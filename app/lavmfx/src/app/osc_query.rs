//! OSC Query panel: finds other apps that list their OSC addresses, shows
//! their address tree and makes control-panel controls that move them
//! ([`lavmfx_core::oscremote`]).

use std::collections::HashSet;
use std::net::Ipv4Addr;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use eframe::egui::{self, RichText, vec2};
use lavmfx_core::Id;
use lavmfx_core::oscremote::{RemoteHost, RemoteNode, RemoteParam, RemoteTree};
use lavmfx_core::signal::panel::Kind;
use lavmfx_core::signal::send::{OscArg, parse_host};
use lavmfx_io::mdns::{Browse, Found};
use lavmfx_io::oscq::{self, Answer};

use super::{LavmfxApp, dock, theme, widgets};

/// The search for apps stops when the panel hasn't been in view this long.
const IDLE: Duration = Duration::from_secs(10);
/// Most controls one click makes.
const MAX_AT_ONCE: usize = 64;

#[derive(Default)]
pub struct OscQueryState {
    browse: Option<Browse>,
    browse_error: Option<String>,
    drawn: Option<Instant>,
    /// `ip:port` of the server, as typed or picked.
    server: String,
    pending: Option<Receiver<Answer>>,
    app: Option<(RemoteHost, RemoteTree)>,
    error: Option<String>,
    filter: String,
    /// Unfolded folders, by path.
    open: HashSet<String>,
    /// The panel new controls go on (`None`: a new one).
    panel: Option<Id>,
    /// Screenshot hook: make controls for the first folder once read.
    demo: bool,
}

/// A visible line of the tree.
struct Row<'a> {
    depth: usize,
    node: Option<&'a RemoteNode>,
    param: Option<usize>,
}

/// What a click in the tree asks for.
enum Act {
    Fold(String),
    /// Controls for these parameters.
    Make(Vec<usize>),
}

impl LavmfxApp {
    /// Once a frame: take answers; stop searching when the panel is closed.
    pub(super) fn tick_osc_query(&mut self) {
        let st = &mut self.osc_query;
        if st.browse.is_some() && st.drawn.is_none_or(|t| t.elapsed() > IDLE) {
            st.browse = None;
        }
        let answer = match st.pending.as_ref().map(Receiver::try_recv) {
            Some(Ok(a)) => a,
            Some(Err(TryRecvError::Disconnected)) => Err("The request was dropped".into()),
            Some(Err(TryRecvError::Empty)) | None => return,
        };
        st.pending = None;
        match answer {
            Ok((host, tree)) => {
                // The same app read again keeps its open folders.
                if st.app.as_ref().is_none_or(|(h, _)| *h != host) {
                    st.open.clear();
                    if let [one] = &tree.root.children[..] {
                        st.open.insert(one.path.clone());
                    }
                }
                st.error = None;
                st.app = Some((host, tree));
            }
            Err(e) => {
                st.error = Some(e);
                st.app = None;
            }
        }
        if std::mem::take(&mut self.osc_query.demo) {
            let first = self.osc_query.app.as_ref().and_then(|(_, t)| t.root.children.first());
            if let Some(f) = first {
                let (path, below) = (f.path.clone(), f.below());
                self.osc_query.open.insert(path);
                self.make_remote_controls(&below);
            }
        }
    }

    fn connect_osc_query(&mut self) {
        let st = &mut self.osc_query;
        let Some((ip, port)) = parse_server(&st.server) else {
            st.error = Some("Type the app's OSC Query address as ip:port, like 192.168.1.20:8080".into());
            return;
        };
        match oscq::fetch(ip, port) {
            Ok(rx) => (st.pending, st.error) = (Some(rx), None),
            Err(e) => st.error = Some(e.to_string()),
        }
    }

    pub(super) fn debug_osc_query(&mut self) {
        self.osc_query.server = std::env::var("LAVMFX_SCREENSHOT_OSCQ").unwrap_or_default();
        self.osc_query.demo = true;
        self.connect_osc_query();
        self.edit_dock(dock::open_osc_query);
    }

    pub(super) fn osc_query_panel(&mut self, ui: &mut egui::Ui) {
        let pal = theme::pal(ui);
        let mut connect = self.osc_query_bar(ui);
        ui.separator();
        let st = &mut self.osc_query;
        if let Some(e) = &st.error {
            ui.add(egui::Label::new(RichText::new(e).color(pal.danger)).wrap());
        }
        // Taken out while its rows are drawn; nothing below replaces it.
        let Some((host, tree)) = st.app.take() else {
            if st.error.is_none() && st.pending.is_none() {
                let t = "Move other apps' parameters from here. Pick an app that offers OSC Query above, or type its \
                         address; then + makes a control for a parameter on a control panel.";
                ui.add(egui::Label::new(RichText::new(t).weak()).wrap());
            }
            return;
        };
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let b = ui.add_enabled(self.osc_query.pending.is_none(), egui::Button::new("Refresh").small());
                connect |= b.on_hover_text("Read the addresses and values again").clicked();
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let n = tree.params.len();
                    let more = if tree.cut { "+" } else { "" };
                    let t = format!("{} · {n}{more} parameters · OSC to {}", host.name, host.osc);
                    ui.add(egui::Label::new(&t).truncate()).on_hover_text(&t);
                });
            });
        });
        self.osc_query_target(ui);
        widgets::search_field(ui, &mut self.osc_query.filter, "Search addresses");
        let act = self.osc_query_rows(ui, &host, &tree);
        self.osc_query.app = Some((host, tree));
        match act {
            Some(Act::Fold(path)) => {
                let open = &mut self.osc_query.open;
                if !open.remove(&path) {
                    open.insert(path);
                }
            }
            Some(Act::Make(list)) => self.make_remote_controls(&list),
            None => {}
        }
        if connect {
            self.connect_osc_query();
        }
    }

    /// The apps found and the address field; true = connect.
    fn osc_query_bar(&mut self, ui: &mut egui::Ui) -> bool {
        let st = &mut self.osc_query;
        st.drawn = Some(Instant::now());
        if st.browse.is_none() && st.browse_error.is_none() {
            match Browse::start() {
                Ok(b) => st.browse = Some(b),
                Err(e) => st.browse_error = Some(e.to_string()),
            }
        }
        let own = self.remote.announced();
        let found: Vec<Found> = st.browse.as_mut().map_or_else(Vec::new, |b| {
            let all = b.poll().iter();
            all.filter(|(full, _)| own.is_none_or(|a| !a.is_own(full)))
                .map(|(_, f)| f.clone())
                .collect()
        });
        let mut connect = false;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let r = ui.menu_button(format!("Apps ({}) ▾", found.len()), |ui| {
                ui.set_min_width(180.0);
                if let Some(e) = &st.browse_error {
                    ui.label(RichText::new(e).weak());
                } else if found.is_empty() {
                    ui.label(RichText::new("None found yet").weak());
                }
                for f in &found {
                    let at = format!("{}:{}", f.ip, f.port);
                    if ui.button(&f.name).on_hover_text(&at).clicked() {
                        st.server = at;
                        connect = true;
                        ui.close();
                    }
                }
            });
            r.response.on_hover_text("Apps on this network that announce OSC Query");
            let r = ui.add(
                egui::TextEdit::singleline(&mut st.server)
                    .hint_text("ip:port")
                    .desired_width(130.0),
            );
            let r = r.on_hover_text("Address of the app's OSC Query (web) server");
            connect |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if st.pending.is_some() {
                ui.label(RichText::new("Reading…").weak());
            } else {
                connect |= ui.button("Connect").clicked();
            }
        });
        if connect && self.osc_query.app.is_none() {
            // With a tree on screen the caller connects after drawing it.
            self.connect_osc_query();
            return false;
        }
        connect
    }

    /// Which panel new controls go on.
    fn osc_query_target(&mut self, ui: &mut egui::Ui) {
        let panels: Vec<(Id, String)> = self.comp.signals.panels().map(|n| (n.id, n.name.clone())).collect();
        let target = &mut self.osc_query.panel;
        if target.is_some_and(|t| panels.iter().all(|(id, _)| *id != t)) {
            *target = None;
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new("Controls go on").weak());
            let name = |t: Option<Id>| {
                let p = panels.iter().find(|(id, _)| Some(*id) == t);
                p.map_or("A new panel", |(_, n)| n.as_str())
            };
            egui::ComboBox::from_id_salt("osc-query-panel")
                .width(140.0)
                .truncate()
                .selected_text(name(*target))
                .show_ui(ui, |ui| {
                    ui.selectable_value(target, None, "A new panel");
                    for (id, n) in &panels {
                        ui.selectable_value(target, Some(*id), n);
                    }
                });
        });
    }

    fn osc_query_rows(&self, ui: &mut egui::Ui, host: &RemoteHost, tree: &RemoteTree) -> Option<Act> {
        let pal = theme::pal(ui);
        let words: Vec<String> = self
            .osc_query
            .filter
            .to_lowercase()
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        let mut rows = Vec::new();
        if words.is_empty() {
            for n in &tree.root.children {
                tree_rows(n, 0, &self.osc_query.open, &mut rows);
            }
        } else {
            let hit = |p: &RemoteParam| {
                let text = format!("{} {}", p.address, p.description).to_lowercase();
                words.iter().all(|w| text.contains(w))
            };
            rows.extend((0..tree.params.len()).filter(|i| hit(&tree.params[*i])).map(|i| Row {
                depth: 0,
                node: None,
                param: Some(i),
            }));
        }
        if rows.is_empty() {
            ui.label(RichText::new("No parameters").weak());
        }
        let mut act = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(
            ui,
            theme::ROW_H,
            rows.len(),
            |ui, range| {
                for row in &rows[range] {
                    let size = vec2(ui.available_width(), theme::ROW_H);
                    let layout = egui::Layout::right_to_left(egui::Align::Center);
                    ui.allocate_ui_with_layout(size, layout, |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if let Some(i) = row.param {
                            let p = &tree.params[i];
                            param_end(ui, p, self.comp.sends_to(&p.address, &host.osc), || {
                                act = Some(Act::Make(vec![i]));
                            });
                        } else if let Some(n) = row.node {
                            let b = ui.small_button("+ all");
                            let b = b.on_hover_text("Make controls for everything in here that has none yet");
                            if b.clicked() {
                                act = Some(Act::Make(n.below()));
                            }
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add_space(row.depth as f32 * 12.0);
                            let folder = row.node.filter(|n| !n.children.is_empty());
                            let (rect, _) = ui.allocate_exact_size(vec2(12.0, theme::ROW_H), egui::Sense::hover());
                            if let Some(n) = folder {
                                let open = self.osc_query.open.contains(&n.path);
                                widgets::fold_arrow(ui.painter(), rect.center(), open, pal.text_weak);
                            }
                            let param = row.param.map(|i| &tree.params[i]);
                            let label = match (row.node, param) {
                                (Some(n), _) => n.name.as_str(),
                                (None, Some(p)) => p.address.as_str(),
                                (None, None) => "",
                            };
                            let text = match param {
                                Some(p) if p.control.is_err() => RichText::new(label).weak(),
                                _ => RichText::new(label),
                            };
                            let r = ui.add(egui::Label::new(text).truncate().sense(egui::Sense::click()));
                            let r = match param {
                                Some(p) if p.description.is_empty() => r.on_hover_text(&p.address),
                                Some(p) => r.on_hover_text(format!("{}\n{}", p.address, p.description)),
                                None => r,
                            };
                            let arrow = ui.interact(rect, r.id.with("arrow"), egui::Sense::click());
                            if let Some(n) = folder
                                && (r.clicked() || arrow.clicked())
                            {
                                act = Some(Act::Fold(n.path.clone()));
                            }
                        });
                    });
                }
            },
        );
        act
    }

    /// Controls for parameters `list` of the app shown, those without one.
    fn make_remote_controls(&mut self, list: &[usize]) {
        let Some((host, tree)) = self.osc_query.app.take() else {
            return;
        };
        let mut todo: Vec<&RemoteParam> = list
            .iter()
            .filter_map(|i| tree.params.get(*i))
            .filter(|p| p.control.is_ok() && !self.comp.sends_to(&p.address, &host.osc))
            .collect();
        let left = todo.len().saturating_sub(MAX_AT_ONCE);
        todo.truncate(MAX_AT_ONCE);
        let mut error = None;
        let mut made = 0;
        if !todo.is_empty() {
            let known = self.osc_query.panel.filter(|p| self.comp.signals.panel(*p).is_some());
            let panel = known.unwrap_or_else(|| self.comp.add_remote_panel(&host.name));
            for p in todo {
                match self.comp.add_remote_control(panel, p, &host.osc) {
                    Ok(a) => {
                        self.sender_known(a.sender, a.source);
                        made += 1;
                    }
                    Err(e) => {
                        error = Some(e);
                        break;
                    }
                }
            }
            if self.osc_query.panel != Some(panel) {
                self.osc_query.panel = Some(panel);
                self.show_surface(panel, false);
            }
        }
        self.status = match (made, error) {
            (n, Some(e)) => format!("{n} controls made. {e}"),
            (0, None) => "Nothing new to make a control for".into(),
            (1, None) => "1 control made".into(),
            (n, None) if left > 0 => format!("{n} controls made, {left} left: click + all again"),
            (n, None) => format!("{n} controls made"),
        };
        self.osc_query.app = Some((host, tree));
    }
}

/// `ip:port`, also as a pasted `http://ip:port/` address.
fn parse_server(text: &str) -> Option<(Ipv4Addr, u16)> {
    let t = text.trim();
    let t = t.strip_prefix("http://").unwrap_or(t);
    let (ip, port) = parse_host(t.split('/').next()?)?;
    Some((ip.parse().ok()?, port))
}

fn tree_rows<'a>(n: &'a RemoteNode, depth: usize, open: &HashSet<String>, out: &mut Vec<Row<'a>>) {
    out.push(Row {
        depth,
        node: Some(n),
        param: n.param,
    });
    if open.contains(&n.path) {
        for c in &n.children {
            tree_rows(c, depth + 1, open, out);
        }
    }
}

/// The right end of a parameter's row: + (or a tick) and its kind and range.
fn param_end(ui: &mut egui::Ui, p: &RemoteParam, made: bool, mut make: impl FnMut()) {
    let c = match &p.control {
        Ok(c) => c,
        Err(why) => {
            ui.label(RichText::new(*why).small().weak());
            return;
        }
    };
    if made {
        ui.add_enabled(false, egui::Button::new("made").small())
            .on_disabled_hover_text("There is a control for it already");
    } else if ui.small_button("+").on_hover_text("Make a control for it").clicked() {
        make();
    }
    let text = match c.kind {
        Kind::Slider => {
            let digits = if c.arg == OscArg::Int { 0 } else { 2 };
            let now = c.lo + c.value * (c.hi - c.lo);
            format!("{now:.digits$}  ({} .. {})", short(c.lo), short(c.hi))
        }
        Kind::Toggle => if c.value >= 0.5 { "on" } else { "off" }.into(),
        Kind::Colour => c.colour.clone().unwrap_or_default(),
        k => k.name().to_lowercase(),
    };
    ui.label(RichText::new(text).small().weak());
}

/// 100.0 → "100", 0.25 → "0.25".
fn short(v: f64) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servers() {
        let want = Some((Ipv4Addr::new(10, 0, 0, 2), 8080));
        for t in [
            "10.0.0.2:8080",
            " http://10.0.0.2:8080/ ",
            "http://10.0.0.2:8080/?HOST_INFO",
        ] {
            assert_eq!(parse_server(t), want, "{t}");
        }
        for t in ["", "10.0.0.2", "studio.local:80", "https://10.0.0.2:80"] {
            assert_eq!(parse_server(t), None, "{t}");
        }
    }

    #[test]
    fn only_open_folders_show_their_rows() {
        let leaf = |name: &str, i| RemoteNode {
            name: name.into(),
            path: format!("/a/{name}"),
            param: Some(i),
            children: vec![],
        };
        let n = RemoteNode {
            name: "a".into(),
            path: "/a".into(),
            param: None,
            children: vec![leaf("x", 0), leaf("y", 1)],
        };
        let rows = |open: &[&str]| {
            let open = open.iter().map(|s| (*s).to_owned()).collect();
            let mut out = Vec::new();
            tree_rows(&n, 0, &open, &mut out);
            out.iter().map(|r| (r.depth, r.param)).collect::<Vec<_>>()
        };
        assert_eq!(rows(&[]), [(0, None)]);
        assert_eq!(rows(&["/a"]), [(0, None), (1, Some(0)), (1, Some(1))]);
    }
}

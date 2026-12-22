//! Control Monitor panel: what comes in (OSC, MIDI, DMX, game controllers),
//! every mapping (key, MIDI, DMX and pad shortcuts, signal links) with a
//! button to remove it, and every control address, to look up and copy.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use eframe::egui::{self, RichText};
use lavmfx_core::control::Value;
use serde_json::Value as J;

use super::{LavmfxApp, theme, widgets};

/// Lines the Incoming log keeps.
const LOG_LINES: usize = 300;
/// How often the address list is built again while shown.
const ADDRESS_REFRESH: Duration = Duration::from_secs(2);

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum View {
    #[default]
    Incoming,
    Outgoing,
    Mappings,
    Addresses,
}

/// One message that came in.
struct Line {
    at: Instant,
    kind: &'static str,
    text: String,
}

/// The panel's state (not saved).
#[derive(Default)]
pub struct ControlMonitor {
    log: VecDeque<Line>,
    /// What went out: senders, OSC output, MIDI feedback, the MIDI clock.
    out: VecDeque<Line>,
    paused: bool,
    view: View,
    filter: String,
    /// Control addresses and what they do, and when they were listed.
    addresses: Option<(Instant, Vec<(String, String)>)>,
}

impl ControlMonitor {
    /// Debug hook: show the Mappings (`m`) or Addresses (`a`) view, filtered.
    pub fn debug_show(&mut self, view: char, filter: &str) {
        self.view = match view {
            'm' => View::Mappings,
            'a' => View::Addresses,
            _ => View::Incoming,
        };
        self.filter = filter.to_owned();
        self.note("OSC", "/composition/layers/1/video/opacity 0.500".into());
        self.note("MIDI", "nanoKONTROL2: CC 7 ch1 = 64".into());
    }

    /// Note an incoming message (dropped while paused).
    pub fn note(&mut self, kind: &'static str, text: String) {
        if !self.paused {
            push(&mut self.log, kind, text);
        }
    }

    /// Note a message that went out.
    pub fn note_out(&mut self, kind: &'static str, text: String) {
        if !self.paused {
            push(&mut self.out, kind, text);
        }
    }
}

fn push(log: &mut VecDeque<Line>, kind: &'static str, text: String) {
    if log.len() >= LOG_LINES {
        log.pop_front();
    }
    log.push_back(Line {
        at: Instant::now(),
        kind,
        text,
    });
}

/// An OSC value as text.
pub fn value_text(v: &Value) -> String {
    match v {
        Value::Trigger => "(press)".into(),
        Value::Float(f) => format!("{f:.3}"),
        Value::Int(i) => i.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Str(s) => format!("\"{s}\""),
        Value::Step(d) => format!("step {d:+}"),
    }
}

/// Every leaf of an OSCQuery tree: (address, description).
fn leaves(node: &J, out: &mut Vec<(String, String)>) {
    if let (Some(path), Some(_)) = (node.get("FULL_PATH").and_then(J::as_str), node.get("TYPE")) {
        let what = node.get("DESCRIPTION").and_then(J::as_str).unwrap_or_default();
        out.push((path.to_owned(), what.to_owned()));
    }
    if let Some(J::Object(c)) = node.get("CONTENTS") {
        for child in c.values() {
            leaves(child, out);
        }
    }
}

/// A mapping row: what it removes.
enum Remove {
    Key(usize),
    Midi(usize),
    Dmx(usize),
    Pad(usize),
    Link(String, lavmfx_core::Id),
}

impl LavmfxApp {
    pub(super) fn control_monitor_panel(&mut self, ui: &mut egui::Ui) {
        let pal = theme::pal(ui);
        ui.horizontal(|ui| {
            let m = &mut self.ctl_mon;
            for (v, name, hover) in [
                (
                    View::Incoming,
                    "Incoming",
                    "OSC, MIDI, DMX and game controller messages as they come in",
                ),
                (
                    View::Outgoing,
                    "Outgoing",
                    "What goes out: OSC output (changed values), MIDI to controllers, the MIDI clock's \
                     state, and the senders (View › Panels › Senders)",
                ),
                (
                    View::Mappings,
                    "Mappings",
                    "Every shortcut and signal link, to check or remove",
                ),
                (
                    View::Addresses,
                    "Addresses",
                    "Every OSC / REST address; click one to copy it",
                ),
            ] {
                if ui.selectable_label(m.view == v, name).on_hover_text(hover).clicked() {
                    m.view = v;
                }
            }
        });
        ui.horizontal(|ui| {
            let m = &mut self.ctl_mon;
            ui.add(
                egui::TextEdit::singleline(&mut m.filter)
                    .hint_text("Filter")
                    .desired_width((ui.available_width() - 120.0).max(80.0)),
            );
            if matches!(m.view, View::Incoming | View::Outgoing) {
                let t = if m.paused { "Resume" } else { "Pause" };
                if ui.button(t).on_hover_text("Stop / go on logging").clicked() {
                    m.paused = !m.paused;
                }
                if ui.button("Clear").clicked() {
                    let outgoing = m.view == View::Outgoing;
                    if outgoing { m.out.clear() } else { m.log.clear() }
                }
            }
        });
        ui.separator();
        let filter = self.ctl_mon.filter.trim().to_lowercase();
        let hit = |s: &str| filter.is_empty() || s.to_lowercase().contains(&filter);
        match self.ctl_mon.view {
            View::Incoming | View::Outgoing => {
                let incoming = self.ctl_mon.view == View::Incoming;
                let log = if incoming { &self.ctl_mon.log } else { &self.ctl_mon.out };
                if log.is_empty() {
                    let t = if incoming {
                        "Nothing came in yet. OSC needs Preferences › OSC input on; MIDI a device \
                         ticked in Preferences › MIDI."
                    } else {
                        "Nothing sent yet. OSC output and MIDI outputs are set in Preferences; \
                         View › Panels › Senders sends signals and parameters out."
                    };
                    ui.add(egui::Label::new(RichText::new(t).weak()).wrap());
                    return;
                }
                let now = Instant::now();
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for l in log.iter().filter(|l| hit(&l.text) || hit(l.kind)) {
                            ui.horizontal(|ui| {
                                let ago = now.duration_since(l.at).as_secs_f32();
                                ui.label(RichText::new(format!("{ago:>5.1} s")).small().monospace().weak());
                                ui.label(RichText::new(l.kind).small().color(pal.accent));
                                let r = ui.add(egui::Label::new(RichText::new(&l.text).monospace()).truncate());
                                copy_menu(&r, address_of(&l.text));
                            });
                        }
                    });
                ui.ctx().request_repaint_after(Duration::from_millis(250));
            }
            View::Mappings => self.mappings_view(ui, &hit),
            View::Addresses => {
                let stale = self
                    .ctl_mon
                    .addresses
                    .as_ref()
                    .is_none_or(|(at, _)| at.elapsed() > ADDRESS_REFRESH);
                if stale {
                    let mut list = Vec::new();
                    leaves(&lavmfx_core::oscquery::tree(&self.comp), &mut list);
                    use lavmfx_core::signal::NodeKind;
                    // No parameter to address.
                    let formula = |id| {
                        self.comp
                            .signals
                            .nodes
                            .iter()
                            .any(|n| n.id == id && matches!(n.kind, NodeKind::Expr { .. } | NodeKind::Math(_)))
                    };
                    // Panel controls are in the tree already.
                    let on_panel = |p: Option<_>| p.is_some_and(|p| self.comp.signals.panel(p).is_some());
                    let outputs = self.comp.signals.outputs();
                    for n in outputs.iter().filter(|o| !formula(o.id) && !on_panel(o.parent)) {
                        let a = format!("/composition/signals/{}", lavmfx_core::control::norm(&n.name));
                        if !list.iter().any(|(p, _)| *p == a) {
                            list.push((a, format!("Signal {}", n.name)));
                        }
                    }
                    list.sort();
                    self.ctl_mon.addresses = Some((Instant::now(), list));
                }
                let Some((_, list)) = &self.ctl_mon.addresses else {
                    return;
                };
                let rows: Vec<&(String, String)> = list.iter().filter(|(a, w)| hit(a) || hit(w)).collect();
                ui.label(
                    RichText::new(format!("{} addresses · click one to copy it", rows.len()))
                        .small()
                        .weak(),
                );
                let h = ui.spacing().interact_size.y;
                let mut copied = None;
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show_rows(ui, h, rows.len(), |ui, range| {
                        for (a, what) in &rows[range] {
                            ui.horizontal(|ui| {
                                let r = ui
                                    .add(
                                        egui::Label::new(RichText::new(a).monospace())
                                            .truncate()
                                            .sense(egui::Sense::click()),
                                    )
                                    .on_hover_text(if what.is_empty() { a.as_str() } else { what.as_str() });
                                if r.clicked() {
                                    copied = Some(a.clone());
                                }
                            });
                        }
                    });
                if let Some(a) = copied {
                    ui.ctx().copy_text(a.clone());
                    self.status = format!("Copied {a}");
                }
            }
        }
    }

    fn mappings_view(&mut self, ui: &mut egui::Ui, hit: &dyn Fn(&str) -> bool) {
        let pal = theme::pal(ui);
        let names: Vec<(lavmfx_core::Id, String)> = self
            .comp
            .signals
            .outputs()
            .into_iter()
            .map(|n| (n.id, n.name))
            .collect();
        let signal = |id| {
            names
                .iter()
                .find(|(i, _)| *i == id)
                .map_or("(deleted signal)".to_owned(), |(_, n)| n.clone())
        };
        // (kind, from, address, remove)
        let mut rows: Vec<(&'static str, String, String, Remove)> = Vec::new();
        let s = &self.shortcuts;
        for (i, k) in s.keys.iter().enumerate() {
            rows.push(("Key", super::shortcuts::key_label(k), k.address.clone(), Remove::Key(i)));
        }
        for (i, m) in s.midi.iter().enumerate() {
            let dev = m.device.clone().unwrap_or_else(|| "any device".into());
            rows.push((
                "MIDI",
                format!("{} · {dev}", m.label()),
                m.address.clone(),
                Remove::Midi(i),
            ));
        }
        for (i, d) in s.dmx.iter().enumerate() {
            rows.push(("DMX", d.label(), d.address.clone(), Remove::Dmx(i)));
        }
        for (i, p) in s.pads.iter().enumerate() {
            let dev = p.device.clone().unwrap_or_else(|| "any pad".into());
            rows.push((
                "Pad",
                format!("{} · {dev}", p.label()),
                p.address.clone(),
                Remove::Pad(i),
            ));
        }
        for l in &self.comp.signal_links {
            let mode = match l.mode {
                lavmfx_core::signal::links::LinkMode::Press => "presses",
                lavmfx_core::signal::links::LinkMode::Switch => "switches",
                lavmfx_core::signal::links::LinkMode::Follow => "sets",
            };
            rows.push((
                "Signal",
                format!("{} {mode}", signal(l.signal)),
                l.address.clone(),
                Remove::Link(l.address.clone(), l.signal),
            ));
        }
        rows.retain(|(k, from, a, _)| hit(k) || hit(from) || hit(a));
        if rows.is_empty() {
            let t = "No mappings. Shortcuts › Edit Keyboard / MIDI / DMX / Gamepad Shortcuts makes them; \
                     drag a signal onto a button or list for a signal link.";
            ui.add(egui::Label::new(RichText::new(t).weak()).wrap());
            return;
        }
        let mut remove = None;
        let h = ui.spacing().interact_size.y;
        let from_w = (ui.available_width() * 0.3).clamp(90.0, 200.0);
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_rows(ui, h, rows.len(), |ui, range| {
                for (kind, from, address, r) in rows.drain(range) {
                    ui.horizontal(|ui| {
                        let x = widgets::icon_button(ui, widgets::Icon::Close, false, egui::vec2(18.0, 18.0), true);
                        if x.on_hover_text("Remove this mapping").clicked() {
                            remove = Some(r);
                        }
                        let left = egui::Layout::left_to_right(egui::Align::Center);
                        ui.allocate_ui_with_layout(egui::vec2(42.0, h), left, |ui| {
                            ui.set_width(42.0);
                            ui.label(RichText::new(kind).small().color(pal.accent));
                        });
                        ui.allocate_ui_with_layout(egui::vec2(from_w, h), left, |ui| {
                            ui.set_width(from_w);
                            ui.add(egui::Label::new(&from).truncate()).on_hover_text(&from);
                        });
                        let a = ui.add(egui::Label::new(RichText::new(&address).monospace()).truncate());
                        copy_menu(&a.on_hover_text(&address), Some(address.clone()));
                    });
                }
            });
        let Some(r) = remove else { return };
        let s = &mut self.shortcuts;
        let saved = match r {
            Remove::Key(i) => (i < s.keys.len()).then(|| s.keys.remove(i)).is_some(),
            Remove::Midi(i) => (i < s.midi.len()).then(|| s.midi.remove(i)).is_some(),
            Remove::Dmx(i) => (i < s.dmx.len()).then(|| s.dmx.remove(i)).is_some(),
            Remove::Pad(i) => (i < s.pads.len()).then(|| s.pads.remove(i)).is_some(),
            Remove::Link(address, signal) => {
                lavmfx_core::signal::links::unlink(&mut self.comp.signal_links, &address, Some(signal));
                false
            }
        };
        if saved && let Err(e) = self.shortcuts.save() {
            self.status = format!("Shortcuts not saved: {e}");
        }
    }
}

/// The control address at the start of a log line, if it has one.
fn address_of(text: &str) -> Option<String> {
    text.split_whitespace()
        .next()
        .filter(|a| a.starts_with('/'))
        .map(str::to_owned)
}

/// Right-click: copy the address.
fn copy_menu(r: &egui::Response, address: Option<String>) {
    let Some(a) = address else { return };
    r.context_menu(|ui| {
        if ui.button("Copy address").clicked() {
            ui.ctx().copy_text(a.clone());
            ui.close();
        }
    });
}

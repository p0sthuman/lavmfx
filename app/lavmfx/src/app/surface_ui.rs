//! Control panels (`Tab::Surface(n)`): the sliders, buttons, XY pads and
//! colours of a panel node ([`lavmfx_core::signal::panel`]) on their grid.
//!
//! Locked, the controls play: sliders drag like every slider of the app,
//! pads and multi-sliders go where the pointer is, buttons are on while
//! held. With **Edit** on they're moved, resized and set up instead: drag a
//! control to move it, its corner to resize it, click it to show its
//! settings below the grid.
//!
//! Each dock tab shows one panel, picked with the tabs at its top, so two
//! panels can be open side by side.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc;

use eframe::egui::{self, Align2, FontId, Rect, RichText, Sense, Stroke, StrokeKind, pos2, vec2};
use lavmfx_core::Id;
use lavmfx_core::control::norm;
use lavmfx_core::signal::links::LinkMode;
use lavmfx_core::signal::panel::{Body, Cells, Control, Kind, MAX_CELLS, MAX_SLIDERS, Panel, PanelFile};
use lavmfx_core::signal::{NodeKind, Signals};

use super::bin_ui::fit;
use super::shortcuts::{LearnTarget, learn_target};
use super::{LavmfxApp, dock, signals_ui, theme, widgets};

/// Space between controls.
const GAP: f32 = 4.0;
/// Rows are never lower than this: a panel that needs more height scrolls.
const MIN_ROW: f32 = 26.0;
/// The corner that resizes a control.
const CORNER: f32 = 12.0;

/// How one tab shows its panel (not saved).
#[derive(Debug, Clone, Default)]
pub struct SurfaceView {
    /// Panel node shown (None: the tab's own number in the list).
    panel: Option<Id>,
    edit: bool,
    /// Control whose settings show while editing.
    selected: Option<Id>,
    /// Panel being renamed.
    rename: Option<(Id, String)>,
    drag: Option<Drag>,
}

/// A control being moved or resized.
#[derive(Debug, Clone, Copy)]
struct Drag {
    control: Id,
    resize: bool,
    from: egui::Pos2,
    cells: Cells,
}

#[derive(Default)]
pub struct Surfaces {
    views: HashMap<u8, SurfaceView>,
    /// Button held by the pointer.
    held: Option<Id>,
    import: Option<mpsc::Receiver<Option<PathBuf>>>,
    export: Option<mpsc::Receiver<Result<PathBuf, String>>>,
}

/// Changes picked in the panel, made after drawing it.
enum Act {
    New,
    RemovePanel(Id),
    Duplicate(Id),
    Import,
    Export(Id),
    Rename(Id, String),
    Add(Kind),
    Copy(Id),
    Remove(Id),
    Sliders(Id, u32),
    Grid(u32, u32),
}

impl LavmfxApp {
    /// View › Panels › Control Panel.
    pub(super) fn surface_view_menu(&mut self, ui: &mut egui::Ui) {
        let t = dock::Tab::Surface(0);
        let mut shown = dock::is_visible(&self.dock, t);
        let behind = !shown && dock::is_open(&self.dock, t);
        let r = ui.checkbox(&mut shown, t.title());
        let r = if behind {
            r.on_hover_text("Open behind another tab: click to bring it to the front")
        } else {
            r.on_hover_text("Your own sliders, buttons, XY pads and colours; each one is a signal")
        };
        if r.clicked() {
            if dock::is_open(&self.dock, t) {
                dock::show_or_hide_tab(&mut self.dock, t);
            } else {
                dock::open_surface_tab(&mut self.dock);
            }
        }
    }

    /// Show panel node `id` in the first control panel tab (opened if needed).
    pub(super) fn show_surface(&mut self, id: Id, edit: bool) {
        let v = self.surfaces.views.entry(0).or_default();
        *v = SurfaceView {
            panel: Some(id),
            edit,
            ..Default::default()
        };
        dock::open_surface_tab(&mut self.dock);
    }

    /// Once a frame: let go of a button whose press ended out of sight, and
    /// take what the file dialogs picked.
    pub(super) fn tick_surfaces(&mut self, ctx: &egui::Context) {
        if let Some(id) = self.surfaces.held
            && !ctx.input(|i| i.pointer.primary_down() && i.focused)
        {
            lavmfx_core::trigger::hold(id, false);
            self.surfaces.held = None;
        }
        let picked = match &self.surfaces.import {
            Some(rx) => match rx.try_recv() {
                Ok(p) => Some(p),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => Some(None),
            },
            None => None,
        };
        if let Some(file) = picked {
            self.surfaces.import = None;
            if let Some(p) = file {
                self.import_panel_file(&p);
            }
        }
        if let Some(rx) = &self.surfaces.export {
            match rx.try_recv() {
                Ok(r) => {
                    self.surfaces.export = None;
                    self.status = match r {
                        Ok(p) => format!("Control panel saved: {}", p.display()),
                        Err(e) => format!("Control panel not saved: {e}"),
                    };
                }
                Err(mpsc::TryRecvError::Empty) => {}
                // Cancelled.
                Err(mpsc::TryRecvError::Disconnected) => self.surfaces.export = None,
            }
        }
    }

    /// Screenshot hook: a panel with every kind of control.
    pub(super) fn surface_shot(&mut self, edit: bool) {
        let ids = &mut self.comp.ids;
        let s = &mut self.comp.signals;
        let p = s.add(ids, NodeKind::Panel(Box::default()));
        let made: Vec<Id> = Kind::ALL
            .iter()
            .filter_map(|(k, _)| s.add_control(ids, p, *k))
            .collect();
        for &id in &made {
            let Some(c) = s.control_mut(id) else { continue };
            match &mut c.body {
                Body::Slider { value } => value.set(0.7),
                Body::Toggle { value } => value.value = true,
                Body::Multi { sliders } => {
                    for (i, p) in sliders.iter_mut().enumerate() {
                        p.set(0.5 + 0.4 * (i as f64 * 0.9).sin());
                    }
                }
                _ => {}
            }
        }
        let slider = made.first().and_then(|id| s.control(*id)?.1.body.part_id(0));
        if let (Some(id), Some(l)) = (slider, self.comp.layers.first_mut()) {
            l.master.inputs.get_or_insert_with(Default::default).bind(id);
        }
        self.show_surface(p, edit);
        if let Some(v) = self.surfaces.views.get_mut(&0).filter(|_| edit) {
            v.selected = made.first().copied();
        }
    }

    fn import_panel_file(&mut self, path: &std::path::Path) {
        let file = std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|t| PanelFile::parse(&t));
        match file {
            Ok(f) => {
                let id = self.comp.signals.import_panel(&mut self.comp.ids, f);
                self.show_surface(id, false);
                self.status = format!(
                    "Control panel {} added",
                    self.comp.signals.name_of(id).unwrap_or_default()
                );
            }
            Err(e) => self.status = format!("{}: {e}", path.display()),
        }
    }

    /// Control panel tab `n`.
    pub(super) fn surface_panel(&mut self, ui: &mut egui::Ui, n: u8) {
        let panels: Vec<(Id, String)> = self.comp.signals.panels().map(|p| (p.id, p.name.clone())).collect();
        let mut view = self.surfaces.views.remove(&n).unwrap_or_default();
        let shown = view
            .panel
            .filter(|id| panels.iter().any(|(p, _)| p == id))
            .or_else(|| panels.get(usize::from(n)).or(panels.first()).map(|p| p.0));
        view.panel = shown;
        let mut acts = Vec::new();
        self.surface_bar(ui, &panels, &mut view, &mut acts);
        match shown {
            Some(id) => {
                ui.separator();
                self.surface_body(ui, id, &mut view, &mut acts);
            }
            None => {
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "A control panel holds your own sliders, buttons, XY pads and colours. Each one is a \
                             signal: drag it onto any parameter to move that parameter, also over MIDI and OSC.",
                        )
                        .weak(),
                    )
                    .wrap(),
                );
                if ui.button("New control panel").clicked() {
                    acts.push(Act::New);
                }
            }
        }
        for a in acts {
            self.surface_act(a, &mut view);
        }
        self.surfaces.views.insert(n, view);
    }

    fn surface_act(&mut self, a: Act, view: &mut SurfaceView) {
        let ids = &mut self.comp.ids;
        let signals = &mut self.comp.signals;
        let show = |view: &mut SurfaceView, id, edit| {
            *view = SurfaceView {
                panel: Some(id),
                edit,
                ..Default::default()
            }
        };
        match a {
            Act::New => {
                let id = signals.add(ids, NodeKind::Panel(Box::default()));
                show(view, id, true);
            }
            Act::RemovePanel(id) => {
                signals.remove(id);
                *view = SurfaceView::default();
            }
            Act::Duplicate(id) => {
                if let Some(f) = signals.export_panel(id) {
                    let id = signals.import_panel(ids, f);
                    show(view, id, view.edit);
                }
            }
            Act::Rename(id, name) => {
                if let Err(e) = signals.rename(id, &name) {
                    self.status = format!("Not renamed: {e}");
                }
            }
            Act::Add(kind) => {
                let id = view.panel.and_then(|p| signals.add_control(ids, p, kind));
                match id {
                    Some(_) => view.selected = id,
                    None => self.status = "No room left on this control panel".into(),
                }
            }
            Act::Copy(id) => match signals.duplicate_control(ids, id) {
                Some(c) => view.selected = Some(c),
                None => self.status = "No room left on this control panel".into(),
            },
            Act::Remove(id) => {
                signals.remove(id);
                view.selected = None;
            }
            Act::Sliders(id, n) => {
                if let Err(e) = signals.set_control_sliders(ids, id, n) {
                    self.status = format!("Can't change the number of sliders: {e}");
                }
            }
            Act::Grid(cols, rows) => {
                if let Some(p) = view.panel.and_then(|id| signals.panel_mut(id)) {
                    p.set_grid(cols, rows);
                }
            }
            Act::Import => {
                let (tx, rx) = mpsc::channel();
                std::thread::spawn(move || {
                    let file = rfd::FileDialog::new()
                        .set_title("Import a control panel")
                        .add_filter("Control panel", &["json"])
                        .pick_file();
                    let _ = tx.send(file);
                });
                self.surfaces.import = Some(rx);
            }
            Act::Export(id) => {
                let Some(f) = signals.export_panel(id) else { return };
                let (tx, rx) = mpsc::channel();
                std::thread::spawn(move || {
                    let file = rfd::FileDialog::new()
                        .set_title("Export this control panel")
                        .add_filter("Control panel", &["json"])
                        .set_file_name(format!("{}.json", f.name))
                        .save_file();
                    if let Some(p) = file {
                        let r = serde_json::to_string_pretty(&f)
                            .map_err(|e| e.to_string())
                            .and_then(|t| std::fs::write(&p, t).map_err(|e| e.to_string()));
                        let _ = tx.send(r.map(|()| p));
                    }
                });
                self.surfaces.export = Some(rx);
            }
        }
    }

    /// The panel tabs, Edit, and while editing + Add and the grid size.
    fn surface_bar(&mut self, ui: &mut egui::Ui, panels: &[(Id, String)], view: &mut SurfaceView, acts: &mut Vec<Act>) {
        let port = self.web_port();
        let mut web_on = false;
        ui.horizontal_wrapped(|ui| {
            for (id, name) in panels {
                if let Some((rid, text)) = &mut view.rename
                    && rid == id
                {
                    let r = ui.add(egui::TextEdit::singleline(text).desired_width(100.0));
                    widgets::focus_first_frame(ui, &r);
                    if r.lost_focus() {
                        if ui.input(|i| !i.key_pressed(egui::Key::Escape)) && text != name {
                            acts.push(Act::Rename(*id, text.clone()));
                        }
                        view.rename = None;
                    }
                    continue;
                }
                let r = ui
                    .selectable_label(view.panel == Some(*id), name)
                    .on_hover_text("Double-click to rename; right-click for more");
                if r.clicked() && view.panel != Some(*id) {
                    *view = SurfaceView {
                        panel: Some(*id),
                        edit: view.edit,
                        ..Default::default()
                    };
                }
                if r.double_clicked() {
                    view.rename = Some((*id, name.clone()));
                }
                r.context_menu(|ui| {
                    if ui.button("Rename…").clicked() {
                        view.rename = Some((*id, name.clone()));
                        ui.close();
                    }
                    if ui.button("Duplicate").clicked() {
                        acts.push(Act::Duplicate(*id));
                        ui.close();
                    }
                    if ui
                        .button("Export…")
                        .on_hover_text("Save this panel as a file, for other compositions")
                        .clicked()
                    {
                        acts.push(Act::Export(*id));
                        ui.close();
                    }
                    if ui.button("Remove panel").clicked() {
                        acts.push(Act::RemovePanel(*id));
                        ui.close();
                    }
                });
            }
            ui.menu_button("+", |ui| {
                if ui.button("New control panel").clicked() {
                    acts.push(Act::New);
                    ui.close();
                }
                if ui
                    .button("Import…")
                    .on_hover_text("Add a panel saved with Export")
                    .clicked()
                {
                    acts.push(Act::Import);
                    ui.close();
                }
            })
            .response
            .on_hover_text("New control panel, or import one");
            let Some(p) = view.panel.and_then(|id| self.comp.signals.panel(id)) else {
                return;
            };
            ui.separator();
            if ui
                .selectable_label(view.edit, "Edit")
                .on_hover_text("Add, move, resize and set up controls; off: play them")
                .clicked()
            {
                view.edit = !view.edit;
                view.drag = None;
            }
            let shown = view.panel.unwrap_or_default();
            ui.menu_button("Web", |ui| {
                web_menu(ui, port, &self.prefs.webserver.address, shown, &mut web_on)
            })
            .response
            .on_hover_text("Play the panels from a phone, a tablet or a browser");
            if !view.edit {
                return;
            }
            ui.menu_button("+ Add ▾", |ui| {
                for (k, name) in Kind::ALL {
                    if ui.button(name).on_hover_text(kind_hover(k)).clicked() {
                        acts.push(Act::Add(k));
                        ui.close();
                    }
                }
            });
            let (mut cols, mut rows) = (p.cols, p.rows);
            let size = |ui: &mut egui::Ui, v: &mut u32, unit: &str| {
                ui.add(egui::DragValue::new(v).range(1..=MAX_CELLS).speed(0.1).suffix(unit))
                    .on_hover_text("Grid size; never smaller than the controls need")
                    .changed()
            };
            if size(ui, &mut cols, " columns") | size(ui, &mut rows, " rows") {
                acts.push(Act::Grid(cols, rows));
            }
        });
        if web_on {
            self.prefs.webserver.enabled = true;
            if let Err(e) = self.prefs.save() {
                self.status = format!("Preferences not saved: {e}");
            }
        }
    }

    /// The grid, and the selected control's settings below it.
    fn surface_body(&mut self, ui: &mut egui::Ui, id: Id, view: &mut SurfaceView, acts: &mut Vec<Act>) {
        let snapshot = view.edit.then(|| self.comp.signals.clone());
        let selected = view.selected.filter(|_| view.edit);
        let held = &mut self.surfaces.held;
        let Some(node) = self.comp.signals.node_mut(id) else {
            return;
        };
        let address = format!("/composition/signals/{}", norm(&node.name));
        let NodeKind::Panel(p) = &mut node.kind else { return };
        let mut area = ui.available_rect_before_wrap();
        let settings = selected.is_some_and(|s| p.controls.iter().any(|c| c.id == s));
        // The settings go beside the grid when there's room, else below it.
        let mut side = area;
        if settings && area.width() > 560.0 {
            area.max.x -= (area.width() * 0.45).clamp(260.0, 340.0);
            side.min.x = area.max.x + 8.0;
        } else if settings {
            area.max.y -= (area.height() * 0.45).clamp(0.0, 230.0);
            side.min.y = area.max.y + 6.0;
        }
        let whole = ui.available_rect_before_wrap();
        let mut grid_ui = ui.new_child(egui::UiBuilder::new().id_salt("grid").max_rect(area));
        egui::ScrollArea::vertical()
            .id_salt(("surface-grid", id))
            .auto_shrink([false, false])
            .show(&mut grid_ui, |ui| {
                let size = vec2(ui.available_width(), area.height().max(p.rows as f32 * MIN_ROW));
                let (area, _) = ui.allocate_exact_size(size, Sense::hover());
                surface_grid(ui, area, p, &address, view, held, acts);
            });
        if let (true, Some(bus), Some(c)) = (
            settings,
            &snapshot,
            selected.and_then(|s| p.controls.iter_mut().find(|c| c.id == s)),
        ) {
            let mut ui = ui.new_child(egui::UiBuilder::new().id_salt("settings").max_rect(side));
            egui::ScrollArea::vertical()
                .id_salt(("control-settings", c.id))
                .auto_shrink([false, false])
                .show(&mut ui, |ui| control_settings(ui, bus, c, acts));
        }
        ui.allocate_rect(whole, Sense::hover());
    }
}

/// The controls on their cells, to play or (Edit) to arrange.
fn surface_grid(
    ui: &mut egui::Ui,
    area: Rect,
    p: &mut Panel,
    address: &str,
    view: &mut SurfaceView,
    held: &mut Option<Id>,
    acts: &mut Vec<Act>,
) {
    if p.controls.is_empty() {
        let t = if view.edit {
            "Empty: add controls with + Add"
        } else {
            "Empty: press Edit to add controls"
        };
        ui.painter().text(
            area.center(),
            Align2::CENTER_CENTER,
            t,
            FontId::proportional(13.0),
            theme::pal(ui).text_weak,
        );
    }
    let grid = Grid::new(area, p);
    if view.edit {
        edit_grid(ui, &grid, p, view, acts);
    } else {
        for c in &mut p.controls {
            let a = format!("{address}/{}", norm(&c.name));
            play_control(ui, grid.rect(&c.cells), c, &a, held);
        }
    }
}

/// Where the panels' web page is, or how to turn it on.
fn web_menu(ui: &mut egui::Ui, port: Option<u16>, address: &str, panel: Id, turn_on: &mut bool) {
    ui.set_min_width(240.0);
    let Some(port) = port else {
        ui.label("The web page needs the webserver.");
        menu_note(
            ui,
            "Devices on your network can then reach this app (Preferences › Webserver).",
        );
        if ui.button("Turn on the webserver").clicked() {
            *turn_on = true;
        }
        return;
    };
    let page = |host: &str| format!("http://{host}:{port}/panels#{panel}");
    if ui.button("Open in the browser").clicked() {
        ui.ctx().open_url(egui::OpenUrl::new_tab(page("127.0.0.1")));
        ui.close();
    }
    let local = address.starts_with("127.") || address == "localhost";
    match lan_address().filter(|_| !local) {
        Some(ip) => {
            let url = page(&ip.to_string());
            ui.label("On a phone or tablet in the same network:");
            if ui
                .button(RichText::new(&url).monospace())
                .on_hover_text("Click to copy")
                .clicked()
            {
                ui.ctx().copy_text(url);
                ui.close();
            }
            menu_note(
                ui,
                &format!("If the page doesn't open there, this computer's firewall blocks it: allow TCP port {port}."),
            );
        }
        None if local => {
            menu_note(
                ui,
                "Only this computer can open it: the Listen Address in Preferences › Webserver is 127.0.0.1. \
                 With 0.0.0.0 other devices can open it too.",
            );
        }
        None => {
            menu_note(ui, "No network found for other devices.");
        }
    }
}

/// A small wrapped paragraph in a menu.
fn menu_note(ui: &mut egui::Ui, text: &str) {
    ui.set_max_width(300.0);
    ui.add(egui::Label::new(RichText::new(text).small().weak()).wrap());
}

/// This computer's address on the local network. Connecting a UDP socket
/// only picks the route; nothing is sent.
fn lan_address() -> Option<std::net::IpAddr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("10.255.255.255:9").ok()?;
    s.local_addr().ok().map(|a| a.ip()).filter(|ip| !ip.is_loopback())
}

fn kind_hover(k: Kind) -> &'static str {
    match k {
        Kind::Slider => "A value from 0 to 1",
        Kind::Button => "On while you hold it",
        Kind::Toggle => "On / off",
        Kind::Pad => "Two values at once: left to right is x, bottom to top is y",
        Kind::Colour => "A colour that colour parameters can follow",
        Kind::Multi => "Several sliders side by side; drag across them to draw",
    }
}

/// Where cells are on screen.
struct Grid {
    area: Rect,
    cell: egui::Vec2,
}

impl Grid {
    fn new(area: Rect, p: &Panel) -> Self {
        Self {
            area,
            cell: vec2(
                area.width() / p.cols.max(1) as f32,
                area.height() / p.rows.max(1) as f32,
            ),
        }
    }

    fn rect(&self, c: &Cells) -> Rect {
        let min = self.area.min + vec2(c.x as f32 * self.cell.x, c.y as f32 * self.cell.y);
        let r = Rect::from_min_size(min, vec2(c.w as f32 * self.cell.x, c.h as f32 * self.cell.y));
        r.shrink((GAP / 2.0).min(r.width() / 4.0).min(r.height() / 4.0))
    }

    /// `d` (a pointer's way) in whole cells.
    fn cells(&self, d: egui::Vec2) -> (i64, i64) {
        let n = |d: f32, c: f32| (d / c.max(1.0)).round() as i64;
        (n(d.x, self.cell.x), n(d.y, self.cell.y))
    }
}

/// `from` moved (or resized) by whole cells, kept inside `cols` × `rows`.
fn dragged(from: Cells, resize: bool, (dx, dy): (i64, i64), cols: u32, rows: u32) -> Cells {
    let add = |v: u32, d: i64, lo: u32, hi: u32| (i64::from(v) + d).clamp(i64::from(lo), i64::from(hi.max(lo))) as u32;
    if resize {
        Cells {
            w: add(from.w, dx, 1, cols.saturating_sub(from.x)),
            h: add(from.h, dy, 1, rows.saturating_sub(from.y)),
            ..from
        }
    } else {
        Cells {
            x: add(from.x, dx, 0, cols.saturating_sub(from.w)),
            y: add(from.y, dy, 0, rows.saturating_sub(from.h)),
            ..from
        }
    }
}

/// Edit mode: the cells, and the controls to select, move and resize.
fn edit_grid(ui: &mut egui::Ui, grid: &Grid, p: &mut Panel, view: &mut SurfaceView, acts: &mut Vec<Act>) {
    let pal = theme::pal(ui);
    let one = |x, y| Cells { x, y, w: 1, h: 1 };
    for y in 0..p.rows {
        for x in 0..p.cols {
            ui.painter().rect_stroke(
                grid.rect(&one(x, y)),
                2.0,
                Stroke::new(1.0, pal.border),
                StrokeKind::Inside,
            );
        }
    }
    let mut place = None;
    for c in &p.controls {
        let rect = grid.rect(&c.cells);
        let r = ui.interact(
            rect,
            ui.scope_id().with(("control-edit", c.id)),
            Sense::click_and_drag(),
        );
        let corner = Rect::from_min_max(rect.max - vec2(CORNER, CORNER), rect.max);
        let rc = ui.interact(corner, ui.scope_id().with(("control-size", c.id)), Sense::drag());
        let on = view.selected == Some(c.id);
        ui.painter()
            .rect_filled(rect, 3.0, if on { pal.accent_dim } else { pal.button });
        ui.painter().rect_stroke(
            rect,
            3.0,
            Stroke::new(if on { 2.0 } else { 1.0 }, if on { pal.accent } else { pal.text_weak }),
            StrokeKind::Inside,
        );
        let inner = rect.shrink(4.0);
        let painter = ui.painter_at(rect);
        let name = fit(&painter, &c.name, 12.0, inner.width(), pal.text_strong);
        painter.galley(inner.min, name, pal.text_strong);
        if rect.height() > 34.0 {
            let kind = fit(&painter, c.body.kind().name(), 10.0, inner.width(), pal.text_weak);
            painter.galley(inner.min + vec2(0.0, 16.0), kind, pal.text_weak);
        }
        painter.add(egui::Shape::convex_polygon(
            vec![corner.right_top(), corner.right_bottom(), corner.left_bottom()],
            pal.text_weak,
            Stroke::NONE,
        ));
        let r = r.on_hover_cursor(egui::CursorIcon::Grab).on_hover_text(format!(
            "{} · drag to move, the corner to resize, click for its settings",
            c.name
        ));
        let rc = rc.on_hover_cursor(egui::CursorIcon::ResizeNwSe);
        for (resp, resize) in [(&r, false), (&rc, true)] {
            if resp.drag_started_by(egui::PointerButton::Primary)
                && let Some(from) = ui.input(|i| i.pointer.press_origin())
            {
                view.selected = Some(c.id);
                view.drag = Some(Drag {
                    control: c.id,
                    resize,
                    from,
                    cells: c.cells,
                });
            }
        }
        if r.clicked() || r.secondary_clicked() {
            view.selected = Some(c.id);
        }
        r.context_menu(|ui| {
            if ui.button("Duplicate").clicked() {
                acts.push(Act::Copy(c.id));
                ui.close();
            }
            if ui.button("Remove").clicked() {
                acts.push(Act::Remove(c.id));
                ui.close();
            }
        });
    }
    let Some(d) = view.drag else { return };
    if let Some(at) = ui.ctx().pointer_latest_pos() {
        let to = dragged(d.cells, d.resize, grid.cells(at - d.from), p.cols, p.rows);
        let ok = p.fits(Some(d.control), &to);
        ui.painter().rect_stroke(
            grid.rect(&to),
            3.0,
            Stroke::new(2.0, if ok { pal.drop } else { pal.danger }),
            StrokeKind::Outside,
        );
        if ok {
            place = Some((d.control, to));
        }
    }
    if !ui.input(|i| i.pointer.primary_down()) {
        if let Some((id, to)) = place {
            p.place(id, to);
        }
        view.drag = None;
    }
}

/// The settings of the control selected while editing.
fn control_settings(ui: &mut egui::Ui, bus: &Signals, c: &mut Control, acts: &mut Vec<Act>) {
    let pal = theme::pal(ui);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.label(RichText::new(c.body.kind().name()).small().color(pal.text_weak));
        signals_ui::name_field(ui, bus, c.id, &mut c.name, "surface", 72.0);
        if ui.small_button("Duplicate").clicked() {
            acts.push(Act::Copy(c.id));
        }
        if ui
            .small_button("Remove")
            .on_hover_text("Parameters bound to it go back to their own value")
            .clicked()
        {
            acts.push(Act::Remove(c.id));
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new("Drag onto any slider, button, clip or parameter:")
                .small()
                .color(pal.text_weak),
        );
    });
    let signals: Vec<(Id, String)> = c.signals().collect();
    // Rows of whole pieces: a dragged piece can't wrap by itself.
    let room = ui.available_width();
    let mut rows: Vec<Vec<&(Id, String)>> = Vec::new();
    let mut left = 0.0;
    for s in &signals {
        let w = signals_ui::chip_width(ui, &s.1) + 6.0;
        if rows.is_empty() || w > left {
            rows.push(Vec::new());
            left = room + 6.0;
        }
        left -= w;
        rows.last_mut().expect("a row was just added").push(s);
    }
    for some in rows {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for (id, name) in some {
                signals_ui::drag_chip(ui, *id, name);
            }
        });
    }
    let row = |ui: &mut egui::Ui, label: &str, p: &mut lavmfx_core::RangeParam| {
        let opts = widgets::RowOpts {
            animate: true,
            hover: "Its value (0..1); it can follow other signals and animations too",
            ..Default::default()
        };
        widgets::param_row(ui, label, p, opts);
    };
    match &mut c.body {
        Body::Slider { value } => row(ui, "Value", value),
        Body::Pad { x, y } => {
            row(ui, "X", x);
            row(ui, "Y", y);
        }
        Body::Multi { sliders } => {
            let mut n = sliders.len() as u32;
            let r = ui.add(
                egui::DragValue::new(&mut n)
                    .range(2..=MAX_SLIDERS)
                    .speed(0.1)
                    .suffix(" sliders"),
            );
            if r.changed() {
                acts.push(Act::Sliders(c.id, n));
            }
            for (i, p) in sliders.iter_mut().enumerate() {
                row(ui, &format!("{}", i + 1), p);
            }
        }
        Body::Colour { colour } => {
            ui.horizontal(|ui| {
                signals_ui::color_gear(ui, colour);
                ui.label("Colour");
                let mut col = color32(&colour.value);
                let alpha = egui::color_picker::Alpha::OnlyBlend;
                if egui::color_picker::color_edit_button_srgba(ui, &mut col, alpha).changed() {
                    colour.value = color_text(col);
                }
            });
            signals_ui::color_rows(ui, colour);
        }
        Body::Button { .. } | Body::Toggle { .. } => {}
    }
    if c.rgba().is_none() {
        ui.label(RichText::new("Expression ($VAL: its value)").small())
            .on_hover_text("What the signal becomes, for example $VAL * lfo_1 or 1 - $VAL. Empty: the value as it is");
        let mut f = c.formula.clone().unwrap_or_default();
        signals_ui::formula_field(ui, bus, c.id, &mut f, "surface");
        c.formula = Some(f).filter(|f| !f.trim().is_empty());
        if let Some(e) = c.error() {
            ui.add(egui::Label::new(RichText::new(e).small().color(pal.danger)).wrap());
        }
    }
}

fn color32(text: &str) -> egui::Color32 {
    let [r, g, b, a] = lavmfx_core::effects::parse_color(text).map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    egui::Color32::from_rgba_unmultiplied(r, g, b, a)
}

fn color_text(c: egui::Color32) -> String {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
}

/// A control in use. `held`: the button the pointer holds.
fn play_control(ui: &mut egui::Ui, rect: Rect, c: &mut Control, address: &str, held: &mut Option<Id>) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let pal = theme::pal(ui);
    let error = c.error().map(str::to_owned);
    // With an expression, what comes out isn't where the control stands.
    let outs = c.formula.is_some().then(|| c.outs.clone());
    let name = c.name.clone();
    let uid = ui.scope_id().with(("control", c.id));
    let hover = |more: &str| {
        let mut t = format!("{name}{more}\nOSC / REST: {address}");
        if let Some(e) = &error {
            t += &format!("\nExpression not used: {e}");
        }
        t
    };
    let label_col = if error.is_some() { pal.danger } else { pal.text };
    match &mut c.body {
        Body::Slider { value } => {
            let vertical = rect.height() > rect.width();
            let mut v = value.value;
            let mut child = ui.new_child(egui::UiBuilder::new().id_salt(uid).max_rect(rect));
            let r = widgets::area_slider(&mut child, &mut v, vertical, rect.size());
            if r.changed() && !value.is_driven() {
                value.set(v);
            }
            widgets::reset_on_right_click(&r, value, None);
            let painter = ui.painter_at(rect);
            let text = format!(
                "{:.2}",
                outs.as_ref().and_then(|o| o.first()).copied().unwrap_or(value.value)
            );
            if vertical {
                centred(&painter, rect, rect.bottom() - 10.0, &name, label_col);
                centred(&painter, rect, rect.top() + 10.0, &text, pal.text_weak);
            } else {
                let num = fit(&painter, &text, 11.0, 40.0, pal.text_weak);
                let left = pos2(rect.left() + 6.0, rect.center().y - 7.0);
                let galley = fit(&painter, &name, 12.0, rect.width() - num.size().x - 18.0, label_col);
                painter.galley(left, galley, label_col);
                painter.galley(
                    pos2(rect.right() - num.size().x - 6.0, rect.center().y - 6.5),
                    num,
                    pal.text_weak,
                );
            }
            learn_target(ui, rect, LearnTarget::Param(value.id));
            signals_ui::row_drop(ui, rect, value);
            tip(r, hover(" · right-click: reset"));
        }
        Body::Button { press } => {
            let r = ui.interact(rect, uid, Sense::click_and_drag());
            let down = r.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down());
            if down && *held != Some(press.id) {
                *held = Some(press.id);
                lavmfx_core::trigger::hold(press.id, true);
            }
            // Lit by any source: the pointer, a pad, OSC.
            let lit = down || lavmfx_core::trigger::held().contains(&press.id) || c.outs.iter().any(|v| *v >= 0.5);
            face(ui, rect, &name, lit, r.hovered(), error.is_some());
            learn_target(ui, rect, LearnTarget::Param(press.id));
            signals_ui::address_link(ui, &r, &format!("{address}/press"), LinkMode::Follow);
            tip(r, hover(" · on while held"));
        }
        Body::Toggle { value } => {
            let r = ui.interact(rect, uid, Sense::click());
            if r.clicked() {
                value.value = !value.value;
            }
            face(ui, rect, &name, value.value, r.hovered(), error.is_some());
            learn_target(ui, rect, LearnTarget::Param(value.id));
            signals_ui::address_link(ui, &r, &format!("{address}/value"), LinkMode::Follow);
            tip(r, hover(""));
        }
        Body::Pad { x, y } => {
            let r = ui.interact(rect, uid, Sense::click_and_drag());
            let inner = rect.shrink(5.0);
            if let Some(p) = r
                .interact_pointer_pos()
                .filter(|_| ui.input(|i| i.pointer.primary_down()))
            {
                let (u, v) = unit_pos(inner, p);
                for (p, v) in [(&mut *x, u), (&mut *y, v)] {
                    if !p.is_driven() {
                        p.set(v);
                    }
                }
            }
            widgets::reset_on_right_click(&r, x, None);
            widgets::reset_on_right_click(&r, y, None);
            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, 3.0, if r.hovered() { pal.button } else { pal.field });
            let at = pos2(
                inner.left() + x.normalized() as f32 * inner.width(),
                inner.bottom() - y.normalized() as f32 * inner.height(),
            );
            let line = Stroke::new(1.0, pal.accent_dim);
            painter.line_segment([pos2(at.x, rect.top()), pos2(at.x, rect.bottom())], line);
            painter.line_segment([pos2(rect.left(), at.y), pos2(rect.right(), at.y)], line);
            painter.circle_filled(at, 5.0, pal.accent);
            let text = match outs.as_deref() {
                Some([a, b]) => format!("{a:.2}  {b:.2}"),
                _ => format!("{:.2}  {:.2}", x.value, y.value),
            };
            let galley = fit(&painter, &name, 12.0, rect.width() - 12.0, label_col);
            painter.galley(rect.min + vec2(6.0, 4.0), galley, label_col);
            painter.text(
                rect.right_bottom() - vec2(6.0, 4.0),
                Align2::RIGHT_BOTTOM,
                text,
                FontId::proportional(11.0),
                pal.text_weak,
            );
            // Learning: the lower half is x, the upper half y.
            let (top, bottom) = rect.split_top_bottom_at_fraction(0.5);
            learn_target(ui, bottom, LearnTarget::Param(x.id));
            learn_target(ui, top, LearnTarget::Param(y.id));
            tip(
                r,
                hover(" · right-click: back to the middle · for MIDI learn the lower half is x, the upper half y"),
            );
        }
        Body::Colour { colour } => {
            let r = ui.interact(rect, uid, Sense::click());
            let mut col = color32(&colour.value);
            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, 3.0, col);
            painter.rect_stroke(
                rect,
                3.0,
                Stroke::new(1.0, if r.hovered() { pal.text_strong } else { pal.border }),
                StrokeKind::Inside,
            );
            let strip = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 18.0), rect.max);
            painter.rect_filled(strip, 3.0, pal.overlay);
            centred(&painter, rect, strip.center().y, &name, pal.overlay_text);
            egui::Popup::menu(&r)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| {
                    ui.spacing_mut().slider_width = 200.0;
                    let alpha = egui::color_picker::Alpha::OnlyBlend;
                    if egui::color_picker::color_picker_color32(ui, &mut col, alpha) {
                        colour.value = color_text(col);
                    }
                });
            learn_target(ui, rect, LearnTarget::Param(colour.id));
            signals_ui::color_drop(ui, rect, colour);
            tip(r, hover(" · click to pick"));
        }
        Body::Multi { sliders } => {
            let r = ui.interact(rect, uid, Sense::click_and_drag());
            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, 3.0, pal.field);
            let bars = Rect::from_min_max(rect.min + vec2(2.0, 2.0), rect.max - vec2(2.0, 18.0));
            let n = sliders.len().max(1);
            let w = bars.width() / n as f32;
            // Drawn across: also the ones the pointer jumped over in a frame.
            if let Some(p) = r
                .interact_pointer_pos()
                .filter(|_| ui.input(|i| i.pointer.primary_down()))
            {
                let last = p - ui.input(|i| i.pointer.delta());
                let from = if r.is_pointer_button_down_on() && r.dragged() {
                    last
                } else {
                    p
                };
                for (i, v) in stroke(bars, n, from, p) {
                    if !sliders[i].is_driven() {
                        sliders[i].set(v);
                    }
                }
            }
            let over = r.hover_pos().map(|p| (((p.x - bars.left()) / w) as usize).min(n - 1));
            for (i, p) in sliders.iter_mut().enumerate() {
                let slot = Rect::from_min_size(pos2(bars.left() + i as f32 * w, bars.top()), vec2(w, bars.height()));
                let bar = slot.shrink2(vec2((w * 0.1).min(2.0), 0.0));
                painter.rect_filled(bar, 0.0, pal.button);
                let mut fill = bar;
                fill.min.y = bar.bottom() - p.normalized() as f32 * bar.height();
                painter.rect_filled(fill, 0.0, if over == Some(i) { pal.accent } else { pal.accent_dim });
                let y = fill.min.y;
                painter.line_segment(
                    [pos2(bar.left(), y), pos2(bar.right(), y)],
                    Stroke::new(2.0, pal.accent),
                );
                learn_target(ui, slot, LearnTarget::Param(p.id));
                signals_ui::row_drop(ui, slot, p);
                if over == Some(i) {
                    widgets::reset_on_right_click(&r, p, None);
                }
            }
            centred(&painter, rect, rect.bottom() - 9.0, &name, label_col);
            let which = over.map_or(String::new(), |i| format!(" s{}: {:.2}", i + 1, sliders[i].value));
            tip(r, hover(&format!("{which} · drag across to draw")));
        }
    }
}

/// A hover of several lines (panels cut text at the first one).
fn tip(r: egui::Response, text: String) {
    r.on_hover_ui(|ui| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        for line in text.lines() {
            ui.label(line);
        }
    });
}

/// A button's face.
fn face(ui: &egui::Ui, rect: Rect, name: &str, on: bool, hovered: bool, error: bool) {
    let pal = theme::pal(ui);
    let fill = match (on, hovered) {
        (true, _) => pal.accent,
        (false, true) => pal.button_hover,
        (false, false) => pal.button,
    };
    let col = match (on, error) {
        (true, _) => pal.on_accent,
        (false, true) => pal.danger,
        (false, false) => pal.text,
    };
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 3.0, fill);
    centred(&painter, rect, rect.center().y, name, col);
}

/// `text` in the middle of `rect` at height `y`, cut with "…".
fn centred(painter: &egui::Painter, rect: Rect, y: f32, text: &str, col: egui::Color32) {
    let g = fit(painter, text, 12.0, rect.width() - 6.0, col);
    painter.galley(pos2(rect.center().x - g.size().x / 2.0, y - g.size().y / 2.0), g, col);
}

/// `p` in `rect` as (left to right, bottom to top), each 0..1.
fn unit_pos(rect: Rect, p: egui::Pos2) -> (f64, f64) {
    let f = |v: f32, len: f32| f64::from((v / len.max(1.0)).clamp(0.0, 1.0));
    (
        f(p.x - rect.left(), rect.width()),
        f(rect.bottom() - p.y, rect.height()),
    )
}

/// The sliders a pointer passes on its way `from` → `to` over `n` bars, each
/// with the value where it crosses (the last one: where it is).
fn stroke(bars: Rect, n: usize, from: egui::Pos2, to: egui::Pos2) -> Vec<(usize, f64)> {
    let w = (bars.width() / n as f32).max(1.0);
    let slot = |x: f32| ((x - bars.left()) / w).floor().clamp(0.0, (n - 1) as f32) as usize;
    let (a, b) = (slot(from.x), slot(to.x));
    let mut v: Vec<(usize, f64)> = (a.min(b)..=a.max(b))
        .filter(|i| *i != a && *i != b)
        .map(|i| {
            let x = bars.left() + (i as f32 + 0.5) * w;
            let k = ((x - from.x) / (to.x - from.x)).clamp(0.0, 1.0);
            (i, unit_pos(bars, pos2(x, from.y + (to.y - from.y) * k)).1)
        })
        .collect();
    v.push((b, unit_pos(bars, to).1));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: Cells = Cells { x: 2, y: 1, w: 3, h: 2 };

    #[test]
    fn drags_stay_on_the_grid() {
        let c = |x, y, w, h| Cells { x, y, w, h };
        assert_eq!(dragged(AT, false, (1, 1), 8, 6), c(3, 2, 3, 2));
        assert_eq!(dragged(AT, false, (-9, 9), 8, 6), c(0, 4, 3, 2));
        assert_eq!(dragged(AT, true, (9, 1), 8, 6), c(2, 1, 6, 3));
        assert_eq!(dragged(AT, true, (-9, -9), 8, 6), c(2, 1, 1, 1));
    }

    #[test]
    fn grid_rects_fill_the_area() {
        let p = Panel::default();
        let area = Rect::from_min_size(pos2(10.0, 20.0), vec2(800.0, 600.0));
        let g = Grid::new(area, &p);
        let r = g.rect(&AT);
        assert_eq!(r.min, pos2(10.0 + 200.0 + GAP / 2.0, 20.0 + 100.0 + GAP / 2.0));
        assert_eq!(r.size(), vec2(300.0 - GAP, 200.0 - GAP));
        assert_eq!(g.cells(vec2(149.0, -160.0)), (1, -2));
        // Squeezed to nothing: still a valid rect.
        let tiny = Grid::new(Rect::from_min_size(area.min, vec2(4.0, 2.0)), &p).rect(&AT);
        assert!(tiny.width() >= 0.0 && tiny.height() >= 0.0);
    }

    #[test]
    fn a_stroke_sets_every_bar_it_crosses() {
        let bars = Rect::from_min_size(pos2(0.0, 0.0), vec2(80.0, 100.0));
        // Across all 8 from bottom left to top right; the first was set before.
        let v = stroke(bars, 8, pos2(5.0, 100.0), pos2(75.0, 0.0));
        assert_eq!(v.len(), 7);
        assert_eq!(v.last(), Some(&(7, 1.0)));
        assert!(v.windows(2).all(|w| w[0].1 < w[1].1), "rising: {v:?}");
        // Straight up or down on one bar: just that bar; outside: the ends.
        assert_eq!(stroke(bars, 8, pos2(15.0, 0.0), pos2(15.0, 25.0)), vec![(1, 0.75)]);
        assert_eq!(stroke(bars, 8, pos2(75.0, 0.0), pos2(500.0, 500.0)), vec![(7, 0.0)]);
    }

    #[test]
    fn pad_corners() {
        let r = Rect::from_min_size(pos2(10.0, 10.0), vec2(100.0, 50.0));
        assert_eq!(unit_pos(r, r.left_bottom()), (0.0, 0.0));
        assert_eq!(unit_pos(r, r.right_top()), (1.0, 1.0));
        assert_eq!(unit_pos(r, pos2(-500.0, 35.0)), (0.0, 0.5));
    }

    #[test]
    fn colours_round_trip() {
        for t in ["#ff8000ff", "#00000000", "#123456ff"] {
            assert_eq!(color_text(color32(t)), t);
        }
    }
}

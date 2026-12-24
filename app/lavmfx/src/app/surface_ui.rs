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
use lavmfx_core::signal::panel::{
    Body, Cells, Control, Kind, MAX_CELLS, MAX_SLIDERS, Orientation, Panel, PanelFile, arrange,
};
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
    /// Tabs editing with a control selected, where they were drawn, and in
    /// which frame: Delete over one removes that control.
    delete_spots: Vec<(u64, egui::Rect, u8)>,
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
    Count(Id, u32),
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
                self.edit_dock(move |d| dock::show_or_hide_tab(d, t));
            } else {
                self.edit_dock(dock::open_surface_tab);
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
        self.edit_dock(dock::open_surface_tab);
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
        // And a multi-slider lying on its side.
        let lying = s.add_control(ids, p, Kind::Multi);
        if let Some(Body::Multi { horizontal, .. }) = lying.and_then(|id| s.control_mut(id)).map(|c| &mut c.body) {
            *horizontal = true;
        }
        for &id in made.iter().chain(&lying) {
            let Some(c) = s.control_mut(id) else { continue };
            match &mut c.body {
                Body::Slider { value, .. } => value.set(0.7),
                Body::Toggle { value } => value.value = true,
                Body::Multi { sliders, .. } => {
                    for (i, p) in sliders.iter_mut().enumerate() {
                        p.set(0.5 + 0.4 * (i as f64 * 0.9).sin());
                    }
                }
                _ => {}
            }
        }
        // A multi select for the layers, the second one selected.
        if let Some(c) = s.add_control(ids, p, Kind::Select).and_then(|id| s.control_mut(id)) {
            c.set_layers(true);
        }
        self.selected_layer = Some(1.min(self.comp.layers.len().saturating_sub(1)));
        for &id in &made {
            if let Some(c) = s.control_mut(id) {
                c.put(1, true);
                c.put(2, true);
                c.set_label(0, "Strobe");
            }
        }
        let slider = made.first().and_then(|id| s.control(*id)?.1.body.part_id(0));
        if let (Some(id), Some(l)) = (slider, self.comp.layers.first_mut()) {
            l.master.inputs.get_or_insert_with(Default::default).bind(id);
        }
        if !dock::is_open(&self.dock, dock::Tab::Signals) {
            self.edit_dock(move |d| dock::toggle_tab(d, dock::Tab::Signals));
        }
        self.show_surface(p, edit);
        if let Some(v) = self.surfaces.views.get_mut(&0).filter(|_| edit) {
            v.selected = made.first().copied();
        }
    }

    /// Once a frame, before the signals: toggles that stand for the layers
    /// show the selected one, and select the one that was pressed (here, over
    /// OSC / MIDI, on the web page).
    pub(super) fn sync_layer_toggles(&mut self) {
        if self.comp.signals.has_layer_toggles() {
            let names: Vec<&str> = self.comp.layers.iter().map(|l| l.name.value.as_str()).collect();
            if let Some(l) = self.comp.signals.sync_layers(self.selected_layer, &names) {
                self.pick_layer(l);
            }
        }
        // Group toggles: the same with the groups.
        if self.comp.signals.has_group_toggles() {
            let names: Vec<&str> = self.comp.layergroups.iter().map(|g| g.name.value.as_str()).collect();
            if let Some(g) = self.comp.signals.sync_groups(self.selected_group, &names) {
                self.selected_group = Some(g);
            }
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
        if view.edit && view.selected.is_some() {
            let frame = ui.ctx().cumulative_frame_nr();
            self.surfaces.delete_spots.push((frame, ui.max_rect(), n));
        }
        self.surfaces.views.insert(n, view);
    }

    /// Before the panels: Delete (or Backspace) with the pointer over a
    /// control panel that's being edited removes its selected control, and
    /// isn't passed on to the grid or a Media Bin. True when it did.
    pub(super) fn surface_delete_key(&mut self, ctx: &egui::Context) -> bool {
        let frame = ctx.cumulative_frame_nr();
        let spots = std::mem::take(&mut self.surfaces.delete_spots);
        let Some(pos) = ctx.pointer_hover_pos() else {
            return false;
        };
        let Some(n) = spots
            .iter()
            .filter(|(f, ..)| *f + 1 >= frame)
            .find(|(_, r, _)| r.contains(pos))
            .map(|s| s.2)
        else {
            return false;
        };
        let pressed = ctx.input_mut(|i| {
            i.consume_key(egui::Modifiers::NONE, egui::Key::Delete)
                || i.consume_key(egui::Modifiers::NONE, egui::Key::Backspace)
        });
        // Only taken out when it's acted on: a view dropped here would lose
        // its edit mode and selection.
        if !pressed {
            return false;
        }
        let Some(mut view) = self.surfaces.views.remove(&n) else {
            return false;
        };
        if let Some(id) = view.selected.filter(|_| view.edit) {
            self.surface_act(Act::Remove(id), &mut view);
        }
        self.surfaces.views.insert(n, view);
        true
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
            Act::Count(id, n) => {
                if let Err(e) = signals.set_control_count(ids, id, n) {
                    self.status = format!("Can't change how many there are: {e}");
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
        let web = (self.web_port(), self.prefs.webserver.address.as_str());
        let web_on = panel_bar(ui, &self.comp.signals, web, panels, view, acts);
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
                .show(&mut ui, |ui| {
                    // How a drag of this control onto a layer's button links.
                    super::signals_ui::any_layer_checkbox(ui);
                    ui.separator();
                    control_settings(ui, bus, c, acts);
                });
        }
        ui.allocate_rect(whole, Sense::hover());
    }
}

/// The row above the grid ([`LavmfxApp::surface_bar`]). True when the web
/// server is to be turned on.
fn panel_bar(
    ui: &mut egui::Ui,
    signals: &Signals,
    (port, address): (Option<u16>, &str),
    panels: &[(Id, String)],
    view: &mut SurfaceView,
    acts: &mut Vec<Act>,
) -> bool {
    let mut web_on = false;
    ui.horizontal_wrapped(|ui| {
        for (id, name) in panels {
            if let Some((rid, text)) = &mut view.rename
                && rid == id
            {
                let r = ui.add(egui::TextEdit::singleline(text).desired_width(100.0));
                widgets::focus_first_frame(ui, &r);
                if let Err(e) = signals.clone().rename(*id, text) {
                    ui.label(RichText::new(e.to_string()).small().color(theme::pal(ui).danger));
                }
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
        let Some(p) = view.panel.and_then(|id| signals.panel(id)) else {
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
        ui.menu_button("Web", |ui| web_menu(ui, port, address, shown, &mut web_on))
            .response
            .on_hover_text("Play the panels from a phone, a tablet or a browser");
        if !view.edit {
            return;
        }
        if let Some((id, name)) = panels.iter().find(|p| Some(p.0) == view.panel) {
            ui.label("Name");
            if let Some(new) = signals_ui::name_edit(ui, signals, *id, name, "surface-bar", 110.0) {
                acts.push(Act::Rename(*id, new));
            }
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
    web_on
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
    match lavmfx_io::mdns::lan_address().filter(|_| !local) {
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

fn kind_hover(k: Kind) -> &'static str {
    match k {
        Kind::Slider => "A value from 0 to 1",
        Kind::Button => "On while you hold it",
        Kind::Toggle => "On / off",
        Kind::Pad => "Two values at once: left to right is x, bottom to top is y",
        Kind::Colour => "A colour that colour parameters can follow",
        Kind::Multi => "Several sliders side by side; drag across them to draw",
        Kind::Toggles => "As many on / off buttons as you like, each on its own",
        Kind::Select => "Buttons of which one is on: turning one on turns the others off. Can select the layers",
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
            if ui.button("Remove    Del").clicked() {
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
        if let Some(new) = signals_ui::name_edit(ui, bus, c.id, &c.name, "surface", 90.0) {
            c.name = new;
        }
        if ui.small_button("Duplicate").clicked() {
            acts.push(Act::Copy(c.id));
        }
        if ui
            .small_button("Remove")
            .on_hover_text("Parameters bound to it go back to their own value (Delete over the panel)")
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
    toggle_settings(ui, c, acts);
    match &mut c.body {
        Body::Slider {
            value,
            orientation,
            steps,
        } => {
            ui.horizontal(|ui| {
                for (o, name) in Orientation::ALL {
                    let tip = match o {
                        Orientation::Auto => "Stands up when it's taller than wide",
                        Orientation::Vertical => "Moves up and down",
                        Orientation::Horizontal => "Moves left and right",
                    };
                    ui.selectable_value(orientation, o, name).on_hover_text(tip);
                }
            });
            ui.horizontal(|ui| {
                ui.label("Steps");
                let r = ui
                    .add(
                        egui::DragValue::new(steps)
                            .range(0..=lavmfx_core::signal::panel::MAX_STEPS)
                            .speed(0.1)
                            .custom_formatter(|n, _| if n < 2.0 { "Off".into() } else { format!("{n}") }),
                    )
                    .on_hover_text(
                        "Positions the slider snaps to, evenly from 0 to 1 (Off: smooth). To pick from a \
                         list, e.g. a Media Bin's layer, give it one step per option: the bin's layer has \
                         the selected layer plus one per layer",
                    );
                if r.changed() {
                    if *steps == 1 {
                        *steps = 0;
                    }
                    value.set(lavmfx_core::signal::panel::snap(value.value, *steps));
                }
            });
            row(ui, "Value", value);
        }
        Body::Pad { x, y } => {
            row(ui, "X", x);
            row(ui, "Y", y);
        }
        Body::Multi { sliders, horizontal } => {
            ui.horizontal(|ui| {
                let mut n = sliders.len() as u32;
                let r = ui.add(
                    egui::DragValue::new(&mut n)
                        .range(2..=MAX_SLIDERS)
                        .speed(0.1)
                        .suffix(" sliders"),
                );
                if r.changed() {
                    acts.push(Act::Count(c.id, n));
                }
                ui.selectable_value(horizontal, false, "Vertical")
                    .on_hover_text("Standing side by side");
                ui.selectable_value(horizontal, true, "Horizontal")
                    .on_hover_text("On their side, one below the other");
            });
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
        Body::Button { .. } | Body::Toggle { .. } | Body::Toggles { .. } => {}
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

/// The settings of a group of toggles: how many, one or several on, what is
/// on them.
fn toggle_settings(ui: &mut egui::Ui, c: &mut Control, acts: &mut Vec<Act>) {
    let Body::Toggles {
        toggles,
        exclusive,
        labels,
        layers,
        groups,
    } = &c.body
    else {
        return;
    };
    let (len, exclusive, layers, groups) = (toggles.len(), *exclusive, *layers, *groups);
    let mut texts: Vec<String> = (0..len).map(|k| labels.get(k).cloned().unwrap_or_default()).collect();
    ui.horizontal_wrapped(|ui| {
        let mut n = len as u32;
        let r = ui.add(
            egui::DragValue::new(&mut n)
                .range(2..=MAX_SLIDERS)
                .speed(0.1)
                .suffix(" toggles"),
        );
        if r.changed() {
            acts.push(Act::Count(c.id, n));
        }
        for (one, name, hover) in [
            (false, "Several on", "Each toggle is on or off by itself"),
            (true, "One on", "Turning one on turns the others off"),
        ] {
            let r = ui.selectable_label(exclusive == one, name).on_hover_text(hover);
            if r.clicked() && exclusive != one {
                c.set_exclusive(one);
            }
        }
        if ui
            .selectable_label(layers, "Select layers")
            .on_hover_text(
                "Toggle 1 selects layer 1, and so on. The lit one is the selected layer, wherever you selected it",
            )
            .clicked()
        {
            c.set_layers(!layers);
        }
        if ui
            .selectable_label(groups, "Select groups")
            .on_hover_text(
                "Toggle 1 selects layer group 1, and so on, with the groups' names. The lit one is the selected \
                 group, wherever you selected it",
            )
            .clicked()
        {
            c.set_groups(!groups);
        }
    });
    if layers || groups {
        return;
    }
    for (k, text) in texts.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.add_sized([20.0, 18.0], egui::Label::new(format!("{}", k + 1)));
            let field = egui::TextEdit::singleline(text)
                .id_salt(("toggle-label", c.id, k))
                .hint_text(format!("{}", k + 1))
                .desired_width((ui.available_width() - 8.0).clamp(40.0, 200.0));
            if ui.add(field).on_hover_text("What is written on it").changed() {
                c.set_label(k, text);
            }
        });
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
    if matches!(c.body, Body::Toggles { .. }) {
        for (k, at) in toggle_places(rect, c).into_iter().enumerate() {
            let (Some(id), Body::Toggles { toggles, .. }) = (c.body.part_id(k), &c.body) else {
                continue;
            };
            let on = toggles[k].value;
            let r = ui.interact(at, uid.with(k), Sense::click());
            let label = c.label(k);
            if r.clicked() && label.is_some() {
                c.press(k);
            }
            match &label {
                Some(text) => face(ui, at, text, on, r.hovered(), error.is_some()),
                // No such layer.
                None => {
                    let border = Stroke::new(1.0, pal.border);
                    ui.painter_at(at).rect_stroke(at, 3.0, border, StrokeKind::Inside);
                }
            }
            learn_target(ui, at, LearnTarget::Param(id));
            signals_ui::address_link(ui, &r, &format!("{address}/toggles/{}", k + 1), LinkMode::Follow);
            let what = match (&label, c.stands()) {
                (Some(text), Some(_)) => format!(" · selects {text}"),
                (None, Some(lavmfx_core::signal::panel::Stands::Groups)) => format!(" · there is no group {}", k + 1),
                (None, _) => format!(" · there is no layer {}", k + 1),
                (Some(text), None) => format!(" · {text}"),
            };
            tip(r, format!("{}/toggles/{}", hover(&what), k + 1));
        }
        return;
    }
    match &mut c.body {
        Body::Slider {
            value,
            orientation,
            steps,
        } => {
            let vertical = orientation.vertical(rect.width(), rect.height());
            // With steps, a wheel notch is a step (a smaller move would snap back).
            if *steps >= 2 && !value.is_driven() {
                let (n, _) = widgets::wheel_turn(ui, rect);
                if n != 0.0 {
                    let step = n.signum() * n.abs().round().max(1.0) / f64::from(*steps - 1);
                    value.set(lavmfx_core::signal::panel::snap(value.value + step, *steps));
                }
            }
            let mut v = value.value;
            let mut child = ui.new_child(egui::UiBuilder::new().id_salt(uid).max_rect(rect));
            let r = widgets::area_slider(&mut child, &mut v, vertical, rect.size());
            if r.changed() && !value.is_driven() {
                value.set(lavmfx_core::signal::panel::snap(v, *steps));
            }
            // Its snap positions, as ticks along it.
            if *steps >= 2 && *steps <= 32 {
                let painter = ui.painter_at(rect);
                let n = (*steps - 1) as f32;
                for k in 1..*steps - 1 {
                    let t = k as f32 / n;
                    let (a, b) = if vertical {
                        let y = rect.bottom() - t * rect.height();
                        (pos2(rect.left(), y), pos2(rect.left() + 5.0, y))
                    } else {
                        let x = rect.left() + t * rect.width();
                        (pos2(x, rect.bottom() - 5.0), pos2(x, rect.bottom()))
                    };
                    painter.line_segment([a, b], egui::Stroke::new(1.0, pal.text_weak));
                }
            }
            signals_ui::release_menu(ui, &r, &mut [value], None);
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
            tip(r, hover(" · right-click: reset, or release it from its inputs"));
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
        // Drawn above.
        Body::Toggles { .. } => {}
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
            // The wheel moves Y; with Shift (or sideways), X.
            let (n, shift) = widgets::wheel_turn(ui, rect);
            if n != 0.0 {
                let p = if shift { &mut *x } else { &mut *y };
                if !p.is_driven() {
                    p.set((p.value + widgets::wheel_amount(n, false)).clamp(0.0, 1.0));
                }
            }
            signals_ui::release_menu(ui, &r, &mut [x, y], None);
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
        Body::Multi { sliders, horizontal } => {
            let lying = *horizontal;
            let r = ui.interact(rect, uid, Sense::click_and_drag());
            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, 3.0, pal.field);
            let bars = Rect::from_min_max(rect.min + vec2(2.0, 2.0), rect.max - vec2(2.0, 18.0));
            let n = sliders.len().max(1);
            // Worked out standing up; lying ones are turned there and back.
            let up = if lying { stand(bars, bars) } else { bars };
            let turn = |p: egui::Pos2| if lying { stand_at(bars, p) } else { p };
            let w = up.width() / n as f32;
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
                for (i, v) in stroke(up, n, turn(from), turn(p)) {
                    if !sliders[i].is_driven() {
                        sliders[i].set(v);
                    }
                }
            }
            let over = r
                .hover_pos()
                .map(|p| (((turn(p).x - up.left()) / w).max(0.0) as usize).min(n - 1));
            // The wheel moves the fader under the pointer.
            let (notches, fine) = widgets::wheel_turn(ui, rect);
            if let Some(p) = over
                .and_then(|i| sliders.get_mut(i))
                .filter(|p| notches != 0.0 && !p.is_driven())
            {
                p.set((p.value + widgets::wheel_amount(notches, fine)).clamp(0.0, 1.0));
            }
            for (i, p) in sliders.iter_mut().enumerate() {
                let slot = if lying {
                    let h = bars.height() / n as f32;
                    Rect::from_min_size(pos2(bars.left(), bars.top() + i as f32 * h), vec2(bars.width(), h))
                } else {
                    Rect::from_min_size(pos2(bars.left() + i as f32 * w, bars.top()), vec2(w, bars.height()))
                };
                let gap = (w * 0.1).min(2.0);
                let bar = slot.shrink2(if lying { vec2(0.0, gap) } else { vec2(gap, 0.0) });
                painter.rect_filled(bar, 0.0, pal.button);
                let t = p.normalized() as f32;
                let mut fill = bar;
                let line = if lying {
                    fill.max.x = bar.left() + t * bar.width();
                    [fill.right_top(), fill.right_bottom()]
                } else {
                    fill.min.y = bar.bottom() - t * bar.height();
                    [fill.left_top(), fill.right_top()]
                };
                painter.rect_filled(fill, 0.0, if over == Some(i) { pal.accent } else { pal.accent_dim });
                painter.line_segment(line, Stroke::new(2.0, pal.accent));
                learn_target(ui, slot, LearnTarget::Param(p.id));
                signals_ui::row_drop(ui, slot, p);
            }
            let mut all: Vec<_> = sliders.iter_mut().collect();
            signals_ui::release_menu(ui, &r, &mut all, Some(over.unwrap_or(usize::MAX)));
            centred(&painter, rect, rect.bottom() - 9.0, &name, label_col);
            let which = over.map_or(String::new(), |i| format!(" s{}: {:.2}", i + 1, sliders[i].value));
            tip(
                r,
                hover(&format!("{which} · drag across to draw, or turn the wheel over one")),
            );
        }
    }
}

/// Where the toggles of group `c` are in `rect`. Layers in one column go from
/// the bottom up, like in the clip grid.
fn toggle_places(rect: Rect, c: &Control) -> Vec<Rect> {
    let n = c.body.parts();
    let (cols, rows) = arrange(n, f64::from(rect.width()), f64::from(rect.height()));
    let cell = vec2(rect.width() / cols as f32, rect.height() / rows as f32);
    let up = cols == 1 && c.is_layers();
    let gap = |len: f32| 1.0_f32.min(len / 4.0);
    (0..n)
        .map(|k| {
            let row = if up { rows - 1 - k } else { k / cols };
            let min = rect.min + vec2((k % cols) as f32 * cell.x, row as f32 * cell.y);
            Rect::from_min_size(min, cell).shrink2(vec2(gap(cell.x), gap(cell.y)))
        })
        .collect()
}

/// `p` in `bars` whose faders lie on their side, turned as if they stood: the
/// first at the left, 0 at the bottom.
fn stand_at(bars: Rect, p: egui::Pos2) -> egui::Pos2 {
    pos2(p.y - bars.top(), bars.right() - p.x)
}

/// `r` turned like [`stand_at`].
fn stand(bars: Rect, r: Rect) -> Rect {
    Rect::from_two_pos(stand_at(bars, r.min), stand_at(bars, r.max))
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

    /// The bar over a few frames, as in the app: what it asks for is done.
    struct Bar {
        ctx: egui::Context,
        t: f64,
        signals: Signals,
        view: SurfaceView,
        status: Vec<String>,
    }

    impl Bar {
        fn new(panels: usize) -> Self {
            let mut signals = Signals::default();
            let mut ids = lavmfx_core::IdGen::default();
            let mut view = SurfaceView {
                edit: true,
                ..Default::default()
            };
            for _ in 0..panels {
                view.panel = Some(signals.add(&mut ids, NodeKind::Panel(Box::default())));
            }
            Self {
                ctx: egui::Context::default(),
                t: 0.0,
                signals,
                view,
                status: Vec::new(),
            }
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            self.t += 0.03;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(700.0, 300.0))),
                time: Some(self.t),
                events,
                ..Default::default()
            };
            let panels: Vec<(Id, String)> = self.signals.panels().map(|p| (p.id, p.name.clone())).collect();
            let mut acts = Vec::new();
            let mut out = self.ctx.run_ui(input, |ui| {
                panel_bar(ui, &self.signals, (None, ""), &panels, &mut self.view, &mut acts);
            });
            out.textures_delta.clear();
            for a in acts {
                if let Act::Rename(id, name) = a
                    && let Err(e) = self.signals.rename(id, &name)
                {
                    self.status.push(e.to_string());
                }
            }
        }

        fn click(&mut self, at: egui::Pos2) {
            for pressed in [true, false] {
                self.frame(vec![
                    egui::Event::PointerMoved(at),
                    egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ]);
            }
        }

        fn key(&mut self, key: egui::Key, modifiers: egui::Modifiers) {
            self.frame(vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }]);
        }

        fn type_name(&mut self, text: &str) {
            self.key(egui::Key::A, egui::Modifiers::COMMAND);
            self.frame(vec![egui::Event::Text(text.to_owned())]);
            self.key(egui::Key::Enter, Default::default());
            self.frame(vec![]);
        }

        /// Inside the Name field: right of the last text "Name".
        fn name_box(&mut self) -> egui::Pos2 {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(700.0, 300.0))),
                time: Some(self.t),
                ..Default::default()
            };
            let panels: Vec<(Id, String)> = self.signals.panels().map(|p| (p.id, p.name.clone())).collect();
            let mut out = self.ctx.run_ui(input, |ui| {
                panel_bar(ui, &self.signals, (None, ""), &panels, &mut self.view, &mut Vec::new());
            });
            out.textures_delta.clear();
            let label = out.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == "Name" => Some(t.visual_bounding_rect()),
                _ => None,
            });
            label.expect("the bar has a Name label").right_center() + vec2(30.0, 0.0)
        }

        fn names(&self) -> Vec<&str> {
            self.signals.panels().map(|p| p.name.as_str()).collect()
        }
    }

    #[test]
    fn a_new_panel_is_renamed_with_a_double_click() {
        let mut b = Bar::new(2);
        b.frame(vec![]);
        b.frame(vec![]);
        // On "Panel 2", the second tab.
        let at = pos2(75.0, 12.0);
        b.click(at);
        b.click(at);
        b.frame(vec![]);
        assert!(b.view.rename.is_some(), "the field opens");
        b.type_name("Drums");
        assert_eq!(b.names(), ["Panel 1", "Drums"], "{:?}", b.status);
        // Refused names leave the old one.
        b.t += 2.0; // not a third click
        b.click(at);
        b.click(at);
        b.frame(vec![]);
        b.type_name("FX-1");
        assert_eq!(b.names(), ["Panel 1", "Drums"]);
        assert_eq!(b.status.len(), 1);
    }

    /// Edit mode has the name in a field of its own.
    #[test]
    fn the_edit_bar_renames_the_panel() {
        let mut b = Bar::new(1);
        b.frame(vec![]);
        b.frame(vec![]);
        let at = b.name_box();
        b.click(at);
        b.type_name("Lights");
        assert_eq!(b.names(), ["Lights"]);
        let at = b.name_box();
        b.click(at);
        b.type_name("Işık");
        assert_eq!(b.names(), ["Lights"], "refused");
        b.type_name("nothing has focus");
        assert_eq!(b.names(), ["Lights"]);
    }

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
    fn lying_bars_are_drawn_across_too() {
        // 4 bars of 25 points, one below the other; 0 at the left.
        let bars = Rect::from_min_size(pos2(10.0, 20.0), vec2(200.0, 100.0));
        let up = stand(bars, bars);
        assert_eq!(up.size(), vec2(100.0, 200.0));
        let draw = |a, b| stroke(up, 4, stand_at(bars, a), stand_at(bars, b));
        assert_eq!(draw(pos2(60.0, 50.0), pos2(60.0, 50.0)), vec![(1, 0.25)]);
        let v = draw(pos2(10.0, 21.0), pos2(210.0, 119.0));
        assert_eq!(v.iter().map(|x| x.0).collect::<Vec<_>>(), [1, 2, 3]);
        assert_eq!(v.last(), Some(&(3, 1.0)));
        assert!(v[0].1 < v[1].1);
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

#[cfg(test)]
mod wheel_tests {
    use super::*;

    /// Turn the wheel 3 notches down over control `kind` (set up by `prep`),
    /// drawn in a scrolling grid as in the app; its first value after.
    fn wheel(kind: Kind, prep: impl Fn(&mut Body)) -> f64 {
        let ctx = egui::Context::default();
        let mut ids = lavmfx_core::IdGen::new();
        let mut bus = Signals::default();
        let p = bus.add(&mut ids, NodeKind::Panel(Box::default()));
        let cid = bus.add_control(&mut ids, p, kind).unwrap();
        let mut c = bus.control(cid).unwrap().1.clone();
        prep(&mut c.body);
        let mut held = None;
        for f in 0..40 {
            let mut events = vec![egui::Event::PointerMoved(egui::pos2(30.0, 40.0))];
            if (5..8).contains(&f) {
                events.push(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Line,
                    delta: vec2(0.0, -1.0),
                    modifiers: Default::default(),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                });
            }
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 300.0))),
                time: Some(f as f64 / 60.0),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                widgets::guard_wheel(ui.ctx());
                egui::ScrollArea::vertical().id_salt("grid").show(ui, |ui| {
                    let rect = Rect::from_min_size(egui::pos2(10.0, 15.0), vec2(200.0, 80.0));
                    play_control(ui, rect, &mut c, "/x", &mut held);
                });
            });
            out.textures_delta.clear();
        }
        match &c.body {
            Body::Slider { value, .. } => value.value,
            Body::Multi { sliders, .. } => sliders[0].value,
            Body::Pad { y, .. } => y.value,
            _ => f64::NAN,
        }
    }

    fn set(b: &mut Body, v: f64) {
        match b {
            Body::Slider { value, .. } => value.set(v),
            Body::Multi { sliders, .. } => sliders.iter_mut().for_each(|p| p.set(v)),
            Body::Pad { y, .. } => y.set(v),
            _ => {}
        }
    }

    #[test]
    fn the_wheel_moves_panel_controls() {
        let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
        // A slider: 3 notches of 0.08.
        let v = wheel(Kind::Slider, |b| set(b, 0.7));
        assert!(close(v, 0.46), "{v}");
        // With 5 steps (0, .25, .5, .75, 1): a notch is a step.
        let v = wheel(Kind::Slider, |b| {
            set(b, 0.75);
            if let Body::Slider { steps, .. } = b {
                *steps = 5;
            }
        });
        assert!(close(v, 0.0), "{v}");
        // A multi-slider: the fader under the pointer (the first).
        let v = wheel(Kind::Multi, |b| set(b, 0.5));
        assert!(close(v, 0.26), "{v}");
        // An XY pad: Y (Shift: X).
        let v = wheel(Kind::Pad, |b| set(b, 0.5));
        assert!(close(v, 0.26), "{v}");
    }
}

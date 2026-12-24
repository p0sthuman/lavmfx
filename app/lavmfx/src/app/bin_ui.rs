//! Media Bin panels (`Tab::Bin(n)`): a bin's pages as tabs, its clips as a
//! wrapping wall of thumbnails (or a list), search and sort, and the bin's
//! playback settings (target layers, voice mode, quantise, auto-eject,
//! preload). A click on a clip launches it ([`LavmfxApp::trigger_bin`]).
//!
//! Dragging: a bin clip dropped on another clip or a page tab moves there
//! (Alt / Ctrl: a copy), on a grid slot it's copied into the slot, on a
//! layer header it plays on that layer. Grid clips and files dropped on a
//! bin are added to the shown page.

use std::collections::HashMap;
use std::path::PathBuf;

use eframe::egui::{self, Rect, RichText, Sense, pos2, vec2};
use lavmfx_core::Id;
use lavmfx_core::bin::{BinAutoPilot, SortKey, Voice};
use lavmfx_core::defaults::CLIP_BEAT_SNAP;

use super::effects_ui::SourceDrop;
use super::shortcuts::{LearnTarget, learn_target};
use super::{LavmfxApp, dock, theme, widgets};

/// A bin clip being dragged.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BinClipDrag {
    pub bin: Id,
    pub clip: Id,
}

/// How a bin panel shows its clips (per panel, not saved).
#[derive(Debug, Clone)]
pub struct BinView {
    /// Thumbnail width in points.
    pub size: f32,
    pub list: bool,
    pub search: String,
    /// Index of the bin shown.
    pub bin: usize,
    /// Bin (index, name) being renamed.
    rename: Option<(usize, String)>,
    /// Page (index, name) being renamed.
    page_rename: Option<(usize, String)>,
    /// Clips picked with Ctrl / Shift clicks (the right-click menu acts on them).
    selected: Vec<Id>,
    /// Where a Shift-click range starts.
    anchor: Option<Id>,
    /// The clip the arrow keys move from: the last one clicked or picked
    /// (with Shift it moves while the anchor stays).
    cursor: Option<Id>,
    /// A box selection being dragged on the free space: where it started
    /// (from the top-left of the scrolled clips, so it scrolls with them)
    /// and the clips selected before (kept with Ctrl / Shift).
    marquee: Option<(egui::Vec2, Vec<Id>)>,
    /// A clip picked with the arrow keys last frame: scrolled into view.
    reveal: Option<Id>,
}

/// A Media Bin panel's tiles as drawn last, for the arrow keys: the bin, its
/// shown slots in order (`None` = a gap), how many fit in a row, and the
/// clip the keys move from.
#[derive(Debug, Clone, Default)]
pub struct BinNav {
    bin: Id,
    order: Vec<Option<Id>>,
    per_row: usize,
    at: Option<Id>,
    /// A clip picked with the keys: the panel selects it (and shows it) at
    /// its next draw.
    /// With Shift: the selection runs from the anchor to it.
    pick: Option<(Id, bool)>,
}

/// Which way an arrow key moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Left,
    Right,
    Up,
    Down,
}

/// The clip an arrow key moves to from `at` among the shown slots `order`
/// (`per_row` in a row): gaps are passed over, the edges stop it. With
/// nothing picked yet, the first clip.
fn nav_step(order: &[Option<Id>], per_row: usize, at: Option<Id>, step: Step) -> Option<Id> {
    let first = || order.iter().flatten().next().copied();
    let Some(i) = at.and_then(|a| order.iter().position(|o| *o == Some(a))) else {
        return first();
    };
    let d: isize = match step {
        Step::Left => -1,
        Step::Right => 1,
        Step::Up => -(per_row.max(1) as isize),
        Step::Down => per_row.max(1) as isize,
    };
    let mut k = i as isize + d;
    while k >= 0 && (k as usize) < order.len() {
        if let Some(id) = order[k as usize] {
            return Some(id);
        }
        k += d;
    }
    at
}

impl Default for BinView {
    fn default() -> Self {
        Self {
            size: 112.0,
            list: false,
            search: String::new(),
            bin: 0,
            rename: None,
            page_rename: None,
            selected: Vec::new(),
            anchor: None,
            cursor: None,
            marquee: None,
            reveal: None,
        }
    }
}

const MIN_SIZE: f32 = 64.0;
const MAX_SIZE: f32 = 240.0;
/// Height of the name strip under each thumbnail.
const NAME_H: f32 = 18.0;
const ROW_H: f32 = 20.0;

/// Where a drop lands in the bin panels, from the rects they drew. Kept for
/// one more frame, since a drag ends in panels drawn before or after them.
#[derive(Default)]
pub struct BinDrops {
    cur: DropRects,
    prev: DropRects,
}

#[derive(Default)]
struct DropRects {
    /// Whole clip area of a panel: (rect, bin, page, clips on the page).
    zones: Vec<(Rect, Id, usize, usize)>,
    /// One clip: (rect, bin, page, index).
    /// (rect, bin, page, index, a gap).
    tiles: Vec<(Rect, Id, usize, usize, bool)>,
    /// A page tab: (rect, bin, page).
    tabs: Vec<(Rect, Id, usize)>,
}

/// What a drop on the bins hits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BinTarget {
    /// Insert on a page at an index.
    At { bin: Id, page: usize, index: usize },
    /// The end of a page (a page tab).
    Page { bin: Id, page: usize },
}

impl BinDrops {
    /// Once a frame, before the panels.
    pub fn new_frame(&mut self) {
        self.prev = std::mem::take(&mut self.cur);
    }

    pub fn at(&self, p: egui::Pos2) -> Option<BinTarget> {
        [&self.cur, &self.prev].into_iter().find_map(|r| r.at(p))
    }

    /// The rect a target would show its outline on.
    fn rect_of(&self, t: BinTarget) -> Option<Rect> {
        [&self.cur, &self.prev].into_iter().find_map(|r| match t {
            BinTarget::At { bin, page, .. } => r.zones.iter().find(|z| z.1 == bin && z.2 == page).map(|z| z.0),
            BinTarget::Page { bin, page } => r.tabs.iter().find(|z| z.1 == bin && z.2 == page).map(|z| z.0),
        })
    }
}

impl DropRects {
    fn at(&self, p: egui::Pos2) -> Option<BinTarget> {
        if let Some(&(_, bin, page)) = self.tabs.iter().find(|t| t.0.contains(p)) {
            return Some(BinTarget::Page { bin, page });
        }
        if let Some(&(r, bin, page, i, gap)) = self.tiles.iter().find(|t| t.0.contains(p)) {
            // A gap is filled; the right half of a clip inserts after it.
            let index = if !gap && p.x > r.center().x { i + 1 } else { i };
            return Some(BinTarget::At { bin, page, index });
        }
        let &(_, bin, page, n) = self.zones.iter().find(|z| z.0.contains(p))?;
        Some(BinTarget::At { bin, page, index: n })
    }
}

/// Changes picked in a panel, applied after drawing it.
enum Act {
    Trigger(Id),
    /// Take clips off the page, leaving gaps.
    Remove(Vec<Id>),
    Duplicate(Vec<Id>),
    /// Turn a file clip into a stack holding its file.
    MakeStack(Id),
    /// Set the clips' Duration back to their files' length.
    ResetDuration(Vec<Id>),
    Copy(Vec<Id>),
    /// Paste after this clip, else at the page's end.
    Paste(Option<Id>),
    /// Copy clips to the grid, behind the last clip of this layer.
    ToLayer(Vec<Id>, usize),
    /// Show the clips' files in the file manager.
    Reveal(Vec<Id>),
    ToPage(Vec<Id>, usize),
    CloseGap(usize),
    CloseAllGaps,
    /// < (-1) and > (1): the previous / next clip of the page.
    Step(isize),
    /// ?: a random clip of the page.
    Random,
    SetPage(usize),
    AddPage,
    RemovePage(usize),
    RenamePage(usize, String),
    MovePage(usize, usize),
    RenameBin(usize, String),
    RemoveBin(usize),
    NewBin,
    ShowBin(usize),
    FollowFolder(Id),
    StopFolder(Id),
    /// Play on this layer: select it, or (true) fix the bin to it.
    Layer(Id, bool),
    /// How it picks a layer (Play On).
    Voice(Voice),
    /// Tick or untick a layer of Cycle / Poly.
    ToggleTarget(Id),
    Quantise(&'static str),
    AutoEject(bool),
    Preload(bool),
    ClickPreviews(bool),
    /// Show the clip on the Preview Monitor (not played).
    Preview(Id),
    AutoPilot(BinAutoPilot),
    /// Stop the bin's clips (×).
    Clear,
    Sort(SortKey, bool),
}

/// Control address of bin `n` (0-based): `/composition/bins/<n+1>`.
fn bin_address(n: usize) -> String {
    format!("/composition/bins/{}", n + 1)
}

/// Address of slot `i` of the page bin `n` shows (0-based both): a pad
/// mapped to it plays whatever the shown page has there.
fn slot_address(n: usize, i: usize) -> String {
    format!("{}/clips/{}/connect", bin_address(n), i + 1)
}

/// A trigger option as the bin shows it: "None" launches at once.
fn trigger_name(option: &str, comp_snap: &str) -> String {
    match option {
        "None" => "Immediately".into(),
        o if o == CLIP_BEAT_SNAP[0] => format!("Composition ({comp_snap})"),
        o => o.into(),
    }
}

/// Sort keys for a page, each with a reversed variant.
fn sort_items(ui: &mut egui::Ui, acts: &mut Vec<Act>) {
    for (key, name) in [
        (SortKey::Name, "By name"),
        (SortKey::Path, "By file path"),
        (SortKey::Duration, "By length"),
    ] {
        ui.horizontal(|ui| {
            if ui.button(name).clicked() {
                acts.push(Act::Sort(key, false));
                ui.close();
            }
            if ui.small_button("↓").on_hover_text("Reversed").clicked() {
                acts.push(Act::Sort(key, true));
                ui.close();
            }
        });
    }
}

/// Select All / Select None.
fn select_items(ui: &mut egui::Ui, sels: &mut Vec<Sel>) {
    if ui.button("Select all").clicked() {
        sels.push(Sel::All);
        ui.close();
    }
    if ui.button("Select none").clicked() {
        sels.push(Sel::None);
        ui.close();
    }
}

/// Page items of the right-click menus: sort, and close the gap at `gap` or all gaps.
fn page_items(ui: &mut egui::Ui, acts: &mut Vec<Act>, gap: Option<usize>, has_gaps: bool) {
    ui.menu_button("Sort page by", |ui| sort_items(ui, acts));
    if let Some(i) = gap
        && ui
            .button("Close gap")
            .on_hover_text("The clips after it move up a slot")
            .clicked()
    {
        acts.push(Act::CloseGap(i));
        ui.close();
    }
    if ui
        .add_enabled(has_gaps, egui::Button::new("Close all gaps"))
        .on_hover_text("Close up every empty slot of the page")
        .clicked()
    {
        acts.push(Act::CloseAllGaps);
        ui.close();
    }
}

/// The clips a box selection `rect` touches (gaps left out), after the ones
/// in `base`: `tiles` are the shown tiles' rectangles with their indices on
/// `page`.
fn boxed_clips(base: &[Id], page: &lavmfx_core::bin::BinPage, tiles: &[(Rect, usize)], rect: Rect) -> Vec<Id> {
    let mut sel = base.to_vec();
    for &(r, i) in tiles {
        let Some(clip) = page.clips.get(i) else { continue };
        if !clip.is_empty() && r.intersects(rect) && !sel.contains(&clip.id) {
            sel.push(clip.id);
        }
    }
    sel
}

/// A change to a bin view's clip selection, from a click or a menu.
enum Sel {
    Only(Id),
    Toggle(Id),
    /// From the anchor to this clip.
    Range(Id),
    All,
    None,
}

/// Label on a clip without a thumbnail (sources, effect clips…).
pub(super) fn source_badge(src: &lavmfx_core::sources::ClipSource) -> &'static str {
    use lavmfx_core::sources::ClipSource;
    match src {
        ClipSource::Effect => "FX",
        ClipSource::Generator(_) => "SOURCE",
        ClipSource::Ndi(_) => "NDI",
        ClipSource::Share(_) => lavmfx_media::share::backend(),
        ClipSource::Capture(_) => "CAMERA",
        ClipSource::Folder(_) => "FOLDER",
        ClipSource::Stack(_) => "STACK",
    }
}

/// One line of text cut to `width` with "…".
pub(super) fn fit(
    painter: &egui::Painter,
    text: &str,
    size: f32,
    width: f32,
    color: egui::Color32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), egui::FontId::proportional(size), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(1.0));
    painter.layout_job(job)
}

fn duration_text(c: &lavmfx_core::Clip) -> String {
    let ms = c
        .video
        .as_ref()
        .and_then(|v| v.fileinfo.as_ref())
        .map_or(0.0, |f| f.duration_ms);
    if ms <= 0.0 {
        return String::new();
    }
    let s = (ms / 1000.0).round() as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

impl LavmfxApp {
    /// View › Panels › Media Bin.
    pub(super) fn bins_view_menu(&mut self, ui: &mut egui::Ui) {
        let t = dock::Tab::Bin(0);
        let mut shown = dock::is_visible(&self.dock, t);
        let behind = !shown && dock::is_open(&self.dock, t);
        let r = ui.checkbox(&mut shown, t.title());
        let r = if behind {
            r.on_hover_text("Open behind another tab: click to bring it to the front")
        } else {
            r
        };
        if r.clicked() {
            if dock::is_open(&self.dock, t) {
                self.edit_dock(move |d| dock::show_or_hide_tab(d, t));
            } else {
                self.edit_dock(move |d| dock::open_bin_tab(d, 0));
            }
        }
    }

    /// Media Bin panel `n`: the bin tabs (+ adds one), then the bin picked there.
    pub(super) fn bin_panel(&mut self, ui: &mut egui::Ui, n: usize) {
        // The panel always has a bin to show: an untouched one isn't saved
        // (see `bin::untouched`), so this marks nothing as changed.
        if self.comp.bins.is_empty() {
            self.comp.add_bin("");
        }
        let mut view = self.bin_views.remove(&n).unwrap_or_default();
        view.bin = view.bin.min(self.comp.bins.len() - 1);
        let bi = view.bin;
        let bin_id = self.comp.bins[bi].id;
        let mut acts = Vec::new();
        self.bin_tabs(ui, &mut view, &mut acts);
        self.bin_top_bar(ui, bi, &mut view, &mut acts);
        self.bin_page_tabs(ui, bi, &mut view, &mut acts);
        ui.separator();
        self.bin_clips(ui, bi, &mut view, &mut acts);
        for a in &acts {
            match a {
                Act::ShowBin(i) => view.bin = *i,
                Act::NewBin => view.bin = self.comp.bins.len(),
                Act::RemoveBin(i) if *i < view.bin || view.bin + 1 >= self.comp.bins.len() => {
                    view.bin = view.bin.saturating_sub(1)
                }
                _ => {}
            }
        }
        self.bin_views.insert(n, view);
        self.apply_bin_acts(ui.ctx(), bin_id, acts);
    }

    /// One tab per bin, like the clip grid's deck tabs; + adds a bin.
    fn bin_tabs(&mut self, ui: &mut egui::Ui, view: &mut BinView, acts: &mut Vec<Act>) {
        let pal = theme::pal(ui);
        let dragging_clip = clip_or_source_dragged(ui.ctx());
        let pos = ui.ctx().pointer_latest_pos();
        let count = self.comp.bins.len();
        ui.horizontal_wrapped(|ui| {
            for (i, b) in self.comp.bins.iter().enumerate() {
                if let Some((ri, name)) = &mut view.rename
                    && *ri == i
                {
                    let r = ui.add(egui::TextEdit::singleline(name).desired_width(100.0));
                    widgets::focus_first_frame(ui, &r);
                    if r.lost_focus() {
                        if ui.input(|i| !i.key_pressed(egui::Key::Escape)) {
                            acts.push(Act::RenameBin(i, name.clone()));
                        }
                        view.rename = None;
                    }
                    continue;
                }
                let r = ui
                    .selectable_label(i == view.bin, &b.name)
                    .on_hover_text("Double-click to rename; right-click for more");
                // A bin clip or source dropped on another bin's tab goes to its shown page.
                if i != view.bin {
                    self.bin_drops.cur.tabs.push((r.rect, b.id, b.page));
                    if dragging_clip && pos.is_some_and(|p| r.rect.contains(p)) {
                        ui.painter().rect_stroke(
                            r.rect,
                            3.0,
                            egui::Stroke::new(2.0, pal.drop),
                            egui::StrokeKind::Inside,
                        );
                    }
                }
                if r.clicked() {
                    acts.push(Act::ShowBin(i));
                }
                if r.double_clicked() {
                    view.rename = Some((i, b.name.clone()));
                }
                r.context_menu(|ui| {
                    if ui.button("Rename…").clicked() {
                        view.rename = Some((i, b.name.clone()));
                        ui.close();
                    }
                    let r = ui.add_enabled(count > 1, egui::Button::new("Remove bin"));
                    if r.clicked() {
                        acts.push(Act::RemoveBin(i));
                        ui.close();
                    }
                });
            }
            if ui.small_button("+").on_hover_text("New Media Bin").clicked() {
                acts.push(Act::NewBin);
            }
        });
    }

    fn bin_top_bar(&mut self, ui: &mut egui::Ui, n: usize, view: &mut BinView, acts: &mut Vec<Act>) {
        let bin = &self.comp.bins[n];
        let selected = self.launch_layer().and_then(|i| self.comp.layers.get(i)).map(|l| l.id);
        let layers: Vec<(Id, String)> = self.comp.layers.iter().map(|l| (l.id, l.name.value.clone())).collect();
        let layer_controls = self.comp.signals.has_layer_toggles();
        ui.horizontal_wrapped(|ui| {
            // The layer it plays on: the selected one, as in the clip grid,
            // unless the bin is fixed to one.
            let ids: Vec<Id> = layers.iter().map(|l| l.0).collect();
            let name_of = |id: Option<Id>| {
                let l = layers.iter().find(|l| Some(l.0) == id);
                l.map_or("no layer: select one", |l| l.1.as_str())
            };
            let voice = bin.voice;
            let on: Vec<Id> = bin.targets.iter().copied().filter(|t| ids.contains(t)).collect();
            // The layer a click in Selected / One shows as current.
            let current = match voice {
                Voice::Mono => on.first().copied().or(selected),
                _ => selected,
            };
            let label = match voice {
                Voice::Selected => format!("Selected · {}", name_of(current)),
                Voice::Mono => format!("Pinned · {}", name_of(current)),
                Voice::Cycle | Voice::Poly => {
                    let mode = if voice == Voice::Cycle { "Cycle" } else { "Free layer" };
                    let nums: Vec<String> = (on.iter())
                        .filter_map(|t| ids.iter().position(|id| id == t).map(|i| format!("L{}", i + 1)))
                        .collect();
                    match nums.is_empty() {
                        true => format!("{mode} · {}", name_of(selected)),
                        false => format!("{mode} · {}", nums.join(", ")),
                    }
                }
            };
            let addr = bin_address(n);
            let link = |ui: &egui::Ui, r: &egui::Response, seg: &str, mode| {
                let a = format!("{addr}/{seg}");
                learn_target(ui, r.rect, LearnTarget::Address(a.clone()));
                super::signals_ui::address_link(ui, r, &a, mode);
            };
            use lavmfx_core::signal::links::LinkMode::{Follow, Press};
            let r = ui
                .menu_button(label, |ui| {
                    // Layers first (what a mouse wants most), top layer first as
                    // in the grid; how a click acts depends on Play On below.
                    let hint = match voice {
                        Voice::Selected => "Select layer",
                        Voice::Mono => "Pin to layer",
                        Voice::Cycle => "Cycle between multiple layers",
                        Voice::Poly => "Play on a free layer",
                    };
                    ui.label(RichText::new(hint).weak().small());
                    for (k, (id, name)) in layers.iter().enumerate().rev() {
                        match voice {
                            Voice::Selected | Voice::Mono => {
                                let r = ui.selectable_label(current == Some(*id), name).on_hover_text(format!(
                                    "Map it: {addr}/layer/{}",
                                    k + 1
                                ));
                                if r.clicked() {
                                    acts.push(Act::Layer(*id, voice == Voice::Mono));
                                    ui.close();
                                }
                            }
                            Voice::Cycle | Voice::Poly => {
                                let mut ticked = on.contains(id);
                                let r = ui
                                    .checkbox(&mut ticked, name.as_str())
                                    .on_hover_text(format!("Map it: {addr}/layers/{}", k + 1));
                                if r.changed() {
                                    acts.push(Act::ToggleTarget(*id));
                                }
                            }
                        }
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.label("Play On:");
                        for (v, text, hover) in [
                            (Voice::Selected, "Selected", "Play on the selected layer, wherever you select it"),
                            (
                                Voice::Mono,
                                "One",
                                "Stay on one layer, whatever is selected (another bin can have another one)",
                            ),
                            (Voice::Cycle, "Cycle", "Each launch on the next of the ticked layers"),
                            (
                                Voice::Poly,
                                "Poly",
                                "Each launch on a ticked layer that plays no bin clip (all busy: the one that \
                                 started longest ago)",
                            ),
                        ] {
                            let r = ui
                                .selectable_label(voice == v, text)
                                .on_hover_text(format!("{hover}. Map it: {addr}/voice/{}", v.name().to_lowercase()));
                            if r.clicked() && voice != v {
                                acts.push(Act::Voice(v));
                            }
                        }
                    });
                    // A layer select control (multi select › Select layers)
                    // moves the selection, which a pinned bin doesn't follow.
                    if voice == Voice::Mono && layer_controls {
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    "Pinned to one layer: a control panel's Select layers doesn't move it. \
                                     Play On: Selected to have it follow the selected layer.",
                                )
                                .small()
                                .weak(),
                            )
                            .wrap(),
                        );
                    }
                })
                .response;
            // Debug: `LAVMFX_SCREENSHOT_BIN_LAYERS` opens this menu (see the bin hook).
            if ui.input(|i| i.time) < 3.0 && std::env::var_os("LAVMFX_SCREENSHOT_BIN_LAYERS").is_some() {
                egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&r));
            }
            let r = r.on_hover_text(
                    "Where this bin's clips play: the selected layer, one pinned layer, or several (Cycle, \
                     Poly). MIDI / OSC / a signal pick the layer here (…/layer 1, 2…; 0: the selected one)",
                );
            link(ui, &r, "layer", Follow);
            let comp_snap = self.comp.clipbeatsnap.value.clone();
            let r = egui::ComboBox::from_id_salt(("bin-quantise", n))
                .selected_text(format!("Trigger: {}", trigger_name(&bin.quantise, &comp_snap)))
                .width(150.0)
                .show_ui(ui, |ui| {
                    for o in CLIP_BEAT_SNAP {
                        if ui
                            .selectable_label(bin.quantise == *o, trigger_name(o, &comp_snap))
                            .clicked()
                        {
                            acts.push(Act::Quantise(o));
                        }
                    }
                })
                .response
                .on_hover_text(
                    "When a launch starts: at once, or on the next beat boundary \
                     (Composition: the composition's Clip Beat Snap)",
                );
            link(ui, &r, "trigger", Follow);
            // The layer's own autopilot: one setting, shown here, in the Layer
            // panel and in the grid's layer menu.
            let autopilot = self.comp.bin_autopilot(bin, selected);
            let r = egui::ComboBox::from_id_salt(("bin-autopilot", n))
                .selected_text(format!("Autopilot: {}", autopilot.name()))
                .width(130.0)
                .show_ui(ui, |ui| {
                    for a in BinAutoPilot::ALL {
                        let hover = match a {
                            BinAutoPilot::Off => "Autopilot off: you're in command",
                            BinAutoPilot::Next => "Then the next clip of the page",
                            BinAutoPilot::Previous => "Then the previous clip of the page",
                            BinAutoPilot::Random => "Then a random other clip of the page",
                        };
                        if ui
                            .selectable_label(autopilot == a, a.name())
                            .on_hover_text(hover)
                            .clicked()
                        {
                            acts.push(Act::AutoPilot(a));
                        }
                    }
                })
                .response
                .on_hover_text(
                    "The autopilot of the layer this bin plays on: the same setting as in the Layer panel \
                     and the clip grid's layer menu. When a clip has played its Loops (Clip panel › \
                     Autopilot), another clip of its page plays on that layer. A clip's own Action wins",
                );
            link(ui, &r, "autopilot", Follow);
            for (text, act, hover, seg) in [
                (
                    "<",
                    Act::Step(-1),
                    "Play the previous clip of the page",
                    "connectprevclip",
                ),
                (">", Act::Step(1), "Play the next clip of the page", "connectnextclip"),
                ("?", Act::Random, "Play a random clip of the page", "connectrandomclip"),
            ] {
                let r = ui.button(text).on_hover_text(hover);
                link(ui, &r, seg, Press);
                if r.clicked() {
                    acts.push(act);
                }
            }
            let r = super::widgets::icon_button(ui, super::widgets::Icon::Close, false, egui::vec2(22.0, 22.0), true)
                .on_hover_text(
                    "Clear layer (stop its clip), like the grid's ×: the layer this bin plays on. Also drops this bin's waiting launches",
                );
            link(ui, &r, "clear", Press);
            if r.clicked() {
                acts.push(Act::Clear);
            }
            let mut eject = bin.auto_eject;
            let r = ui
                .checkbox(&mut eject, "Auto-eject")
                .on_hover_text("Take a clip off its layer once it has played through");
            link(ui, &r, "autoeject", Follow);
            if r.changed() {
                acts.push(Act::AutoEject(eject));
            }
            let mut preload = bin.preload;
            let r = ui.checkbox(&mut preload, "Preload").on_hover_text(format!(
                "Keep the files of the shown page open (the first {}), so launches start at once",
                lavmfx_core::bin::MAX_PRELOAD
            ));
            link(ui, &r, "preload", Follow);
            if r.changed() {
                acts.push(Act::Preload(preload));
            }
            let previews = bin.click_previews;
            let r = ui
                .selectable_label(previews, if previews { "Click: Preview" } else { "Click: Play" })
                .on_hover_text(if previews {
                    "A click on a clip shows it on the Preview Monitor; Alt-click (or Alt+Enter) plays it. Click to play on click"
                } else {
                    "A click on a clip plays it; Alt-click (or Alt+Enter) shows it on the Preview Monitor. Click to preview on click"
                });
            link(ui, &r, "clickpreview", Follow);
            if r.clicked() {
                acts.push(Act::ClickPreviews(!previews));
            }
        });
        ui.horizontal(|ui| {
            ui.menu_button("Sort", |ui| sort_items(ui, acts))
                .response
                .on_hover_text("Sort this page's clips");
            ui.selectable_value(&mut view.list, false, "Wall");
            ui.selectable_value(&mut view.list, true, "List");
            if !view.list {
                ui.add_sized(
                    vec2(80.0, ui.spacing().interact_size.y),
                    egui::Slider::new(&mut view.size, MIN_SIZE..=MAX_SIZE).show_value(false),
                )
                .on_hover_text("Thumbnail size");
            }
            widgets::search_field(ui, &mut view.search, "Search name or path");
        });
    }

    fn bin_page_tabs(&mut self, ui: &mut egui::Ui, n: usize, view: &mut BinView, acts: &mut Vec<Act>) {
        let bin = &self.comp.bins[n];
        let (bin_id, shown, count) = (bin.id, bin.page, bin.pages.len());
        let pal = theme::pal(ui);
        let dragging_clip = clip_or_source_dragged(ui.ctx());
        let pos = ui.ctx().pointer_latest_pos();
        let row = ui.horizontal_wrapped(|ui| {
            for (i, page) in bin.pages.iter().enumerate() {
                if let Some((pi, name)) = &mut view.page_rename
                    && *pi == i
                {
                    let r = ui.add(egui::TextEdit::singleline(name).desired_width(90.0));
                    widgets::focus_first_frame(ui, &r);
                    if r.lost_focus() {
                        if ui.input(|i| !i.key_pressed(egui::Key::Escape)) {
                            acts.push(Act::RenamePage(i, name.clone()));
                        }
                        view.page_rename = None;
                    }
                    continue;
                }
                let label = format!(
                    "{} ({})",
                    page.name,
                    page.clips.iter().filter(|c| !c.is_empty()).count()
                );
                // A folder page: in italics, its folder on hover.
                let text = if page.folder.is_some() {
                    RichText::new(label).italics()
                } else {
                    RichText::new(label)
                };
                let r = ui.selectable_label(i == shown, text);
                let r = match &page.folder {
                    Some(f) => r.on_hover_text(format!("Follows the folder {f}")),
                    None => r,
                };
                self.bin_drops.cur.tabs.push((r.rect, bin_id, i));
                learn_target(
                    ui,
                    r.rect,
                    LearnTarget::Address(format!("{}/pages/{}/select", bin_address(n), i + 1)),
                );
                if dragging_clip && pos.is_some_and(|p| r.rect.contains(p)) {
                    ui.painter()
                        .rect_stroke(r.rect, 3.0, egui::Stroke::new(2.0, pal.drop), egui::StrokeKind::Inside);
                }
                if r.clicked() {
                    acts.push(Act::SetPage(i));
                }
                if r.double_clicked() {
                    view.page_rename = Some((i, page.name.clone()));
                }
                r.context_menu(|ui| {
                    if ui.button("Rename…").clicked() {
                        view.page_rename = Some((i, page.name.clone()));
                        ui.close();
                    }
                    if i > 0 && ui.button("Move left").clicked() {
                        acts.push(Act::MovePage(i, i - 1));
                        ui.close();
                    }
                    if i + 1 < count && ui.button("Move right").clicked() {
                        acts.push(Act::MovePage(i, i + 1));
                        ui.close();
                    }
                    ui.separator();
                    let follow = if page.folder.is_some() {
                        "Follow another folder…"
                    } else {
                        "Follow a folder…"
                    };
                    if ui
                        .button(follow)
                        .on_hover_text("The page's clips follow the media files in a folder as they come and go")
                        .clicked()
                    {
                        acts.push(Act::FollowFolder(page.id));
                        ui.close();
                    }
                    if page.folder.is_some() && ui.button("Stop following the folder").clicked() {
                        acts.push(Act::StopFolder(page.id));
                        ui.close();
                    }
                    ui.separator();
                    let r = ui.add_enabled(count > 1, egui::Button::new("Remove page"));
                    if r.clicked() {
                        acts.push(Act::RemovePage(i));
                        ui.close();
                    }
                });
            }
            if ui.small_button("+").on_hover_text("New page").clicked() {
                acts.push(Act::AddPage);
            }
        });
        // In learn mode the row's free space maps a fader to the pages (`…/page`).
        let row = row.response.rect.with_max_x(ui.max_rect().right());
        learn_target(ui, row, LearnTarget::Address(format!("{}/page", bin_address(n))));
    }

    fn bin_clips(&mut self, ui: &mut egui::Ui, n: usize, view: &mut BinView, acts: &mut Vec<Act>) {
        let playing = self.bin_clips_playing();
        let bin_id = self.comp.bins[n].id;
        let waiting = self.bin_waiting(bin_id);
        let picked = self.selected_bin_clip;
        let pal = theme::pal(ui);
        let ctx = ui.ctx().clone();
        let pos = ctx.pointer_latest_pos();
        let can_paste = !self.clipboard.is_empty();
        // For Copy to layer: the top layer first, as in the grid.
        let layers: Vec<(usize, String)> = self
            .comp
            .layers
            .iter()
            .enumerate()
            .rev()
            .map(|(i, l)| (i, l.name.value.clone()))
            .collect();
        let selected_layer = self.selected_layer;
        let page_i = self.comp.bins[n].page;
        let shown: Vec<usize> = self.comp.bins[n].search(page_i, &view.search);
        // Something that could land here is being dragged: a bin clip, a source, grid clips or files.
        let incoming =
            clip_or_source_dragged(&ctx) || self.clip_drag.is_some() || ctx.input(|i| !i.raw.hovered_files.is_empty());
        let area = ui.available_rect_before_wrap();
        let thumbs = &mut self.thumbs;
        let drops = &mut self.bin_drops;
        let bin = &self.comp.bins[n];
        let Some(page) = bin.pages.get(page_i) else { return };
        drops.cur.zones.push((area, bin_id, page_i, page.clips.len()));
        if page.clips.is_empty() && page.folder.is_some() {
            ui.add_space(12.0);
            ui.label(RichText::new("No media files in the folder yet").weak().italics());
        } else if page.clips.is_empty() {
            ui.add_space(12.0);
            ui.label(
                RichText::new("Drop files, folders, sources or clips from the grid here")
                    .weak()
                    .italics(),
            );
        } else if shown.is_empty() {
            ui.label(RichText::new("No clip matches the search").weak());
        }
        let mut tile_rects: Vec<(Rect, usize)> = Vec::new();
        // Clips gone from the page (removed, moved, another page shown) leave the selection.
        view.selected
            .retain(|id| page.clips.iter().any(|c| c.id == *id && !c.is_empty()));
        let mods = ctx.input(|i| i.modifiers);
        let has_gaps = page.clips.iter().any(lavmfx_core::Clip::is_empty);
        let click_previews = bin.click_previews;
        let reveal = view.reveal;
        let mut sels: Vec<Sel> = Vec::new();
        // The empty space between and after the tiles: a click there selects
        // nothing, a drag draws a box that selects, a right-click opens the
        // page menu.
        let bg = ui.interact(area, ui.scope_id().with(("bin-area", n)), Sense::click_and_drag());
        // Top-left of the scrolled clips: a box selection is kept from it.
        let mut origin = area.min;
        // In learn mode the free space maps a fader to the slots (`…/clip`).
        learn_target(ui, area, LearnTarget::Address(format!("{}/clip", bin_address(n))));
        egui::ScrollArea::vertical()
            .id_salt(("bin-scroll", n))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                origin = ui.max_rect().min;
                let draw_clip = |ui: &mut egui::Ui, rect: Rect, i: usize, thumbs: &mut crate::thumbs::Thumbs| {
                    let clip = &page.clips[i];
                    let r = ui.interact(rect, ui.scope_id().with(("bin-clip", clip.id)), Sense::click_and_drag());
                    if clip.is_empty() {
                        // A gap: an empty slot that keeps the clips after it in place.
                        let p = ui.painter_at(rect.expand(1.0));
                        let edge = if r.hovered() { pal.text_weak } else { pal.border };
                        p.rect_stroke(
                            rect.shrink(1.0),
                            3.0,
                            egui::Stroke::new(1.0, edge),
                            egui::StrokeKind::Inside,
                        );
                        return (
                            r.on_hover_text("Empty slot: drop a clip here. Close Gap (right-click) closes it up"),
                            clip.id,
                        );
                    }
                    let on = playing.contains(&clip.id);
                    let wait = waiting.contains(&clip.id);
                    let path = clip.video_path().filter(|_| !clip.is_missing());
                    let p = ui.painter_at(rect.expand(1.0));
                    // List rows that aren't playing sit back (the field colour), so the
                    // playing / opening ones and the one under the pointer stand out.
                    let fill = if r.hovered() {
                        pal.button_hover
                    } else if view.list && !on && !wait {
                        pal.field
                    } else {
                        pal.button
                    };
                    p.rect_filled(rect, 3.0, fill);
                    let strip = if view.list {
                        rect
                    } else {
                        Rect::from_min_max(pos2(rect.left(), rect.bottom() - NAME_H), rect.max)
                    };
                    let picture = if view.list {
                        Rect::from_min_size(rect.min, vec2(ROW_H * 16.0 / 9.0, ROW_H))
                    } else {
                        Rect::from_min_max(rect.min, pos2(rect.right(), strip.top()))
                    };
                    let thumb = path
                        .filter(|p| !lavmfx_media::is_audio_file(std::path::Path::new(p)))
                        .and_then(|p| thumbs.get(p))
                        .map(|t| (t.id(), t.size_vec2()));
                    match (thumb, clip.source()) {
                        (Some((tex, size)), _) => {
                            let inner = picture.shrink(2.0);
                            let scale = (inner.width() / size.x).min(inner.height() / size.y);
                            let img = Rect::from_center_size(inner.center(), size * scale);
                            p.image(
                                tex,
                                img,
                                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                                egui::Color32::WHITE,
                            );
                        }
                        (None, Some(src)) if !view.list => {
                            p.text(
                                picture.center(),
                                egui::Align2::CENTER_CENTER,
                                source_badge(src),
                                egui::FontId::proportional(13.0),
                                pal.text,
                            );
                        }
                        _ => {}
                    }
                    if view.list {
                        if on || wait {
                            let band = if on { pal.accent } else { pal.pending };
                            p.rect_filled(rect.with_min_x(picture.right() + 2.0), 3.0, band.gamma_multiply(0.35));
                        }
                        let x = picture.right() + 6.0;
                        let dur = duration_text(clip);
                        let dur_w = 44.0;
                        let name_w = (rect.width() * 0.45).min(rect.right() - x - dur_w);
                        let g = fit(&p, &clip.name.value, 12.0, name_w, pal.text);
                        p.galley(pos2(x, rect.center().y - g.size().y / 2.0), g, pal.text);
                        let g = fit(&p, &dur, 11.0, dur_w, pal.text_weak);
                        p.galley(
                            pos2(x + name_w + 6.0, rect.center().y - g.size().y / 2.0),
                            g,
                            pal.text_weak,
                        );
                        let rest = rect.right() - (x + name_w + dur_w + 12.0);
                        let g = fit(&p, path.unwrap_or_default(), 11.0, rest, pal.text_weak);
                        p.galley(
                            pos2(x + name_w + dur_w + 12.0, rect.center().y - g.size().y / 2.0),
                            g,
                            pal.text_weak,
                        );
                    } else {
                        let band = if on {
                            pal.accent
                        } else if wait {
                            pal.pending
                        } else {
                            pal.band
                        };
                        p.rect_filled(
                            strip,
                            egui::CornerRadius {
                                nw: 0,
                                ne: 0,
                                sw: 3,
                                se: 3,
                            },
                            band,
                        );
                        let text = if on { pal.on_accent } else { pal.text };
                        let g = fit(&p, &clip.name.value, 10.5, strip.width() - 8.0, text);
                        p.galley(pos2(strip.left() + 4.0, strip.center().y - g.size().y / 2.0), g, text);
                    }
                    if view.selected.contains(&clip.id) {
                        p.rect_stroke(rect, 3.0, egui::Stroke::new(2.0, pal.accent), egui::StrokeKind::Inside);
                    } else if picked == Some(clip.id) {
                        // Shown in the Clip panel.
                        p.rect_stroke(
                            rect,
                            3.0,
                            egui::Stroke::new(1.5, pal.text_strong),
                            egui::StrokeKind::Inside,
                        );
                    }
                    let mut hover = clip.name.value.clone();
                    if let Some(path) = clip.video_path() {
                        hover.push('\n');
                        hover.push_str(path);
                    }
                    if clip.is_missing() {
                        hover.push_str("\n(missing file)");
                    }
                    (r.on_hover_text(hover), clip.id)
                };
                let handle = |r: egui::Response, id: Id, i: usize, acts: &mut Vec<Act>, sels: &mut Vec<Sel>| {
                    // Tiles don't keep the keyboard focus: the arrow keys move
                    // the bin's pick, not egui's focus into other panels.
                    if r.has_focus() {
                        r.surrender_focus();
                    }
                    let gap = page.clips[i].is_empty();
                    if r.clicked() {
                        if gap {
                            sels.push(Sel::None);
                        } else if mods.command {
                            sels.push(Sel::Toggle(id));
                        } else if mods.shift {
                            sels.push(Sel::Range(id));
                        } else {
                            // Alt does what the bin's click switch doesn't.
                            acts.push(if mods.alt != click_previews {
                                Act::Preview(id)
                            } else {
                                Act::Trigger(id)
                            });
                            sels.push(Sel::Only(id));
                        }
                    }
                    // The menu acts on the selection when the clip is in it, else on the clip.
                    if r.secondary_clicked() && !gap && !view.selected.contains(&id) {
                        sels.push(Sel::Only(id));
                    }
                    if r.drag_started() && !gap {
                        r.dnd_set_drag_payload(BinClipDrag { bin: bin_id, clip: id });
                    }
                    let many: Vec<Id> = if view.selected.contains(&id) {
                        view.selected.clone()
                    } else {
                        vec![id]
                    };
                    r.context_menu(|ui| {
                        if !gap {
                            if ui.button("Launch").clicked() {
                                acts.push(Act::Trigger(id));
                                ui.close();
                            }
                            if ui
                                .button("Preview    Alt+click")
                                .on_hover_text("Show it on the Preview Monitor without playing it")
                                .clicked()
                            {
                                acts.push(Act::Preview(id));
                                ui.close();
                            }
                            ui.separator();
                        }
                        select_items(ui, sels);
                        if !gap {
                            ui.separator();
                            let what = if many.len() == 1 {
                                "clip".to_string()
                            } else {
                                format!("{} clips", many.len())
                            };
                            if ui.button(format!("Copy {what}    Ctrl+C")).clicked() {
                                acts.push(Act::Copy(many.clone()));
                                ui.close();
                            }
                            if ui
                                .add_enabled(can_paste, egui::Button::new("Paste    Ctrl+V"))
                                .on_hover_text("Puts copied grid or bin clips after this one")
                                .clicked()
                            {
                                acts.push(Act::Paste(Some(id)));
                                ui.close();
                            }
                            ui.menu_button(format!("Copy {what} to layer"), |ui| {
                                for (li, name) in &layers {
                                    if ui
                                        .selectable_label(selected_layer == Some(*li), name)
                                        .on_hover_text("Goes behind the layer's last clip in the grid")
                                        .clicked()
                                    {
                                        acts.push(Act::ToLayer(many.clone(), *li));
                                        ui.close();
                                    }
                                }
                            });
                            if ui.button(format!("Duplicate {what}")).clicked() {
                                acts.push(Act::Duplicate(many.clone()));
                                ui.close();
                            }
                            let clip = bin.find(id).and_then(|s| bin.clip(s));
                            if clip.is_some_and(|c| super::clipboard::stackable(c).is_some())
                                && ui
                                    .button("Make Stack")
                                    .on_hover_text(super::clipboard::MAKE_STACK_HOVER)
                                    .clicked()
                            {
                                acts.push(Act::MakeStack(id));
                                ui.close();
                            }
                            if clip.is_some_and(super::clipboard::timed_file)
                                && ui
                                    .button("Reset Duration")
                                    .on_hover_text(super::clipboard::RESET_DURATION_HOVER)
                                    .clicked()
                            {
                                acts.push(Act::ResetDuration(many.clone()));
                                ui.close();
                            }
                            if ui.button("Show in file manager").clicked() {
                                acts.push(Act::Reveal(many.clone()));
                                ui.close();
                            }
                            if bin.pages.len() > 1 {
                                ui.menu_button("Move to page", |ui| {
                                    for (pi, pg) in bin.pages.iter().enumerate() {
                                        if pi != page_i && ui.button(&pg.name).clicked() {
                                            acts.push(Act::ToPage(many.clone(), pi));
                                            ui.close();
                                        }
                                    }
                                });
                            }
                            if ui
                                .button(format!("Remove {what}"))
                                .on_hover_text("Leaves an empty slot, so the other clips keep their places")
                                .clicked()
                            {
                                acts.push(Act::Remove(many.clone()));
                                ui.close();
                            }
                        }
                        ui.separator();
                        page_items(ui, acts, gap.then_some(i), has_gaps);
                    });
                };
                if view.list {
                    for &i in &shown {
                        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
                        tile_rects.push((rect, i));
                        if reveal.is_some_and(|id| page.clips[i].id == id) {
                            ui.scroll_to_rect(rect, None);
                        }
                        if ui.is_rect_visible(rect) {
                            let (r, id) = draw_clip(ui, rect, i, thumbs);
                            learn_target(ui, rect, LearnTarget::Address(slot_address(n, i)));
                            handle(r, id, i, acts, &mut sels);
                        }
                    }
                } else {
                    let w = view.size;
                    let h = w * 9.0 / 16.0 + NAME_H;
                    ui.horizontal_wrapped(|ui| {
                        for &i in &shown {
                            let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
                            tile_rects.push((rect, i));
                            if reveal.is_some_and(|id| page.clips[i].id == id) {
                                ui.scroll_to_rect(rect, None);
                            }
                            if ui.is_rect_visible(rect) {
                                let (r, id) = draw_clip(ui, rect, i, thumbs);
                                learn_target(ui, rect, LearnTarget::Address(slot_address(n, i)));
                                handle(r, id, i, acts, &mut sels);
                            }
                        }
                    });
                }
            });
        if bg.has_focus() {
            bg.surrender_focus();
        }
        if bg.clicked() {
            sels.push(Sel::None);
        }
        if bg.drag_started()
            && let Some(start) = ctx.input(|i| i.pointer.press_origin())
        {
            let base = if mods.command || mods.shift {
                view.selected.clone()
            } else {
                Vec::new()
            };
            view.marquee = Some((start - origin, base));
        }
        let boxed = Self::bin_marquee(ui, area, origin, view, page, &tile_rects);
        bg.context_menu(|ui| {
            select_items(ui, &mut sels);
            if ui
                .add_enabled(can_paste, egui::Button::new("Paste    Ctrl+V"))
                .on_hover_text("Puts copied grid or bin clips at the page's end")
                .clicked()
            {
                acts.push(Act::Paste(None));
                ui.close();
            }
            ui.separator();
            page_items(ui, acts, None, has_gaps);
        });
        let filled: Vec<Id> = shown
            .iter()
            .map(|&i| &page.clips[i])
            .filter(|c| !c.is_empty())
            .map(|c| c.id)
            .collect();
        let clip_area = ui.min_rect().intersect(area);
        for &(r, i) in &tile_rects {
            if clip_area.intersects(r) {
                drops
                    .cur
                    .tiles
                    .push((r.intersect(clip_area), bin_id, page_i, i, page.clips[i].is_empty()));
            }
        }
        // Where a drag would land: an insertion line, or the whole area outlined.
        if incoming
            && let Some(p) = pos
            && area.contains(p)
        {
            let painter = ui.painter_at(area);
            match drops.cur.at(p) {
                // Onto a gap: the gap is outlined.
                Some(BinTarget::At { index, .. }) if page.clips.get(index).is_some_and(lavmfx_core::Clip::is_empty) => {
                    if let Some((r, _)) = tile_rects.iter().find(|(_, i)| *i == index) {
                        painter.rect_stroke(*r, 3.0, egui::Stroke::new(2.0, pal.drop), egui::StrokeKind::Inside);
                    }
                }
                Some(BinTarget::At { index, .. }) if index < page.clips.len() || !tile_rects.is_empty() => {
                    let line = tile_rects
                        .iter()
                        .find(|(_, i)| *i == index)
                        .map(|(r, _)| {
                            if view.list {
                                (r.left_top(), r.right_top())
                            } else {
                                (r.left_top(), r.left_bottom())
                            }
                        })
                        .or_else(|| {
                            tile_rects.last().map(|(r, _)| {
                                if view.list {
                                    (r.left_bottom(), r.right_bottom())
                                } else {
                                    (r.right_top(), r.right_bottom())
                                }
                            })
                        });
                    if let Some((a, b)) = line {
                        let off = if view.list { vec2(0.0, -1.5) } else { vec2(-2.0, 0.0) };
                        // Before the first tile it stays inside the panel.
                        let inside = area.min + vec2(1.5, 1.5);
                        let line = [(a + off).max(inside), (b + off).max(inside)];
                        painter.line_segment(line, egui::Stroke::new(3.0, pal.drop));
                    }
                }
                _ => {
                    painter.rect_stroke(
                        area.shrink(1.0),
                        3.0,
                        egui::Stroke::new(2.0, pal.drop),
                        egui::StrokeKind::Inside,
                    );
                }
            }
        }
        // A clip picked with the arrow keys.
        let key_pick = self
            .bin_nav
            .as_mut()
            .filter(|nav| nav.bin == bin_id)
            .and_then(|nav| nav.pick.take());
        match key_pick {
            Some((id, true)) => sels.push(Sel::Range(id)),
            Some((id, false)) => sels.push(Sel::Only(id)),
            None => {}
        }
        let picked_now = !sels.is_empty() || boxed;
        for sel in sels {
            match sel {
                Sel::Only(id) => {
                    view.selected = vec![id];
                    view.anchor = Some(id);
                    view.cursor = Some(id);
                }
                Sel::Toggle(id) => {
                    if let Some(k) = view.selected.iter().position(|s| *s == id) {
                        view.selected.remove(k);
                    } else {
                        view.selected.push(id);
                    }
                    view.anchor = Some(id);
                    view.cursor = Some(id);
                }
                Sel::Range(id) => {
                    view.cursor = Some(id);
                    let at = |x: Id| filled.iter().position(|f| *f == x);
                    if let Some(b) = at(id) {
                        let a = view.anchor.and_then(at).unwrap_or(b);
                        view.selected = filled[a.min(b)..=a.max(b)].to_vec();
                    }
                }
                Sel::All => view.selected = filled.clone(),
                Sel::None => view.selected.clear(),
            }
        }
        if picked_now {
            // Copy / cut / paste keys act where clips were selected last.
            self.bin_keys = (!view.selected.is_empty()).then(|| (bin_id, view.selected.clone()));
        }
        view.reveal = key_pick.map(|(id, _)| id);
        // For the arrow keys: the bin that has the keys, as drawn.
        if self.bin_keys.as_ref().is_some_and(|(b, _)| *b == bin_id) {
            let top = tile_rects.first().map(|(r, _)| r.top());
            let per_row = if view.list {
                1
            } else {
                tile_rects.iter().take_while(|(r, _)| Some(r.top()) == top).count()
            };
            let order = tile_rects
                .iter()
                .map(|&(_, i)| page.clips.get(i).filter(|c| !c.is_empty()).map(|c| c.id))
                .collect();
            let at = view.cursor.or(view.anchor).filter(|a| view.selected.contains(a));
            self.bin_nav = Some(BinNav {
                bin: bin_id,
                order,
                per_row,
                at: at.or(view.selected.last().copied()),
                pick: None,
            });
        }
    }

    /// Arrow keys move the pick in the Media Bin that had clips selected
    /// last (Shift: selecting from the anchor), and the grid's arrow keys
    /// stay quiet meanwhile; Enter plays the picked clip and Alt+Enter
    /// previews it (the other way round when the bin's click previews).
    /// Call only when no text field has focus.
    pub(super) fn bin_key_nav(&mut self, ctx: &egui::Context) {
        let Some(nav) = self.bin_nav.as_mut() else { return };
        if !self.bin_keys.as_ref().is_some_and(|(b, _)| *b == nav.bin) {
            return;
        }
        let mut enter = None;
        let mut step = None;
        ctx.input_mut(|i| {
            i.events.retain(|e| {
                let egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } = e
                else {
                    return true;
                };
                // Ctrl+Shift+arrows switch decks, wherever you are.
                if modifiers.command && modifiers.shift {
                    return true;
                }
                // Every other arrow is the bin's: the grid's (clips, columns)
                // don't fire while working in a bin. Plain: move; Shift:
                // select from the anchor; with Ctrl / Alt: nothing.
                let plain = !modifiers.command && !modifiers.alt;
                let dir = match key {
                    egui::Key::Enter if !modifiers.command && !modifiers.shift => {
                        enter = Some(modifiers.alt);
                        return false;
                    }
                    egui::Key::ArrowLeft => Step::Left,
                    egui::Key::ArrowRight => Step::Right,
                    egui::Key::ArrowUp => Step::Up,
                    egui::Key::ArrowDown => Step::Down,
                    _ => return true,
                };
                if plain {
                    step = Some((dir, modifiers.shift));
                }
                false
            });
        });
        if let Some((s, range)) = step
            && let Some(id) = nav_step(&nav.order, nav.per_row, nav.at, s)
        {
            nav.at = Some(id);
            nav.pick = Some((id, range));
        }
        let (bin, at) = (nav.bin, nav.at);
        if let (Some(alt), Some(clip)) = (enter, at) {
            let previews = self.comp.bin(bin).is_some_and(|b| b.click_previews);
            let act = if alt != previews {
                Act::Preview(clip)
            } else {
                Act::Trigger(clip)
            };
            self.apply_bin_acts(ctx, bin, vec![act]);
        }
    }

    /// While a box selection is dragged on a bin's free space: the box, and
    /// every clip it touches selected (added to the ones selected before when
    /// Ctrl / Shift was held at the start). Whether it changed the selection.
    fn bin_marquee(
        ui: &egui::Ui,
        area: Rect,
        origin: egui::Pos2,
        view: &mut BinView,
        page: &lavmfx_core::bin::BinPage,
        tiles: &[(Rect, usize)],
    ) -> bool {
        let Some((start, base)) = &view.marquee else {
            return false;
        };
        let (pos, down) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down()));
        let Some(pos) = pos.filter(|_| down) else {
            view.marquee = None;
            return false;
        };
        let rect = Rect::from_two_pos(origin + *start, pos);
        view.selected = boxed_clips(base, page, tiles, rect);
        let accent = theme::pal(ui).accent;
        let painter = ui.painter_at(area).with_layer_id(egui::LayerId::new(
            egui::Order::Foreground,
            ui.scope_id().with("bin-marquee"),
        ));
        let shown = rect.intersect(area);
        painter.rect_filled(shown, 0.0, accent.gamma_multiply(0.12));
        painter.rect_stroke(shown, 0.0, egui::Stroke::new(1.0, accent), egui::StrokeKind::Inside);
        ui.ctx().request_repaint();
        true
    }

    /// Take the clips `ids` out of bin `bin`, leaving empty slots, so the
    /// other clips keep their places (and their control addresses).
    pub(super) fn remove_bin_clips(&mut self, bin: Id, ids: &[Id]) {
        let c = &mut self.comp;
        let Some(b) = c.bins.iter_mut().find(|b| b.id == bin) else {
            return;
        };
        let mut n = 0;
        for page in 0..b.pages.len() {
            n += b.remove_leaving_gaps(&mut c.ids, page, ids);
        }
        self.bin_keys = None;
        if self.selected_bin_clip.is_some_and(|id| ids.contains(&id)) {
            self.selected_bin_clip = None;
        }
        if n > 0 {
            self.status = format!("{n} clip(s) removed; their slots stay empty (Close All Gaps closes them up)");
        }
    }

    /// Bin `bin`'s clips `ids`, in page order.
    fn bin_clips_of(&self, bin: Id, ids: &[Id]) -> Vec<lavmfx_core::Clip> {
        let Some(b) = self.comp.bin(bin) else { return Vec::new() };
        let mut slots: Vec<_> = ids.iter().filter_map(|&id| b.find(id)).collect();
        slots.sort_unstable();
        slots.into_iter().filter_map(|s| b.clip(s).cloned()).collect()
    }

    /// Copy (or cut) Media Bin clips: they paste into the grid or a bin.
    pub(super) fn copy_bin_clips(&mut self, ctx: &egui::Context, bin: Id, ids: &[Id], cut: bool) {
        let clips = self.bin_clips_of(bin, ids);
        if !self.clipboard.copy_row(&clips) {
            self.status = "Nothing to copy: select clips in the Media Bin (Ctrl / Shift + click, or drag a box)".into();
            return;
        }
        let text = self.clipboard.paths_text();
        ctx.copy_text(if text.is_empty() { "lavmfx clips".into() } else { text });
        if cut {
            let c = &mut self.comp;
            if let Some(b) = c.bins.iter_mut().find(|b| b.id == bin) {
                for page in 0..b.pages.len() {
                    b.remove_leaving_gaps(&mut c.ids, page, ids);
                }
            }
            self.bin_keys = None;
        }
        let n = clips.len();
        self.status = format!("{} {n} clip(s)", if cut { "Cut" } else { "Copied" });
    }

    /// Paste copied clips on the page bin `bin` shows, after clip `after`
    /// when it's there, else at the end.
    pub(super) fn paste_to_bin(&mut self, bin: Id, after: Option<Id>) {
        let Some(b) = self.comp.bin(bin) else { return };
        let (page, name) = (b.page, b.name.clone());
        let at = after
            .and_then(|id| b.find(id))
            .filter(|(p, _)| *p == page)
            .map_or(usize::MAX, |(_, i)| i + 1);
        let n = self.clipboard.paste_to_bin(&mut self.comp, bin, page, at);
        if n > 0 {
            self.status = format!("Pasted {n} clip(s) into {name}");
        }
    }

    /// Copy bin clips to the grid, behind the last clip of layer `li`; the
    /// grid scrolls to them.
    fn bin_clips_to_layer(&mut self, bin: Id, ids: &[Id], li: usize) {
        let mut row = lavmfx_core::clipboard::ClipBoard::default();
        row.copy_row(&self.bin_clips_of(bin, ids));
        let written = row.paste_after_last(&mut self.comp, li);
        let Some(&first) = written.first() else { return };
        self.comp.ensure_spare_column();
        self.reveal = Some(first);
        self.status = format!(
            "{} clip(s) copied to {}, from column {}",
            written.len(),
            self.comp.layers[li].name.value,
            first.1 + 1
        );
    }

    fn apply_bin_acts(&mut self, ctx: &egui::Context, bin_id: Id, acts: Vec<Act>) {
        for a in acts {
            if let Act::Trigger(clip) | Act::Preview(clip) = a {
                if matches!(a, Act::Preview(_)) {
                    self.preview_bin_clip(bin_id, clip);
                } else {
                    self.trigger_bin(bin_id, clip);
                }
                // The Clip panel shows it.
                self.selected_bin_clip = Some(clip);
                self.selected_clip = None;
                self.selection.clear();
                continue;
            }
            match a {
                Act::NewBin => {
                    self.comp.add_bin("");
                    continue;
                }
                Act::RemoveBin(i) => {
                    if self.comp.bins.len() > 1 && i < self.comp.bins.len() {
                        self.comp.bins.remove(i);
                    }
                    continue;
                }
                Act::RenameBin(i, name) => {
                    if let Some(b) = self.comp.bins.get_mut(i)
                        && !name.trim().is_empty()
                    {
                        b.name = name.trim().to_string();
                    }
                    continue;
                }
                Act::ShowBin(_) => continue,
                Act::Step(_) | Act::Random => {
                    let played = match a {
                        Act::Step(step) => self.bin_step(bin_id, step),
                        _ => self.bin_random(bin_id),
                    };
                    if played.is_some() {
                        self.selected_bin_clip = played;
                        self.selected_clip = None;
                        self.selection.clear();
                    }
                    continue;
                }
                Act::Clear => {
                    self.bin_clear(bin_id);
                    continue;
                }
                Act::MakeStack(id) => {
                    let c = &mut self.comp;
                    if let Some(b) = c.bins.iter_mut().find(|b| b.id == bin_id)
                        && let Some(slot) = b.find(id)
                        && let Some(clip) = b.clip_mut(slot)
                        && let Some(file) = super::clipboard::stackable(clip)
                    {
                        clip.load_stack(&mut c.ids, vec![file]);
                        // The Clip panel shows it, with Add files….
                        self.selected_bin_clip = Some(clip.id);
                        self.selected_clip = None;
                        self.selection.clear();
                    }
                    continue;
                }
                Act::Copy(ids) => {
                    self.copy_bin_clips(ctx, bin_id, &ids, false);
                    continue;
                }
                Act::Paste(after) => {
                    self.paste_to_bin(bin_id, after);
                    continue;
                }
                Act::ToLayer(ids, li) => {
                    self.bin_clips_to_layer(bin_id, &ids, li);
                    continue;
                }
                Act::ResetDuration(ids) => {
                    self.reset_durations(|c| ids.contains(&c.id));
                    continue;
                }
                Act::Reveal(ids) => {
                    self.reveal_bin_files(bin_id, &ids);
                    continue;
                }
                Act::Remove(_) | Act::Duplicate(_) | Act::ToPage(..) => {
                    let c = &mut self.comp;
                    let Some(b) = c.bins.iter_mut().find(|b| b.id == bin_id) else {
                        return;
                    };
                    let page = b.page;
                    self.status = match a {
                        Act::Remove(ids) => {
                            let n = b.remove_leaving_gaps(&mut c.ids, page, &ids);
                            format!("{n} clip(s) removed; their slots stay empty (Close All Gaps closes them up)")
                        }
                        Act::Duplicate(ids) => {
                            let n = b.duplicate(&mut c.ids, page, &ids).len();
                            format!("{n} clip(s) duplicated")
                        }
                        Act::ToPage(ids, to) => {
                            let mut n = 0;
                            for id in ids {
                                if let Some(slot) = b.find(id)
                                    && let Some(clip) = b.take_leaving_gap(&mut c.ids, slot)
                                {
                                    b.insert(to, usize::MAX, clip);
                                    n += 1;
                                }
                            }
                            let name = b.pages.get(to).map(|p| p.name.clone()).unwrap_or_default();
                            format!("{n} clip(s) moved to {name}")
                        }
                        _ => unreachable!(),
                    };
                    continue;
                }
                Act::FollowFolder(page) => {
                    self.pick_bin_folder(bin_id, page);
                    continue;
                }
                Act::StopFolder(page) => {
                    self.set_bin_folder(bin_id, page, None);
                    continue;
                }
                _ => {}
            }
            let selected_layer = self.bin_selected_layer();
            let Some(b) = self.comp.bin_mut(bin_id) else { return };
            let page = b.page;
            match a {
                Act::CloseGap(i) => {
                    b.close_gap(page, i);
                }
                Act::CloseAllGaps => {
                    b.close_all_gaps(page);
                }
                Act::SetPage(i) => b.set_page(i),
                Act::AddPage => {
                    let i = self.comp.add_bin_page(bin_id, "");
                    if let (Some(i), Some(b)) = (i, self.comp.bin_mut(bin_id)) {
                        b.set_page(i);
                    }
                }
                Act::RemovePage(i) => {
                    b.remove_page(i);
                }
                Act::RenamePage(i, name) => {
                    b.rename_page(i, &name);
                }
                Act::MovePage(from, to) => {
                    b.move_page(from, to);
                }
                Act::Layer(l, fixed) => {
                    b.use_layer(l, fixed);
                    // As a click on the layer in the grid: the Clip panel shows its clip.
                    if let Some(li) = self.comp.layers.iter().position(|x| x.id == l) {
                        self.pick_layer(li);
                    }
                }
                Act::Voice(v) => b.set_voice(v, selected_layer),
                Act::ToggleTarget(l) => b.toggle_target(l),
                Act::Quantise(o) => {
                    b.set_quantise(o);
                }
                Act::AutoEject(on) => b.auto_eject = on,
                Act::AutoPilot(a) => {
                    let selected = self.bin_selected_layer();
                    self.comp.set_bin_autopilot(bin_id, selected, a);
                }
                Act::Preload(on) => b.preload = on,
                Act::ClickPreviews(on) => b.click_previews = on,
                Act::Sort(key, desc) => {
                    b.sort_page(page, key, desc);
                }
                _ => {}
            }
        }
    }

    /// Show the files of bin clips in the file manager: one window per
    /// folder, at most a few.
    fn reveal_bin_files(&mut self, bin_id: Id, ids: &[Id]) {
        let Some(b) = self.comp.bin(bin_id) else { return };
        let mut dirs = Vec::new();
        let mut files = Vec::new();
        for id in ids {
            if let Some(path) = b.find(*id).and_then(|s| b.clip(s)).and_then(|c| c.video_path()) {
                let path = PathBuf::from(path);
                let dir = path.parent().map(|d| d.to_path_buf());
                if !dirs.contains(&dir) {
                    dirs.push(dir);
                    files.push(path);
                }
            }
        }
        const MAX_WINDOWS: usize = 4;
        if files.is_empty() {
            self.status = "No file to show: the clip(s) aren't files".into();
        }
        if files.len() > MAX_WINDOWS {
            self.status = format!(
                "The clips are in {} folders: showing the first {MAX_WINDOWS}",
                files.len()
            );
        }
        for f in files.iter().take(MAX_WINDOWS) {
            super::help::reveal_file(f);
        }
    }

    /// Grid clips dropped on a bin: copies go to the page at the drop.
    pub(super) fn grid_clips_to_bin(&mut self, slots: &[(usize, usize)], t: BinTarget) {
        let (bin, page, mut index) = match t {
            BinTarget::At { bin, page, index } => (bin, page, index),
            BinTarget::Page { bin, page } => (bin, page, usize::MAX),
        };
        let mut added = 0;
        for &(l, c) in slots {
            let Some(clip) = self.comp.layers.get(l).and_then(|x| x.clips.get(c)).cloned() else {
                continue;
            };
            if let Some((_, at)) = self.comp.insert_bin_copy(bin, page, index, &clip) {
                index = at + 1;
                added += 1;
            }
        }
        if let Some(b) = self.comp.bin_mut(bin) {
            b.set_page(page);
            self.status = format!("{added} clip(s) copied to {}", b.name);
        }
    }

    /// Files dropped on a bin: added to the page at the drop.
    pub(super) fn files_to_bin(&mut self, files: &[PathBuf], t: BinTarget) {
        let (bin, page, mut index) = match t {
            BinTarget::At { bin, page, index } => (bin, page, index),
            BinTarget::Page { bin, page } => (bin, page, usize::MAX),
        };
        // A folder becomes a page of its own that follows it.
        let (dirs, files): (Vec<&PathBuf>, Vec<&PathBuf>) = files.iter().partition(|f| f.is_dir());
        let mut shown = page;
        for d in &dirs {
            let dir = d.to_string_lossy().into_owned();
            let name = lavmfx_core::bin::folder_page_name(&dir);
            if let Some(i) = self.comp.add_bin_page(bin, &name)
                && let Some(pid) = self.comp.bin(bin).map(|b| b.pages[i].id)
            {
                self.set_bin_folder(bin, pid, Some(dir));
                shown = i;
            }
        }
        if files.is_empty() {
            if let Some(b) = self.comp.bin_mut(bin) {
                b.set_page(shown);
            }
            return;
        }
        let mut added = 0;
        for f in &files {
            if let Some(id) = self.add_file_to_bin(bin, page, f)
                && let Some(b) = self.comp.bin_mut(bin)
                && let Some((p, i)) = b.find(id)
            {
                let to = index.min(b.pages[p].clips.len() - 1);
                b.move_clip((p, i), (page, to));
                // Onto a gap it traded places with it: the gap left at the end goes.
                if b.clip((p, i)).is_some_and(lavmfx_core::Clip::is_empty) {
                    b.close_gap(p, i);
                }
                index = to + 1;
                added += 1;
            }
        }
        if let Some(b) = self.comp.bin_mut(bin) {
            b.set_page(page);
            if added < files.len() && added > 0 {
                self.status = format!("{added} of {} files added to {}", files.len(), b.name);
            }
        }
    }

    /// A source (or rendered file) dragged from its list and released over a
    /// bin: a new clip on the page at the drop.
    pub(super) fn source_drop_on_bin(&mut self, ctx: &egui::Context) {
        if !egui::DragAndDrop::has_payload_of_type::<SourceDrop>(ctx) || !ctx.input(|i| i.pointer.any_released()) {
            return;
        }
        let Some(t) = ctx.pointer_latest_pos().and_then(|p| self.bin_drops.at(p)) else {
            return;
        };
        let Some(s) = super::effects_ui::take::<SourceDrop>(ctx) else {
            return;
        };
        if let Some(path) = s.name.strip_prefix(super::render_ui::FILE_PREFIX) {
            self.files_to_bin(&[PathBuf::from(path)], t);
            return;
        }
        let (bin, page, index) = match t {
            BinTarget::At { bin, page, index } => (bin, page, index),
            BinTarget::Page { bin, page } => (bin, page, usize::MAX),
        };
        let added = self.comp.insert_bin_source(bin, page, index, &s.name);
        if let Some((p, i)) = added
            && let Some(b) = self.comp.bin_mut(bin)
        {
            b.set_page(page);
            self.status = format!("{} added to {}", b.pages[p].clips[i].name.value, b.name);
        }
    }

    /// The Clip panel (dock tab), and effects dropped on it. A bin clip
    /// picked in a Media Bin is shown there: for the panel's draw it sits in
    /// a slot added at the end of the layer it plays on (else layer 1), so
    /// the panel and its effect drop work as for a grid clip; then it goes
    /// back into its bin. Edits reach its playing copy at once.
    pub(super) fn clip_tab(&mut self, ui: &mut egui::Ui, rect: Rect) {
        if self.selected_clip.is_some() {
            self.selected_bin_clip = None;
        }
        let found = self
            .selected_bin_clip
            .and_then(|id| Some((id, self.comp.find_bin_clip(id)?)));
        let Some((id, (b, (p, i)))) = found.filter(|_| !self.comp.layers.is_empty()) else {
            self.selected_bin_clip = None;
            self.clip_panel(ui);
            if let Some(t) = self.panel_fx_target(dock::Tab::Clip) {
                super::effects_ui::panel_drop(ui, &mut self.comp, t, rect);
            }
            return;
        };
        let label = format!("{} · {}", self.comp.bins[b].name, self.comp.bins[b].pages[p].name);
        let on = self.bin_clip_layer(id);
        let li = on.unwrap_or(0);
        let clip = self.comp.bins[b].pages[p].clips.remove(i);
        let before = clip.clone();
        let ci = self.comp.layers[li].clips.len();
        self.comp.layers[li].clips.push(clip);
        let selected_layer = self.selected_layer;
        self.selected_clip = Some((li, ci));
        self.clip_panel_bin = Some((label, false));
        self.clip_panel(ui);
        if let Some(t) = self.panel_fx_target(dock::Tab::Clip) {
            super::effects_ui::panel_drop(ui, &mut self.comp, t, rect);
        }
        let trigger = self.clip_panel_bin.take().is_some_and(|(_, t)| t);
        self.selected_clip = None;
        // A click in the panel selects the layer the clip plays on, as for a
        // grid clip. One that isn't playing has no layer: nothing changes.
        if on.is_none() {
            self.selected_layer = selected_layer;
        }
        let clip = match self.comp.layers[li].clips.get(ci).map(|c| c.id) {
            Some(cid) if cid == id => self.comp.layers[li].clips.remove(ci),
            // The panel replaced the clip (a new id): keep what it made.
            _ => self.comp.layers[li].clips.pop().unwrap_or(before.clone()),
        };
        let changed = clip != before;
        let new_id = clip.id;
        self.comp.bins[b].pages[p].clips.insert(i, clip);
        self.selected_bin_clip = Some(new_id);
        // The layer plays a copy: give it the edits.
        if changed && let Some(k) = self.comp.timeline.staged_index(new_id) {
            let mut copy = self.comp.bins[b].pages[p].clips[i].clone();
            copy.selected = None;
            copy.connected = None;
            self.comp.timeline.staged[k] = copy;
        }
        if trigger {
            let bin = self.comp.bins[b].id;
            self.trigger_bin(bin, new_id);
        }
    }

    /// A dragged bin clip released this frame: where it lands.
    pub(super) fn bin_drag_release(&mut self, ctx: &egui::Context) {
        if !egui::DragAndDrop::has_payload_of_type::<BinClipDrag>(ctx) {
            return;
        }
        let (pos, released, copy) = ctx.input(|i| {
            (
                i.pointer.latest_pos(),
                i.pointer.any_released(),
                i.modifiers.alt || i.modifiers.command,
            )
        });
        let Some(p) = pos else { return };
        if !released {
            self.bin_drag_label(ctx, p, copy);
            return;
        }
        let Some(d) = super::effects_ui::take::<BinClipDrag>(ctx).map(|d| *d) else {
            return;
        };
        let Some((b, slot)) = self.comp.find_bin_clip(d.clip) else {
            return;
        };
        // On a timeline track (or its new-track row): it goes on the show
        // there, the other selected clips after it in their order on the page.
        if let Some((track, t)) = self.tl_view.drop_at(p, ctx.cumulative_frame_nr()) {
            let ids: Vec<Id> = self
                .bin_clips_of(d.bin, &self.dragged_bin_clips(d.clip))
                .iter()
                .map(|c| c.id)
                .collect();
            self.timeline_add_bin_clips(track, t, &ids);
            return;
        }
        // On a layer header: plays there.
        if let Some(&(_, li)) = self.header_rects.iter().find(|(r, _)| r.contains(p)) {
            self.trigger_bin_on(d.bin, d.clip, li);
            return;
        }
        // On a grid slot: a copy goes there, and the other selected clips
        // follow to its right.
        if let Some((l, c)) = self.slot_at(p) {
            let many = self.dragged_bin_clips(d.clip);
            if many.len() > 1 {
                let mut row = lavmfx_core::clipboard::ClipBoard::default();
                row.copy_row(&self.bin_clips_of(d.bin, &many));
                let n = row.paste(&mut self.comp, (l, c), &[]).len();
                self.comp.ensure_spare_column();
                self.status = format!("{n} clips copied to layer {}, from column {}", l + 1, c + 1);
                return;
            }
            let clip = self.comp.bins[b].pages[slot.0].clips[slot.1].duplicate(&mut self.comp.ids);
            let name = clip.name.value.clone();
            self.comp.layers[l].clips[c] = clip;
            self.comp.ensure_spare_column();
            self.status = format!("{name} copied to layer {}, column {}", l + 1, c + 1);
            return;
        }
        let Some(t) = self.bin_drops.at(p) else { return };
        let (to_bin, page, index) = match t {
            BinTarget::At { bin, page, index } => (bin, page, index),
            BinTarget::Page { bin, page } => (bin, page, usize::MAX),
        };
        if copy || to_bin != d.bin {
            let clip = self.comp.bins[b].pages[slot.0].clips[slot.1].clone();
            if copy {
                self.comp.insert_bin_copy(to_bin, page, index, &clip);
            } else if let Some(moved) = self.comp.bins[b].take_leaving_gap(&mut self.comp.ids, slot)
                && let Some(target) = self.comp.bin_mut(to_bin)
            {
                // Off its page: a gap stays, so the other clips keep their slots.
                target.insert(page, index, moved);
            }
            return;
        }
        let onto_gap = self.comp.bins[b]
            .clip((page, index))
            .is_some_and(lavmfx_core::Clip::is_empty);
        if page != slot.0 || onto_gap {
            if onto_gap {
                // move_clip trades the clip and the gap.
                self.comp.bins[b].move_clip(slot, (page, index));
            } else if let Some(moved) = self.comp.bins[b].take_leaving_gap(&mut self.comp.ids, slot) {
                self.comp.bins[b].insert(page, index, moved);
            }
            return;
        }
        // Within the bin: on the same page the index counts without the clip itself.
        let to = if page == slot.0 && index > slot.1 && index != usize::MAX {
            index - 1
        } else {
            index
        };
        let len = self.comp.bins[b].pages.get(page).map_or(0, |p| p.clips.len());
        let to = if page == slot.0 { to.min(len - 1) } else { to.min(len) };
        self.comp.bins[b].move_clip(slot, (page, to));
    }

    /// The clips a drag of bin clip `id` takes to the grid: the selection
    /// when it's in it.
    fn dragged_bin_clips(&self, id: Id) -> Vec<Id> {
        self.bin_views
            .values()
            .find(|v| v.selected.contains(&id))
            .map_or_else(|| vec![id], |v| v.selected.clone())
    }

    /// The label next to the pointer while a bin clip is dragged.
    fn bin_drag_label(&self, ctx: &egui::Context, p: egui::Pos2, copy: bool) {
        let on_timeline = self.tl_view.drop_at(p, ctx.cumulative_frame_nr());
        let many = egui::DragAndDrop::payload::<BinClipDrag>(ctx).map_or(1, |d| self.dragged_bin_clips(d.clip).len());
        let what = if many > 1 {
            format!("Add {many} clips")
        } else {
            "Add".into()
        };
        let text = if let Some((track, _)) = on_timeline {
            if track < self.comp.timeline.tracks.len() {
                format!("{what} to timeline track {}", track + 1)
            } else {
                format!("{what} to a new timeline track")
            }
        } else if let Some(&(_, li)) = self.header_rects.iter().find(|(r, _)| r.contains(p)) {
            format!("Play on layer {}", li + 1)
        } else if let Some((l, c)) = self.slot_at(p) {
            match many {
                n if n > 1 => format!("Copy {n} clips to layer {}, from column {}", l + 1, c + 1),
                _ => format!("Copy to layer {}, column {}", l + 1, c + 1),
            }
        } else if let Some(t) = self.bin_drops.at(p) {
            if let Some(r) = self.bin_drops.rect_of(t)
                && matches!(t, BinTarget::Page { .. })
            {
                let painter = ctx.layer_painter(egui::LayerId::new(
                    egui::Order::Foreground,
                    egui::Id::unique("bin-drag"),
                ));
                painter.rect_stroke(
                    r,
                    3.0,
                    egui::Stroke::new(2.0, theme::cur().drop),
                    egui::StrokeKind::Inside,
                );
            }
            (if copy { "Copy here" } else { "Move here" }).to_string()
        } else {
            return;
        };
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            egui::Id::unique("bin-drag-label"),
        ));
        let galley = painter.layout_no_wrap(text, egui::FontId::proportional(13.0), theme::cur().overlay_text);
        let at = p + vec2(14.0, 14.0);
        painter.rect_filled(
            Rect::from_min_size(at, galley.size()).expand(5.0),
            4.0,
            theme::cur().overlay,
        );
        painter.galley(at, galley, theme::cur().overlay_text);
    }
}

/// Something a bin takes is being dragged inside the app: a bin clip, or a
/// source from the Sources browser. (Grid clips have their own drag.)
fn clip_or_source_dragged(ctx: &egui::Context) -> bool {
    egui::DragAndDrop::has_payload_of_type::<BinClipDrag>(ctx)
        || egui::DragAndDrop::has_payload_of_type::<SourceDrop>(ctx)
}

/// Per-panel views by tab index.
pub type BinViews = HashMap<usize, BinView>;

#[cfg(test)]
mod tests {
    use super::*;
    use lavmfx_core::model::{FrameRate, VideoFileInfo};
    use lavmfx_core::{Clip, Composition};

    fn file_clip(c: &mut Composition, name: &str) -> Clip {
        let mut clip = Clip::empty(&mut c.ids);
        let info = VideoFileInfo {
            path: format!("/m/{name}.mov"),
            exists: true,
            duration: String::new(),
            duration_ms: 1000.0,
            framerate: FrameRate { num: 30, denom: 1 },
            width: 1,
            height: 1,
        };
        clip.load_video(&mut c.ids, name, info);
        clip
    }

    #[test]
    fn arrows_move_over_gaps_and_stop_at_the_edges() {
        // Two rows of three: 1 2 _ / 4 _ 6, then 7.
        let order = [Some(1), Some(2), None, Some(4), None, Some(6), Some(7)];
        let go = |at, s| nav_step(&order, 3, at, s);
        assert_eq!(go(None, Step::Down), Some(1), "nothing picked: the first clip");
        assert_eq!(
            go(Some(99), Step::Right),
            Some(1),
            "a clip gone from the page: the first"
        );
        assert_eq!(go(Some(1), Step::Right), Some(2));
        assert_eq!(go(Some(2), Step::Right), Some(4), "over the gap, onto the next row");
        assert_eq!(go(Some(4), Step::Left), Some(2));
        assert_eq!(go(Some(1), Step::Left), Some(1), "the start stops it");
        assert_eq!(go(Some(7), Step::Right), Some(7), "the end stops it");
        assert_eq!(go(Some(1), Step::Down), Some(4));
        assert_eq!(go(Some(4), Step::Down), Some(7));
        assert_eq!(go(Some(2), Step::Down), Some(2), "a gap below and nothing under it");
        assert_eq!(go(Some(6), Step::Up), Some(6), "a gap above and nothing over it");
        assert_eq!(go(Some(7), Step::Up), Some(4));
        // A list: one per row.
        assert_eq!(nav_step(&order, 1, Some(2), Step::Down), Some(4));
    }

    #[test]
    fn a_box_selects_the_clips_it_touches_but_not_gaps() {
        let mut c = Composition::new("Test", 1, 1);
        let mut page = lavmfx_core::bin::BinPage::new(&mut c.ids, "Page 1");
        page.clips = vec![
            file_clip(&mut c, "a"),
            Clip::empty(&mut c.ids),
            file_clip(&mut c, "c"),
            file_clip(&mut c, "d"),
        ];
        let ids: Vec<Id> = page.clips.iter().map(|c| c.id).collect();
        // Four 10×10 tiles in a row.
        let tiles: Vec<(Rect, usize)> = (0..4)
            .map(|i| (Rect::from_min_size(pos2(i as f32 * 10.0, 0.0), vec2(10.0, 10.0)), i))
            .collect();
        let rect = Rect::from_two_pos(pos2(5.0, 5.0), pos2(25.0, 6.0));
        assert_eq!(
            boxed_clips(&[], &page, &tiles, rect),
            vec![ids[0], ids[2]],
            "the gap is left out"
        );
        // Ctrl / Shift: added to what was selected, without doubles.
        assert_eq!(
            boxed_clips(&[ids[3], ids[0]], &page, &tiles, rect),
            vec![ids[3], ids[0], ids[2]]
        );
        let none = Rect::from_two_pos(pos2(0.0, 20.0), pos2(40.0, 30.0));
        assert!(boxed_clips(&[], &page, &tiles, none).is_empty());
    }
}

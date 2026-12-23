//! Docking shell: panels are tabs in an `egui_dock` tree that the user can
//! drag, split, close and undock. Layouts are saved as JSON in the config
//! directory (`layouts/<name>.json`; the current one in `layout.json`).

use std::path::PathBuf;

use eframe::egui::{self, Id, Ui, WidgetText};
use egui_dock::{DockState, NodeIndex, TabViewer};
use serde::{Deserialize, Serialize};

use super::LavmfxApp;

/// A dockable panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Tab {
    /// Layers & clips: the clip grid with deck tabs.
    Clips,
    /// Retired: the composition is a choice of the preview monitors now.
    /// Kept so layouts saved with it still load; [`fold_monitor`] turns it
    /// into a preview monitor showing the composition. Built-in layouts use
    /// it to mark where that monitor goes.
    Monitor,
    /// Preview monitor: a clip played on its own (thumbnail click).
    Preview,
    Composition,
    Layer,
    /// Selected layer group.
    Group,
    Clip,
    /// Effects browser (effects + presets to drag).
    Effects,
    /// Audio input spectrum + input choice (External FFT source).
    ExternalFft,
    /// Sources browser (generators to drag onto slots).
    Sources,
    /// Advanced output screens / slices / masks (Slices tab).
    Slices,
    /// SMPTE 1 / 2 timecode inputs (View › SMPTE).
    Smpte,
    /// Render queue (Clip › Render to File).
    Render,
    /// Parameter cues (stored looks).
    Cues,
    /// Show timeline (tracks against show time).
    Timeline,
    /// Signal bus: values and formulas parameters can follow.
    Signals,
    /// The signal selected in the Signals list, with all its settings.
    SignalEditor,
    /// Incoming OSC / MIDI / DMX, every mapping, every control address.
    ControlMonitor,
    /// Signals and parameters sent out as OSC / MIDI / DMX.
    Senders,
    /// Other apps' OSC addresses, to make controls for.
    OscQuery,
    /// Two-channel mixers between layers / groups.
    Mixer,
    /// The beat clock: tempo, tap, bar / beat, where the beat comes from.
    Clock,
    /// Media Bin n of the composition (by index: layouts are kept apart from
    /// compositions). Not in [`Tab::ALL`]: View › Panels lists the bins.
    Bin(u8),
    /// A control panel view (0: the Control Panel, then Control Panel 2…).
    Surface(u8),
    /// Another preview monitor (n = 0 is "Preview Monitor 2"); each shows
    /// what its picker says ([`PreviewSource`]). Not in [`Tab::ALL`].
    PreviewMore(u8),
    /// Another Layer panel (n = 0 is "Layer Panel 2"), showing the layer
    /// its picker pins (or the selected one). Not in [`Tab::ALL`].
    LayerMore(u8),
    /// Another Group panel, like [`Tab::LayerMore`].
    GroupMore(u8),
}

/// Extra preview monitors at most (besides the Preview Monitor).
pub const MORE_PREVIEWS: u8 = 7;
/// Layer / Group panels there can be: the first one and the numbered ones.
pub const PANELS: usize = 1 + MORE_PREVIEWS as usize;

/// What a preview monitor shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PreviewSource {
    /// The clip whose thumbnail was clicked, played on its own.
    #[default]
    Clip,
    /// The whole composition, as the outputs get it.
    Composition,
    /// Layer n (0-based) as it plays, after its effects.
    Layer(usize),
    /// Group n (0-based) after its effects.
    Group(usize),
    /// Whichever layer is selected (as in the clip grid, the layer a Media
    /// Bin plays on), as it plays.
    SelectedLayer,
}

impl Tab {
    /// Which Layer panel this is (0 = the Layer panel).
    pub fn layer_index(self) -> Option<usize> {
        match self {
            Tab::Layer => Some(0),
            Tab::LayerMore(n) if n < MORE_PREVIEWS => Some(usize::from(n) + 1),
            _ => None,
        }
    }

    /// Which Group panel this is (0 = the Group panel).
    pub fn group_index(self) -> Option<usize> {
        match self {
            Tab::Group => Some(0),
            Tab::GroupMore(n) if n < MORE_PREVIEWS => Some(usize::from(n) + 1),
            _ => None,
        }
    }

    /// Which preview monitor this is (0 = the Preview Monitor).
    pub fn preview_index(self) -> Option<usize> {
        match self {
            Tab::Preview => Some(0),
            Tab::PreviewMore(n) if n < MORE_PREVIEWS => Some(usize::from(n) + 1),
            _ => None,
        }
    }
}

impl Tab {
    pub const ALL: [Tab; 21] = [
        Tab::Clips,
        Tab::Preview,
        Tab::Composition,
        Tab::Layer,
        Tab::Group,
        Tab::Clip,
        Tab::Effects,
        Tab::Sources,
        Tab::Slices,
        Tab::ExternalFft,
        Tab::Smpte,
        Tab::Render,
        Tab::Cues,
        Tab::Timeline,
        Tab::Signals,
        Tab::SignalEditor,
        Tab::ControlMonitor,
        Tab::Senders,
        Tab::OscQuery,
        Tab::Mixer,
        Tab::Clock,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Tab::Clips => "Layers & Clips",
            Tab::Monitor => "Composition Monitor",
            Tab::Preview => "Preview Monitor",
            Tab::Composition => "Composition",
            Tab::Layer => "Layer",
            Tab::Group => "Group",
            Tab::Effects => "Effects",
            Tab::ExternalFft => "External FFT",
            Tab::Sources => "Sources",
            Tab::Slices => "Slices",
            Tab::Smpte => "SMPTE",
            Tab::Render => "Render Queue",
            Tab::Cues => "Parameter Cues",
            Tab::Timeline => "Timeline",
            Tab::Signals => "Signals",
            Tab::ControlMonitor => "Control Monitor",
            Tab::Senders => "Senders",
            Tab::OscQuery => "OSC Query",
            Tab::Mixer => "Mixer",
            Tab::Clock => "Clock",
            Tab::SignalEditor => "Signal Editor",
            Tab::Bin(_) => "Media Bin",
            Tab::Surface(n) => match n {
                0 => "Control Panel",
                1 => "Control Panel 2",
                2 => "Control Panel 3",
                3 => "Control Panel 4",
                4 => "Control Panel 5",
                5 => "Control Panel 6",
                6 => "Control Panel 7",
                _ => "Control Panel 8",
            },
            Tab::PreviewMore(n) => match n {
                0 => "Preview Monitor 2",
                1 => "Preview Monitor 3",
                2 => "Preview Monitor 4",
                3 => "Preview Monitor 5",
                4 => "Preview Monitor 6",
                5 => "Preview Monitor 7",
                _ => "Preview Monitor 8",
            },
            Tab::LayerMore(n) => match n {
                0 => "Layer Panel 2",
                1 => "Layer Panel 3",
                2 => "Layer Panel 4",
                3 => "Layer Panel 5",
                4 => "Layer Panel 6",
                5 => "Layer Panel 7",
                _ => "Layer Panel 8",
            },
            Tab::GroupMore(n) => match n {
                0 => "Group Panel 2",
                1 => "Group Panel 3",
                2 => "Group Panel 4",
                3 => "Group Panel 5",
                4 => "Group Panel 6",
                5 => "Group Panel 7",
                _ => "Group Panel 8",
            },
            Tab::Clip => "Clip",
        }
    }
}

/// View-menu toggles, saved with the layout.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewOptions {
    /// Mini transport (< || >) in each layer header.
    pub layer_transport: bool,
    /// Transition time + mode column right of each layer header.
    pub layer_transition: bool,
    /// Crossfader in the composition row above the grid.
    pub crossfader: bool,
    /// A / V toggles right of each layer header.
    #[serde(default = "yes")]
    pub audio_controls: bool,
    /// Dashboard sections of the Composition, Group, Layer and Clip panels.
    #[serde(default = "yes")]
    pub dashboards: bool,
    /// Toolbar row under the menu (BPM, tap, FFT gain).
    #[serde(default = "yes")]
    pub toolbar: bool,
    /// What each preview monitor shows (0: the Preview Monitor, then
    /// Preview Monitor 2…).
    pub preview_sources: [PreviewSource; 1 + MORE_PREVIEWS as usize],
    /// Layouts saved before pins were kept with the composition: the layer
    /// each Layer panel showed, by position. Read once into the composition's
    /// pins (by id), then cleared.
    pub layer_pins: [Option<usize>; PANELS],
    /// The same for the Group panels.
    pub group_pins: [Option<usize>; PANELS],
}

fn yes() -> bool {
    true
}

impl Default for ViewOptions {
    fn default() -> Self {
        Self {
            layer_transport: true,
            layer_transition: true,
            crossfader: true,
            audio_controls: true,
            dashboards: true,
            toolbar: true,
            preview_sources: Default::default(),
            layer_pins: Default::default(),
            group_pins: Default::default(),
        }
    }
}

impl ViewOptions {
    /// Take `o`'s on / off switches; what each preview monitor shows and
    /// the old pins stay.
    pub fn set_switches(&mut self, o: &ViewOptions) {
        *self = ViewOptions {
            preview_sources: self.preview_sources,
            layer_pins: self.layer_pins,
            group_pins: self.group_pins,
            ..*o
        };
    }
}

/// What a layout file holds.
#[derive(Serialize, Deserialize)]
pub struct LayoutFile {
    pub dock: DockState<Tab>,
    #[serde(default)]
    pub view: ViewOptions,
    /// Colours to switch to with the layout (Save Layout As › Keep my
    /// colours with it); none = the colours stay.
    #[serde(default)]
    pub look: Option<super::theme::Appearance>,
}

/// Built-in layouts. The first three each come with a way of working:
/// Clip Launcher (the clip grid first, the app's own default), Modular (the
/// Media Bin, signals and the Clock panel first, no toolbar) and Hybrid
/// (both). The others only move panels.
pub const PRESETS: &[&str] = &[
    "Clip Launcher",
    "Modular",
    "Hybrid",
    "Big Monitor",
    "Panels On Top",
    "Panels Left & Right",
    "Monitor Top Left",
];

/// `tabs` side by side in equal columns (debug screenshots).
pub fn columns(tabs: &[Tab]) -> DockState<Tab> {
    let mut dock = DockState::new(tabs[..1].to_vec());
    let mut node = egui_dock::NodeIndex::root();
    for (i, t) in tabs.iter().enumerate().skip(1) {
        let share = 1.0 / (tabs.len() - i + 1) as f32;
        [_, node] = dock.main_surface_mut().split_right(node, share, vec![*t]);
    }
    dock
}

/// View switches and theme a built-in layout comes with (None: unchanged).
pub fn preset_extras(name: &str) -> (Option<ViewOptions>, Option<&'static str>) {
    let all_on = ViewOptions::default();
    match name {
        "Clip Launcher" => (Some(all_on), Some("Dark")),
        // The Clock panel stands in for the toolbar; mixers for the crossfader.
        "Modular" => (
            Some(ViewOptions {
                toolbar: false,
                crossfader: false,
                layer_transition: false,
                ..all_on
            }),
            Some("LightMustard"),
        ),
        "Hybrid" => (
            Some(ViewOptions {
                crossfader: false,
                audio_controls: false,
                // Preview Monitor 2 shows layer 2.
                preview_sources: {
                    let mut p = all_on.preview_sources;
                    p[1] = PreviewSource::Layer(1);
                    p
                },
                ..all_on
            }),
            Some("DarkFocus"),
        ),
        _ => (None, None),
    }
}

/// A built-in layout (unknown names give "Clip Launcher").
pub fn preset(name: &str) -> DockState<Tab> {
    preset_and_monitor(name).0
}

/// A built-in layout, and the preview monitor that shows the composition in
/// it (where its Composition Monitor was).
pub fn preset_and_monitor(name: &str) -> (DockState<Tab>, Option<usize>) {
    let mut d = preset_base(name);
    add_preview(&mut d);
    add_group_tab(&mut d);
    add_effects_tab(&mut d);
    add_sources_tab(&mut d);
    add_slices_tab(&mut d);
    add_external_fft_tab(&mut d);
    let comp = fold_monitor(&mut d);
    (d, comp)
}

/// Turn the retired Composition Monitor tab into the first preview monitor
/// that isn't open, in its place, and say which one (its source is then
/// set to [`PreviewSource::Composition`]). With every monitor open it's
/// closed. Run after [`add_preview`], which puts the clip preview below it.
pub fn fold_monitor(dock: &mut DockState<Tab>) -> Option<usize> {
    let mut picked = None;
    while let Some(at) = dock.find_tab(&Tab::Monitor) {
        let free = (0..=MORE_PREVIEWS).map(preview_tab).find(|t| !is_open(dock, *t));
        match free {
            Some(t) => {
                if let Some((_, tab)) = dock.iter_all_tabs_mut().find(|(p, _)| *p == at) {
                    *tab = t;
                }
                picked = picked.or(t.preview_index());
            }
            None => {
                dock.remove_tab(at);
            }
        }
    }
    picked
}

/// Tab of preview monitor `m` (0: the Preview Monitor).
pub fn preview_tab(m: u8) -> Tab {
    match m {
        0 => Tab::Preview,
        n => Tab::PreviewMore(n - 1),
    }
}

/// Add the Sources browser next to the Effects browser if missing.
pub fn add_sources_tab(dock: &mut DockState<Tab>) {
    if is_open(dock, Tab::Sources) {
        return;
    }
    match dock.find_tab(&Tab::Effects) {
        Some(p) => {
            let active = dock[p.surface][p.node].tabs().and_then(|t| t.first().copied());
            dock[p.surface][p.node].append_tab(Tab::Sources);
            if let Some(a) = active {
                focus_tab(dock, a);
            }
        }
        None if dock.main_surface().is_empty() => *dock = DockState::new(vec![Tab::Sources]),
        None => dock.push_to_first_leaf(Tab::Sources),
    }
}

/// Add the Slices tab next to the Effects browser if missing.
pub fn add_slices_tab(dock: &mut DockState<Tab>) {
    if is_open(dock, Tab::Slices) {
        return;
    }
    match dock.find_tab(&Tab::Effects) {
        Some(p) => {
            let active = dock[p.surface][p.node].tabs().and_then(|t| t.first().copied());
            dock[p.surface][p.node].append_tab(Tab::Slices);
            if let Some(a) = active {
                focus_tab(dock, a);
            }
        }
        None if dock.main_surface().is_empty() => *dock = DockState::new(vec![Tab::Slices]),
        None => dock.push_to_first_leaf(Tab::Slices),
    }
}

/// Add the External FFT panel next to the Effects browser if missing.
pub fn add_external_fft_tab(dock: &mut DockState<Tab>) {
    if is_open(dock, Tab::ExternalFft) {
        return;
    }
    match dock.find_tab(&Tab::Effects) {
        Some(p) => {
            let active = dock[p.surface][p.node].tabs().and_then(|t| t.first().copied());
            dock[p.surface][p.node].append_tab(Tab::ExternalFft);
            if let Some(a) = active {
                focus_tab(dock, a);
            }
        }
        None if dock.main_surface().is_empty() => *dock = DockState::new(vec![Tab::ExternalFft]),
        None => dock.push_to_first_leaf(Tab::ExternalFft),
    }
}

/// The Render Queue next to the Effects browser (like the External FFT panel).
pub fn add_render_tab(dock: &mut DockState<Tab>) {
    if is_open(dock, Tab::Render) {
        return;
    }
    match dock.find_tab(&Tab::Effects) {
        Some(p) => dock[p.surface][p.node].append_tab(Tab::Render),
        None if dock.main_surface().is_empty() => *dock = DockState::new(vec![Tab::Render]),
        None => dock.push_to_first_leaf(Tab::Render),
    }
}

/// Add the Effects browser as a tab next to the Preview Monitor if missing
/// (browser bottom right).
pub fn add_effects_tab(dock: &mut DockState<Tab>) {
    if is_open(dock, Tab::Effects) {
        return;
    }
    match dock.find_tab(&Tab::Preview) {
        Some(p) => {
            dock[p.surface][p.node].append_tab(Tab::Effects);
            focus_tab(dock, Tab::Preview);
        }
        None if dock.main_surface().is_empty() => *dock = DockState::new(vec![Tab::Effects]),
        None => dock.push_to_first_leaf(Tab::Effects),
    }
}

/// Add the Group tab next to the Layer tab if the layout lacks it.
pub fn add_group_tab(dock: &mut DockState<Tab>) {
    if is_open(dock, Tab::Group) {
        return;
    }
    match dock.find_tab(&Tab::Layer) {
        Some(p) => {
            dock[p.surface][p.node].append_tab(Tab::Group);
            focus_tab(dock, Tab::Layer); // appending made Group the active tab
        }
        None if dock.main_surface().is_empty() => *dock = DockState::new(vec![Tab::Group]),
        None => dock.push_to_first_leaf(Tab::Group),
    }
}

/// Width a tab title takes in egui_dock's tab bar (its formula: text + 2 × 8
/// spacing + the close button).
fn tab_width(ui: &Ui, title: &str) -> f32 {
    let galley = egui::WidgetText::from(title).into_galley(ui, None, f32::INFINITY, egui::TextStyle::Button);
    galley.size().x + 16.0 + 22.0
}

/// egui_dock's add-button width (the tab-menu button at a tab bar's end).
const TAB_MENU_W: f32 = 24.0;

/// Tab-bar scroll (egui_dock's: 0 or less, tabs moved left by its size)
/// that shows a tab `w` wide starting `x` into the tabs, in a bar `avail`
/// wide; the same scroll if it's already in view.
fn scroll_to_show(scroll: f32, x: f32, w: f32, avail: f32) -> f32 {
    if x + scroll < 0.0 || w >= avail {
        -x
    } else if x + w + scroll > avail {
        avail - (x + w)
    } else {
        scroll
    }
}

/// Panels whose front tab changed since the last frame (picked in the tab
/// menu, View › Panels, a button that opens a panel…) scroll their tab bar
/// so that tab is in view. The tab bar keeps the scroll the user gave it
/// otherwise.
fn show_front_tabs(ui: &Ui, dock: &mut DockState<Tab>) {
    let id = Id::unique("dock-front-tabs");
    let before: Vec<Tab> = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    let mut now = Vec::new();
    for (_, leaf) in dock.iter_leaves_mut() {
        let Some(front) = leaf.tabs.get(leaf.active.0).copied() else {
            continue;
        };
        now.push(front);
        if before.contains(&front) || leaf.tab_bar_hidden {
            continue;
        }
        let x: f32 = leaf.tabs[..leaf.active.0]
            .iter()
            .map(|t| tab_width(ui, t.title()))
            .sum();
        let w = tab_width(ui, front.title());
        let scroll = scroll_to_show(leaf.scroll, x, w, leaf.rect.width() - TAB_MENU_W);
        if scroll != leaf.scroll {
            leaf.scroll = scroll;
            ui.ctx().request_repaint();
        }
    }
    ui.data_mut(|d| d.insert_temp(id, now));
}

/// The mouse wheel over a tab bar scrolls its tabs sideways (up / down too),
/// and nothing else. Done here, before the dock is drawn, so a panel below
/// doesn't also take the wheel; egui_dock limits the scroll to the tabs.
fn wheel_on_tab_bars(ui: &Ui, dock: &mut DockState<Tab>, bar_h: f32) {
    let (pos, delta) = ui.input(|i| (i.pointer.hover_pos(), i.smooth_scroll_delta));
    let (Some(pos), true) = (pos, delta != egui::Vec2::ZERO) else {
        return;
    };
    for (_, leaf) in dock.iter_leaves_mut() {
        let bar = egui::Rect::from_min_size(leaf.rect.min, egui::vec2(leaf.rect.width(), bar_h));
        if !leaf.tab_bar_hidden && bar.contains(pos) {
            leaf.scroll = (leaf.scroll + delta.x + delta.y).min(0.0);
            ui.ctx().input_mut(|i| i.smooth_scroll_delta = egui::Vec2::ZERO);
            return;
        }
    }
}

/// A chevron on each panel's tab-menu button: bright when some tabs don't fit
/// the bar (they're in the menu), dim when all are visible.
fn tab_menu_chevrons(ui: &Ui, dock: &DockState<Tab>, bar_h: f32) {
    const BUTTON: f32 = TAB_MENU_W;
    let pal = super::theme::pal(ui);
    for (_, leaf) in dock.iter_leaves() {
        if leaf.tabs.is_empty() || leaf.tab_bar_hidden || leaf.rect.width() < BUTTON {
            continue;
        }
        let needed: f32 = leaf.tabs.iter().map(|t| tab_width(ui, t.title())).sum();
        let overflow = needed > leaf.rect.width() - BUTTON;
        let r = egui::Rect::from_min_size(
            egui::pos2(leaf.rect.right() - BUTTON, leaf.rect.top()),
            egui::vec2(BUTTON, bar_h),
        );
        let c = r.center();
        let color = if overflow {
            pal.text_strong
        } else {
            pal.text_weak.gamma_multiply(0.6)
        };
        ui.painter().add(egui::Shape::line(
            vec![
                c + egui::vec2(-4.0, -2.0),
                c + egui::vec2(0.0, 2.0),
                c + egui::vec2(4.0, -2.0),
            ],
            egui::Stroke::new(1.5, color),
        ));
    }
}

/// Bring `tab` to the front of its panel (if open).
pub fn focus_tab(dock: &mut DockState<Tab>, tab: Tab) {
    if let Some(p) = dock.find_tab(&tab) {
        let _ = dock.set_active_tab(p);
    }
}

/// Give a layout without the preview monitor one, below the composition
/// monitor (layouts saved before it existed get it this way).
pub fn add_preview(dock: &mut DockState<Tab>) {
    if is_open(dock, Tab::Preview) {
        return;
    }
    match dock.find_tab(&Tab::Monitor) {
        Some(p) if p.surface == egui_dock::SurfaceIndex::main() => {
            dock.main_surface_mut().split_below(p.node, 0.5, vec![Tab::Preview]);
        }
        _ if dock.main_surface().is_empty() => *dock = DockState::new(vec![Tab::Preview]),
        _ => dock.push_to_first_leaf(Tab::Preview),
    }
}

fn preset_base(name: &str) -> DockState<Tab> {
    use Tab::*;
    let root = NodeIndex::root();
    match name {
        // No clip grid (View › Panels has it): the Media Bin along the bottom;
        // over it the monitors (preview, effects and sources below), the
        // Composition, Layer (Group, Mixer) and Clip panels side by side; the
        // clock over the signals in a column down the right.
        "Modular" => {
            let mut d = DockState::new(vec![Monitor]);
            let t = d.main_surface_mut();
            let [left, right] = t.split_right(root, 0.77, vec![Clock, ExternalFft]);
            t.split_below(right, 0.39, vec![Signals, SignalEditor, Surface(0)]);
            let [top, _] = t.split_below(left, 0.6, vec![Bin(0)]);
            let [_, rest] = t.split_right(top, 0.285, vec![Composition]);
            let [_, rest] = t.split_right(rest, 0.33, vec![Layer, Group, Mixer]);
            t.split_right(rest, 0.48, vec![Clip]);
            d
        }
        // The user's arrangement. Top: the monitors (preview and a second one
        // on layer 2 below), the Media Bin in front of the grid and the
        // timeline, signals, External FFT / SMPTE. Bottom: Composition,
        // Group, Layer and Clip side by side, cues and the browsers.
        "Hybrid" => {
            let mut d = DockState::new(vec![Monitor]);
            let t = d.main_surface_mut();
            let [top, bottom] = t.split_below(root, 0.435, vec![Composition]);
            let [top, _] = t.split_right(top, 0.832, vec![ExternalFft, Smpte]);
            let [top, _] = t.split_right(top, 0.803, vec![Signals, SignalEditor]);
            let [mon, _] = t.split_right(top, 0.236, vec![Clips, Bin(0), Timeline]);
            let [_, previews] = t.split_below(mon, 0.5, vec![Preview]);
            t.split_right(previews, 0.5, vec![PreviewMore(0)]);
            let [bottom, _] = t.split_right(bottom, 0.798, vec![Cues, Effects, Sources, Slices]);
            let [_, rest] = t.split_right(bottom, 0.249, vec![Group]);
            let [_, rest] = t.split_right(rest, 0.342, vec![Layer]);
            t.split_right(rest, 0.472, vec![Clip]);
            focus_tab(&mut d, Bin(0));
            d
        }
        "Big Monitor" => {
            let mut d = DockState::new(vec![Clips]);
            let t = d.main_surface_mut();
            let [left, _] = t.split_right(root, 0.58, vec![Monitor]);
            t.split_below(left, 0.5, vec![Composition, Layer, Group, Clip]);
            d
        }
        "Panels On Top" => {
            let mut d = DockState::new(vec![Composition, Layer, Group]);
            let t = d.main_surface_mut();
            let [top, _] = t.split_below(root, 0.5, vec![Clips]);
            let [_, right] = t.split_right(top, 0.36, vec![Clip]);
            t.split_right(right, 0.5, vec![Monitor]);
            d
        }
        "Panels Left & Right" => {
            let mut d = DockState::new(vec![Composition, Layer, Group]);
            let t = d.main_surface_mut();
            let [_, centre] = t.split_right(root, 0.24, vec![Clips]);
            let [centre, _] = t.split_right(centre, 0.68, vec![Clip]);
            t.split_below(centre, 0.55, vec![Monitor]);
            d
        }
        "Monitor Top Left" => {
            let mut d = DockState::new(vec![Monitor]);
            let t = d.main_surface_mut();
            let [mon, clips] = t.split_right(root, 0.32, vec![Clips]);
            t.split_below(mon, 0.42, vec![Composition, Layer, Group]);
            t.split_below(clips, 0.5, vec![Clip]);
            d
        }
        // Main screen: grid on top; monitor, composition/layer and clip below.
        _ => {
            let mut d = DockState::new(vec![Clips]);
            let t = d.main_surface_mut();
            let [_, bottom] = t.split_below(root, 0.42, vec![Monitor]);
            let [_, rest] = t.split_right(bottom, 0.26, vec![Composition, Layer, Group]);
            t.split_right(rest, 0.5, vec![Clip]);
            d
        }
    }
}

/// Is `tab` open anywhere (main area or an undocked window)?
pub fn is_open(dock: &DockState<Tab>, tab: Tab) -> bool {
    dock.find_tab(&tab).is_some()
}

/// Is `tab` open and in front (the active tab of its panel group, and the
/// group not collapsed)? Open tabs behind another tab don't count.
pub fn is_visible(dock: &DockState<Tab>, tab: Tab) -> bool {
    let Some(p) = dock.find_tab(&tab) else { return false };
    let node = &dock[p.surface][p.node];
    !node.is_collapsed() && node.get_leaf().is_some_and(|l| l.active == p.tab)
}

/// View menu: close `tab` when it's in front, bring it to the front when it's
/// open behind another tab, else open it.
pub fn show_or_hide_tab(dock: &mut DockState<Tab>, tab: Tab) {
    if is_open(dock, tab) && !is_visible(dock, tab) {
        focus_tab(dock, tab);
    } else {
        toggle_tab(dock, tab);
    }
}

/// Bring Media Bin tab `n` to the front. One that isn't open joins another
/// open bin, else gets a column right of the clip grid, so clips can be
/// dragged between the two.
pub fn open_bin_tab(dock: &mut DockState<Tab>, n: u8) {
    let tab = Tab::Bin(n);
    if !is_open(dock, tab) {
        let other_bin = dock
            .iter_all_tabs()
            .find(|(_, t)| matches!(t, Tab::Bin(_)))
            .map(|(p, _)| p);
        match (other_bin, dock.find_tab(&Tab::Clips)) {
            (Some(p), _) => dock[p.surface][p.node].append_tab(tab),
            (None, Some(p)) if p.surface == egui_dock::SurfaceIndex::main() => {
                dock.main_surface_mut().split_right(p.node, 0.62, vec![tab]);
            }
            _ => toggle_tab(dock, tab),
        }
    }
    focus_tab(dock, tab);
}

/// Bring the Control Panel to the front. One that isn't open gets a column
/// right of the clip grid (with the Media Bin, if that's there), so both are
/// in reach while playing.
pub fn open_surface_tab(dock: &mut DockState<Tab>) {
    let tab = Tab::Surface(0);
    if !is_open(dock, tab) {
        let bin = dock
            .iter_all_tabs()
            .find(|(_, t)| matches!(t, Tab::Bin(_)))
            .map(|(p, _)| p);
        match (bin, dock.find_tab(&Tab::Clips)) {
            (Some(p), _) => dock[p.surface][p.node].append_tab(tab),
            (None, Some(p)) if p.surface == egui_dock::SurfaceIndex::main() => {
                dock.main_surface_mut().split_right(p.node, 0.6, vec![tab]);
            }
            _ => toggle_tab(dock, tab),
        }
    }
    focus_tab(dock, tab);
}

/// Open another Control Panel tab beside an open one. None when all are open.
pub fn open_new_surface(dock: &mut DockState<Tab>) -> Option<Tab> {
    if !is_open(dock, Tab::Surface(0)) {
        open_surface_tab(dock);
        return Some(Tab::Surface(0));
    }
    let more = |n: u8| Tab::Surface(n + 1);
    open_new_panel(dock, more, |t| matches!(t, Tab::Surface(_)), Tab::Clips)
}

/// Open a new preview monitor (the first free number) next to an open
/// one, else beside the clip grid. None when all are open.
pub fn open_new_preview(dock: &mut DockState<Tab>) -> Option<Tab> {
    open_new_panel(dock, Tab::PreviewMore, |t| t.preview_index().is_some(), Tab::Clips)
}

/// Open a new Layer panel beside an open one. None when all are open.
pub fn open_new_layer_panel(dock: &mut DockState<Tab>) -> Option<Tab> {
    open_new_panel(dock, Tab::LayerMore, |t| t.layer_index().is_some(), Tab::Composition)
}

/// Open a new Group panel beside an open one. None when all are open.
pub fn open_new_group_panel(dock: &mut DockState<Tab>) -> Option<Tab> {
    open_new_panel(dock, Tab::GroupMore, |t| t.group_index().is_some(), Tab::Composition)
}

/// The first free `make(n)` tab, split right of a tab `same` says is of its
/// kind (else of `fallback`), and brought to the front.
fn open_new_panel(
    dock: &mut DockState<Tab>,
    make: fn(u8) -> Tab,
    same: fn(&Tab) -> bool,
    fallback: Tab,
) -> Option<Tab> {
    let tab = (0..MORE_PREVIEWS).map(make).find(|t| !is_open(dock, *t))?;
    let near = dock
        .iter_all_tabs()
        .find(|(_, t)| same(t))
        .map(|(p, _)| p)
        .or_else(|| dock.find_tab(&fallback));
    match near {
        Some(p) if p.surface == egui_dock::SurfaceIndex::main() => {
            dock.main_surface_mut().split_right(p.node, 0.5, vec![tab]);
        }
        _ => toggle_tab(dock, tab),
    }
    focus_tab(dock, tab);
    Some(tab)
}

/// Bring the Signal Editor to the front; one that isn't open goes below the
/// Signals list (or next to it in an undocked window), so both show at once.
pub fn open_signal_editor(dock: &mut DockState<Tab>) {
    let tab = Tab::SignalEditor;
    if !is_open(dock, tab) {
        match dock.find_tab(&Tab::Signals) {
            Some(p) if p.surface == egui_dock::SurfaceIndex::main() => {
                dock.main_surface_mut().split_below(p.node, 0.4, vec![tab]);
            }
            Some(p) => dock[p.surface][p.node].append_tab(tab),
            None => toggle_tab(dock, tab),
        }
    }
    focus_tab(dock, tab);
}

/// Bring the Senders panel to the front; one that isn't open joins the
/// Signal Editor, the Signals list or the Clip panel.
pub fn open_senders(dock: &mut DockState<Tab>) {
    open_near(dock, Tab::Senders, &[Tab::SignalEditor, Tab::Signals, Tab::Clip]);
}

/// Bring the OSC Query panel to the front, with the signal panels.
pub fn open_osc_query(dock: &mut DockState<Tab>) {
    open_near(dock, Tab::OscQuery, &[Tab::Senders, Tab::Signals, Tab::Clip]);
}

/// Bring the Mixer panel to the front; one that isn't open joins the Clip
/// panel (the Layer panel stays in view).
pub fn open_mixer(dock: &mut DockState<Tab>) {
    open_near(dock, Tab::Mixer, &[Tab::Clip, Tab::Composition]);
}

/// Bring `tab` to the front, joining the first open one of `near` if it
/// isn't open.
fn open_near(dock: &mut DockState<Tab>, tab: Tab, near: &[Tab]) {
    if !is_open(dock, tab) {
        match near.iter().find_map(|t| dock.find_tab(t)) {
            Some(p) => dock[p.surface][p.node].append_tab(tab),
            None => toggle_tab(dock, tab),
        }
    }
    focus_tab(dock, tab);
}

/// Close `tab` if open, else add it to the focused (or first) panel group.
pub fn toggle_tab(dock: &mut DockState<Tab>, tab: Tab) {
    if let Some(path) = dock.find_tab(&tab) {
        dock.remove_tab(path);
    } else if matches!(tab, Tab::Smpte | Tab::Clock)
        && let Some(p) = dock.find_tab(&Tab::ExternalFft)
    {
        // Small panels: with the browsers (bottom right), not over the grid.
        dock[p.surface][p.node].append_tab(tab);
        focus_tab(dock, tab);
    } else if dock.main_surface().is_empty() {
        *dock = DockState::new(vec![tab]);
    } else if dock.focused_leaf().is_some() {
        dock.push_to_focused_leaf(tab);
    } else {
        dock.push_to_first_leaf(tab);
    }
}

// ------------------------------------------------------------- files

pub(crate) fn config_dir() -> PathBuf {
    crate::app_dirs()
        .map(|d| d.config_dir().to_owned())
        .unwrap_or_else(|| PathBuf::from("."))
}

fn layouts_dir() -> PathBuf {
    config_dir().join("layouts")
}

fn current_path() -> PathBuf {
    config_dir().join("layout.json")
}

/// File-name-safe version of a layout name.
fn file_stem(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_&".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Layout as JSON. Node rects that were never laid out are infinite, which
/// JSON can't hold (they'd come back as `null`); they are zeroed in the copy,
/// egui_dock recomputes them every frame anyway.
pub fn to_json(dock: &DockState<Tab>, view: ViewOptions) -> String {
    to_json_with(dock, view, None)
}

/// [`to_json`] with colours to switch to when the layout is loaded.
pub fn to_json_with(dock: &DockState<Tab>, view: ViewOptions, look: Option<&super::theme::Appearance>) -> String {
    #[derive(Serialize)]
    struct Ref<'a> {
        dock: &'a DockState<Tab>,
        view: ViewOptions,
        #[serde(skip_serializing_if = "Option::is_none")]
        look: Option<&'a super::theme::Appearance>,
    }
    let finite = |r: egui::Rect| if r.is_finite() { r } else { egui::Rect::ZERO };
    let mut dock = dock.clone();
    for (_, node) in dock.iter_all_nodes_mut() {
        if let Some(r) = node.rect() {
            node.set_rect(finite(r));
        }
        if let Some(leaf) = node.get_leaf_mut() {
            leaf.viewport = finite(leaf.viewport);
        }
    }
    serde_json::to_string_pretty(&Ref {
        dock: &dock,
        view,
        look,
    })
    .unwrap_or_default()
}

fn read(path: &std::path::Path) -> anyhow::Result<LayoutFile> {
    Ok(serde_json::from_str(&std::fs::read_to_string(path)?)?)
}

fn write(path: &std::path::Path, json: &str) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(tmp, path)?;
    Ok(())
}

/// The layout in use when the app last ran, if any.
pub fn load_current() -> Option<LayoutFile> {
    read(&current_path())
        .map_err(|e| {
            if current_path().exists() {
                log::warn!("layout.json: {e}");
            }
        })
        .ok()
}

pub fn save_current(json: &str) {
    if let Err(e) = write(&current_path(), json) {
        log::warn!("saving layout.json: {e}");
    }
}

/// Names of saved layouts, sorted.
pub fn saved_names() -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(layouts_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension()? != "json" {
                return None;
            }
            Some(p.file_stem()?.to_string_lossy().into_owned())
        })
        .collect();
    v.sort();
    v
}

pub fn save_named(name: &str, json: &str) -> anyhow::Result<String> {
    let stem = file_stem(name);
    anyhow::ensure!(!stem.is_empty(), "empty layout name");
    write(&layouts_dir().join(format!("{stem}.json")), json)?;
    Ok(stem)
}

pub fn load_named(name: &str) -> anyhow::Result<LayoutFile> {
    read(&layouts_dir().join(format!("{}.json", file_stem(name))))
}

pub fn delete_named(name: &str) -> anyhow::Result<()> {
    Ok(std::fs::remove_file(
        layouts_dir().join(format!("{}.json", file_stem(name))),
    )?)
}

// ------------------------------------------------------------- viewer

/// Shows each tab's panel from the app.
pub struct Viewer<'a> {
    pub app: &'a mut LavmfxApp,
    /// Tabs per panel (for the tab menu) and the tab picked there.
    leaves: Vec<(egui_dock::NodePath, Vec<Tab>, usize)>,
    picked: Option<Tab>,
}

impl TabViewer for Viewer<'_> {
    type Tab = Tab;

    fn id(&mut self, tab: &mut Tab) -> Id {
        Id::unique(("lavmfx-tab", *tab))
    }

    fn title(&mut self, tab: &mut Tab) -> WidgetText {
        tab.title().into()
    }

    fn ui(&mut self, ui: &mut Ui, tab: &mut Tab) {
        let rect = ui.clip_rect();
        super::prof::mark("dock: tabs/frames");
        // Sections folded in a panel are saved with the composition, per panel.
        super::widgets::set_fold_scope(ui.ctx(), Some(tab.title()));
        match tab {
            Tab::Clips => self.app.clip_grid(ui),
            // Folded away on load; drawn like a monitor on the composition.
            Tab::Monitor => self.app.composition_view(ui),
            Tab::Preview => self.app.preview_monitor(ui, 0),
            Tab::PreviewMore(_) => self.app.preview_monitor(ui, tab.preview_index().unwrap_or(1)),
            Tab::Composition => self.app.composition_panel(ui),
            Tab::Layer | Tab::LayerMore(_) => self.app.layer_panel(ui, tab.layer_index().unwrap_or(0)),
            Tab::Group | Tab::GroupMore(_) => self.app.group_tab(ui, tab.group_index().unwrap_or(0)),
            Tab::Effects => self.app.effects_browser(ui),
            Tab::ExternalFft => self.app.external_fft_panel(ui),
            Tab::Sources => self.app.sources_browser(ui),
            Tab::Slices => self.app.slices_tab(ui),
            Tab::Smpte => self.app.smpte_panel(ui),
            Tab::Render => self.app.render_queue_panel(ui),
            Tab::Cues => self.app.cues_panel(ui),
            Tab::Timeline => self.app.timeline_panel(ui),
            Tab::Signals => self.app.signals_panel(ui),
            Tab::ControlMonitor => self.app.control_monitor_panel(ui),
            Tab::Senders => self.app.senders_panel(ui),
            Tab::OscQuery => self.app.osc_query_panel(ui),
            Tab::Mixer => self.app.mixer_panel(ui),
            Tab::Clock => self.app.clock_panel(ui),
            Tab::SignalEditor => self.app.signal_editor_panel(ui),
            Tab::Bin(n) => self.app.bin_panel(ui, usize::from(*n)),
            Tab::Surface(n) => self.app.surface_panel(ui, *n),
            // Also shows a Media Bin clip, and takes effects dropped on it.
            Tab::Clip => self.app.clip_tab(ui, rect),
        }
        super::widgets::set_fold_scope(ui.ctx(), None);
        // Effects dropped anywhere on a panel join that panel's chain.
        if *tab != Tab::Clip
            && let Some(t) = self.app.panel_fx_target(*tab)
        {
            super::effects_ui::panel_drop(ui, &mut self.app.comp, t, rect);
        }
        super::prof::mark("dock: panel drops");
        super::prof::mark(match tab {
            Tab::Clips => "tab: clip grid",
            Tab::Monitor => "tab: monitor",
            Tab::Preview => "tab: preview",
            Tab::Composition => "tab: composition",
            Tab::Layer => "tab: layer",
            Tab::Group => "tab: group",
            Tab::Effects => "tab: effects browser",
            Tab::ExternalFft => "tab: external fft",
            Tab::Sources => "tab: sources",
            Tab::Slices => "tab: slices",
            Tab::Smpte => "tab: smpte",
            Tab::Render => "tab: render",
            Tab::Cues => "tab: cues",
            Tab::Timeline => "tab: timeline",
            Tab::Signals => "tab: signals",
            Tab::ControlMonitor => "tab: control monitor",
            Tab::Senders => "tab: senders",
            Tab::OscQuery => "tab: osc query",
            Tab::Mixer => "tab: mixer",
            Tab::Clock => "tab: clock",
            Tab::SignalEditor => "tab: signal editor",
            Tab::Bin(_) => "tab: bin",
            Tab::Surface(_) => "tab: control panel",
            Tab::PreviewMore(_) => "tab: preview",
            Tab::LayerMore(_) => "tab: layer",
            Tab::GroupMore(_) => "tab: group",
            Tab::Clip => "tab: clip",
        });
    }

    /// The tab-bar button: every tab of this panel (the ones that don't fit
    /// the bar are hidden there); a click brings it to the front.
    fn add_popup(&mut self, ui: &mut Ui, path: egui_dock::NodePath) {
        let Some((_, tabs, active)) = self.leaves.iter().find(|(p, ..)| *p == path) else {
            return;
        };
        ui.set_min_width(140.0);
        for (i, t) in tabs.iter().enumerate() {
            let text = egui::RichText::new(t.title());
            let text = if i == *active { text.strong() } else { text };
            if ui.add(egui::Button::selectable(i == *active, text)).clicked() {
                self.picked = Some(*t);
                ui.close();
            }
        }
    }

    fn scroll_bars(&self, tab: &Tab) -> [bool; 2] {
        match tab {
            // The grid scrolls itself; the monitor fits the panel.
            Tab::Clips
            | Tab::Monitor
            | Tab::Preview
            | Tab::PreviewMore(_)
            | Tab::Effects
            | Tab::Sources
            | Tab::Slices
            | Tab::Bin(_)
            | Tab::Surface(_) => [false, false],
            _ => [false, true],
        }
    }
}

/// Draw the dock filling `ui`.
pub fn show(app: &mut LavmfxApp, ui: &mut Ui) {
    super::prof::mark("before dock");
    // Panels get a copy of the layout to read; what they change goes
    // through `edit_dock`, run on the real one below.
    let copy = app.dock.clone();
    let mut dock = std::mem::replace(&mut app.dock, copy);
    app.dock_drawing = true;
    app.fft_panel_shown = is_visible(&dock, Tab::ExternalFft);
    let style = super::theme::dock_style(ui);
    let leaves = dock
        .iter_leaves()
        .map(|(p, l)| (p, l.tabs.clone(), l.active.0))
        .collect();
    let mut viewer = Viewer {
        app,
        leaves,
        picked: None,
    };
    let bar_h = style.tab_bar.height;
    wheel_on_tab_bars(ui, &mut dock, bar_h);
    show_front_tabs(ui, &mut dock);
    super::prof::mark("dock: setup");
    egui_dock::DockArea::new(&mut dock)
        .id(egui::Id::unique("lavmfx-dock"))
        .style(style)
        .show_add_buttons(true)
        .show_add_popup(true)
        .show_leaf_collapse_buttons(false)
        .show_leaf_close_all_buttons(false)
        .show_inside(ui, &mut viewer);
    let picked = viewer.picked.take();
    let app = viewer.app;
    tab_menu_chevrons(ui, &dock, bar_h);
    app.dock = dock;
    app.dock_drawing = false;
    for f in std::mem::take(&mut app.dock_later) {
        f(&mut app.dock);
    }
    if let Some(t) = picked {
        focus_tab(&mut app.dock, t);
    }
    if let Some(t) = app.focus_tab.take() {
        focus_tab(&mut app.dock, t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn working_layouts_bring_their_view_and_theme() {
        let themes: Vec<String> = super::super::themes::builtin().into_iter().map(|t| t.name).collect();
        for name in ["Clip Launcher", "Modular", "Hybrid"] {
            let (view, theme) = preset_extras(name);
            assert!(view.is_some(), "{name}");
            assert!(
                themes.iter().any(|t| Some(t.as_str()) == theme),
                "{name}: {theme:?} isn't shipped"
            );
        }
        assert!(!preset_extras("Modular").0.unwrap().toolbar, "the Clock panel instead");
        assert!(is_open(&preset("Modular"), Tab::Clock));
        let m = preset("Modular");
        assert!(is_visible(&m, Tab::Bin(0)));
        for t in [
            Tab::Composition,
            Tab::Layer,
            Tab::Clip,
            Tab::Clock,
            Tab::Signals,
            Tab::Preview,
        ] {
            assert!(is_visible(&m, t), "Modular shows {t:?}");
        }
        assert!(!is_open(&m, Tab::Clips), "Modular has no clip grid");
        let h = preset("Hybrid");
        for t in [
            Tab::Bin(0),
            Tab::PreviewMore(1),
            Tab::Preview,
            Tab::PreviewMore(0),
            Tab::Signals,
            Tab::Clip,
        ] {
            assert!(is_visible(&h, t), "Hybrid shows {t:?}");
        }
        assert!(is_open(&h, Tab::Clips) && is_open(&h, Tab::Timeline) && is_open(&h, Tab::Cues));
        let hv = preset_extras("Hybrid").0.unwrap();
        assert!(hv.toolbar && !hv.crossfader && !hv.audio_controls);
        assert_eq!(hv.preview_sources[1], PreviewSource::Layer(1));
        assert_eq!(preset_extras("Big Monitor"), (None, None), "panels only");
        // Unknown names (old settings) give Clip Launcher's panels.
        assert_eq!(
            to_json(&preset("Default"), ViewOptions::default()),
            to_json(&preset("Clip Launcher"), ViewOptions::default())
        );
    }

    #[test]
    fn layout_colours_are_optional_in_the_file() {
        let d = preset("Hybrid");
        let plain: LayoutFile = serde_json::from_str(&to_json(&d, ViewOptions::default())).unwrap();
        assert!(plain.look.is_none());
        let look = super::super::theme::Appearance {
            light: true,
            ..Default::default()
        };
        let json = to_json_with(&d, ViewOptions::default(), Some(&look));
        let back: LayoutFile = serde_json::from_str(&json).unwrap();
        assert_eq!(back.look, Some(look));
        let mut v = ViewOptions::default();
        v.preview_sources[1] = PreviewSource::Layer(2);
        v.set_switches(&ViewOptions {
            toolbar: false,
            ..ViewOptions::default()
        });
        assert!(!v.toolbar);
        assert_eq!(
            v.preview_sources[1],
            PreviewSource::Layer(2),
            "monitors keep their pick"
        );
    }

    #[test]
    fn front_tab_scrolls_into_view_only_when_hidden() {
        // Bar 100 wide; tab 40 wide at 200 → scrolled so it ends at the right edge.
        assert_eq!(scroll_to_show(0.0, 200.0, 40.0, 100.0), -140.0);
        // Left of the view → it starts at the left edge.
        assert_eq!(scroll_to_show(-150.0, 50.0, 40.0, 100.0), -50.0);
        // Already in view → the scroll stays.
        assert_eq!(scroll_to_show(-30.0, 60.0, 40.0, 100.0), -30.0);
        // Wider than the bar → its start shows.
        assert_eq!(scroll_to_show(0.0, 80.0, 140.0, 100.0), -80.0);
    }

    #[test]
    fn presets_hold_every_tab_once_and_round_trip() {
        for name in PRESETS {
            let d = preset(name);
            for t in Tab::ALL {
                // SMPTE, Cues, Timeline and Signals start hidden (View ›
                // Panels opens them); the Render Queue opens with the first render.
                // Modular and Hybrid open some of them.
                let optional = matches!(
                    t,
                    Tab::Smpte
                        | Tab::Render
                        | Tab::Cues
                        | Tab::Timeline
                        | Tab::Signals
                        | Tab::SignalEditor
                        | Tab::ControlMonitor
                        | Tab::Senders
                        | Tab::OscQuery
                        | Tab::Mixer
                        | Tab::Clock
                );
                // Modular works from the Media Bin, without the grid.
                let optional = optional || (t == Tab::Clips && *name == "Modular");
                let n = d.iter_all_tabs().filter(|(_, x)| **x == t).count();
                if optional {
                    assert!(n <= 1, "{name}: {t:?}");
                } else {
                    assert_eq!(n, 1, "{name}: {t:?}");
                }
            }
            let json = to_json(&d, ViewOptions::default());
            let back: LayoutFile = serde_json::from_str(&json).unwrap();
            assert_eq!(to_json(&back.dock, back.view), json);
        }
    }

    #[test]
    fn control_panels_open_beside_the_grid_and_each_other() {
        // Layouts that don't come with a control panel.
        for name in PRESETS.iter().filter(|n| !is_open(&preset(n), Tab::Surface(0))) {
            let mut d = preset(name);
            let grid = is_visible(&d, Tab::Clips);
            assert_eq!(open_new_surface(&mut d), Some(Tab::Surface(0)));
            // Beside the grid: both in view (Hybrid has the Media Bin in front of it).
            assert!(is_visible(&d, Tab::Surface(0)), "{name}");
            assert_eq!(is_visible(&d, Tab::Clips), grid, "{name}");
            for n in 1..=MORE_PREVIEWS {
                assert_eq!(open_new_surface(&mut d), Some(Tab::Surface(n)));
            }
            assert_eq!(open_new_surface(&mut d), None);
            let back: LayoutFile = serde_json::from_str(&to_json(&d, ViewOptions::default())).unwrap();
            assert!(is_open(&back.dock, Tab::Surface(3)));
        }
    }

    #[test]
    fn smpte_opens_beside_external_fft() {
        // Hybrid opens it there itself.
        for name in PRESETS.iter().filter(|n| !is_open(&preset(n), Tab::Smpte)) {
            let mut d = preset(name);
            toggle_tab(&mut d, Tab::Smpte);
            let (a, b) = (d.find_tab(&Tab::Smpte).unwrap(), d.find_tab(&Tab::ExternalFft).unwrap());
            assert_eq!((a.surface, a.node), (b.surface, b.node), "{name}");
            toggle_tab(&mut d, Tab::Smpte);
            assert!(!is_open(&d, Tab::Smpte));
        }
    }

    #[test]
    fn toggling_tabs() {
        let mut d = preset("Default");
        toggle_tab(&mut d, Tab::Clip);
        assert!(!is_open(&d, Tab::Clip));
        toggle_tab(&mut d, Tab::Clip);
        assert!(is_open(&d, Tab::Clip));
        let mut empty = DockState::new(Vec::new());
        toggle_tab(&mut empty, Tab::Preview);
        assert!(is_open(&empty, Tab::Preview));
    }

    #[test]
    fn composition_monitor_folds_into_a_preview_monitor() {
        // Every built-in layout: no Composition Monitor, one preview monitor
        // on the composition, the clip preview still there.
        for name in PRESETS.iter().chain(&["Default"]) {
            let (d, m) = preset_and_monitor(name);
            assert!(!is_open(&d, Tab::Monitor), "{name}");
            let m = m.unwrap_or_else(|| panic!("{name}: no composition monitor"));
            assert!(is_open(&d, preview_tab(m as u8)), "{name}");
            assert!(is_open(&d, Tab::Preview), "{name}: clip preview");
        }
        // Hybrid's second monitor keeps layer 2; the composition is the third.
        assert_eq!(preset_and_monitor("Hybrid").1, Some(2));
        // In its place, among the tabs it shared.
        let mut d = DockState::new(vec![Tab::Clips, Tab::Monitor, Tab::Cues]);
        assert_eq!(fold_monitor(&mut d), Some(0));
        let tabs: Vec<Tab> = d.iter_all_tabs().map(|(_, t)| *t).collect();
        assert_eq!(tabs, [Tab::Clips, Tab::Preview, Tab::Cues]);
        // Every monitor open: it's closed.
        let mut all: Vec<Tab> = (0..=MORE_PREVIEWS).map(preview_tab).collect();
        all.push(Tab::Monitor);
        let mut d = DockState::new(all);
        assert_eq!(fold_monitor(&mut d), None);
        assert!(!is_open(&d, Tab::Monitor));
        // Nothing to fold.
        assert_eq!(fold_monitor(&mut preset("Modular")), None);
    }

    #[test]
    fn layouts_saved_with_the_composition_monitor_still_load() {
        // A layout file as older versions wrote it ("Monitor" tab, sources
        // without "Composition").
        let mut old = DockState::new(vec![Tab::Clips]);
        let root = NodeIndex::root();
        old.main_surface_mut().split_below(root, 0.5, vec![Tab::Monitor]);
        let json = to_json(&old, ViewOptions::default());
        assert!(json.contains("\"Monitor\""));
        let mut l: LayoutFile = serde_json::from_str(&json).unwrap();
        add_preview(&mut l.dock);
        let m = fold_monitor(&mut l.dock).unwrap();
        // The clip preview went below it first: the composition is Preview Monitor 2.
        assert_eq!(m, 1);
        assert!(is_open(&l.dock, Tab::Preview) && is_open(&l.dock, Tab::PreviewMore(0)));
        // The new source round-trips.
        l.view.preview_sources[m] = PreviewSource::Composition;
        l.view.preview_sources[2] = PreviewSource::SelectedLayer;
        let back: LayoutFile = serde_json::from_str(&to_json(&l.dock, l.view)).unwrap();
        assert_eq!(back.view.preview_sources[m], PreviewSource::Composition);
        assert_eq!(back.view.preview_sources[2], PreviewSource::SelectedLayer);
    }

    #[test]
    fn view_menu_ticks_only_tabs_in_front() {
        let mut d = preset("Default");
        // Sources is added behind another tab of its group: open, not visible.
        assert!(is_open(&d, Tab::Sources) && !is_visible(&d, Tab::Sources));
        let p = d.find_tab(&Tab::Sources).unwrap();
        let leaf = d[p.surface][p.node].get_leaf().unwrap();
        let front = leaf.tabs()[leaf.active.0];
        assert!(is_visible(&d, front));
        show_or_hide_tab(&mut d, Tab::Sources);
        assert!(is_visible(&d, Tab::Sources) && !is_visible(&d, front));
        show_or_hide_tab(&mut d, Tab::Sources);
        assert!(!is_open(&d, Tab::Sources));
        show_or_hide_tab(&mut d, Tab::Sources);
        assert!(is_visible(&d, Tab::Sources));
    }

    #[test]
    fn bin_tabs_open_beside_the_grid_and_save() {
        let mut d = preset("Default");
        open_bin_tab(&mut d, 2);
        let (a, b) = (d.find_tab(&Tab::Bin(2)).unwrap(), d.find_tab(&Tab::Clips).unwrap());
        assert_ne!(a.node, b.node, "beside the grid, both on screen");
        assert!(is_visible(&d, Tab::Bin(2)) && is_visible(&d, Tab::Clips));
        open_bin_tab(&mut d, 0);
        let c = d.find_tab(&Tab::Bin(0)).unwrap();
        assert_eq!(c.node, a.node, "a second bin joins the first");
        open_bin_tab(&mut d, 2);
        assert_eq!(d.iter_all_tabs().filter(|(_, t)| **t == Tab::Bin(2)).count(), 1);
        let json = to_json(&d, ViewOptions::default());
        let back: LayoutFile = serde_json::from_str(&json).unwrap();
        assert!(is_open(&back.dock, Tab::Bin(2)));
    }

    #[test]
    fn layout_names_are_file_safe() {
        assert_eq!(file_stem("My / Show: 2"), "My _ Show_ 2");
        assert_eq!(file_stem("Panels Left & Right"), "Panels Left & Right");
    }
}

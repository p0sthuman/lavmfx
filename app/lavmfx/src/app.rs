//! Main window. Layout follows the usual VJ-app arrangement:
//! clip grid on top, composition/layer controls bottom-left, preview bottom-right.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Instant;

use anyhow::Context as _;
use eframe::egui::{self, Color32, Panel, RichText, pos2, vec2};
use eframe::egui_wgpu::RenderState;
use lavmfx_core::transport::TransportSettings;
use lavmfx_core::{Clock, Composition, Id};
use lavmfx_render::{Compositor, FrameInput, LayerDraw, Transition};

use crate::output::{OutputMode, Outputs};
use crate::playback::{self, Opening, Outgoing, Playback, Slot, Tick};
use crate::thumbs::Thumbs;

mod agent_api;
mod audio_fx_ui;
mod chase_ui;
mod choices;
mod clipboard;
mod control_monitor;
mod cues_ui;
mod dialog;
mod dock;
mod effects_ui;
mod live;
mod media_ui;
mod midi_clock;
mod mixer_ui;
mod osc_query;
pub(crate) mod prefs;
mod presets;
pub(crate) mod prof;
mod remote;
mod schedule;
mod screens_ui;
mod senders;
mod shortcuts;
mod signals_ui;
mod smpte;
mod surface_ui;
mod tablet;
pub(crate) use dock::config_dir;
mod bin_run;
mod bin_ui;
mod clock_ui;
mod ffgl_host;
mod fft_ui;
mod gpu_check;
mod help;
mod isf_host;
mod laser;
mod preview;
mod proxies;
mod record_ui;
mod render_ui;
mod show_render;
mod structure;
mod takeover;
mod text;
mod theme;
mod themes;
mod timecode_out;
mod timeline_run;
mod timeline_ui;
mod toolbar;
mod updater;
mod widgets;

use lavmfx_core::effects::FxTarget;
use lavmfx_core::mix::shader_blend;
use shortcuts::{LearnTarget, learn_target};
use widgets::{RowOpts, Wheel, choice_combo, choice_combo_with, choice_row, param_row, section, wheel_slider};

/// A change to the dock layout, waiting for the dock to finish drawing.
type DockEdit = Box<dyn Fn(&mut egui_dock::DockState<dock::Tab>)>;

const COMP_SIZE: (u32, u32) = (1920, 1080);
const CLIP_W: f32 = 112.0;
/// Slot height incl. the name strip (`NAME_H`).
const CLIP_H: f32 = 86.0;

pub struct LavmfxApp {
    comp: Composition,
    path: Option<PathBuf>,
    clock: Clock,
    gpu: RenderState,
    compositor: Compositor,
    /// ISF shader programs (shared by both compositors).
    isf: isf_host::IsfHost,
    /// FFGL plugin host (OpenGL thread; Preferences › Video folders).
    ffgl: std::sync::Arc<ffgl_host::Ffgl>,
    /// Composition as an NDI source / shared video (Output menu / Preferences › Video).
    live_out: crate::live_out::LiveOut,
    /// Recording besides the recorder (audio tap, size).
    rec: record_ui::RecordState,
    /// Clip › Render to File jobs and results.
    render_queue: render_ui::RenderQueue,
    comp_tex: egui::TextureId,
    pub(crate) outputs: Outputs,
    /// Advanced Output editor (open = Some).
    screens_editor: Option<screens_ui::Editor>,
    monitors_polled: Option<Instant>,
    gpu_summary: String,
    /// Rendering on an integrated GPU while a faster one exists: (short, details).
    gpu_warning: Option<(String, String)>,
    /// CPU / GPU / RAM usage for the status bar.
    sysload: crate::sysload::SysLoad,
    /// Focused slot (layer, column) in the active deck: the clip panel shows
    /// it and it anchors Shift-selection.
    selected_clip: Option<(usize, usize)>,
    /// All selected slots in the active deck (includes `selected_clip`).
    selection: BTreeSet<(usize, usize)>,
    /// Clip slot being dragged (by its thumbnail).
    clip_drag: Option<(usize, usize)>,
    status: String,
    fps: FpsCounter,
    /// Playing clip per layer (index = layer). Keeps playing across deck switches.
    playing: Vec<Option<Playback>>,
    /// Clip being opened per layer; replaces `playing[layer]` when ready.
    opening: Vec<Option<Opening>>,
    /// Running transition per layer: the clip fading out.
    outgoing: Vec<Option<Outgoing>>,
    /// Layer group shown in the Group panel.
    selected_group: Option<usize>,
    /// Slot to scroll into view on the next grid pass (layer select → its playing clip).
    reveal: Option<(usize, usize)>,
    /// The selected layer and the clip playing (or opening) on it last frame:
    /// when that clip changes, the selection follows it.
    followed: (Option<usize>, Option<lavmfx_core::Id>),
    /// Dock tab to bring to the front after this frame's panels.
    focus_tab: Option<dock::Tab>,
    /// The signal the Signal Editor shows (picked in the Signals list).
    pub(crate) selected_signal: Option<lavmfx_core::Id>,
    /// Open rename dialog: what, and the text being edited.
    rename: Option<(structure::RenameTarget, String)>,
    /// Group band rows of the last grid pass, with the group's top layer.
    group_bands: Vec<(egui::Rect, usize)>,
    /// Visible part of the clip grid (drop targets outside it are scrolled away).
    grid_view: egui::Rect,
    /// Layer shown in the layer panel.
    selected_layer: Option<usize>,
    /// The layer each Layer panel is pinned to, by id (None: it follows
    /// the selection); saved with the composition.
    layer_pins: [Option<lavmfx_core::Id>; dock::PANELS],
    /// The same for the Group panels.
    group_pins: [Option<lavmfx_core::Id>; dock::PANELS],
    /// Right edge (screen x) of the clip grid's pinned header column; slots
    /// left of it are hidden under the headers.
    grid_pin: f32,
    /// Box selection being dragged on the clip grid.
    grid_marquee: Option<Marquee>,
    /// Screen position of the clip grid's content origin (moves with scrolling).
    grid_origin: egui::Pos2,
    /// Last position of clips that stopped (for play-mode-away "Continue").
    resume: HashMap<Id, f64>,
    /// Last launched column (deck, column), highlighted in the header.
    launched_column: Option<(usize, usize)>,
    /// Per layer: the clip a fader or signal over its clips launched last,
    /// and the same for columns (`…/layers/<l>/clip`, `…/column`).
    swept_clips: std::collections::HashMap<lavmfx_core::Id, lavmfx_core::Id>,
    swept_column: Option<lavmfx_core::Id>,
    /// The layer group a fader or signal over the groups (`/composition/group`)
    /// stood on last: it selects a group only when it moves to another one.
    swept_group: Option<lavmfx_core::Id>,
    thumbs: Thumbs,
    /// Audio waveforms of clip files (grid slots, clip banner).
    waves: crate::waves::Waves,
    /// Copied clips (Ctrl+C / Ctrl+X), pasted with Ctrl+V.
    clipboard: lavmfx_core::clipboard::ClipBoard,
    started: Instant,
    last_tick: Instant,
    /// Wall seconds the last tick advanced the playheads by (clip audio rate).
    last_wall_dt: f64,
    last_stats: Instant,
    /// Clip slot rectangles from the last frame, for drag-and-drop targeting.
    slot_rects: Vec<(egui::Rect, (usize, usize))>,
    /// Layer header rects of the clip grid this frame (bin clips dropped there play).
    header_rects: Vec<(egui::Rect, usize)>,
    /// Media Bin panels: view per tab, and where drops land.
    bin_views: bin_ui::BinViews,
    bin_drops: bin_ui::BinDrops,
    /// Clips selected last were a Media Bin's (its id, the clips in the order
    /// picked): Ctrl+C / X / V act there, not on the grid.
    bin_keys: Option<(Id, Vec<Id>)>,
    /// The Media Bin panel's tiles as drawn last, for the arrow keys.
    bin_nav: Option<bin_ui::BinNav>,
    surfaces: surface_ui::Surfaces,
    /// Bin clip shown in the Clip panel (clicked in a Media Bin; a grid
    /// clip selected later takes over).
    selected_bin_clip: Option<Id>,
    /// While the Clip panel shows a bin clip: its banner label, and a
    /// Trigger pressed there.
    clip_panel_bin: Option<(String, bool)>,
    /// Pointer position while files are dragged over the window, and how
    /// many files are being dragged. Only known where the backend reports
    /// motion during a drag (not winit 0.30 X11/Wayland).
    drag: Option<(egui::Pos2, usize)>,
    /// Files dropped but not yet placed: (files, when, pointer position at drop).
    pending_drop: Option<(Vec<PathBuf>, Instant, Option<egui::Pos2>)>,
    /// Pending "Open video…" dialog result.
    picker: Option<mpsc::Receiver<Vec<PathBuf>>>,
    /// Clip panel › Stack › Add files…: the stack clip and the dialog's answer.
    stack_picker: Option<(Id, mpsc::Receiver<Vec<PathBuf>>)>,
    /// Preferences › Schedule: the clock watcher and what fired.
    schedule: schedule::Scheduler,
    /// GPU samples BC textures, so HAP decodes to raw blocks.
    native_bc: bool,
    /// Docked panels.
    dock: egui_dock::DockState<dock::Tab>,
    /// Layout changes panels asked for while the dock was drawing them, run
    /// on the real layout afterwards (see [`Self::edit_dock`]).
    dock_later: Vec<DockEdit>,
    /// The dock is drawing: `dock` is a copy of the layout for reading.
    dock_drawing: bool,
    /// View-menu toggles.
    view: dock::ViewOptions,
    /// Preferences (saved in `~/.config/lavmfx/preferences.json`).
    prefs: prefs::Preferences,
    prefs_win: prefs::PrefsWindow,
    /// Help › About LAVMFX… window open.
    about_open: bool,
    /// Audio devices: FFT input tap (M5).
    audio: crate::audio::Audio,
    /// Preferences changed outside the window (toolbar, panels): save once idle.
    prefs_dirty: Option<Instant>,
    /// Appearance last applied to egui.
    theme_applied: Option<theme::Appearance>,
    /// Composition › Media Manager window (open while Some).
    media: Option<media_ui::MediaManager>,
    /// Slice Chase: running chases and the window.
    chase: chase_ui::ChaseState,
    /// Test card as last sent to the compositor (composition size), None = off.
    test_card_shown: Option<(u32, u32)>,
    /// Quit confirmation dialog open / confirmed.
    quit_dialog: bool,
    /// Update check and install (Preferences › General).
    updater: updater::Updater,
    quit_ok: bool,
    /// Quit once the pending Save As… has written the file.
    quit_after_save: bool,
    /// Fingerprint of the composition as last saved / opened / created (the
    /// quit dialog only asks when it differs), or the worker computing it.
    saved_key: Option<u64>,
    /// A composition was opened or made: show its saved view (folds,
    /// selection, timeline zoom) at the next frame.
    restore_view: bool,
    saved_job: Option<mpsc::Receiver<u64>>,
    /// Layout JSON last written to `layout.json` (to save only on change).
    layout_saved: String,
    layout_checked: Instant,
    /// Preview monitor: its compositor, texture, clip and clip being opened.
    preview_comp: Compositor,
    /// Effect tried on the Preview Monitor (double-click in the Effects
    /// browser), whether it's on, and whether this frame's click kept it.
    preview_fx: Option<(effects_ui::FxDrop, lavmfx_core::VideoEffect)>,
    preview_fx_on: bool,
    preview_fx_keep: bool,
    preview_tex: egui::TextureId,
    /// Per preview monitor: its texture for a layer / group it shows
    /// (registered when first needed).
    preview_route_tex: Vec<Option<egui::TextureId>>,
    preview: Option<Playback>,
    preview_opening: Option<Opening>,
    /// Composition-time step of the last tick (for the preview).
    last_dt: f64,
    /// Composition time: the steps so far, each at the speed of its moment
    /// (what sources and effects animate by; a new speed doesn't make it jump).
    comp_secs: f64,
    /// The audio input's spectrum this frame (before the threshold), mixed and per channel.
    fft_external: lavmfx_core::fft::Spectrum,
    fft_channels: lavmfx_core::fft::ChannelSpectra,
    /// The FFT tracks' levels, each through its Smooth.
    fft_levels: lavmfx_core::fft::TrackLevels,
    /// The parameters that followed an FFT track last frame.
    fft_followers: Vec<(lavmfx_core::fft::TrackId, lavmfx_core::Id)>,
    /// The External FFT panel is in front in its panel group.
    fft_panel_shown: bool,
    /// Pending Composition › Open… dialog.
    comp_picker: Option<mpsc::Receiver<Option<PathBuf>>>,
    /// Pending "Save As…" file dialog.
    save_picker: Option<mpsc::Receiver<Option<PathBuf>>>,
    /// Report of the last `.avc` import (file name, report), shown until OK.
    import_report: Option<(String, lavmfx_project::avc::ImportReport)>,
    /// Layer whose name strip is being dragged (reorder).
    layer_drag: Option<usize>,
    /// Layer row rectangles from the last grid pass, top row first.
    layer_rows: Vec<(egui::Rect, usize)>,
    /// Name typed in the "Save Layout As…" dialog (`Some` = dialog open).
    layout_name: Option<String>,
    /// Save Layout As › Keep my colours with it.
    layout_keeps_look: bool,
    /// Composition undo / redo (M7).
    history: lavmfx_core::history::History,
    /// Last user input or control message not yet committed to `history`.
    history_poke: Option<Instant>,
    /// Snapshot whose undo key a worker thread is computing (see `track_history`).
    /// Snapshot, its undo key, and its parameter values when a cue is armed (REC).
    history_job: Option<mpsc::Receiver<(lavmfx_core::Composition, u64, Option<cues_ui::CueValues>)>>,
    /// Launches waiting for their Beat Snap boundary (beat, launch).
    launch_queue: Vec<(f64, live::Launch)>,
    /// Deck the queue belongs to.
    launch_deck: Option<usize>,
    /// Keyboard + MIDI shortcuts (`shortcuts.json`; default keys built in).
    shortcuts: shortcuts::Shortcuts,
    /// Control Monitor panel: incoming messages, mappings, addresses.
    ctl_mon: control_monitor::ControlMonitor,
    /// MIDI devices and feedback.
    midi: shortcuts::MidiState,
    dmx_in: shortcuts::DmxInState,
    gamepad: shortcuts::GamepadState,
    takeover: takeover::TakeoverState,
    senders: senders::SendersState,
    osc_query: osc_query::OscQueryState,
    mixer: mixer_ui::MixerState,
    lasers: laser::Lasers,
    /// Show cues: armed cue, running fade.
    cue_state: cues_ui::CueState,
    /// The playing timeline (transport, what it put on which layer).
    tl_run: timeline_run::TimelineRun,
    bin_run: bin_run::BinRun,
    /// Timeline › Render running.
    show_render: Option<show_render::ShowRender>,
    /// Timeline proxies (PROXY, Make proxies).
    proxies: proxies::Proxies,
    /// Timeline panel view (zoom, scroll, selection, drags).
    tl_view: timeline_ui::TimelineView,
    /// SMPTE 1 / 2 timecode inputs.
    smpte: smpte::SmpteState,
    midi_clock: midi_clock::MidiClockState,
    tc_out: timecode_out::TimecodeOutState,
    /// Shortcuts › Edit Keyboard / MIDI (learn mode) when on.
    learn: Option<shortcuts::Learn>,
    /// Ableton Link (created the first time it is switched on).
    link: Option<lavmfx_io::link::Link>,
    /// Last tempo tap (the TAP button flashes).
    tap_flash: Option<Instant>,
    /// Tempo nudge held: by a key, MIDI or OSC, or a button on screen this
    /// frame (toolbar or Clock panel); `apply_nudge` uses it after the panels.
    nudge: lavmfx_core::clock::NudgeHold,
    /// Beat detection: the input's onset count last frame; a beat this frame.
    beat_seen: u64,
    beat_now: bool,
    /// Signal bus outputs this frame (stepped before the parameter drive).
    pub(crate) signal_frame: lavmfx_core::signal::SignalFrame,
    /// What each signal link last saw ([`lavmfx_core::signal::links`]).
    /// Panel buttons held down by a key: (key, address).
    held_keys: Vec<(egui::Key, String)>,
    pub(crate) link_run: lavmfx_core::signal::links::LinkRun,
    link_params: signals_ui::LinkParams,
    /// RESYNC was pressed: restart LFOs and sequencers on the next step.
    pub(crate) resync_signals: bool,
    /// Event parameters pressed since the last frame ([`lavmfx_core::trigger`]),
    /// read once here for the signal bus and Slice Chase.
    pub(crate) fired: Vec<lavmfx_core::Id>,
    /// Parameters gesture loopers record, as the drive left them last frame.
    tapped: Vec<(lavmfx_core::Id, f64)>,
    /// Autopilot changes waiting for the next detected beat:
    /// (layer, column, clip, beats after which it changes anyway).
    beat_launch: Vec<(usize, usize, lavmfx_core::Id, f64)>,
    /// Cue jumps waiting for their clip to start: (layer, clip, seconds, asked).
    cue_seek: Vec<(usize, lavmfx_core::Id, f64, Instant)>,
    /// OSC in / out and the REST webserver.
    remote: remote::Remote,
}

/// Screenshot hooks: add effect `name`, or `name=/its/file`, to a chain.
fn debug_add_effect(comp: &mut Composition, to: FxTarget, name: &str) {
    let (name, file) = name.split_once('=').unwrap_or((name, ""));
    comp.add_effect(to, name.trim(), None);
    let last = comp.effects_mut(to).and_then(|c| c.last_mut());
    if let Some(lavmfx_core::Param::Text(t)) = last.and_then(|e| e.params.get_mut(lavmfx_core::effects::FILE_KEY)) {
        t.value = file.into();
    }
}

impl LavmfxApp {
    pub fn new(cc: &eframe::CreationContext<'_>, open: Vec<PathBuf>, show_output: bool) -> anyhow::Result<Self> {
        let gpu = cc.wgpu_render_state.clone().context("wgpu renderer not available")?;
        prof::start_watchdog();
        {
            let i = gpu.adapter.get_info();
            log::info!(
                "GPU: {} ({:?}, driver {} {})",
                i.name,
                i.backend,
                i.driver,
                i.driver_info
            );
        }
        let outputs = Outputs::new(&gpu, (1920, 1080));
        let mut compositor = Compositor::new(&gpu.device, COMP_SIZE.0, COMP_SIZE.1);
        let comp_tex = gpu.renderer.write().register_native_texture(
            &gpu.device,
            compositor.view(),
            eframe::wgpu::FilterMode::Linear,
        );
        let mut preview_comp = Compositor::new(&gpu.device, preview::PREVIEW_SIZE.0, preview::PREVIEW_SIZE.1);
        let preview_tex = gpu.renderer.write().register_native_texture(
            &gpu.device,
            preview_comp.view(),
            eframe::wgpu::FilterMode::Linear,
        );
        // Text never spills over neighbouring widgets: it ends in "…"
        // (paragraphs opt in to wrapping with `Label::wrap`).
        // Theme (`theme.rs`; re-applied when Preferences › Appearance changes).
        let prefs = prefs::Preferences::load();
        prefs.apply_globals();
        isf_host::reload(&prefs.folders.isf_shaders);
        prefs.ndi.apply_runtime_dir();
        let isf = isf_host::IsfHost::new();
        compositor.set_isf_library(isf.lib.clone());
        preview_comp.set_isf_library(isf.lib.clone());
        let ffgl = ffgl_host::Ffgl::start(&gpu.adapter.get_info().name);
        let scan = ffgl.reload(&prefs.folders.ffgl_plugins);
        // Debug screenshots load plugins at start: wait for the catalogue.
        if std::env::var_os("LAVMFX_SCREENSHOT").is_some() {
            let _ = scan.join();
        }
        compositor.set_external_fx(ffgl.clone());
        preview_comp.set_external_fx(ffgl.clone());
        cc.egui_ctx.set_fonts(theme::fonts());
        theme::apply(&cc.egui_ctx, &prefs.appearance);
        let gpu_summary = lavmfx_render::adapter_summary(&gpu.adapter);
        let native_bc = gpu.device.features().contains(lavmfx_render::WANTED_FEATURES);
        log::info!("GPU: {gpu_summary}");
        let gpu_warning = gpu_check::check(&gpu);
        let sysload = {
            let i = gpu.adapter.get_info();
            crate::sysload::SysLoad::start(i.vendor, i.name)
        };
        if let Some((_, details)) = &gpu_warning {
            log::warn!("{details}");
        }

        let mut app = Self {
            comp: Composition::new("New Composition", 3, 8),
            path: None,
            clock: Clock::default(),
            gpu,
            compositor,
            isf,
            ffgl,
            live_out: crate::live_out::LiveOut::new(),
            rec: Default::default(),
            render_queue: Default::default(),
            comp_tex,
            outputs,
            screens_editor: None,
            monitors_polled: None,
            gpu_summary,
            gpu_warning,
            sysload,
            selected_clip: None,
            selection: BTreeSet::new(),
            clip_drag: None,
            status: String::new(),
            fps: FpsCounter::default(),
            playing: Vec::new(),
            opening: Vec::new(),
            outgoing: Vec::new(),
            selected_layer: None,
            layer_pins: Default::default(),
            group_pins: Default::default(),
            grid_pin: f32::NEG_INFINITY,
            grid_marquee: None,
            grid_origin: egui::Pos2::ZERO,
            selected_group: None,
            reveal: None,
            focus_tab: None,
            selected_signal: None,
            rename: None,
            group_bands: Vec::new(),
            grid_view: egui::Rect::NOTHING,
            resume: HashMap::new(),
            launched_column: None,
            swept_clips: Default::default(),
            swept_column: None,
            swept_group: None,
            thumbs: Thumbs::new(),
            waves: crate::waves::Waves::new(),
            clipboard: Default::default(),
            started: Instant::now(),
            last_tick: Instant::now(),
            last_wall_dt: 0.0,
            last_stats: Instant::now(),
            slot_rects: Vec::new(),
            header_rects: Vec::new(),
            bin_views: Default::default(),
            bin_keys: None,
            bin_nav: None,
            bin_drops: Default::default(),
            surfaces: Default::default(),
            selected_bin_clip: None,
            clip_panel_bin: None,
            picker: None,
            stack_picker: None,
            schedule: Default::default(),
            pending_drop: None,
            drag: None,
            native_bc,
            dock: dock::preset("Default"),
            dock_later: Vec::new(),
            followed: (None, None),
            dock_drawing: false,
            view: dock::ViewOptions::default(),
            prefs,
            prefs_win: Default::default(),
            about_open: false,
            audio: Default::default(),
            prefs_dirty: None,
            theme_applied: None,
            test_card_shown: None,
            media: None,
            chase: Default::default(),
            quit_dialog: false,
            updater: updater::Updater::new(),
            quit_ok: false,
            quit_after_save: false,
            saved_key: None,
            restore_view: false,
            saved_job: None,
            layout_saved: String::new(),
            layout_checked: Instant::now(),
            layout_name: None,
            layout_keeps_look: false,
            history: Default::default(),
            history_poke: None,
            history_job: None,
            launch_queue: Vec::new(),
            launch_deck: None,
            shortcuts: shortcuts::Shortcuts::load(),
            ctl_mon: Default::default(),
            midi: Default::default(),
            dmx_in: Default::default(),
            gamepad: Default::default(),
            takeover: Default::default(),
            senders: Default::default(),
            osc_query: Default::default(),
            mixer: Default::default(),
            lasers: Default::default(),
            cue_state: Default::default(),
            tl_run: Default::default(),
            bin_run: Default::default(),
            show_render: None,
            proxies: Default::default(),
            tl_view: Default::default(),
            smpte: Default::default(),
            midi_clock: Default::default(),
            tc_out: Default::default(),
            learn: None,
            link: None,
            tap_flash: None,
            nudge: Default::default(),
            beat_seen: 0,
            beat_now: false,
            signal_frame: Default::default(),
            held_keys: Vec::new(),
            link_run: Default::default(),
            link_params: Default::default(),
            resync_signals: false,
            fired: Vec::new(),
            tapped: Vec::new(),
            beat_launch: Vec::new(),
            cue_seek: Vec::new(),
            remote: Default::default(),
            layer_drag: None,
            comp_picker: None,
            save_picker: None,
            import_report: None,
            preview_comp,
            preview_fx: None,
            preview_fx_on: false,
            preview_fx_keep: false,
            preview_tex,
            preview_route_tex: Vec::new(),
            preview: None,
            preview_opening: None,
            last_dt: 0.0,
            comp_secs: 0.0,
            fft_external: lavmfx_core::fft::SILENT,
            fft_channels: [lavmfx_core::fft::SILENT; lavmfx_core::fft::MAX_CHANNELS],
            fft_levels: Default::default(),
            fft_followers: Vec::new(),
            fft_panel_shown: false,
            layer_rows: Vec::new(),
        };
        match dock::load_current() {
            Some(l) => app.apply_layout(l),
            // No saved layout: the default one's composition monitor.
            None => app.apply_preset("Default"),
        }
        app.layout_saved = dock::to_json(&app.dock, app.view);
        if show_output && !app.outputs.is_on() {
            app.outputs.set_mode(OutputMode::Windowed(0));
        }
        app.mark_saved();
        // Debug: `LAVMFX_SCREENSHOT_TESTCARD=1` starts with Show Test Card on.
        if std::env::var_os("LAVMFX_SCREENSHOT").is_some() && std::env::var_os("LAVMFX_SCREENSHOT_TESTCARD").is_some() {
            app.outputs.test_card = true;
        }
        match open.as_slice() {
            [] => {}
            // A composition; a folder becomes a folder clip like a media file.
            [p] if !lavmfx_media::is_media_file(p) && !p.is_dir() => app.load(p),
            files => {
                for (li, p) in files.iter().enumerate() {
                    while app.comp.layers.len() <= li {
                        app.comp.add_layer();
                    }
                    app.put_file(p, (li, 0));
                }
                // Debug: `LAVMFX_SCREENSHOT_SOURCE="Lines"` / `LAVMFX_SCREENSHOT_FXCLIP="Invert RGB"` put a
                // source clip / effect clip on new top layers (column 1).
                for (var, effect) in [("LAVMFX_SCREENSHOT_SOURCE", false), ("LAVMFX_SCREENSHOT_FXCLIP", true)] {
                    if let Ok(name) = std::env::var(var) {
                        app.comp.add_layer();
                        let li = app.comp.layers.len() - 1;
                        let ids = &mut app.comp.ids;
                        let clip = &mut app.comp.layers[li].clips[0];
                        let ok = if effect {
                            clip.load_effect_clip(ids, &name)
                        } else {
                            clip.load_source(ids, &name)
                        };
                        if !ok {
                            log::warn!("{var}: unknown {name}");
                        }
                    }
                }
                app.launch_column(0);
                app.select_only((0, 0));
                if std::env::var_os("LAVMFX_SCREENSHOT").is_some() {
                    app.preview_clip(0, 0); // so self-screenshots show the preview monitor
                    // Debug: `LAVMFX_SCREENSHOT_AUDIOFX="LowPass:Frequency=0.3,Flanger:Depth=1"` adds
                    // audio effects (with values) to Layer 1 (`LAVMFX_SCREENSHOT_AUDIOFX_COMP=1`: the composition).
                    if let Ok(list) = std::env::var("LAVMFX_SCREENSHOT_AUDIOFX") {
                        for item in list.split(',') {
                            let mut it = item.split(':');
                            let name = it.next().unwrap_or("").trim();
                            let Some(mut e) = lavmfx_core::AudioEffect::new(&mut app.comp.ids, name) else {
                                log::warn!("LAVMFX_SCREENSHOT_AUDIOFX: unknown {name}");
                                continue;
                            };
                            for kv in it.next().unwrap_or("").split(';').filter(|s| !s.is_empty()) {
                                let (k, v) = kv.split_once('=').unwrap_or((kv, "1"));
                                match e.params.get_mut(k.trim()) {
                                    Some(lavmfx_core::Param::Range(r)) => r.set(v.trim().parse().unwrap_or(r.value)),
                                    Some(lavmfx_core::Param::Bool(b)) => b.value = v.trim() == "1",
                                    _ => log::warn!("LAVMFX_SCREENSHOT_AUDIOFX: {name} has no {k}"),
                                }
                            }
                            // `LAVMFX_SCREENSHOT_AUDIOFX_COMP=1`: on the composition instead.
                            let track = if std::env::var_os("LAVMFX_SCREENSHOT_AUDIOFX_COMP").is_some() {
                                app.comp.audio.as_mut()
                            } else {
                                app.comp.layers.first_mut().and_then(|l| l.audio.as_mut())
                            };
                            if let Some(a) = track {
                                a.effects.push(e);
                            }
                        }
                    }
                    // Debug: `LAVMFX_SCREENSHOT_COMPFX="Shift RGB"` adds composition effects.
                    if let Ok(list) = std::env::var("LAVMFX_SCREENSHOT_COMPFX") {
                        for name in list.split(',') {
                            app.comp.add_effect(FxTarget::Composition, name.trim(), None);
                        }
                    }
                    // Debug: `LAVMFX_SCREENSHOT_AO=input|output|points|handles|masks|inmask|bezier|shapes|shapes-input` opens the
                    // Advanced Output editor embedded in the main window, with a
                    // corner-pinned + warped second slice. Use a scratch
                    // XDG_CONFIG_HOME: the setup is saved.
                    // Debug: `LAVMFX_SCREENSHOT_POINTER=1` turns on Output › Show Mouse
                    // Pointer with the output windows embedded (in the screenshot);
                    // with `LAVMFX_SCREENSHOT_WHEEL=x,y` over the composition monitor (a preview monitor set to Composition).
                    if std::env::var_os("LAVMFX_SCREENSHOT_POINTER").is_some() {
                        cc.egui_ctx.set_embed_viewports(true);
                        app.outputs.show_pointer = true;
                    }
                    if let Some(v) = std::env::var_os("LAVMFX_SCREENSHOT_AO") {
                        cc.egui_ctx.set_embed_viewports(true);
                        app.open_screens_editor();
                        app.screens_debug(&v.to_string_lossy());
                    }
                    // Debug: `LAVMFX_SCREENSHOT_SLICES=1`: three demo slices (left third,
                    // a tilted quad, a small one) without opening the editor.
                    if std::env::var_os("LAVMFX_SCREENSHOT_SLICES").is_some() {
                        let comp = app.comp.resolution();
                        let (w, h) = (comp.0 as f32, comp.1 as f32);
                        let mut a = lavmfx_core::output::AdvancedOutput::with_default_screen(comp);
                        a.screens[0].slices[0].input = lavmfx_core::output::rect(0.0, 0.0, w / 3.0, h);
                        let i = a.add_slice(0, comp);
                        a.screens[0].slices[i].input = [
                            [w * 0.45, h * 0.1],
                            [w * 0.9, h * 0.2],
                            [w * 0.85, h * 0.6],
                            [w * 0.5, h * 0.5],
                        ];
                        let j = a.add_slice(0, comp);
                        a.screens[0].slices[j].input = lavmfx_core::output::rect(w * 0.55, h * 0.7, w * 0.3, h * 0.2);
                        // Outputs where the inputs are (screen = composition size).
                        for sl in &mut a.screens[0].slices {
                            sl.output = sl.input;
                        }
                        // `LAVMFX_SCREENSHOT_SLICES=layer`: slice 1 reads Layer 1;
                        // `LAVMFX_SCREENSHOT_BYPASS=1` bypasses Layer 1.
                        if std::env::var("LAVMFX_SCREENSHOT_SLICES").is_ok_and(|v| v == "layer") {
                            a.screens[0].slices[0].input_source = lavmfx_core::sources::RouteTarget::Layer(0);
                        }
                        if std::env::var_os("LAVMFX_SCREENSHOT_BYPASS").is_some()
                            && let Some(l) = app.comp.layers.first_mut()
                        {
                            l.bypassed.value = true;
                        }
                        app.outputs.setup = a;
                    }
                    // Debug: `LAVMFX_SCREENSHOT_LAYOUT="Big Monitor"` starts in that built-in
                    // layout (View › Layouts).
                    if let Ok(name) = std::env::var("LAVMFX_SCREENSHOT_LAYOUT") {
                        if dock::PRESETS.contains(&name.as_str()) {
                            app.apply_preset(&name);
                        } else {
                            log::warn!("LAVMFX_SCREENSHOT_LAYOUT: unknown layout {name}");
                        }
                    }
                    // Debug: `LAVMFX_SCREENSHOT_NODASH=1` hides the dashboards.
                    if std::env::var_os("LAVMFX_SCREENSHOT_NODASH").is_some() {
                        app.view.dashboards = false;
                    }
                    // Debug: `LAVMFX_SCREENSHOT_SOURCES=1` brings the Sources tab to the front.
                    // `=effects` / `=layer` / `=composition`: that tab instead; `=fft`: the
                    // External FFT panel (added next to the Effects browser).
                    match std::env::var("LAVMFX_SCREENSHOT_SOURCES").as_deref() {
                        Ok("effects") => dock::focus_tab(&mut app.dock, dock::Tab::Effects),
                        Ok("fft") => {
                            dock::add_external_fft_tab(&mut app.dock);
                            dock::focus_tab(&mut app.dock, dock::Tab::ExternalFft);
                        }
                        // `=fft-side`: the External FFT panel in the Clip panel's (tall) column.
                        Ok("fft-side") => {
                            if let Some(p) = app.dock.find_tab(&dock::Tab::Clip) {
                                app.dock[p.surface][p.node].append_tab(dock::Tab::ExternalFft);
                            }
                            dock::focus_tab(&mut app.dock, dock::Tab::ExternalFft);
                        }
                        Ok("layer") => dock::focus_tab(&mut app.dock, dock::Tab::Layer),
                        // `=panels`: the Layer, Group, Composition and Clip panels as four tall
                        // columns, with layers 1 and 2 grouped; `=panels-fx`: Effects on top in the Layer panel;
                        // `=panels-groups`: layers 3 and 4 a second group.
                        Ok(v @ ("panels" | "panels-fx" | "panels-groups")) => {
                            if v == "panels-fx" {
                                let order = ["Effects", "Dashboard", "Layer", "Audio"];
                                let order = order.map(str::to_owned).to_vec();
                                app.comp.view_state.orders.insert("Layer".into(), order);
                                app.restore_view = true;
                            }
                            app.selected_group = Some(app.comp.new_group(&[0, 1], "Group 1"));
                            if v == "panels-groups" && app.comp.layers.len() >= 4 {
                                app.comp.new_group(&[2, 3], "Foreground");
                            }
                            app.dock = dock::columns(&[
                                dock::Tab::Layer,
                                dock::Tab::Group,
                                dock::Tab::Composition,
                                dock::Tab::Clip,
                            ]);
                            // The Clip panel's Autopilot open.
                            let id = app.comp.layers[0].clips[0].id;
                            let open = (format!("Clip/{:?}", ("clip-autopilot", id)), true);
                            app.comp.view_state.folds.extend([open.clone()]);
                            widgets::load_folds(&cc.egui_ctx, &[open].into());
                        }
                        // `=previews`: a second preview monitor showing layer 1;
                        // `=previews-selected`: the selected layer (layer 2 selected).
                        Ok(v @ ("previews" | "previews-selected")) => {
                            dock::open_new_preview(&mut app.dock);
                            app.view.preview_sources[1] = if v == "previews" {
                                dock::PreviewSource::Layer(0)
                            } else {
                                app.selected_layer = Some(1.min(app.comp.layers.len().saturating_sub(1)));
                                dock::PreviewSource::SelectedLayer
                            };
                        }
                        // `=control-in` / `=control-mappings` / `=control-addresses`: the
                        // Control Monitor in that view (addresses filtered to "opacity").
                        Ok(v @ ("control-in" | "control-mappings" | "control-addresses")) => {
                            if let Some(p) = app.dock.find_tab(&dock::Tab::Clip) {
                                app.dock[p.surface][p.node].append_tab(dock::Tab::ControlMonitor);
                            }
                            dock::focus_tab(&mut app.dock, dock::Tab::ControlMonitor);
                            let filter = if v == "control-addresses" { "opacity" } else { "" };
                            app.ctl_mon.debug_show(v.chars().nth(8).unwrap_or('i'), filter);
                        }
                        // `=takeover`: a MIDI fader that waits for layer 1's opacity and
                        // master, and the MIDI learn window (nothing is saved).
                        Ok("takeover") => {
                            dock::focus_tab(&mut app.dock, dock::Tab::Layer);
                            app.selected_layer = Some(0);
                            app.debug_takeover();
                        }
                        // `=senders`: the Senders panel with one of each kind (OSC off, MIDI
                        // to no output, DMX to this computer).
                        Ok("senders") => app.debug_senders(),
                        // `=osc-query`: the OSC Query panel reading the server at
                        // `LAVMFX_SCREENSHOT_OSCQ=ip:port`, its first folder made into controls.
                        Ok("osc-query") => app.debug_osc_query(),
                        // `=mixer`: the Mixer panel with layer 1 → layer 2 part way over.
                        Ok("mixer") => app.debug_mixer(),
                        // `=clock`: the Clock panel, beside the External FFT panel;
                        // `=clock-side`: in the Clip panel's (tall) column.
                        Ok("clock") => {
                            dock::toggle_tab(&mut app.dock, dock::Tab::Clock);
                            dock::focus_tab(&mut app.dock, dock::Tab::Clock);
                        }
                        Ok("clock-side") => {
                            if let Some(p) = app.dock.find_tab(&dock::Tab::Clip) {
                                app.dock[p.surface][p.node].append_tab(dock::Tab::Clock);
                            }
                            dock::focus_tab(&mut app.dock, dock::Tab::Clock);
                        }
                        Ok("smpte") => {
                            dock::toggle_tab(&mut app.dock, dock::Tab::Smpte);
                            dock::focus_tab(&mut app.dock, dock::Tab::Smpte);
                        }
                        // `=marks`: layer 1's master with three snap marks, in MIDI learn mode.
                        Ok("marks") => {
                            dock::focus_tab(&mut app.dock, dock::Tab::Layer);
                            app.selected_layer = Some(0);
                            for m in [0.25, 0.5, 0.75] {
                                app.comp.layers[0].master.add_mark(m);
                            }
                            app.start_learn(shortcuts::LearnKind::Midi);
                        }
                        // `=layers`: the Layer panel plus a second one pinned to layer 2.
                        Ok("layers") => {
                            dock::focus_tab(&mut app.dock, dock::Tab::Layer);
                            dock::open_new_layer_panel(&mut app.dock);
                            app.layer_pins[1] = app.comp.layers.get(1).map(|l| l.id);
                            app.selected_layer = Some(0);
                        }
                        // `=timeline`: the Timeline panel in place of the clip grid (with
                        // `LAVMFX_SCREENSHOT_TIMELINE` it shows the demo show).
                        Ok("timeline") => {
                            if let Some(p) = app.dock.find_tab(&dock::Tab::Clips) {
                                app.dock[p.surface][p.node].append_tab(dock::Tab::Timeline);
                            }
                            dock::focus_tab(&mut app.dock, dock::Tab::Timeline);
                        }
                        // `=signals`: the Signals panel next to the Clip panel, with a value, a
                        // formula reading it and a broken formula; layer 1's master follows both
                        // (the value within 20..75 %). The value goes from 0.2 to 0.8, in the Signal Editor.
                        Ok("signals") => {
                            if let Some(p) = app.dock.find_tab(&dock::Tab::Clip) {
                                app.dock[p.surface][p.node].append_tab(dock::Tab::Signals);
                            }
                            dock::focus_tab(&mut app.dock, dock::Tab::Signals);
                            dock::focus_tab(&mut app.dock, dock::Tab::Layer);
                            use lavmfx_core::signal::NodeKind;
                            let s = &mut app.comp.signals;
                            let v = s.add_value(&mut app.comp.ids, 0.6);
                            let _ = s.rename(v, "Fader");
                            let f = s.add(
                                &mut app.comp.ids,
                                NodeKind::Expr {
                                    formula: "fader * 0.5 + sin($BEATS * pi) * 0.25".into(),
                                },
                            );
                            s.add(
                                &mut app.comp.ids,
                                NodeKind::Expr {
                                    formula: "nope + 1".into(),
                                },
                            );
                            if let Some(l) = app.comp.layers.first_mut() {
                                let inp = l.master.inputs.get_or_insert_with(Default::default);
                                inp.bind(v);
                                inp.bind(f);
                                inp.bindings[0].transform.set_low(0.2, 0.0, 1.0);
                                inp.bindings[0].transform.set_high(0.75, 0.0, 1.0);
                            }
                            if let Some(NodeKind::Value { value }) = s.node_mut(v).map(|n| &mut n.kind) {
                                value.set_limits(0.2, 0.8);
                            }
                            app.selected_signal = Some(v);
                            dock::open_signal_editor(&mut app.dock);
                            app.selected_layer = Some(0);
                        }
                        // `=lfo`: the Signals panel with a sine LFO driving layer 1's master,
                        // a square, a drawn curve recording the sine (shown in the Signal Editor), a
                        // value and a formula: the compact list above the editor.
                        Ok("lfo") => {
                            if let Some(p) = app.dock.find_tab(&dock::Tab::Clip) {
                                app.dock[p.surface][p.node].append_tab(dock::Tab::Signals);
                            }
                            dock::focus_tab(&mut app.dock, dock::Tab::Signals);
                            use lavmfx_core::signal::NodeKind;
                            use lavmfx_core::signal::lfo::{Lfo, Unit, Wave};
                            let ids = &mut app.comp.ids;
                            let s = &mut app.comp.signals;
                            let l = Lfo::new(ids);
                            let sine = s.add(ids, NodeKind::Lfo(Box::new(l)));
                            let mut sq = Lfo::new(ids);
                            sq.wave = Wave::Square;
                            sq.unit = Unit::Seconds;
                            sq.length.set(0.5);
                            sq.width.set(0.3);
                            s.add(ids, NodeKind::Lfo(Box::new(sq)));
                            let mut cv = Lfo::new(ids);
                            cv.wave = Wave::Curve;
                            cv.curve.move_point(1, 1.0, 0.2);
                            cv.curve.insert(0.3, 0.9);
                            cv.length.set(8.0);
                            cv.record(sine);
                            let cv = s.add(ids, NodeKind::Lfo(Box::new(cv)));
                            let v = s.add_value(ids, 0.4);
                            let _ = s.rename(v, "Fader");
                            s.add(
                                ids,
                                NodeKind::Expr {
                                    formula: "fader * lfo_1".into(),
                                },
                            );
                            // The curve LFO (recording the sine) in the Signal Editor.
                            app.selected_signal = Some(cv);
                            dock::open_signal_editor(&mut app.dock);
                            if let Some(l) = app.comp.layers.first_mut() {
                                l.master.inputs.get_or_insert_with(Default::default).bind(sine);
                            }
                            app.selected_layer = Some(0);
                        }
                        // `=math`: FFT Low and an LFO in a math signal, in the Signal Editor.
                        Ok("math") => {
                            use lavmfx_core::signal::math::{Op, Operand, Step};
                            use lavmfx_core::signal::{NodeKind, fft_id, lfo::Lfo};
                            if let Some(p) = app.dock.find_tab(&dock::Tab::Clip) {
                                app.dock[p.surface][p.node].append_tab(dock::Tab::Signals);
                            }
                            dock::focus_tab(&mut app.dock, dock::Tab::Signals);
                            let l = Lfo::new(&mut app.comp.ids);
                            let l = app.comp.signals.add(&mut app.comp.ids, NodeKind::Lfo(Box::new(l)));
                            app.add_math(fft_id(lavmfx_core::fft::TrackId::Low));
                            let id = app.selected_signal.unwrap_or_default();
                            if let Some(NodeKind::Math(m)) = app.comp.signals.node_mut(id).map(|n| &mut n.kind) {
                                m.steps = [Op::Multiply, Op::Average, Op::Invert, Op::Smooth, Op::Fall]
                                    .map(Step::new)
                                    .into();
                                m.steps[0].by = Operand::Number(1.5);
                                m.steps[1].by = Operand::Signal(l);
                                m.steps[2].on = false;
                            }
                        }
                        // `=seq`: a step sequencer in the Signal Editor below the list: 16 steps with
                        // two skipped, a gliding number track (driving layer 1's master), a bool
                        // track with a short gate, an index track and a rainbow colour track.
                        Ok("seq") => {
                            if let Some(p) = app.dock.find_tab(&dock::Tab::Clip) {
                                app.dock[p.surface][p.node].append_tab(dock::Tab::Signals);
                            }
                            dock::focus_tab(&mut app.dock, dock::Tab::Signals);
                            use lavmfx_core::signal::seq::{Fill, TrackKind};
                            let ids = &mut app.comp.ids;
                            let s = &mut app.comp.signals;
                            let q = s.add_sequencer(ids);
                            let b = s.add_track(ids, q, TrackKind::Bool);
                            let x = s.add_track(ids, q, TrackKind::Index);
                            let c = s.add_track(ids, q, TrackKind::Colour);
                            let names = ["Level", "Kick", "Pick", "Tint"];
                            let level = s.outputs()[1].id;
                            for (id, name) in [Some(level), b, x, c].into_iter().zip(names) {
                                if let Some(id) = id {
                                    let _ = s.rename(id, name);
                                }
                            }
                            if let Some(sq) = s.sequencer_mut(q) {
                                sq.set_skip(6, true);
                                sq.set_skip(7, true);
                                let steps = sq.steps;
                                for (k, t) in sq.tracks.iter_mut().enumerate() {
                                    match k {
                                        0 => {
                                            t.fill(Fill::Ramp, steps, 0);
                                            t.glide = lavmfx_core::drive::Curve::Smooth;
                                        }
                                        1 => {
                                            for i in [0, 3, 4, 8, 11, 12, 14] {
                                                t.set(i, 1.0);
                                            }
                                            t.gate = 0.5;
                                        }
                                        2 => {
                                            t.count = 4;
                                            t.fill(Fill::Random, steps, 7);
                                        }
                                        _ => t.fill(Fill::Ramp, steps, 0),
                                    }
                                }
                            }
                            app.selected_signal = Some(q);
                            dock::open_signal_editor(&mut app.dock);
                            if let Some(l) = app.comp.layers.first_mut() {
                                l.master.inputs.get_or_insert_with(Default::default).bind(level);
                            }
                            // With `LAVMFX_SCREENSHOT_COMPFX=Colorize`: its colour follows Tint.
                            if let (Some(v), Some(tint)) = (app.comp.video.as_mut(), c) {
                                for e in &mut v.effects {
                                    for p in e.params.values_mut() {
                                        if let lavmfx_core::Param::Color(p) = p {
                                            p.inputs.get_or_insert_with(Default::default).bind(tint);
                                        }
                                    }
                                }
                            }
                            app.selected_layer = Some(0);
                        }
                        // `=looper`: two gesture loopers: one with a two-bar take (a drawn swell)
                        // playing from the next bar, shown in the Signal Editor; one recording
                        // layer 1's master, which follows it.
                        Ok("looper") => {
                            if let Some(p) = app.dock.find_tab(&dock::Tab::Clip) {
                                app.dock[p.surface][p.node].append_tab(dock::Tab::Signals);
                            }
                            dock::focus_tab(&mut app.dock, dock::Tab::Signals);
                            use lavmfx_core::signal::NodeKind;
                            use lavmfx_core::signal::looper::{Looper, RES, Source};
                            let ids = &mut app.comp.ids;
                            let mut a = Looper::new(ids);
                            let n = (8.0 * RES) as usize;
                            a.data = (0..n)
                                .map(|k| {
                                    let x = k as f32 / n as f32;
                                    (0.5 - 0.45 * (x * std::f32::consts::TAU).cos())
                                        * (0.6 + 0.4 * (x * 9.0).sin().abs())
                                })
                                .collect();
                            a.bars = 2;
                            lavmfx_core::trigger::fire(a.play.id);
                            let a = app.comp.signals.add(ids, NodeKind::Looper(Box::new(a)));
                            let mut b = Looper::new(ids);
                            let master = app.comp.layers.first().map(|l| l.master.id);
                            if let Some(m) = master {
                                b.source = Source::Param {
                                    id: m,
                                    label: "/composition/layers/1/master".into(),
                                };
                            }
                            let b = app.comp.signals.add(ids, NodeKind::Looper(Box::new(b)));
                            if let Some(l) = app.comp.layers.first_mut() {
                                l.master.inputs.get_or_insert_with(Default::default).bind(b);
                            }
                            app.selected_signal = Some(a);
                            dock::open_signal_editor(&mut app.dock);
                            app.selected_layer = Some(0);
                        }
                        // `=surface` / `=surface-edit`: a control panel with every kind of control
                        // below the grid; layer 1's master follows its slider. `-edit`: in edit
                        // mode with the slider's settings open.
                        Ok(v @ ("surface" | "surface-edit")) => app.surface_shot(v == "surface-edit"),
                        // `=cues`: the Parameter Cues panel next to the Clip panel, with a base look,
                        // a recorded cue (armed, values shown) and a slow recall running.
                        Ok("cues") => {
                            if let Some(p) = app.dock.find_tab(&dock::Tab::Clip) {
                                app.dock[p.surface][p.node].append_tab(dock::Tab::Cues);
                            }
                            dock::focus_tab(&mut app.dock, dock::Tab::Cues);
                            let sel = app.control_selection();
                            let look = lavmfx_core::showcues::base_look(&mut app.comp, &sel);
                            let i = app.comp.cuelist.add(look);
                            app.comp.cuelist.cues[i].name = "Base look".into();
                            let j = app.comp.cuelist.add(Vec::new());
                            let cue = &mut app.comp.cuelist.cues[j];
                            cue.name = "Dark verse".into();
                            cue.fade = 30.0;
                            use lavmfx_core::showcues::CueValue;
                            cue.set("/composition/layers/1/video/opacity", CueValue::Float(0.25));
                            cue.set("/composition/master", CueValue::Float(0.6));
                            cue.set("/composition/layers/2/bypassed", CueValue::Bool(true));
                            let id = cue.id;
                            app.cue_state.armed = Some(id);
                            app.cue_state.open = Some(id);
                            app.recall_cue(j);
                        }
                        Ok("composition") => dock::focus_tab(&mut app.dock, dock::Tab::Composition),
                        Ok(_) => dock::focus_tab(&mut app.dock, dock::Tab::Sources),
                        Err(_) => {}
                    }
                    // Debug: `LAVMFX_SCREENSHOT_AUDITION="Kaleidoscope"` tries an effect on the preview.
                    if let Ok(name) = std::env::var("LAVMFX_SCREENSHOT_AUDITION") {
                        app.audition_effect(effects_ui::FxDrop {
                            effect: name,
                            preset: None,
                        });
                    }
                    // Debug: `LAVMFX_SCREENSHOT_RECORD=secs` records that long from the start;
                    // `LAVMFX_SCREENSHOT_SNAPSHOT=1` saves a snapshot.
                    if let Some(secs) = std::env::var("LAVMFX_SCREENSHOT_RECORD")
                        .ok()
                        .and_then(|s| s.parse::<f64>().ok())
                    {
                        app.rec.debug_stop = Some(Instant::now() + std::time::Duration::from_secs_f64(secs));
                        app.toggle_recording();
                        log::info!("{}", app.status);
                    }
                    // Debug: `LAVMFX_SCREENSHOT_PREFS=1` opens Preferences (Defaults page).
                    // `LAVMFX_SCREENSHOT_PREFS=audio` / `video` / `dmx` / `midi` / `appearance` / `schedule` opens that page.
                    if let Some(v) = std::env::var_os("LAVMFX_SCREENSHOT_PREFS") {
                        app.prefs_win.open = true;
                        app.prefs_win.page = if v == "audio" {
                            prefs::Page::Audio
                        } else if v == "video" {
                            prefs::Page::Video
                        } else if v == "dmx" {
                            prefs::Page::Dmx
                        } else if v == "midi" {
                            prefs::Page::Midi
                        } else if v == "appearance" {
                            prefs::Page::Appearance
                        } else if v == "schedule" {
                            // `LAVMFX_SCREENSHOT_ICS=file.ics` imports that calendar first.
                            if let Some(text) =
                                std::env::var_os("LAVMFX_SCREENSHOT_ICS").and_then(|f| std::fs::read_to_string(f).ok())
                            {
                                let r = lavmfx_core::ics::import_local(&text);
                                app.prefs_win.schedule_msg =
                                    format!("Imported {}, skipped: {}", r.entries.len(), r.skipped.join("; "));
                                app.prefs.schedule.extend(r.entries);
                            }
                            prefs::Page::Schedule
                        } else {
                            prefs::Page::Defaults
                        };
                    }
                    // Debug: `LAVMFX_SCREENSHOT_FFT=1` drives Layer 1 + comp Master by External FFT,
                    // `=clip` by Layer / Composition FFT (clip audio), `=tracks` / `=editor` below.
                    if let Some(v) = std::env::var_os("LAVMFX_SCREENSHOT_FFT") {
                        use lavmfx_core::drive::Source;
                        let (l, c) = if v == "clip" {
                            (Source::LayerFft, Source::CompositionFft)
                        } else {
                            (Source::ExternalFft, Source::ExternalFft)
                        };
                        app.comp.layers[0].master.set_source(l);
                        app.comp.master.set_source(c);
                        if let Some(d) = app.comp.master.drive.as_mut() {
                            d.fft.threshold = 0.6; // shows the threshold line
                            if v != "clip" {
                                d.fft.channel = 2; // follows input channel 2
                            }
                        }
                        dock::focus_tab(&mut app.dock, dock::Tab::ExternalFft);
                        // `=tracks`: Layer 1 on Low, Speed on a track of its own (Kick), Master on a band of its
                        // own, with the Signals list; `=editor`: FFT Low in the Signal
                        // Editor, the panel closed, the list's tracks folded.
                        if v == "tracks" || v == "editor" {
                            use lavmfx_core::{fft::TrackId, signal::fft_id};
                            let low = fft_id(TrackId::Low);
                            app.comp.layers[0].master.follow_signal(low);
                            if let Some(kick) = app.comp.add_fft_track()
                                && let Some(c) = app.comp.fft_tracks.as_mut().and_then(|t| t.custom.first_mut())
                            {
                                c.name = "Kick".into();
                                (c.track.centre, c.track.gain, c.track.smooth) = (0.15, 1.2, 0.25);
                                c.track.fall = 0.2;
                                app.comp.speed.follow_signal(fft_id(kick));
                            }
                            if let Some(d) = app.comp.master.drive.as_mut() {
                                d.fft.channel = 0;
                                d.fft.threshold = 0.3;
                                d.fft.set_band(0.4, 0.6);
                            }
                            if v == "editor" {
                                dock::toggle_tab(&mut app.dock, dock::Tab::ExternalFft);
                                let folded = ("Signals/\"fft-tracks\"".to_owned(), false);
                                widgets::load_folds(&cc.egui_ctx, &[folded].into());
                            }
                            dock::toggle_tab(&mut app.dock, dock::Tab::Signals);
                            app.selected_signal = Some(low);
                            dock::open_signal_editor(&mut app.dock);
                        }
                    }
                    // Debug: `LAVMFX_SCREENSHOT_BPM=1` makes clip 1 a BPM Sync clip.
                    if std::env::var_os("LAVMFX_SCREENSHOT_BPM").is_some() {
                        let bpm = app.clock.bpm;
                        app.comp.layers[0].clips[0].set_transport_type(&mut app.comp.ids, 1, bpm);
                    }
                    // Debug: `LAVMFX_SCREENSHOT_SMPTE=3600` makes clip 1 an SMPTE 1 clip
                    // starting at that timecode (seconds) and opens the SMPTE panel.
                    if let Some(off) = std::env::var("LAVMFX_SCREENSHOT_SMPTE")
                        .ok()
                        .and_then(|v| v.parse::<f64>().ok())
                    {
                        let bpm = app.clock.bpm;
                        let clip = &mut app.comp.layers[0].clips[0];
                        clip.set_transport_type(&mut app.comp.ids, 2, bpm);
                        if let Some(lavmfx_core::Transport::Timeline(t)) = clip.transport.as_mut()
                            && let Some(o) = t.controls.smpteoffset.as_mut()
                        {
                            o.set(off);
                        }
                        if !dock::is_open(&app.dock, dock::Tab::Smpte) {
                            dock::toggle_tab(&mut app.dock, dock::Tab::Smpte);
                        }
                        dock::focus_tab(&mut app.dock, dock::Tab::Smpte);
                    }
                    // Debug: `LAVMFX_SCREENSHOT_FX="Kaleidoscope,Hue Rotate"` adds effects to clip 1
                    // (`Color LUT=/a/table.cube`: with its file).
                    if std::env::var_os("LAVMFX_SCREENSHOT_FX").is_some() {
                        // Layer Master: Timeline + triangle envelope (shows the editor).
                        let m = &mut app.comp.layers[0].master;
                        m.set_source(lavmfx_core::drive::Source::Timeline);
                        if let Some(md) = m.drive.as_mut() {
                            let mut e = lavmfx_core::drive::Envelope::default();
                            e.move_point(1, 1.0, 0.0);
                            e.insert(0.5, 1.0);
                            md.envelope = Some(e);
                        }
                    }
                    if let Ok(list) = std::env::var("LAVMFX_SCREENSHOT_FX") {
                        for name in list.split(',') {
                            debug_add_effect(&mut app.comp, FxTarget::Clip(0, 0), name);
                        }
                        // …and drives the clip's Transform › Scale by Timeline (shows the drive UI);
                        // `LAVMFX_SCREENSHOT_DRIVE="BPM Rate"` picks another source by its menu name.
                        if let Some(t) = app.comp.effects_mut(FxTarget::Clip(0, 0)).and_then(|c| c.get_mut(0))
                            && let Some(lavmfx_core::Param::Range(p)) = t.params.get_mut("Scale")
                        {
                            let source = std::env::var("LAVMFX_SCREENSHOT_DRIVE")
                                .ok()
                                .and_then(|n| lavmfx_core::drive::Source::ALL.iter().find(|(_, m)| *m == n))
                                .map_or(lavmfx_core::drive::Source::Timeline, |(s, _)| *s);
                            p.set_source(source);
                            if let Some(d) = p.drive.as_mut() {
                                (d.from, d.to) = (50.0, 150.0);
                                let mut e = lavmfx_core::drive::Envelope::default();
                                e.move_point(1, 1.0, 0.0);
                                e.insert(0.5, 1.0);
                                d.envelope = Some(e);
                            }
                        }
                    }
                }
                app.selected_layer = Some(0);
                // Debug: `LAVMFX_SCREENSHOT_LAYERFX="Invert RGB"` adds effects to layer 1.
                if std::env::var_os("LAVMFX_SCREENSHOT").is_some()
                    && let Ok(list) = std::env::var("LAVMFX_SCREENSHOT_LAYERFX")
                {
                    for name in list.split(',') {
                        debug_add_effect(&mut app.comp, FxTarget::Layer(0), name);
                    }
                    // All but the last folded.
                    if let Some(fx) = app.comp.effects_mut(FxTarget::Layer(0)) {
                        let last = fx.len().saturating_sub(1);
                        fx.iter_mut().take(last).for_each(|e| e.collapsed = true);
                    }
                }
                // Debug: `LAVMFX_SCREENSHOT_TOPFX="Radar"` adds effects to the top layer
                // (e.g. the `LAVMFX_SCREENSHOT_SOURCE` clip).
                if std::env::var_os("LAVMFX_SCREENSHOT").is_some()
                    && let Ok(list) = std::env::var("LAVMFX_SCREENSHOT_TOPFX")
                {
                    let top = app.comp.layers.len() - 1;
                    for name in list.split(',') {
                        app.comp.add_effect(FxTarget::Layer(top), name.trim(), None);
                    }
                }
                // Debug: `LAVMFX_SCREENSHOT_RENDER=1` renders clip 1 (after the FX hooks above).
                if std::env::var_os("LAVMFX_SCREENSHOT").is_some()
                    && std::env::var_os("LAVMFX_SCREENSHOT_RENDER").is_some()
                {
                    app.render_selected_clip();
                    log::info!("{}", app.status);
                }
                // …and the source clip is selected (its params in the Clip panel).
                if std::env::var_os("LAVMFX_SCREENSHOT_SOURCE").is_some()
                    && let Some(li) = app.comp.layers.iter().position(|l| {
                        matches!(
                            l.clips[0].source(),
                            Some(lavmfx_core::sources::ClipSource::Generator(_))
                        )
                    })
                {
                    app.select_only((li, 0));
                    app.selected_layer = Some(li);
                    dock::focus_tab(&mut app.dock, dock::Tab::Clip);
                    if std::env::var_os("LAVMFX_SCREENSHOT_PREVIEW_SOURCE").is_some() {
                        app.preview_clip(li, 0);
                    }
                    // `LAVMFX_SCREENSHOT_SOURCEFX="Hue Rotate,Blur"`: effects on the source clip.
                    if let Ok(list) = std::env::var("LAVMFX_SCREENSHOT_SOURCEFX") {
                        for name in list.split(',') {
                            app.comp.add_effect(FxTarget::Clip(li, 0), name.trim(), None);
                        }
                    }
                }
            }
        }
        // After the files: opening them selects their clip.
        app.debug_bin_hook();
        // Debug: `LAVMFX_SCREENSHOT_CHASE=1` opens the Slice Chase window (embedded);
        // `=demo` also adds a rule and a hand-made sequence over the current slices.
        if std::env::var_os("LAVMFX_SCREENSHOT").is_some()
            && let Some(v) = std::env::var_os("LAVMFX_SCREENSHOT_CHASE")
        {
            cc.egui_ctx.set_embed_viewports(true);
            if v == "demo" {
                app.chase_demo();
            }
            app.open_slice_chase();
        }
        // Debug: `LAVMFX_SCREENSHOT_ABOUT=1` opens Help › About LAVMFX….
        if std::env::var_os("LAVMFX_SCREENSHOT").is_some() && std::env::var_os("LAVMFX_SCREENSHOT_ABOUT").is_some() {
            app.about_open = true;
        }
        // `LAVMFX_SCREENSHOT_CHASE_PARAMS="Sequence=Columns;Trail=2"` sets chase effect params.
        if std::env::var_os("LAVMFX_SCREENSHOT").is_some()
            && let Ok(spec) = std::env::var("LAVMFX_SCREENSHOT_CHASE_PARAMS")
        {
            app.chase_debug_params(&spec);
        }
        // Debug: `LAVMFX_SCREENSHOT_CUES=1` sets three cue points on clip 1 and selects it.
        if std::env::var_os("LAVMFX_SCREENSHOT").is_some()
            && std::env::var_os("LAVMFX_SCREENSHOT_CUES").is_some()
            && let Some(c) = app.comp.layers.first_mut().and_then(|l| l.clips.first_mut())
        {
            for t in [1.0, 2.5, 4.0] {
                c.add_cue(t);
            }
            app.select_only((0, 0));
        }
        // Debug: `LAVMFX_SCREENSHOT_TRIM=1` sets in / out points on clip 1
        // (1 s to 4 s) and selects it.
        if std::env::var_os("LAVMFX_SCREENSHOT").is_some()
            && std::env::var_os("LAVMFX_SCREENSHOT_TRIM").is_some()
            && let Some(c) = app.comp.layers.first_mut().and_then(|l| l.clips.first_mut())
        {
            c.trim = Some(lavmfx_core::transport::Trim { start: 1.0, end: 4.0 });
            app.select_only((0, 0));
        }
        // Debug: `LAVMFX_SCREENSHOT_STACK=1` stacks the files loaded on the
        // command line (one per layer) into layer 1's clip 1, selects and
        // plays it, zoomed out so the Clip panel's Stack section shows.
        if std::env::var_os("LAVMFX_SCREENSHOT").is_some()
            && std::env::var_os("LAVMFX_SCREENSHOT_STACK").is_some()
            && !app.comp.layers.is_empty()
        {
            for li in 0..app.playing.len() {
                app.stop_layer_now(li);
            }
            let mut files = Vec::new();
            for l in app.comp.layers.iter_mut() {
                for c in l.clips.iter_mut() {
                    if let Some(p) = c.video_path() {
                        files.push(p.to_owned());
                        *c = lavmfx_core::Clip::empty(&mut app.comp.ids);
                    }
                }
            }
            app.comp.layers[0].clips[0].load_stack(&mut app.comp.ids, files);
            app.select_only((0, 0));
            app.trigger(0, 0);
            app.prefs.appearance.scale = 0.62;
        }
        // Debug: `LAVMFX_SCREENSHOT_TIMELINE=1` builds a show from layer 1's
        // first file (fading in over 0–2 s, to 4 s) and a Gradient dissolving
        // in over it (3–10 s, 1 s fade-in) on a track for layer 1, a parameter-cue mark at 3 s that
        // dims layer 1, and plays it. Layer 2 (no track) keeps its grid clip.
        // A number as the value starts everything that many seconds later.
        if std::env::var_os("LAVMFX_SCREENSHOT").is_some()
            && let Ok(v) = std::env::var("LAVMFX_SCREENSHOT_TIMELINE")
            && let Some(layer) = app.comp.layers.first()
        {
            let later = v.parse::<f64>().unwrap_or(0.0).max(0.0);
            use lavmfx_core::timeline::{TlClip, TlSource};
            let lid = layer.id;
            let file = layer.clips.iter().find_map(|c| c.video_path().map(str::to_owned));
            app.stop_layer_now(0);
            let tl = &mut app.comp.timeline;
            let t = tl.add_track(Some(lid));
            if let Some(f) = file {
                tl.add_clip(
                    t,
                    TlClip {
                        source: TlSource::File(f),
                        start: later,
                        length: 4.0,
                        fade_in: 2.0,
                        ..TlClip::default()
                    },
                );
            }
            tl.add_clip(
                t,
                TlClip {
                    source: TlSource::Generator("Gradient".into()),
                    start: 3.0 + later,
                    length: 7.0,
                    fade_in: 1.0,
                    ..TlClip::default()
                },
            );
            let c = app.comp.cuelist.add(Vec::new());
            let cue = &mut app.comp.cuelist.cues[c];
            cue.name = "Dim".into();
            cue.fade = 0.5;
            cue.set(
                "/composition/layers/1/video/opacity",
                lavmfx_core::showcues::CueValue::Float(0.5),
            );
            let cue_id = cue.id;
            app.comp.timeline.add_mark(3.0 + later, cue_id);
            // An animation lane: layer 2's opacity from 100 % to 20 % over 2–6 s.
            let l = app.comp.timeline.add_lane("/composition/layers/2/video/opacity");
            use lavmfx_core::showcues::{CueValue, Curve};
            let lane = &mut app.comp.timeline.lanes[l];
            lane.add_key(2.0 + later, CueValue::Float(1.0), Curve::Linear);
            lane.add_key(6.0 + later, CueValue::Float(0.2), Curve::Smooth);
            // `LAVMFX_SCREENSHOT_LANE_PICK=1` puts layer 1's first grid clip on the
            // track at 10 s, selects it and opens "+ Lane" (its parameters only).
            if std::env::var_os("LAVMFX_SCREENSHOT_LANE_PICK").is_some() {
                if let Some(ci) = app.comp.layers[0].clips.iter().position(|c| c.video_path().is_some()) {
                    app.timeline_add_grid_clips(t, 10.0 + later, &[(0, ci)]);
                }
                app.timeline_open_lane_pick();
            }
            // `LAVMFX_SCREENSHOT_PROXY=1` makes the show's proxies and turns PROXY on.
            if std::env::var_os("LAVMFX_SCREENSHOT_PROXY").is_some() {
                app.make_timeline_proxies();
                app.proxies.on = true;
                log::info!("{}", app.status);
            }
            // `LAVMFX_SCREENSHOT_RENDER_SHOW=1` renders the show instead of playing it.
            if std::env::var_os("LAVMFX_SCREENSHOT_RENDER_SHOW").is_some() {
                app.start_show_render();
                log::info!("{}", app.status);
            } else {
                app.timeline_play();
            }
        }
        // Debug: `LAVMFX_SCREENSHOT_MEDIA=1` opens the Media Manager (embedded).
        if std::env::var_os("LAVMFX_SCREENSHOT").is_some() && std::env::var_os("LAVMFX_SCREENSHOT_MEDIA").is_some() {
            cc.egui_ctx.set_embed_viewports(true);
            app.open_media_manager();
        }
        // Old layout pins (positions) fit the composition the app starts
        // with; one being opened takes them on its first frame.
        if !app.restore_view {
            app.take_layout_pins();
        }
        Ok(app)
    }

    // ------------------------------------------------------------- file ops

    fn default_dir() -> PathBuf {
        crate::app_dirs()
            .map(|d| d.data_dir().join("compositions"))
            .unwrap_or_else(|| PathBuf::from("."))
    }

    /// Put the selection and the timeline's zoom into the composition's saved
    /// view (the folds are kept there every frame).
    fn capture_view_state(&mut self) {
        let c = &self.comp;
        let clip = self
            .selected_clip
            .and_then(|(l, k)| c.layers.get(l)?.clips.get(k))
            .map(|k| k.id);
        let layer = self.selected_layer.and_then(|l| c.layers.get(l)).map(|l| l.id);
        let group = self.selected_group.and_then(|g| c.layergroups.get(g)).map(|g| g.id);
        let timeline = (!c.timeline.is_empty()).then(|| self.tl_view.saved());
        let pins = |p: &[Option<lavmfx_core::Id>]| {
            let n = p.iter().rposition(Option::is_some).map_or(0, |i| i + 1);
            p[..n].to_vec()
        };
        let (layer_pins, group_pins) = (pins(&self.layer_pins), pins(&self.group_pins));
        let v = &mut self.comp.view_state;
        v.selected_clip = clip;
        v.selected_layer = layer;
        v.selected_group = group;
        v.timeline = timeline;
        v.layer_pins = layer_pins;
        v.group_pins = group_pins;
    }

    /// Pins of a layout saved before they were kept with the composition
    /// (positions) become pins of this composition (ids).
    fn take_layout_pins(&mut self) {
        for m in 0..dock::PANELS {
            if let Some(l) = self.view.layer_pins[m].take() {
                self.layer_pins[m] = self.comp.layers.get(l).map(|l| l.id);
            }
            if let Some(g) = self.view.group_pins[m].take() {
                self.group_pins[m] = self.comp.layergroups.get(g).map(|g| g.id);
            }
        }
    }

    /// Show the view saved with the composition just opened: folded
    /// sections, selection, timeline zoom.
    fn apply_view_state(&mut self, ctx: &egui::Context) {
        let v = self.comp.view_state.clone();
        widgets::load_folds(ctx, &v.folds);
        widgets::load_orders(ctx, &v.orders);
        let slot = v.selected_clip.and_then(|id| {
            self.comp
                .layers
                .iter()
                .enumerate()
                .find_map(|(l, layer)| layer.clips.iter().position(|k| k.id == id).map(|k| (l, k)))
        });
        match slot {
            Some(s) => {
                self.select_only(s);
                self.reveal = Some(s);
            }
            None => self.select_none(),
        }
        if let Some(l) = v
            .selected_layer
            .and_then(|id| self.comp.layers.iter().position(|l| l.id == id))
        {
            self.selected_layer = Some(l);
        }
        self.selected_group = v
            .selected_group
            .and_then(|id| self.comp.layergroups.iter().position(|g| g.id == id));
        if let Some(t) = &v.timeline {
            self.tl_view.restore(t);
        }
        let pins = |saved: &[Option<lavmfx_core::Id>]| {
            let mut p = [None; dock::PANELS];
            for (to, from) in p.iter_mut().zip(saved) {
                *to = *from;
            }
            p
        };
        self.layer_pins = pins(&v.layer_pins);
        self.group_pins = pins(&v.group_pins);
    }

    /// Save to the current file (or a new one in the default folder); true on success.
    fn save(&mut self) -> bool {
        let path = self.path.clone().unwrap_or_else(|| {
            Self::default_dir().join(format!(
                "{}.{}",
                sanitize(&self.comp.name.value),
                lavmfx_project::EXTENSION
            ))
        });
        let res = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .map_err(Into::into)
            .and_then(|_| {
                self.capture_view_state();
                lavmfx_project::save(&self.comp, &path)
            });
        let ok = res.is_ok();
        self.status = match res {
            Ok(()) => {
                let s = format!("Saved {}", file_name(&path));
                self.prefs.add_recent(&path);
                self.path = Some(path);
                self.mark_saved();
                s
            }
            Err(e) => format!("Save failed: {e}"),
        };
        log::info!("{}", self.status);
        ok
    }

    /// Open a composition: our `.lavmfx`, or an `.avc` (imported; saving
    /// then writes a new `.lavmfx`, the `.avc` is never touched).
    fn load(&mut self, path: &Path) {
        let avc = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("avc"));
        let result = if avc {
            lavmfx_project::avc::import(path).map(|i| (i.composition, Some(i.report)))
        } else {
            lavmfx_project::load(path).map(|c| (c, None))
        };
        self.status = match result {
            Ok((c, report)) => {
                self.stop_all();
                self.stop_preview();
                self.resume.clear();
                // Cues belong to the composition being replaced.
                self.cue_state = Default::default();
                self.finish_show_render(Some("another composition was opened".into()));
                self.tl_run = Default::default();
                self.bin_run.clear();
                self.tl_view.selected = None;
                self.comp = c;
                // Saved before the tracks belonged to the composition.
                self.comp
                    .fft_tracks
                    .get_or_insert_with(|| self.prefs.audio.fft_tracks.clone());
                lavmfx_core::trigger::release_all();
                self.restore_view = true;
                self.history_job = None;
                self.comp.sync_dmx(&self.outputs.setup.lumiverses);
                self.history.reset(&self.comp);
                self.launch_queue.clear();
                self.ensure_layers();
                self.clock.set_bpm(self.comp.tempo_controller.tempo.value);
                self.path = (!avc).then(|| path.to_owned());
                self.prefs.add_recent(path);
                // Files may have moved since the save: check them (before
                // the "saved" fingerprint, so this isn't an unsaved change).
                let found: HashMap<String, bool> = self
                    .comp
                    .media_files()
                    .into_iter()
                    .map(|f| {
                        let e = Path::new(&f.path).is_file();
                        (f.path, e)
                    })
                    .collect();
                self.comp.check_media(&found);
                let missing = found.values().filter(|e| !**e).count();
                // Sequences find this setup's slices (not an unsaved change either).
                self.chase_loaded();
                self.comp.sync_dmx(&self.outputs.setup.lumiverses);
                self.history.reset(&self.comp);
                self.mark_saved();
                if self.media.is_some() {
                    self.media = None;
                    self.open_media_manager();
                }
                self.select_none();
                self.selected_layer = None;
                self.launched_column = None;
                let opened = match report {
                    Some(r) => {
                        let s = format!("Imported {}: {}", file_name(path), r.summary());
                        self.import_report = Some((file_name(path), r));
                        s
                    }
                    None => format!("Opened {}", file_name(path)),
                };
                if missing > 0 {
                    format!("{opened} · {missing} missing file(s): Composition › Media Manager")
                } else {
                    opened
                }
            }
            Err(e) => format!("Open failed: {e}"),
        };
        log::info!("{}", self.status);
    }

    /// Composition › Open… (`.lavmfx` or `.avc`).
    fn open_composition_dialog(&mut self) {
        let (tx, rx) = mpsc::channel();
        let dir = Self::default_dir();
        std::thread::spawn(move || {
            let file = rfd::FileDialog::new()
                .set_title("Open composition")
                .set_directory(dir)
                .add_filter("Composition", &[lavmfx_project::EXTENSION, "avc"])
                .pick_file();
            let _ = tx.send(file);
        });
        self.comp_picker = Some(rx);
    }

    /// What the quit dialog compares: the undo key (edits only, no play
    /// positions / animated values / selection) plus the tempo, which is saved
    /// but not an undo step.
    fn saved_fingerprint(c: &Composition) -> u64 {
        lavmfx_core::history::undo_key(c) ^ c.tempo_controller.tempo.value.to_bits().rotate_left(17)
    }

    /// Remember the composition as it is now as "saved" (keyed on a worker so
    /// big compositions don't stall Ctrl+S).
    fn mark_saved(&mut self) {
        let snap = self.comp.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(Self::saved_fingerprint(&snap));
        });
        self.saved_job = Some(rx);
    }

    /// Changed since the last save / open / new.
    fn is_modified(&mut self) -> bool {
        if let Some(rx) = self.saved_job.take() {
            self.saved_key = rx.recv().ok();
        }
        self.saved_key != Some(Self::saved_fingerprint(&self.comp))
    }

    /// Preferences › General › quit confirmation: closing the window asks first,
    /// but only when the composition has unsaved changes.
    fn quit_confirmation(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().close_requested())
            && self.prefs.general.quit_confirmation
            && !self.quit_ok
            && !self.quit_dialog
        {
            if self.is_modified() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.quit_dialog = true;
            } else {
                self.quit_ok = true;
            }
        }
        // Debug: `LAVMFX_SCREENSHOT_QUIT=1` logs the modified state at 3 s and opens the dialog.
        if std::env::var_os("LAVMFX_SCREENSHOT_QUIT").is_some() && std::env::var_os("LAVMFX_SCREENSHOT").is_some() {
            static SHOWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if self.started.elapsed().as_secs() >= 3 && !SHOWN.swap(true, std::sync::atomic::Ordering::Relaxed) {
                log::info!("quit probe: modified = {}", self.is_modified());
                self.quit_dialog = true;
            }
        }
        if self.quit_dialog && ctx.input(|i| i.viewport().close_requested()) && !self.quit_ok {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        if !self.quit_dialog {
            return;
        }
        let pal = theme::pal_ctx(ctx);
        let name = self.comp.name.value.clone();
        let has_path = self.path.is_some();
        let r = egui::Modal::new(egui::Id::unique("quit-confirm"))
            .frame(
                egui::Frame::new()
                    .fill(pal.panel)
                    .stroke(egui::Stroke::new(1.0, pal.border))
                    .corner_radius(6)
                    .inner_margin(egui::Margin::same(24)),
            )
            .show(ctx, |ui| {
                ui.set_width(440.0);
                ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
                ui.label(
                    RichText::new("Save changes before quitting?")
                        .size(19.0)
                        .strong()
                        .color(pal.text_strong),
                );
                ui.add_space(2.0);
                ui.label(
                    RichText::new(format!("\u{201c}{name}\u{201d} has unsaved changes."))
                        .size(14.0)
                        .color(pal.text),
                );
                let note = if has_path {
                    "If you quit without saving, your changes since the last save are lost."
                } else {
                    "This composition has never been saved as a .lavmfx file."
                };
                ui.label(RichText::new(note).size(13.0).color(pal.text_weak));
                ui.add_space(14.0);
                let size = vec2(0.0, 34.0);
                let btn = |text: &str, fill: Color32, fg: Color32| {
                    egui::Button::new(RichText::new(text).size(14.0).color(fg))
                        .fill(fill)
                        .min_size(size + vec2(96.0, 0.0))
                        .corner_radius(4)
                };
                let mut action = None;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    if ui
                        .add(btn("Don\u{2019}t Save", pal.button, pal.danger))
                        .on_hover_text("Quit and lose the unsaved changes")
                        .clicked()
                    {
                        action = Some("discard");
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (label, hover) = if has_path {
                            ("Save", "Save, then quit")
                        } else {
                            ("Save As\u{2026}", "Choose a file, save, then quit")
                        };
                        if ui
                            .add(btn(label, pal.accent, pal.on_accent))
                            .on_hover_text(hover)
                            .clicked()
                            || ui.input(|i| i.key_pressed(egui::Key::Enter))
                        {
                            action = Some(if has_path { "save" } else { "save_as" });
                        }
                        if has_path
                            && ui
                                .add(btn("Save As\u{2026}", pal.button, pal.text))
                                .on_hover_text("Choose a file, save, then quit")
                                .clicked()
                        {
                            action = Some("save_as");
                        }
                        if ui.add(btn("Cancel", pal.button, pal.text)).clicked()
                            || ui.input(|i| i.key_pressed(egui::Key::Escape))
                        {
                            action = Some("cancel");
                        }
                    });
                });
                action
            });
        let quit = |app: &mut Self| {
            app.quit_ok = true;
            app.quit_dialog = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        };
        match r.inner {
            Some("save") => {
                if self.save() {
                    quit(self);
                } else {
                    self.quit_dialog = false;
                }
            }
            Some("save_as") => {
                self.quit_dialog = false;
                self.quit_after_save = true;
                self.save_as_dialog();
            }
            Some("discard") => quit(self),
            Some(_) => self.quit_dialog = false,
            None => {}
        }
        if r.should_close() {
            self.quit_dialog = false;
        }
    }

    /// Composition › Save As…: pick a file, then save there (it becomes the current file).
    fn save_as_dialog(&mut self) {
        let (tx, rx) = mpsc::channel();
        let dir = self
            .path
            .as_ref()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_else(Self::default_dir);
        let _ = std::fs::create_dir_all(&dir);
        let name = format!("{}.{}", sanitize(&self.comp.name.value), lavmfx_project::EXTENSION);
        std::thread::spawn(move || {
            let file = rfd::FileDialog::new()
                .set_title("Save composition as")
                .set_directory(dir)
                .set_file_name(name)
                .add_filter("Composition", &[lavmfx_project::EXTENSION])
                .save_file();
            let _ = tx.send(file);
        });
        self.save_picker = Some(rx);
    }

    fn poll_save_dialog(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.save_picker else { return };
        match rx.try_recv() {
            Ok(file) => {
                self.save_picker = None;
                if let Some(mut f) = file {
                    if f.extension().is_none_or(|e| e != lavmfx_project::EXTENSION) {
                        f.set_extension(lavmfx_project::EXTENSION);
                    }
                    self.path = Some(f);
                    if self.save() && self.quit_after_save {
                        // Quit dialog › Save As…: saved, now quit.
                        self.quit_ok = true;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
                self.quit_after_save = false;
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => self.save_picker = None,
        }
    }

    fn poll_composition_dialog(&mut self) {
        let Some(rx) = &self.comp_picker else { return };
        match rx.try_recv() {
            Ok(file) => {
                self.comp_picker = None;
                if let Some(f) = file {
                    self.load(&f);
                }
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => self.comp_picker = None,
        }
    }

    /// After an `.avc` import: what came in, what's missing.
    fn import_report_dialog(&mut self, ctx: &egui::Context) {
        let Some((name, r)) = &self.import_report else { return };
        let resp = egui::Modal::new(egui::Id::unique("import-report")).show(ctx, |ui| {
            ui.set_width(560.0);
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
            ui.heading(format!("Imported {name}"));
            ui.label(format!("{} video clips imported.", r.clips));
            for (d, p) in &r.drives {
                ui.label(format!("Drive {d}: found at {}", p.display()));
            }
            if r.bpm_sync > 0 {
                ui.label(format!("{} clips use BPM Sync (loop length in beats kept).", r.bpm_sync));
            }
            if r.sources > 0 {
                ui.label(format!(
                    "{} source (generator) clips imported with their numbers and colours; choices keep their defaults.",
                    r.sources
                ));
            }
            if r.transports > 0 {
                ui.label(format!(
                    "{} clips keep their transport: speed, duration, direction, play mode, \"when triggered again\".",
                    r.transports
                ));
            }
            if r.clip_blends + r.group_speeds > 0 {
                ui.label(format!(
                    "{} clips with their own blend mode; {} groups with a Speed.",
                    r.clip_blends, r.group_speeds
                ));
            }
            if r.spout > 0 {
                let senders: Vec<&str> = r.spout_senders.iter().map(String::as_str).collect();
                ui.label(format!(
                    "{} Spout clips became shared-video clips ({}: they play when an app shares that name): {}.",
                    r.spout,
                    lavmfx_media::share::backend(),
                    senders.join(", ")
                ));
            }
            if r.skipped > 0 {
                ui.label(format!(
                    "{} other clips without a file we can't make yet (unknown sources) were skipped.",
                    r.skipped
                ));
            }
            if r.effects > 0 {
                ui.label(format!(
                    "{} effects imported (clips, layers, groups, composition) with their values, bypass, opacity and blend.",
                    r.effects
                ));
            }
            if r.animations > 0 {
                ui.label(format!(
                    "{} animated params (Timeline, BPM Sync, External FFT, with range and envelope).",
                    r.animations
                ));
            }
            if r.dashboard_knobs + r.dashboard_links > 0 {
                ui.label(format!(
                    "Dashboards: {} knobs (values and names), {} params linked to knobs.",
                    r.dashboard_knobs, r.dashboard_links
                ));
            }
            if r.autopilot_layers > 0 {
                ui.label(format!(
                    "{} layers had Autopilot on in the imported file; it starts Off here (Layer panel › Autopilot). Clip Loops imported for {} clips.",
                    r.autopilot_layers, r.autopilot_loops
                ));
            }
            if !r.unknown_effects.is_empty() {
                ui.label(format!("Unknown effects (skipped): {:?}", r.unknown_effects));
            }
            if !r.unknown_modes.is_empty() {
                ui.label(format!("Unknown modes (set to Alpha): {:?}", r.unknown_modes));
            }
            if !r.missing.is_empty() {
                ui.add_space(6.0);
                ui.label(
                    RichText::new(format!(
                        "Warning: {} clips' files were not found. They stay in the grid marked \"missing\" \
                         (drop a video on one to replace it).",
                        r.missing.len()
                    ))
                    .color(theme::cur().danger),
                );
                egui::CollapsingHeader::new("Missing files").show(ui, |ui| {
                    egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                        let mut v: Vec<&String> = r.missing.iter().collect();
                        v.sort();
                        v.dedup();
                        for m in v {
                            ui.label(RichText::new(m).small().monospace());
                        }
                    });
                });
            }
            ui.add_space(6.0);
            ui.label(
                RichText::new("Save (Ctrl+S) writes a new .lavmfx file; the .avc is left unchanged.")
                    .weak()
                    .small(),
            );
            if ui.button("OK").clicked() {
                ui.close();
            }
        });
        if resp.should_close() {
            self.import_report = None;
        }
    }

    fn new_composition(&mut self) {
        self.stop_all();
        self.resume.clear();
        self.comp = Composition::new("New Composition", 3, 8);
        lavmfx_core::trigger::release_all();
        self.restore_view = true;
        self.chase_loaded();
        self.history_job = None;
        self.comp.sync_dmx(&self.outputs.setup.lumiverses);
        self.history.reset(&self.comp);
        self.launch_queue.clear();
        self.path = None;
        self.select_none();
        self.mark_saved();
        self.status = "New composition".into();
    }

    // ------------------------------------------------------------ playback

    fn ensure_layers(&mut self) {
        let n = self.comp.layers.len();
        self.playing.resize_with(n.max(self.playing.len()), || None);
        self.opening.resize_with(n.max(self.opening.len()), || None);
        self.outgoing.resize_with(n.max(self.outgoing.len()), || None);
    }

    fn remember(&mut self, pb: &Playback) {
        self.resume.insert(pb.slot.clip, pb.offset());
    }

    /// `old` (the clip leaving layer `li`, or none) fades out over the
    /// layer's transition duration. Returns false when the layer has no
    /// transition (then `old` is just remembered for "Continue").
    fn transition_out(&mut self, li: usize, mut old: Option<Playback>) -> bool {
        // Timeline clips: kept under the next one while they overlap, else cut.
        if let Some(kept) = self.timeline_out(li, &mut old) {
            return kept;
        }
        let duration = self.comp.layers.get(li).map_or(0.0, |l| l.transition.duration.value);
        if duration <= 0.0 {
            if let Some(o) = &old {
                self.remember(o);
            }
            return false;
        }
        if old.is_none() && self.outgoing[li].is_some() {
            return true; // keep the running fade
        }
        if let Some(pb) = self.outgoing[li].take().and_then(|o| o.pb) {
            self.remember(&pb);
        }
        self.compositor.begin_transition(&self.gpu.device, li);
        self.outgoing[li] = Some(Outgoing {
            pb: old,
            elapsed: 0.0,
            duration,
        });
        true
    }

    /// Stop layer `li`, fading out over its transition duration.
    fn stop_layer(&mut self, li: usize) {
        self.ensure_layers();
        self.opening[li] = None;
        let old = self.playing[li].take();
        if !self.transition_out(li, old) {
            self.compositor.clear_layer(li);
        }
    }

    /// Stop layer `li` at once, including a running transition
    /// (remembers clip positions for "Continue").
    fn stop_layer_now(&mut self, li: usize) {
        self.ensure_layers();
        self.opening[li] = None;
        for pb in [self.playing[li].take(), self.outgoing[li].take().and_then(|o| o.pb)]
            .into_iter()
            .flatten()
        {
            self.remember(&pb);
        }
        self.compositor.clear_layer(li);
    }

    fn stop_all(&mut self) {
        for li in 0..self.playing.len().max(self.opening.len()) {
            self.stop_layer_now(li);
        }
        self.compositor.clear_video();
        self.launched_column = None;
    }

    /// Trigger the clip at (layer, column) of the active deck, on its Beat
    /// Snap boundary (Composition / Clip › Beat Snap) or now.
    fn trigger(&mut self, li: usize, ci: usize) {
        if let Some(clip) = self.launch_clip(li, ci) {
            self.arm_fades(&[(li, clip)]);
        }
    }

    /// [`trigger`](Self::trigger) without the mixers' auto-fade; the clip's id.
    fn launch_clip(&mut self, li: usize, ci: usize) -> Option<lavmfx_core::Id> {
        let clip = self.comp.layers.get(li)?.clips.get(ci)?.id;
        if !self.queue_launch(live::Launch::Clip {
            layer: li,
            column: ci,
            clip,
        }) {
            self.trigger_now(li, ci);
        }
        Some(clip)
    }

    /// Trigger the clip at (layer, column) of the active deck on its layer.
    /// Re-triggering the playing clip restarts it.
    fn trigger_now(&mut self, li: usize, ci: usize) {
        let deck = self.comp.active_deck();
        let Some(clip) = self.comp.layers.get(li).and_then(|l| l.clips.get(ci)) else {
            return;
        };
        if clip.source().is_some() {
            self.trigger_without_file(li, ci);
            return;
        }
        let Some(path) = clip.video_path() else { return };
        if clip.is_missing() {
            self.status = format!("Missing file: {path}");
            return;
        }
        let slot = Slot {
            deck,
            layer: li,
            col: ci,
            clip: clip.id,
        };
        let mut settings = TransportSettings::for_clip(clip, self.clock.bpm);
        settings.speed *= self.comp.layer_speed(li);
        let path = PathBuf::from(path);
        self.ensure_layers();
        // (A clip that was a stack when it started opens its file anew.)
        if let Some(pb) = &mut self.playing[li]
            && pb.slot == slot
            && pb.folder.is_none()
        {
            pb.scrub_to(0.0);
            pb.played = 0.0;
            self.opening[li] = None;
            return;
        }
        let start = if settings.continue_away {
            self.resume.get(&slot.clip).copied().unwrap_or(0.0)
        } else {
            0.0
        };
        self.status = format!("Opening {}…", file_name(&path));
        self.opening[li] = Some(Opening::spawn(path, slot, start, self.native_bc));
    }

    /// Start a source / effect clip: no decoder to open, it plays at once.
    fn trigger_without_file(&mut self, li: usize, ci: usize) {
        let deck = self.comp.active_deck();
        let Some(clip) = self.comp.layers.get(li).and_then(|l| l.clips.get(ci)) else {
            return;
        };
        let slot = Slot {
            deck,
            layer: li,
            col: ci,
            clip: clip.id,
        };
        self.start_without_file(li, slot);
    }

    /// Start the source / effect clip at `slot` on layer `li` (a grid slot,
    /// or a staged timeline clip).
    fn start_without_file(&mut self, li: usize, slot: Slot) {
        let Some(clip) = self.comp.clip(slot.deck, slot.layer, slot.col) else {
            return;
        };
        let mut settings = TransportSettings::for_clip(clip, self.clock.bpm);
        settings.speed *= self.comp.layer_speed(li);
        let name = clip.name.value.clone();
        let folder = match clip.source() {
            Some(lavmfx_core::sources::ClipSource::Folder(dir)) => Some(playback::FolderSrc::Dir(PathBuf::from(dir))),
            Some(lavmfx_core::sources::ClipSource::Stack(files)) => {
                Some(playback::FolderSrc::Files(files.iter().map(PathBuf::from).collect()))
            }
            _ => None,
        };
        self.ensure_layers();
        self.opening[li] = None;
        if let Some(pb) = &mut self.playing[li]
            && pb.slot == slot
        {
            pb.scrub_to(0.0);
            pb.played = 0.0;
            return;
        }
        let start = if settings.continue_away {
            self.resume.get(&slot.clip).copied().unwrap_or(0.0)
        } else {
            0.0
        };
        let old = self.playing[li].take();
        self.transition_out(li, old);
        let mut pb = Playback::without_file(slot, lavmfx_core::sources::VIRTUAL_SECONDS, start);
        pb.settings = settings;
        pb.native_bc = self.native_bc;
        match folder {
            Some(playback::FolderSrc::Dir(dir)) => pb.start_folder(dir),
            Some(playback::FolderSrc::Files(files)) => pb.start_stack(files),
            None => {}
        }
        pb.live_src = clip_live_source(&self.comp, slot);
        if let Some(e) = pb.connect_live() {
            self.status = format!("{name}: {e}");
        }
        self.playing[li] = Some(pb);
        self.status = format!("Layer {}: {name}", li + 1);
    }

    /// Launch column `ci`: every layer plays its clip in that column; layers
    /// with an empty slot there stop. Layers/clips set to ignore column
    /// triggers are left alone.
    fn launch_column(&mut self, ci: usize) {
        if !self.queue_launch(live::Launch::Column(ci)) {
            self.launch_column_now(ci);
        }
    }

    fn launch_column_now(&mut self, ci: usize) {
        let mut launched = Vec::new();
        for li in 0..self.comp.layers.len() {
            let layer = &self.comp.layers[li];
            if layer.ignorecolumntrigger.value {
                continue;
            }
            match layer.clips.get(ci) {
                Some(c) if c.ignorecolumntrigger.value == "On" => {}
                Some(c) if !c.is_empty() => launched.extend(self.launch_clip(li, ci).map(|id| (li, id))),
                _ => self.stop_layer(li),
            }
        }
        // As one launch: a column on both sides of a mixer moves nothing.
        self.arm_fades(&launched);
        self.launched_column = Some((self.comp.active_deck(), ci));
    }

    fn select_deck(&mut self, i: usize) {
        if self.comp.select_deck(i) {
            self.select_none();
        }
    }

    /// Remove the media from slot (layer, column) of the active deck.
    fn eject(&mut self, li: usize, ci: usize) {
        let deck = self.comp.active_deck();
        if self
            .playing
            .get(li)
            .and_then(Option::as_ref)
            .is_some_and(|p| (p.slot.deck, p.slot.col) == (deck, ci))
        {
            self.stop_layer_now(li);
        }
        let ids = &mut self.comp.ids;
        if let Some(c) = self.comp.layers.get_mut(li).and_then(|l| l.clips.get_mut(ci)) {
            self.resume.remove(&c.id);
            *c = lavmfx_core::Clip::empty(ids);
        }
    }

    /// Set the playdirection of the clip playing on layer `li` (0 back, 1 pause, 2 forward).
    fn set_direction(&mut self, li: usize, dir: usize) {
        let Some(pb) = self.playing.get(li).and_then(Option::as_ref) else {
            return;
        };
        let s = pb.slot;
        if let Some(t) = self
            .comp
            .clip_mut(s.deck, s.layer, s.col)
            .and_then(|c| c.transport.as_mut())
        {
            transport_controls_mut(t).0.select(dir);
        }
    }

    fn step(&mut self, li: usize, n: i32) {
        self.set_direction(li, 1);
        if let Some(pb) = self.playing.get_mut(li).and_then(Option::as_mut) {
            pb.settings.direction = lavmfx_core::transport::Direction::Pause;
            pb.step(n);
        }
    }

    /// Change the dock layout (open, show or focus a panel). While the dock
    /// draws its panels it holds the layout and `dock` is a copy: the change
    /// goes to the copy, so panels read it this frame, and again to the real
    /// layout once drawing is done.
    pub(super) fn edit_dock(&mut self, f: impl Fn(&mut egui_dock::DockState<dock::Tab>) + 'static) {
        f(&mut self.dock);
        if self.dock_drawing {
            self.dock_later.push(Box::new(f));
        }
    }

    fn select_none(&mut self) {
        self.selected_clip = None;
        self.selection.clear();
    }

    fn select_only(&mut self, slot: (usize, usize)) {
        self.selected_clip = Some(slot);
        self.selected_layer = Some(slot.0);
        self.selection = BTreeSet::from([slot]);
        self.bin_keys = None;
    }

    /// Select layer `li` and, when it plays a clip (of the deck on view, or
    /// from a Media Bin), that clip: the Clip panel shows it, and the grid
    /// scrolls to it (a bin clip: to the same file in the layer's row, if
    /// it's there; the bins never move). The selected group stays.
    fn pick_layer(&mut self, li: usize) {
        self.selected_layer = Some(li);
        let deck = self.comp.active_deck();
        let opening = self.opening.get(li).and_then(Option::as_ref).map(|o| o.slot);
        let playing = self.playing.get(li).and_then(Option::as_ref).map(|p| p.slot);
        if let Some(id) = self.bin_clip_on(li) {
            self.selected_bin_clip = Some(id);
            self.selected_clip = None;
            self.selection.clear();
            let row = self.comp.layers.get(li).map(|l| l.clips.as_slice()).unwrap_or_default();
            let clip = self.comp.find_bin_clip(id).and_then(|(b, s)| self.comp.bins[b].clip(s));
            if let Some(col) = clip.and_then(|c| lavmfx_core::bin::same_file_slot(row, c)) {
                self.reveal = Some((li, col));
            }
        } else if let Some(s) = opening.or(playing).filter(|s| s.deck == deck) {
            self.selected_clip = Some((li, s.col));
            self.selection = BTreeSet::from([(li, s.col)]);
            self.reveal = Some((li, s.col));
        }
    }

    /// A new clip plays on the selected layer (autopilot, its arrows, a
    /// column, MIDI…): it becomes the selected clip, the grid scrolls to it
    /// (a Media Bin clip: the bin shows it) and the Clip panel shows it, as
    /// when the layer is picked. Picking another layer does that itself; a
    /// selection of several clips (Ctrl / Shift) stays.
    fn follow_active_clip(&mut self) {
        let li = self.selected_layer;
        let active = li.and_then(|l| {
            let opening = self.opening.get(l).and_then(Option::as_ref).map(|o| o.slot.clip);
            opening.or_else(|| self.playing.get(l).and_then(Option::as_ref).map(|p| p.slot.clip))
        });
        let before = std::mem::replace(&mut self.followed, (li, active));
        if let Some(l) = li
            && before.0 == li
            && active.is_some()
            && before.1 != active
            && self.selection.len() <= 1
        {
            self.pick_layer(l);
        }
    }

    /// Name-strip click: plain = select one, Ctrl = toggle, Shift = range
    /// (rectangle) from the focused slot.
    fn click_select(&mut self, slot: (usize, usize), mods: egui::Modifiers) {
        self.bin_keys = None;
        if mods.command {
            if !self.selection.remove(&slot) {
                self.selection.insert(slot);
                self.selected_clip = Some(slot);
            } else if self.selected_clip == Some(slot) {
                self.selected_clip = self.selection.iter().next().copied();
            }
        } else if let (true, Some(a)) = (mods.shift, self.selected_clip) {
            let (l0, l1) = (a.0.min(slot.0), a.0.max(slot.0));
            let (c0, c1) = (a.1.min(slot.1), a.1.max(slot.1));
            self.selection = (l0..=l1).flat_map(|l| (c0..=c1).map(move |c| (l, c))).collect();
        } else {
            self.select_only(slot);
        }
    }

    /// Slots a drag from `from` would move (the selection if `from` is in it).
    fn drag_sources(&self, from: (usize, usize)) -> Vec<(usize, usize)> {
        if self.selection.contains(&from) && self.selection.len() > 1 {
            self.selection.iter().copied().collect()
        } else {
            vec![from]
        }
    }

    /// Where `sources` land when `from` is dropped at `at`; `None` if a
    /// clip would fall outside the layers or left of column 1.
    fn drop_targets(
        &self,
        sources: &[(usize, usize)],
        from: (usize, usize),
        at: DropAt,
    ) -> Option<Vec<(usize, usize)>> {
        let n = self.comp.layers.len() as isize;
        // Between slots, the group's leftmost clip lands at the insert index.
        let (to, anchor_col) = match at {
            DropAt::On(l, c) => ((l, c), from.1),
            DropAt::Between(l, k) => ((l, k), sources.iter().map(|s| s.1).min().unwrap_or(from.1)),
        };
        let (dl, dc) = (to.0 as isize - from.0 as isize, to.1 as isize - anchor_col as isize);
        sources
            .iter()
            .map(|&(l, c)| {
                let (l, c) = (l as isize + dl, c as isize + dc);
                (l >= 0 && l < n && c >= 0).then_some((l as usize, c as usize))
            })
            .collect()
    }

    /// Drop of a clip drag. On a slot: the clips overwrite the targets.
    /// Between slots: in each target layer, slots from the insert point on
    /// shift right by the group's width first. Move leaves the sources
    /// empty; copy (Alt or Ctrl) duplicates with fresh ids.
    fn move_clips(&mut self, from: (usize, usize), at: DropAt, copy: bool) {
        let sources = self.drag_sources(from);
        if !copy {
            let noop = match at {
                DropAt::On(l, c) => (l, c) == from,
                // A single clip dropped right beside itself.
                DropAt::Between(l, k) => sources.len() == 1 && l == from.0 && (k == from.1 || k == from.1 + 1),
            };
            if noop {
                return;
            }
        }
        let Some(targets) = self.drop_targets(&sources, from, at) else {
            self.status = "Clips don't fit there".into();
            return;
        };
        let insert = match at {
            DropAt::Between(_, k) => Some(k),
            DropAt::On(..) => None,
        };
        self.comp.place_clips(&sources, &targets, insert, copy);
        // Playing/opening clips follow their clip within the layer (an
        // overwritten or cross-layer-moved playing clip stops on the next tick).
        let deck = self.comp.active_deck();
        for li in 0..self.playing.len() {
            let find = |id: Id| {
                self.comp
                    .layers
                    .get(li)
                    .and_then(|l| l.clips.iter().position(|c| c.id == id))
            };
            if let Some(pb) = self.playing[li].as_mut().filter(|p| p.slot.deck == deck)
                && let Some(c) = find(pb.slot.clip)
            {
                pb.slot.col = c;
            }
            if let Some(op) = self.opening[li].as_mut().filter(|o| o.slot.deck == deck)
                && let Some(c) = find(op.slot.clip)
            {
                op.slot.col = c;
            }
        }
        let map = |s: (usize, usize)| sources.iter().position(|x| *x == s).map(|i| targets[i]);
        self.selected_clip = self.selected_clip.and_then(map).or(targets.first().copied());
        self.selection = targets.iter().copied().collect();
        let n = targets.len();
        self.status = format!(
            "{} {n} clip{}",
            if copy { "Copied" } else { "Moved" },
            if n == 1 { "" } else { "s" }
        );
    }

    /// Where a clip drag at `p` would drop: on a slot, or between two slots
    /// (the gap and the outer ~15 % of each slot's width).
    fn drop_at(&self, p: egui::Pos2, gap: f32) -> Option<DropAt> {
        let edge = CLIP_W * 0.15;
        // Off-screen slots keep their rects; they may lie under another panel.
        if p.x < self.grid_pin || !self.grid_view.contains(p) {
            return None;
        }
        self.slot_rects.iter().find_map(|(r, (l, c))| {
            let zone = r.expand2(vec2(gap / 2.0, 0.0));
            if !zone.contains(p) {
                return None;
            }
            Some(if p.x < r.left() + edge {
                DropAt::Between(*l, *c)
            } else if p.x > r.right() - edge {
                DropAt::Between(*l, c + 1)
            } else {
                DropAt::On(*l, *c)
            })
        })
    }

    /// Eject every selected slot.
    fn eject_selection(&mut self) {
        let sel: Vec<_> = self.selection.iter().copied().collect();
        for (li, ci) in sel {
            self.eject(li, ci);
        }
    }

    /// Layer whose playback the transport keys act on: the selected slot's.
    fn focus_layer(&self) -> Option<usize> {
        self.selected_clip.map(|(li, _)| li)
    }

    /// Put a video file into slot (layer, column) of the active deck,
    /// adding columns as needed. Returns false if it can't be opened.
    fn put_file(&mut self, path: &Path, (li, ci): (usize, usize)) -> bool {
        // A folder becomes a folder clip: its videos and images in turn.
        if path.is_dir() {
            while ci >= self.comp.columns.len() {
                self.comp.add_column();
            }
            let Some(layer) = self.comp.layers.get_mut(li) else {
                return false;
            };
            layer.clips[ci].load_folder(&mut self.comp.ids, &path.to_string_lossy());
            return true;
        }
        let info = match probe_media(path) {
            Ok(i) => i,
            Err(e) => {
                self.status = e;
                return false;
            }
        };
        while ci >= self.comp.columns.len() {
            self.comp.add_column();
        }
        let Some(layer) = self.comp.layers.get_mut(li) else {
            return false;
        };
        load_media(
            &mut layer.clips[ci],
            &mut self.comp.ids,
            &self.prefs,
            self.clock.bpm,
            path,
            &info,
        );
        true
    }

    /// Load files into consecutive slots of `start`'s layer and play the first.
    fn load_files(&mut self, paths: &[PathBuf], (li, mut ci): (usize, usize)) {
        let mut first = None;
        for path in paths {
            if self.put_file(path, (li, ci)) {
                first.get_or_insert((li, ci));
                ci += 1;
            }
        }
        if let Some((li, ci)) = first {
            self.select_only((li, ci));
            self.trigger(li, ci);
        }
    }

    /// Where loaded files go: the selected slot, else the first empty slot of the bottom layer.
    fn default_target(&self) -> (usize, usize) {
        self.selected_clip.unwrap_or_else(|| {
            let ci = self
                .comp
                .layers
                .first()
                .and_then(|l| l.clips.iter().position(|c| c.is_empty()));
            (0, ci.unwrap_or(self.comp.columns.len()))
        })
    }

    fn open_dialog(&mut self) {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let files = rfd::FileDialog::new()
                .set_title("Open video, image or audio")
                .add_filter(
                    "Video, image and audio",
                    &[
                        lavmfx_media::VIDEO_EXTENSIONS,
                        lavmfx_media::IMAGE_EXTENSIONS,
                        lavmfx_media::AUDIO_EXTENSIONS,
                    ]
                    .concat(),
                )
                .add_filter("Video", lavmfx_media::VIDEO_EXTENSIONS)
                .add_filter("Image", lavmfx_media::IMAGE_EXTENSIONS)
                .add_filter("Audio", lavmfx_media::AUDIO_EXTENSIONS)
                .pick_files()
                .unwrap_or_default();
            let _ = tx.send(files);
        });
        self.picker = Some(rx);
    }

    fn poll_dialog(&mut self) {
        self.poll_stack_picker();
        let Some(rx) = &self.picker else { return };
        match rx.try_recv() {
            Ok(files) => {
                self.picker = None;
                let target = self.default_target();
                self.load_files(&files, target);
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => self.picker = None,
        }
    }

    /// Swap in clips that finished opening.
    fn poll_openings(&mut self) {
        for li in 0..self.opening.len() {
            let Some(r) = self.opening[li].as_ref().and_then(Opening::poll) else {
                continue;
            };
            let op = self.opening[li].take().unwrap();
            match r {
                Ok(player) => {
                    let old = self.playing[li].take();
                    self.transition_out(li, old);
                    let i = player.info();
                    self.status = if lavmfx_media::is_audio_file(&op.path) {
                        format!("Layer {}: {} · audio {}", li + 1, file_name(&op.path), i.codec)
                    } else {
                        format!(
                            "Layer {}: {} · {}x{} {} · {}",
                            li + 1,
                            file_name(&op.path),
                            i.width,
                            i.height,
                            i.codec,
                            i.decode_path
                        )
                    };
                    self.fill_staged(op.slot, i);
                    let mut pb = Playback::new(player, op.slot, op.start);
                    pb.crossfade_on = true;
                    pb.native_bc = self.native_bc;
                    self.playing[li] = Some(pb);
                }
                Err(e) => self.status = format!("Can't play {}: {e}", file_name(&op.path)),
            }
            log::info!("{}", self.status);
        }
    }

    /// Advance every playing clip and upload new frames.
    fn tick_playback(&mut self) {
        let now = Instant::now();
        let wall = match &self.show_render {
            Some(r) => r.step,
            None => now.duration_since(self.last_tick).as_secs_f64().min(0.25),
        };
        self.last_wall_dt = wall;
        let dt = wall * self.comp.speed.value;
        self.last_dt = dt;
        self.comp_secs += dt;
        self.last_tick = now;
        self.tick_transitions(dt);
        let log_stats = now.duration_since(self.last_stats).as_secs() >= 5;
        if log_stats {
            self.last_stats = now;
        }
        let bpm = self.clock.bpm;
        for li in 0..self.playing.len() {
            let Some(pb) = &mut self.playing[li] else { continue };
            pb.connect_live(); // live clips: reconnect until the source is there
            let s = pb.slot;
            // Random set by OSC / MIDI / REST: its settings are there to
            // control even if no panel has shown the clip.
            let mut ids = std::mem::take(&mut self.comp.ids);
            if let Some(t) = self
                .comp
                .clip_mut(s.deck, s.layer, s.col)
                .and_then(|c| c.transport.as_mut())
            {
                t.ensure_random(&mut ids);
            }
            self.comp.ids = ids;
            // Settings follow the clip's params; a clip that was ejected stops.
            let ended = match self.comp.clip(s.deck, s.layer, s.col) {
                Some(c) if c.id == s.clip => {
                    pb.settings = TransportSettings::for_clip(c, bpm);
                    pb.settings.speed *= self.comp.layer_speed(li);
                    if let Some(
                        src
                        @ (lavmfx_core::sources::ClipSource::Folder(_) | lavmfx_core::sources::ClipSource::Stack(_)),
                    ) = c.source()
                    {
                        let p = c.video.as_ref().and_then(|v| v.sourceparams.as_ref());
                        let (order, beats) = lavmfx_core::folder::settings(p);
                        pb.folder_settings(order, beats, bpm);
                        if let lavmfx_core::sources::ClipSource::Stack(files) = src {
                            pb.set_stack_files(files);
                        }
                    }
                    pb.smpte_time = smpte::clip_time(&self.smpte.now, &pb.settings);
                    // A timeline clip: its position comes from the show time.
                    if let Some(t) = self.tl_run.source_time(s) {
                        pb.settings.smpte = Some(lavmfx_core::transport::SmpteFollow { input: 0, offset: 0.0 });
                        pb.smpte_time = Some(t);
                    }
                    let ended = match pb.tick(dt) {
                        Tick::Frame(f) => {
                            self.compositor
                                .set_layer_frame(&self.gpu.device, &self.gpu.queue, li, &f);
                            false
                        }
                        Tick::Nothing => false,
                        Tick::Ended => true,
                    };
                    // Loop Crossfade: the overlap's frame goes where a transition's
                    // outgoing clip would; a running transition keeps that slot.
                    if self.outgoing.get(li).is_none_or(Option::is_none)
                        && let Some(f) = pb.take_overlap_frame()
                    {
                        self.compositor
                            .set_outgoing_frame(&self.gpu.device, &self.gpu.queue, li, &f);
                    }
                    ended
                }
                _ => true,
            };
            if ended {
                self.resume.remove(&s.clip);
                self.playing[li] = None;
                self.compositor.clear_layer(li);
                continue;
            }
            if log_stats {
                log::debug!(
                    "layer {} · video {:.1} fps · pos {:.2}s",
                    li + 1,
                    pb.shown_fps(),
                    pb.offset()
                );
            }
            // Mirror the position into the clip's transport param (REST/OSC later).
            let offset_ms = pb.offset() * 1000.0;
            if let Some(t) = self
                .comp
                .clip_mut(s.deck, s.layer, s.col)
                .and_then(|c| c.transport.as_mut())
            {
                transport_position_mut(t).value = offset_ms;
            }
        }
    }

    /// Playing (and outgoing) clips → mixer voices. Clips whose file turns
    /// out to have audio get an audio track (volume / pan in the clip panel).
    fn tick_audio(&mut self) {
        use lavmfx_audio::mixer::Bus;
        use lavmfx_core::audiofx::chain;
        let mix = self.comp.audio_mix();
        // Buses: composition, groups, layers (parents first).
        let fx_of = |t: Option<&lavmfx_core::AudioTrack>| t.map(|t| chain(&t.effects)).unwrap_or_default();
        let mut buses = vec![Bus {
            key: u64::MAX,
            parent: None,
            gain: mix.first().map_or(1.0, |m| m.comp),
            pan: 0.0,
            fx: fx_of(self.comp.audio.as_ref()),
        }];
        for (g, gm) in self.comp.layergroups.iter().zip(self.comp.group_audio_mix()) {
            buses.push(Bus {
                key: g.id as u64,
                parent: Some(0),
                gain: gm.gain,
                pan: gm.pan,
                fx: fx_of(g.audio.as_ref()),
            });
        }
        let first_layer = buses.len();
        for (l, m) in self.comp.layers.iter().zip(&mix) {
            buses.push(Bus {
                key: l.id as u64,
                parent: Some(m.group.map_or(0, |g| g + 1)),
                gain: m.stage,
                pan: m.stage_pan,
                fx: fx_of(l.audio.as_ref()),
            });
        }
        let mut found: Vec<(Slot, PathBuf)> = Vec::new();
        let mut wants: Vec<crate::audio::Want> = Vec::new();
        for li in 0..self.playing.len() {
            let Some(m) = mix.get(li).copied() else { continue };
            // Two overlapping timeline clips sound at their own gains (the
            // earlier one under the later: what the later one leaves of it).
            let tl_pair = self.tl_overlap(li).is_some();
            let top_gain = self.playing[li].as_ref().map_or(1.0, |p| self.tl_run.gain(p.slot));
            let progress = self
                .outgoing
                .get(li)
                .and_then(Option::as_ref)
                .map(|o| if tl_pair { top_gain } else { o.progress() });
            let parts = [
                (
                    self.playing[li].as_ref(),
                    if tl_pair { 1.0 } else { progress.unwrap_or(1.0) },
                    0u64,
                ),
                (
                    self.outgoing
                        .get(li)
                        .and_then(Option::as_ref)
                        .and_then(|o| o.pb.as_ref()),
                    1.0 - progress.unwrap_or(1.0),
                    1u64 << 62,
                ),
            ];
            for (pb, fade, tag) in parts {
                let Some(pb) = pb else { continue };
                let s = pb.slot;
                let Some(c) = self.comp.clip(s.deck, s.layer, s.col).filter(|c| c.id == s.clip) else {
                    continue;
                };
                // A folder clip sounds its current file.
                let Some(path) = c.video_path().map(PathBuf::from).or_else(|| pb.folder_file()) else {
                    continue;
                };
                let tag = tag ^ pb.folder.as_ref().map_or(0, |f| f.serial << 40);
                let (cv, cp) = c.audio.as_ref().map_or((1.0, 0.0), |a| {
                    (
                        lavmfx_core::mix::db_gain(a.track.volume.value),
                        a.track.pan.value as f32,
                    )
                });
                let fx = fx_of(c.audio.as_ref().map(|a| &a.track));
                if c.audio.is_none() && tag == 0 {
                    found.push((s, path.clone()));
                }
                // Loop Crossfade: in the overlap the clip's other end is a second
                // voice. Voice keys alternate by lap, so the one that played the
                // start during the overlap goes on as the main voice after the wrap.
                let lap_key = |lap: i64| {
                    if pb.overlap_secs() > 0.0 && lap & 1 == 1 {
                        1u64 << 61
                    } else {
                        0
                    }
                };
                let overlap = pb.overlap_head();
                let main_share = overlap.map_or(1.0, |(_, m)| 1.0 - m as f32);
                let voices = [
                    Some((pb.offset(), main_share, lap_key(pb.head.lap))),
                    overlap.map(|(pos, m)| (pos, m as f32, lap_key(pb.head.lap + 1))),
                ];
                let tl_gain = self.tl_run.gain(s);
                for (pos, share, lap_tag) in voices.into_iter().flatten() {
                    let g = cv * fade * share * tl_gain;
                    wants.push(crate::audio::Want {
                        key: (s.clip as u64) ^ tag ^ lap_tag,
                        path: path.clone(),
                        layer: li,
                        pos,
                        duration: pb.duration(),
                        random: pb.settings.muted_by_jumps(),
                        gains: [g, g, m.layer * g],
                        pan: cp,
                        bus: first_layer + li,
                        fx: fx.clone(),
                    });
                }
            }
        }
        if let Some(r) = &mut self.show_render {
            // A show render mixes the sound offline once the frame is ready.
            r.sound = Some((wants, buses));
        } else {
            self.audio.play(&wants, buses, self.last_tick, self.last_wall_dt);
        }
        for (s, path) in found {
            if self.audio.has_audio(&path) == Some(true) {
                let ids = &mut self.comp.ids;
                let track = lavmfx_core::AudioTrack::new(ids);
                if let Some(c) = self.comp.clip_mut(s.deck, s.layer, s.col) {
                    c.audio = Some(lavmfx_core::AudioTrackClip {
                        track,
                        description: None,
                        fileinfo: None,
                    });
                }
            }
        }
    }

    /// Advance running transitions: outgoing clips keep playing (with the
    /// transport settings they had) until the transition is over.
    fn tick_transitions(&mut self, dt: f64) {
        for li in 0..self.outgoing.len() {
            let Some(o) = &mut self.outgoing[li] else { continue };
            o.elapsed += dt;
            if o.elapsed >= o.duration {
                if let Some(pb) = self.outgoing[li].take().and_then(|o| o.pb) {
                    self.remember(&pb);
                }
                self.compositor.end_transition(li);
                continue;
            }
            if let Some(pb) = &mut o.pb {
                // A timeline clip under the next one: its position comes from the show time.
                if let Some(t) = self.tl_run.source_time(pb.slot) {
                    pb.settings.smpte = Some(lavmfx_core::transport::SmpteFollow { input: 0, offset: 0.0 });
                    pb.smpte_time = Some(t);
                }
                match pb.tick(dt) {
                    Tick::Frame(f) => self
                        .compositor
                        .set_outgoing_frame(&self.gpu.device, &self.gpu.queue, li, &f),
                    Tick::Ended => o.pb = None, // its last frame stays while fading
                    Tick::Nothing => {}
                }
            }
        }
    }

    /// Which layer each staged clip (Media Bin / timeline launch) is on:
    /// (index in `timeline.staged`, layer), playing, opening or fading out.
    fn staged_layers(&self) -> Vec<(usize, usize)> {
        let stage = lavmfx_core::timeline::STAGE_DECK;
        let mut out = Vec::new();
        for li in 0..self.comp.layers.len() {
            let slots = [
                self.playing.get(li).and_then(Option::as_ref).map(|p| p.slot),
                self.opening.get(li).and_then(Option::as_ref).map(|o| o.slot),
                self.outgoing
                    .get(li)
                    .and_then(Option::as_ref)
                    .and_then(|o| o.pb.as_ref())
                    .map(|p| p.slot),
            ];
            for s in slots.into_iter().flatten().filter(|s| s.deck == stage) {
                if !out.iter().any(|&(k, _)| k == s.col) {
                    out.push((s.col, li));
                }
            }
        }
        out
    }

    /// Video opacity of the clip playing on layer `li` (1 when none).
    fn clip_opacity(&self, li: usize) -> f32 {
        let Some(s) = self.playing.get(li).and_then(Option::as_ref).map(|p| p.slot) else {
            return 1.0;
        };
        let own = self
            .comp
            .clip(s.deck, s.layer, s.col)
            .and_then(|c| c.video.as_ref())
            .map_or(1.0, |v| v.track.opacity.value as f32);
        match self.tl_overlap(li) {
            Some((_, mix_opacity)) => own * mix_opacity,
            None => own * self.tl_run.gain(s),
        }
    }

    /// Bypassed layers (also via their group) and groups: slices with them as
    /// Input Source go black; Video Routers still read them.
    fn bypassed_routes(&self) -> Vec<lavmfx_core::sources::RouteTarget> {
        use lavmfx_core::sources::RouteTarget;
        let group_off = |g: usize| self.comp.layergroups.get(g).is_some_and(|g| g.bypassed.value);
        let layers = self.comp.layers.iter().enumerate().filter_map(|(li, l)| {
            (l.bypassed.value || self.comp.group_of(li).is_some_and(group_off)).then_some(RouteTarget::Layer(li))
        });
        let groups = (0..self.comp.layergroups.len())
            .filter(|&g| group_off(g))
            .map(RouteTarget::Group);
        layers.chain(groups).collect()
    }

    /// The topmost visible layer playing a Slice Outline source, with its
    /// opacity: the outputs lay its picture over the screen; it isn't mixed
    /// into the composition.
    fn slice_outline(&self) -> Option<(usize, f32)> {
        use lavmfx_core::sources::ClipSource;
        let draws = self.layer_draws();
        (0..self.playing.len()).rev().find_map(|li| {
            let s = self.playing[li].as_ref()?.slot;
            let v = self.comp.clip(s.deck, s.layer, s.col)?.video.as_ref()?;
            let Some(ClipSource::Generator(name)) = &v.source else {
                return None;
            };
            let opacity = draws.get(li).map_or(0.0, |d| d.opacity);
            (name == lavmfx_core::sources::SLICE_OUTLINE && opacity > 0.0).then_some((li, opacity))
        })
    }

    /// Direction index (0 back, 1 pause, 2 forward) of the clip playing on layer `li`.
    fn playing_direction(&self, li: usize) -> Option<i32> {
        let s = self.playing.get(li)?.as_ref()?.slot;
        let t = self.comp.clip(s.deck, s.layer, s.col)?.transport.as_ref()?;
        Some(match t {
            lavmfx_core::Transport::Timeline(t) => t.controls.playdirection.index,
            lavmfx_core::Transport::BpmSync(t) => t.controls.playdirection.index,
        })
    }

    // ------------------------------------------------------------ layouts

    /// Write the layout to `layout.json` when it changed (checked once a second).
    fn autosave_layout(&mut self) {
        if self.layout_checked.elapsed().as_secs_f32() < 1.0 {
            return;
        }
        self.layout_checked = Instant::now();
        let json = dock::to_json(&self.dock, self.view);
        if json != self.layout_saved {
            dock::save_current(&json);
            self.layout_saved = json;
        }
    }

    /// A built-in layout, with the view switches and colours it comes with.
    fn apply_preset(&mut self, name: &str) {
        let comp_monitor;
        (self.dock, comp_monitor) = dock::preset_and_monitor(name);
        let (view, theme) = dock::preset_extras(name);
        if let Some(v) = view {
            self.view.set_switches(&v);
            // The extra preview monitors the layout opens show what it says.
            for n in 0..dock::MORE_PREVIEWS {
                if dock::is_open(&self.dock, dock::Tab::PreviewMore(n)) {
                    let i = usize::from(n) + 1;
                    self.view.preview_sources[i] = v.preview_sources[i];
                }
            }
        }
        if let Some(m) = comp_monitor {
            self.view.preview_sources[m] = dock::PreviewSource::Composition;
        }
        if let Some(t) = theme.and_then(|n| themes::builtin().into_iter().find(|t| t.name == n)) {
            self.set_look(&t.look);
        }
    }

    /// Switch to these colours (the UI scale stays) and save them.
    fn set_look(&mut self, look: &theme::Appearance) {
        if !self.prefs.appearance.same_colours(look) {
            self.prefs.appearance.set_colours(look);
            self.prefs_dirty = Some(std::time::Instant::now());
        }
    }

    fn apply_layout(&mut self, l: dock::LayoutFile) {
        self.dock = l.dock;
        self.view = l.view;
        if let Some(look) = &l.look {
            self.set_look(look);
        }
        dock::add_preview(&mut self.dock);
        // Layouts saved with the Composition Monitor: a preview monitor on
        // the composition in its place.
        if let Some(m) = dock::fold_monitor(&mut self.dock) {
            self.view.preview_sources[m] = dock::PreviewSource::Composition;
        }
        dock::add_group_tab(&mut self.dock);
        dock::add_effects_tab(&mut self.dock);
        dock::add_sources_tab(&mut self.dock);
        dock::add_slices_tab(&mut self.dock);
        dock::add_external_fft_tab(&mut self.dock);
    }

    /// The Effects browser tab: drag effects onto panels / clips;
    /// double-click tries one on the Preview Monitor.
    fn effects_browser(&mut self, ui: &mut egui::Ui) {
        let on = self
            .preview_fx
            .as_ref()
            .filter(|_| self.preview_fx_on)
            .map(|p| p.0.clone());
        let (picked, clicked) = effects_ui::browser(ui, on.as_ref());
        if clicked.is_some() && clicked == on {
            self.preview_fx_keep = true;
        }
        if let Some(d) = picked {
            self.audition_effect(d);
        }
    }

    /// Show `d` over the Preview Monitor (starting a preview of the selected
    /// clip when nothing is previewed).
    fn audition_effect(&mut self, d: effects_ui::FxDrop) {
        let Some(fx) = effects_ui::make_effect(&mut self.comp.ids, &d) else {
            return;
        };
        let name = fx.display_name.clone();
        self.preview_fx = Some((d, fx));
        self.preview_fx_on = true;
        self.preview_fx_keep = true;
        if self.preview.is_none() && self.preview_opening.is_none() {
            match self.selected_clip {
                Some((l, c))
                    if self
                        .comp
                        .layers
                        .get(l)
                        .and_then(|x| x.clips.get(c))
                        .is_some_and(|c| !c.is_empty()) =>
                {
                    self.preview_clip(l, c);
                }
                _ => {
                    self.status =
                        format!("{name}: preview a clip (click its thumbnail) to see it on the Preview Monitor");
                    return;
                }
            }
        }
        self.status = format!("Trying {name} on the Preview Monitor (click elsewhere to switch it off)");
    }

    /// The Sources browser tab; double-click loads the source into the selected slot (or the
    /// first empty slot of the bottom layer) and plays it.
    fn sources_browser(&mut self, ui: &mut egui::Ui) {
        if let Some(name) = effects_ui::sources_browser(ui) {
            let (li, ci) = self.default_target();
            while ci >= self.comp.columns.len() {
                self.comp.add_column();
            }
            self.ensure_layers();
            if li < self.comp.layers.len() {
                if !self.comp.layers[li].clips[ci].is_empty() {
                    self.eject(li, ci);
                }
                if self.comp.layers[li].clips[ci].load_source(&mut self.comp.ids, &name) {
                    self.select_only((li, ci));
                    self.trigger(li, ci);
                }
            }
        }
    }

    /// Effects dragged (from the browser, or moved from a chain; Alt/Ctrl = copy) and released
    /// over the grid: a filled clip slot → that clip, a layer's header → the layer, a group
    /// band → the group.
    fn effect_drop_on_grid(&mut self, ctx: &egui::Context) {
        let moving = egui::DragAndDrop::payload::<effects_ui::FxMove>(ctx);
        let source = egui::DragAndDrop::payload::<effects_ui::SourceDrop>(ctx);
        if moving.is_none() && source.is_none() && !egui::DragAndDrop::has_payload_of_type::<effects_ui::FxDrop>(ctx) {
            return;
        }
        let Some(pos) = ctx.pointer_latest_pos().filter(|p| self.grid_view.contains(*p)) else {
            return;
        };
        let filled = |li: usize, ci: usize| {
            self.comp
                .layers
                .get(li)
                .and_then(|l| l.clips.get(ci))
                .is_some_and(|c| c.video.is_some())
        };
        let slot = self
            .slot_rects
            .iter()
            .find(|(r, _)| pos.x >= self.grid_pin && r.contains(pos))
            .map(|(r, s)| (*r, *s));
        // Sources go into any slot (replacing its clip); effects into an empty slot make an
        // effect clip.
        if let Some((r, (li, ci))) = slot
            && (source.is_some() || !filled(li, ci))
        {
            self.drop_into_slot(ctx, r, (li, ci), moving.is_some());
            return;
        }
        let hit = match slot {
            Some((r, (li, ci))) => filled(li, ci).then_some((r, FxTarget::Clip(li, ci))),
            None => {
                // Layer header = the row left of its first slot.
                // Layer header = the pinned column left of the slots.
                let layer = self.layer_rows.iter().find(|(r, _)| r.contains(pos)).map(|(r, li)| {
                    let left = self.grid_view.left().max(r.left());
                    (
                        egui::Rect::from_min_max(egui::pos2(left, r.top()), egui::pos2(self.grid_pin, r.bottom())),
                        FxTarget::Layer(*li),
                    )
                });
                layer.filter(|(r, _)| r.contains(pos)).or_else(|| {
                    self.group_bands
                        .iter()
                        .find(|(r, _)| r.contains(pos))
                        .and_then(|(r, li)| self.comp.group_of(*li).map(|g| (*r, FxTarget::Group(g))))
                })
            }
        };
        let Some((rect, target)) = hit else { return };
        let copy = moving.is_some() && effects_ui::copy_held(ctx);
        let colour = if copy { theme::cur().accent } else { theme::cur().drop };
        ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("fx-grid-drop"),
        ))
        .rect_stroke(rect, 2.0, egui::Stroke::new(2.0, colour), egui::StrokeKind::Inside);
        if !ctx.input(|i| i.pointer.any_released()) {
            return;
        }
        let what = match target {
            FxTarget::Clip(li, ci) => format!("layer {} · clip {}", li + 1, ci + 1),
            FxTarget::Layer(li) => format!("layer {}", li + 1),
            FxTarget::Group(g) => format!("group {}", g + 1),
            FxTarget::Composition => "the composition".into(),
        };
        let end = self.comp.effects(target).map_or(0, Vec::len);
        if let Some(m) = effects_ui::take::<effects_ui::FxMove>(ctx) {
            if self.comp.transfer_effect(m.from, m.index, target, end, copy).is_some() {
                let verb = if copy { "Copied" } else { "Moved" };
                self.status = format!("{verb} {} to {what}", m.name);
            }
        } else if let Some(d) = effects_ui::take::<effects_ui::FxDrop>(ctx)
            && effects_ui::apply_drop(&mut self.comp, target, &d, None)
        {
            self.status = format!("Added {} to {what}", d.effect);
        }
    }

    /// A source, or an effect onto an empty slot: a new source / effect clip there.
    fn drop_into_slot(&mut self, ctx: &egui::Context, rect: egui::Rect, (li, ci): (usize, usize), moving: bool) {
        let copy = moving && effects_ui::copy_held(ctx);
        let colour = if copy { theme::cur().accent } else { theme::cur().drop };
        ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("fx-slot-new"),
        ))
        .rect_stroke(rect, 2.0, egui::Stroke::new(2.0, colour), egui::StrokeKind::Inside);
        if !ctx.input(|i| i.pointer.any_released()) {
            return;
        }
        let made = if let Some(s) = effects_ui::take::<effects_ui::SourceDrop>(ctx) {
            if !self.comp.layers[li].clips[ci].is_empty() {
                self.eject(li, ci);
            }
            let ok = match s.name.strip_prefix(render_ui::FILE_PREFIX) {
                Some(path) => self.put_file(Path::new(path), (li, ci)),
                None => self.comp.layers[li].clips[ci].load_source(&mut self.comp.ids, &s.name),
            };
            ok.then(|| format!("Source {}", s.name))
        } else if let Some(m) = effects_ui::take::<effects_ui::FxMove>(ctx) {
            let ids = &mut self.comp.ids;
            self.comp.layers[li].clips[ci].make_effect_clip(ids, &m.name);
            self.comp
                .transfer_effect(m.from, m.index, FxTarget::Clip(li, ci), usize::MAX, copy)
                .map(|_| format!("Effect clip {}", m.name))
        } else if let Some(d) = effects_ui::take::<effects_ui::FxDrop>(ctx) {
            let ids = &mut self.comp.ids;
            let ok = self.comp.layers[li].clips[ci].load_effect_clip(ids, &d.effect);
            if ok && d.preset.is_some() {
                // Recall the preset on the new clip's effect.
                let clip = &mut self.comp.layers[li].clips[ci];
                if let Some(v) = clip.video.as_mut() {
                    v.track.effects.pop();
                }
                effects_ui::apply_drop(&mut self.comp, FxTarget::Clip(li, ci), &d, None);
            }
            ok.then(|| format!("Effect clip {}", self.comp.layers[li].clips[ci].name.value))
        } else {
            None
        };
        if let Some(what) = made {
            self.status = format!("{what} in layer {} · clip {}", li + 1, ci + 1);
            self.select_only((li, ci));
        }
    }

    fn view_menu(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Panels").weak());
        for t in dock::Tab::ALL {
            let mut shown = dock::is_visible(&self.dock, t);
            let behind = !shown && dock::is_open(&self.dock, t);
            let r = ui.checkbox(&mut shown, t.title());
            let r = if behind {
                r.on_hover_text("Open behind another tab: click to bring it to the front")
            } else {
                r
            };
            if r.clicked() {
                dock::show_or_hide_tab(&mut self.dock, t);
            }
        }
        self.bins_view_menu(ui);
        self.surface_view_menu(ui);
        let more = (0..dock::MORE_PREVIEWS).flat_map(|n| {
            [
                dock::Tab::PreviewMore(n),
                dock::Tab::LayerMore(n),
                dock::Tab::GroupMore(n),
                dock::Tab::Surface(n + 1),
            ]
        });
        for t in more.collect::<Vec<_>>() {
            if dock::is_open(&self.dock, t) {
                let mut shown = true;
                if ui.checkbox(&mut shown, t.title()).clicked() {
                    dock::toggle_tab(&mut self.dock, t);
                }
            }
        }
        if ui
            .button("New Preview Monitor")
            .on_hover_text("Another monitor; pick what it shows at its top: the clip preview, a layer or a group")
            .clicked()
        {
            if dock::open_new_preview(&mut self.dock).is_none() {
                self.status = "All preview monitors are open".into();
            }
            ui.close();
        }
        if ui
            .button("New Layer Panel")
            .on_hover_text("Another Layer panel; its picker shows the selected layer or always one layer")
            .clicked()
        {
            if dock::open_new_layer_panel(&mut self.dock).is_none() {
                self.status = "All Layer panels are open".into();
            }
            ui.close();
        }
        if ui
            .button("New Group Panel")
            .on_hover_text("Another Group panel; its picker shows the selected group or always one group")
            .clicked()
        {
            if dock::open_new_group_panel(&mut self.dock).is_none() {
                self.status = "All Group panels are open".into();
            }
            ui.close();
        }
        if ui
            .button("New Control Panel View")
            .on_hover_text("Another Control Panel tab, to have two panels in view at once")
            .clicked()
        {
            if dock::open_new_surface(&mut self.dock).is_none() {
                self.status = "All Control Panel tabs are open".into();
            }
            ui.close();
        }
        ui.separator();
        ui.checkbox(&mut self.view.toolbar, "Toolbar (BPM, FFT gain)")
            .on_hover_text("The Clock panel (Panels above) has the tempo controls too, bigger");
        ui.checkbox(&mut self.view.audio_controls, "Audio controls")
            .on_hover_text("Show audio controls: M / A faders in the layer headers and the Audio sections of the Composition, Group, Layer and Clip panels");
        ui.checkbox(&mut self.view.dashboards, "Dashboards").on_hover_text(
            "Show the Dashboard sections of the Composition, Group, Layer and Clip panels. \
             Hidden, their knobs keep working",
        );
        ui.checkbox(&mut self.view.layer_transport, "Layer transport");
        ui.checkbox(&mut self.view.layer_transition, "Layer transition");
        ui.checkbox(&mut self.view.crossfader, "Crossfader")
            .on_hover_text("Show the crossfader and every A/B control (grid, Composition / Layer / Group panels)");
        ui.separator();
        ui.menu_button("Layouts", |ui| {
            for name in dock::PRESETS {
                let hover = match *name {
                    "Clip Launcher" => "The clip grid first, toolbar on top; Dark colours",
                    "Modular" => {
                        "The Media Bin instead of the clip grid, the Composition, Layer and Clip panels side by side, \
                         the Clock panel instead of the toolbar, signals; LightMustard colours"
                    }
                    "Hybrid" => {
                        "The Media Bin in front of the grid and the timeline, two preview monitors, signals, \
                         cues, toolbar on; DarkFocus colours"
                    }
                    _ => "Moves the panels only",
                };
                if ui.button(*name).on_hover_text(hover).clicked() {
                    self.apply_preset(name);
                    ui.close();
                }
            }
            let saved = dock::saved_names();
            if !saved.is_empty() {
                ui.separator();
                ui.label(RichText::new("Saved").weak());
            }
            for name in saved {
                ui.horizontal(|ui| {
                    if ui.button(&name).clicked() {
                        match dock::load_named(&name) {
                            Ok(l) => {
                                self.apply_layout(l);
                                self.take_layout_pins();
                            }
                            Err(e) => self.status = format!("Layout {name}: {e}"),
                        }
                        ui.close();
                    }
                    let x = widgets::icon_button(ui, widgets::Icon::Close, false, egui::vec2(18.0, 18.0), true);
                    if x.on_hover_text("Delete this layout").clicked()
                        && let Err(e) = dock::delete_named(&name)
                    {
                        self.status = format!("Delete layout: {e}");
                    }
                });
            }
            ui.separator();
            if ui.button("Save Layout As…").clicked() {
                self.layout_name = Some(String::new());
                ui.close();
            }
        });
    }

    /// "Save Layout As…" dialog (a text field inside a menu would close it).
    fn layout_dialog(&mut self, ctx: &egui::Context) {
        let Some(name) = &mut self.layout_name else { return };
        let mut save = false;
        let r = egui::Modal::new(egui::Id::unique("save-layout")).show(ctx, |ui| {
            ui.heading("Save layout");
            let edit = ui.add(
                egui::TextEdit::singleline(name)
                    .hint_text("Layout name")
                    .desired_width(220.0),
            );
            if !edit.has_focus() && !ui.memory(|m| m.has_focus(edit.id)) && name.is_empty() {
                edit.request_focus();
            }
            let ok = !name.trim().is_empty();
            save = ok && edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.checkbox(&mut self.layout_keeps_look, "Keep my colours with it")
                .on_hover_text("Loading this layout then switches to the colours in use now");
            ui.horizontal(|ui| {
                save |= ui.add_enabled(ok, egui::Button::new("Save")).clicked();
                if ui.button("Cancel").clicked() {
                    ui.close();
                }
            });
        });
        if save {
            let look = self.layout_keeps_look.then_some(&self.prefs.appearance);
            let json = dock::to_json_with(&self.dock, self.view, look);
            self.status = match dock::save_named(name, &json) {
                Ok(n) => format!("Layout saved: {n}"),
                Err(e) => format!("Save layout: {e}"),
            };
            self.layout_name = None;
        } else if r.should_close() {
            self.layout_name = None;
        }
    }

    /// Effect chains of this frame: playing clip + layer per layer (outgoing
    /// clips too), groups, composition.
    fn fx_frame(&self) -> lavmfx_render::FxFrame {
        use effects_ui::draws;
        let comp = &self.comp;
        let (w, h) = comp.resolution();
        text::set_frame(w, h, self.comp_secs);
        let clip_fx = |s: Option<Slot>| effects_ui::clip_draws(s.and_then(|s| comp.clip(s.deck, s.layer, s.col)));
        let n = comp.layers.len();
        let mut f = lavmfx_render::FxFrame::default();
        for li in 0..n {
            let layer = draws(comp.effects(FxTarget::Layer(li)));
            let cur = self.playing.get(li).and_then(Option::as_ref).map(|p| p.slot);
            f.layer.push([clip_fx(cur), layer.clone()].concat());
            let out = self.outgoing_slot(li);
            let mut chain = [clip_fx(out), layer].concat();
            chain.retain(|e| !e.feedback);
            f.outgoing.push(chain);
        }
        f.group = (0..comp.layergroups.len())
            .map(|g| draws(comp.effects(FxTarget::Group(g))))
            .collect();
        f.composition = draws(comp.effects(FxTarget::Composition));
        f.images = text::images(&f);
        f.slices = self.outputs.fx_slices();
        f.fft = self.isf_fft();
        f
    }

    /// External FFT as ISF `audioFFT` inputs see it (after the global threshold).
    fn isf_fft(&self) -> lavmfx_core::fft::Spectrum {
        lavmfx_core::fft::gate_spectrum(&self.fft_external, self.prefs.audio.fft_threshold)
    }

    /// Video Router clips list the current layers / groups as inputs.
    fn refresh_router_inputs(&mut self) {
        use lavmfx_core::sources::{ROUTER, ROUTER_INPUT, router_options};
        let opts = router_options(self.comp.layers.len(), self.comp.layergroups.len());
        for l in &mut self.comp.layers {
            for c in &mut l.clips {
                let Some(v) = c.video.as_mut() else { continue };
                if !matches!(&v.source, Some(lavmfx_core::sources::ClipSource::Generator(n)) if n == ROUTER) {
                    continue;
                }
                if let Some(lavmfx_core::Param::Choice(ch)) =
                    v.sourceparams.as_mut().and_then(|p| p.get_mut(ROUTER_INPUT))
                    && ch.options != opts
                {
                    ch.options = opts.clone();
                    let i = opts.iter().position(|o| *o == ch.value).unwrap_or(0);
                    ch.index = i as i32;
                    ch.value = opts[i].clone();
                }
            }
        }
    }

    /// Follow the composition resolution: resize both compositors (the
    /// preview renders at the same size so pixel params match) and re-point
    /// their egui textures.
    fn sync_resolution(&mut self) {
        let (w, h) = self.comp.resolution();
        let (w, h) = (w.clamp(16, 8192), h.clamp(16, 8192));
        let filter = eframe::wgpu::FilterMode::Linear;
        if self.compositor.size() != (w, h) {
            self.compositor.resize(&self.gpu.device, w, h);
            self.gpu.renderer.write().update_egui_texture_from_wgpu_texture(
                &self.gpu.device,
                self.compositor.view(),
                filter,
                self.comp_tex,
            );
        }
        if self.preview_comp.size() != (w, h) {
            self.preview_comp.resize(&self.gpu.device, w, h);
            self.gpu.renderer.write().update_egui_texture_from_wgpu_texture(
                &self.gpu.device,
                self.preview_comp.view(),
                filter,
                self.preview_tex,
            );
        }
    }

    /// Sizing of the clip in `slot` (its Resize choice).
    fn clip_fit(&self, slot: Option<Slot>) -> lavmfx_render::Fit {
        slot.and_then(|s| self.comp.clip(s.deck, s.layer, s.col))
            .and_then(|c| c.video.as_ref())
            .map_or(lavmfx_render::Fit::Fit, |v| {
                lavmfx_render::Fit::from_index(v.resize.index)
            })
    }

    /// What a playing clip's layer chain starts from: its video frame, nothing (sources) or
    /// the layers below (effect clips).
    fn clip_input(&self, slot: Option<Slot>) -> lavmfx_render::LayerInput {
        use lavmfx_core::sources::ClipSource;
        let clip = slot.and_then(|s| self.comp.clip(s.deck, s.layer, s.col));
        match clip.and_then(|c| c.source()) {
            Some(ClipSource::Generator(name)) if lavmfx_core::sources::routed_source(name) => {
                use lavmfx_core::sources::RouteTarget;
                let params = clip
                    .and_then(|c| c.video.as_ref())
                    .and_then(|v| v.sourceparams.as_ref());
                let r = match lavmfx_core::sources::clip_route(name, params) {
                    Some(RouteTarget::Layer(i)) => lavmfx_render::Route::Layer(i as u32),
                    Some(RouteTarget::Group(i)) => lavmfx_render::Route::Group(i as u32),
                    _ => lavmfx_render::Route::Composition,
                };
                lavmfx_render::LayerInput::Route(r)
            }
            Some(ClipSource::Generator(_)) => lavmfx_render::LayerInput::Clear,
            Some(ClipSource::Effect) => lavmfx_render::LayerInput::Below,
            Some(
                ClipSource::Ndi(_)
                | ClipSource::Share(_)
                | ClipSource::Capture(_)
                | ClipSource::Folder(_)
                | ClipSource::Stack(_),
            )
            | None => lavmfx_render::LayerInput::Frame,
        }
    }

    /// Loop Crossfade mix of layer `li`'s clip (None during a transition,
    /// which uses the same compositor slot).
    fn overlap_mix(&self, li: usize) -> Option<f64> {
        if self.outgoing.get(li).is_some_and(Option::is_some) {
            return None;
        }
        self.playing
            .get(li)
            .and_then(Option::as_ref)
            .and_then(Playback::overlap_mix)
    }

    /// What the compositor's outgoing slot of layer `li` shows: a
    /// transition's outgoing clip, or in a Loop Crossfade overlap the clip itself.
    fn outgoing_slot(&self, li: usize) -> Option<Slot> {
        match self.outgoing.get(li).and_then(Option::as_ref) {
            Some(o) => o.pb.as_ref().map(|p| p.slot),
            None => self
                .overlap_mix(li)
                .and(self.playing.get(li).and_then(Option::as_ref).map(|p| p.slot)),
        }
    }

    /// How the compositor draws each layer: mix settings plus running transitions.
    fn layer_draws(&self) -> Vec<LayerDraw> {
        self.comp
            .layer_mix()
            .into_iter()
            .enumerate()
            .map(|(li, m)| LayerDraw {
                group: m.group.map(|g| g as u32),
                opacity: m.opacity * self.clip_opacity(li),
                blend: self
                    .playing
                    .get(li)
                    .and_then(Option::as_ref)
                    .and_then(|p| self.comp.clip(p.slot.deck, p.slot.layer, p.slot.col))
                    .and_then(lavmfx_core::Clip::blend_override)
                    .unwrap_or(m.blend),
                transition: self
                    .tl_overlap(li)
                    .map(|(top, _)| Transition {
                        progress: top,
                        blend: 0, // Alpha
                    })
                    .or_else(|| {
                        self.outgoing.get(li).and_then(Option::as_ref).map(|o| Transition {
                            progress: o.progress(),
                            blend: self.comp.layers[li].transition_mode(),
                        })
                    })
                    .or_else(|| {
                        // Loop Crossfade: the clip's other end fades in over the overlap.
                        self.overlap_mix(li).map(|m| Transition {
                            progress: 1.0 - m as f32,
                            blend: 0, // Alpha
                        })
                    }),
                fit: self.clip_fit(self.playing.get(li).and_then(Option::as_ref).map(|p| p.slot)),
                input: self.clip_input(self.playing.get(li).and_then(Option::as_ref).map(|p| p.slot)),
                fit_prev: self.clip_fit(self.outgoing_slot(li)),
            })
            .collect()
    }

    /// Selected clip panel: name banner,
    /// Transport (time, timeline, direction icons, play mode, speed,
    /// duration), Video.
    /// The effect chain a dock panel shows (drop target for the whole panel).
    pub(crate) fn panel_fx_target(&self, tab: dock::Tab) -> Option<FxTarget> {
        match tab {
            dock::Tab::Clip => self.selected_clip.map(|(li, ci)| FxTarget::Clip(li, ci)),
            dock::Tab::Layer | dock::Tab::LayerMore(_) => {
                self.layer_of_panel(tab.layer_index().unwrap_or(0)).map(FxTarget::Layer)
            }
            dock::Tab::Group | dock::Tab::GroupMore(_) => {
                self.group_of_panel(tab.group_index().unwrap_or(0)).map(FxTarget::Group)
            }
            dock::Tab::Composition => Some(FxTarget::Composition),
            _ => None,
        }
    }

    fn clip_panel(&mut self, ui: &mut egui::Ui) {
        let Some((li, ci)) = self.selected_clip else {
            ui.add(egui::Label::new(RichText::new("Drop video or audio files on clip slots (or Composition › Open video…). Click a clip's name strip to play it live, its thumbnail to preview it; click a column header to launch the column.").weak()).wrap());
            return;
        };
        // A click anywhere in the Clip panel selects the clip's layer.
        if widgets::pressed_in(ui, ui.max_rect()) {
            self.selected_layer = Some(li);
        }
        let deck = self.comp.active_deck();
        let Some(clip) = self.comp.layers.get(li).and_then(|l| l.clips.get(ci)) else {
            return;
        };
        if clip.is_empty() {
            ui.label(RichText::new(format!("Layer {} · clip {}: empty", li + 1, ci + 1)).weak());
            return;
        }
        let clip_id = clip.id;
        let path = clip.video_path().filter(|_| !clip.is_missing()).map(str::to_owned);
        let audio_only = path
            .as_deref()
            .is_some_and(|p| lavmfx_media::is_audio_file(Path::new(p)));
        let thumb = path
            .as_deref()
            .filter(|_| !audio_only)
            .and_then(|p| self.thumbs.get(p).map(|t| t.id()));
        let wave = path.as_deref().and_then(|p| self.waves.get(p));
        let clip = &mut self.comp.layers[li].clips[ci];
        clip_banner(
            ui,
            &mut clip.name.value,
            thumb,
            wave.as_deref(),
            &match &self.clip_panel_bin {
                Some((label, _)) => label.clone(),
                None => format!("Layer {} · Clip {}", li + 1, ci + 1),
            },
        );
        // Drag or right-click a section's band to put it elsewhere (saved with the composition).
        let show_dash = widgets::dashboards_shown(ui.ctx());
        let mut srt = widgets::Sorted::begin(ui, "Clip");
        if show_dash {
            srt.item(ui, "Dashboard", |ui| {
                widgets::dashboard_section(ui, &mut clip.dashboard, &mut self.comp.ids, ("clip", clip_id), false)
            });
        }
        // Live playback of this clip, else its preview (Preview Monitor).
        let has_video = clip.video.is_some();
        // /2 and *2 on Speed, and no Duration of their own: only a still image
        // or a generator needs one.
        let timed_file = clipboard::timed_file(clip);
        let live = self.playing.get(li).and_then(Option::as_ref).is_some_and(|p| {
            // A bin clip plays as a staged copy under its own id.
            p.slot.clip == clip_id && (p.slot.deck == deck || self.clip_panel_bin.is_some())
        });
        let mut action = None;
        // One section for the picture and how it plays.
        let title = if has_video { "Video" } else { "Transport" };
        srt.item_as(ui, "Video", title, |ui| {
            let open = widgets::section_header(ui, "Video", title, true, false);
            if open.open {
                self.clip_video_rows(ui, (li, ci), live, thumb);
            }
            let clip = &mut self.comp.layers[li].clips[ci];
            let grid_clip = self.clip_panel_bin.is_none();
            let pb = if live {
                self.playing[li].as_mut()
            } else {
                self.preview.as_mut().filter(|p| p.slot.clip == clip_id)
            };
            let opening = self
                .opening
                .get(li)
                .and_then(Option::as_ref)
                .is_some_and(|o| o.slot.clip == clip_id);
            let file_s = clip.file_seconds();
            let bpm = self.clock.bpm;
            if let Some(lavmfx_core::Transport::BpmSync(t)) = clip.transport.as_mut() {
                t.controls.ensure_bpm(&mut self.comp.ids);
            }
            if let Some(t) = clip.transport.as_mut() {
                t.ensure_crossfade(&mut self.comp.ids);
                t.ensure_random(&mut self.comp.ids);
            }
            // Transport SMPTE 1 / 2: input, its timecode now, its frame rate.
            let smpte_k = match clip.transporttype.index {
                i @ (2 | 3) => Some(i as usize - 2),
                _ => None,
            };
            let smpte_now = smpte_k.and_then(|k| self.smpte.now[k]);
            let smpte_fps = smpte_now.map_or(self.prefs.audio.smpte_fps, |n| n.fps);
            if clip.transport.is_none() && open.open && grid_clip {
                choice_row(ui, "Beat Snap", ("beatsnap", clip_id), &mut clip.beatsnap, |_| true);
            }
            let Some(t) = clip.transport.as_mut() else { return };
            let file_dur = file_s;
            let played_s = clip.trim.and_then(|t| t.span(file_s)).map_or(file_s, |(_, len)| len);
            let (dir, mode, away, speed, sync, smpte_offset, crossfade, random) = transport_controls_mut(t);
            let _ = open.open.then(|| {
                // Time (top right), then the timeline.
                let (pos, dur) = pb.as_ref().map_or((0.0, file_dur), |p| (p.offset(), p.duration()));
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(fmt_clock(pos)).small().weak());
                        if opening {
                            ui.spinner();
                        }
                    });
                });
                let trim_dur = if dur > 0.0 { dur } else { file_dur };
                if let Some(p) = timeline_bar(ui, pos, trim_dur, pb.is_some(), &clip.cues, &mut clip.trim) {
                    action = Some(ClipAction::Scrub(p.0, p.1));
                }
                let cue_addr = format!("/composition/layers/{}/clips/{}", li + 1, ci + 1);
                if let Some(t) = cue_row(ui, &mut clip.cues, pos, pb.is_some(), &cue_addr) {
                    action = Some(ClipAction::Scrub(t, false));
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if let Some(k) = smpte_k {
                        ui.label(RichText::new(format!("Follows SMPTE {}", k + 1)).weak())
                            .on_hover_text("Clip time = timecode − offset. Direction and speed don't apply.");
                    }
                    for (i, (icon, hover)) in [
                        (TransportIcon::Back, "Play backward"),
                        (TransportIcon::Pause, "Pause (Space)"),
                        (TransportIcon::Forward, "Play forward"),
                    ]
                    .into_iter()
                    .enumerate()
                    .filter(|_| smpte_k.is_none())
                    {
                        if transport_icon(ui, icon, dir.index == i as i32)
                            .on_hover_text(hover)
                            .clicked()
                        {
                            dir.select(i);
                            if pb.is_none() && i != 1 {
                                action = Some(ClipAction::Trigger);
                            }
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // Share the space right of the icons; long names end in "…".
                        let w = ((ui.available_width() - 12.0) / 2.0 - 20.0).clamp(40.0, 130.0);
                        ui.spacing_mut().combo_width = w;
                        choice_combo(ui, "playmodeaway", "When triggered again", away);
                        choice_combo(ui, "playmode", "Play mode", mode);
                    });
                });
                ui.add_space(2.0);
                if let (Some(_), Some(off)) = (smpte_k, smpte_offset) {
                    smpte_offset_row(ui, off, smpte_fps, smpte_now);
                } else {
                    let pass = match &sync {
                        Length::Seconds(d) if timed_file && speed.value > 0.0 => {
                            let d = if d.value > 0.0 { d.value } else { file_s };
                            format!("{:.2} s", d / speed.value)
                        }
                        _ => String::new(),
                    };
                    param_row(
                        ui,
                        "Speed",
                        speed,
                        RowOpts {
                            animate: true,
                            hover: "Clip speed, and how long one pass takes (right-click: 1)",
                            halves: timed_file,
                            note: &pass,
                            ..Default::default()
                        },
                    );
                    match sync {
                        Length::Beats(sync) => beats_rows(ui, sync, file_s, bpm, clip_id),
                        Length::Seconds(d) => duration_row(ui, file_s, d, timed_file),
                    }
                }
                if let Some(xf) = crossfade.filter(|_| {
                    lavmfx_core::transport::PlayMode::from_option(&mode.value)
                        == lavmfx_core::transport::PlayMode::LoopCrossfade
                }) {
                    param_row(
                        ui,
                        "Crossfade",
                        xf,
                        RowOpts {
                            hover: "Seconds at the loop point where the clip's end fades into its start \
                                    (at most half the clip)",
                            ..Default::default()
                        },
                    );
                }
                // Under SMPTE the timecode says where the clip is: nothing jumps.
                if smpte_k.is_none()
                    && lavmfx_core::transport::PlayMode::from_option(&mode.value)
                        == lavmfx_core::transport::PlayMode::Random
                {
                    random_rows(ui, random, played_s);
                }
                if grid_clip {
                    choice_row(ui, "Beat Snap", ("beatsnap", clip_id), &mut clip.beatsnap, |_| true);
                }
                ui.horizontal(|ui| {
                    ui.add_space(widgets::SUB_INDENT);
                    let has_pb = pb.is_some();
                    if ui
                        .add_enabled(has_pb, egui::Button::new("|<").small())
                        .on_hover_text("Restart")
                        .clicked()
                    {
                        action = Some(ClipAction::Restart);
                    }
                    if ui
                        .add_enabled(has_pb, egui::Button::new("< 1").small())
                        .on_hover_text("Previous frame (Left)")
                        .clicked()
                    {
                        action = Some(ClipAction::Step(-1));
                    }
                    if ui
                        .add_enabled(has_pb, egui::Button::new("1 >").small())
                        .on_hover_text("Next frame (Right)")
                        .clicked()
                    {
                        action = Some(ClipAction::Step(1));
                    }
                    if ui
                        .add_enabled(has_pb, egui::Button::new("Stop").small())
                        .on_hover_text("Stop layer")
                        .clicked()
                    {
                        action = Some(ClipAction::Stop);
                    }
                    if !live && !opening && ui.button("Trigger").clicked() {
                        action = Some(ClipAction::Trigger);
                    }
                });
            });
            // Transport type at the right of the section header.
            let hr = open.header;
            let mut tt = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(egui::Rect::from_min_max(
                        pos2(ui.max_rect().right() - 110.0, hr.top()),
                        pos2(ui.max_rect().right(), hr.bottom()),
                    ))
                    .layout(egui::Layout::right_to_left(egui::Align::Center)),
            );
            tt.spacing_mut().combo_width = 100.0;
            let mut choice = clip.transporttype.clone();
            if choice_combo_with(
                &mut tt,
                ("transporttype", clip_id),
                "Transport type",
                &mut choice,
                |t| matches!(t, "Timeline" | "BPM Sync" | "SMPTE 1" | "SMPTE 2"),
            ) {
                clip.set_transport_type(&mut self.comp.ids, choice.index.max(0) as usize, bpm);
            }
        });
        srt.item(ui, "Autopilot", |ui| {
            let ap = self.comp.layers[li].clips[ci].autopilot_mut(&mut self.comp.ids);
            let open = widgets::section_header(ui, ("clip-autopilot", clip_id), "Autopilot", false, false);
            if open.open {
                let hover = "How many times the clip plays before the layer's autopilot moves on \
                             (a still image plays 4 beats each time). The change waits for the next bar.";
                let loops = ("Loops", &mut ap.loops, hover);
                widgets::choice_count_row(ui, "Action", ("ap-action", clip_id), &mut ap.action, loops);
            }
        });
        // What a clip without a plain file plays: one section, titled by its kind.
        let source_title = self.comp.layers[li].clips[ci].source().and_then(source_section_title);
        if let Some(title) = source_title {
            srt.item_as(ui, "Source", &title, |ui| self.clip_source_rows(ui, (li, ci), live));
        }
        if self.comp.layers[li].clips[ci].video.is_some() {
            srt.item(ui, "Transform", |ui| {
                effects_ui::transform_block(ui, &mut self.comp, FxTarget::Clip(li, ci))
            });
            srt.item(ui, "Effects", |ui| {
                effects_ui::effects_section(ui, &mut self.comp, FxTarget::Clip(li, ci))
            });
        }
        if let Some(a) = self.comp.layers[li].clips[ci]
            .audio
            .as_mut()
            .filter(|_| self.view.audio_controls)
        {
            let ids = &mut self.comp.ids;
            srt.item(ui, "Audio", |ui| {
                section(ui, "Audio", |ui| {
                    widgets::audio_rows(ui, &mut a.track, true);
                    audio_fx_ui::audio_fx_rows(ui, &mut a.track, ids, ("clip", li, ci));
                })
            });
        }
        srt.end(ui);

        match action {
            Some(ClipAction::Scrub(p, dragging)) => {
                if let Some(pb) = self.clip_target(li, live) {
                    pb.scrubbing = dragging;
                    pb.scrub_to(p);
                }
            }
            Some(ClipAction::Restart) => {
                if let Some(pb) = self.clip_target(li, live) {
                    pb.scrub_to(0.0);
                    pb.played = 0.0;
                }
            }
            Some(ClipAction::Step(n)) if live => self.step(li, n),
            Some(ClipAction::Step(n)) => {
                if let Some(t) = self.comp.layers[li].clips[ci].transport.as_mut() {
                    transport_controls_mut(t).0.select(1); // pause
                }
                if let Some(pb) = self.preview.as_mut() {
                    pb.settings.direction = lavmfx_core::transport::Direction::Pause;
                    pb.step(n);
                }
            }
            Some(ClipAction::Stop) if live => self.stop_layer(li),
            Some(ClipAction::Stop) => self.stop_preview(),
            Some(ClipAction::Trigger) if self.clip_panel_bin.is_some() => {
                if let Some((_, t)) = &mut self.clip_panel_bin {
                    *t = true;
                }
            }
            Some(ClipAction::Trigger) => self.trigger(li, ci),
            None => {
                // Release after a timeline drag.
                if let Some(pb) = self.clip_target(li, live)
                    && pb.scrubbing
                    && !ui.input(|i| i.pointer.primary_down())
                {
                    pb.scrubbing = false;
                }
            }
        }
    }

    /// Clip panel › Video: file info, blend mode, picture size and opacity.
    fn clip_video_rows(
        &mut self,
        ui: &mut egui::Ui,
        (li, ci): (usize, usize),
        live: bool,
        thumb: Option<egui::TextureId>,
    ) {
        let clip_id = self.comp.layers[li].clips[ci].id;
        if let Some(pb) = self.clip_target(li, live).filter(|p| p.slot.clip == clip_id) {
            let preview = if live { "" } else { "preview · " };
            let text = match pb.info() {
                Some(i) if lavmfx_media::is_audio_file(&i.path) => format!("{preview}audio only · {}", i.codec),
                Some(i) if i.is_still => {
                    format!("{preview}{}x{} · {} · still image", i.width, i.height, i.codec)
                }
                Some(i) => format!(
                    "{preview}{}x{} · {} · {:.2} fps · {} · showing {:.0} fps",
                    i.width,
                    i.height,
                    i.codec,
                    i.fps(),
                    i.decode_path,
                    pb.shown_fps()
                ),
                None => format!("{preview}no file · rendered live · {:.0} fps", pb.shown_fps()),
            };
            ui.label(RichText::new(text).small().weak());
        }
        let clip = &mut self.comp.layers[li].clips[ci];
        if let Some(b) = clip.blend_mode_mut(&mut self.comp.ids) {
            widgets::choice_row(ui, "Blend Mode", ("clipblend", clip_id), b, |m| {
                m == lavmfx_core::mix::LAYER_DETERMINED_BLEND || lavmfx_core::mix::shader_blend(m).is_some()
            });
        }
        if let Some(v) = clip.video.as_mut() {
            video_container(ui, v, thumb);
            param_row(
                ui,
                "Opacity",
                &mut v.track.opacity,
                RowOpts {
                    animate: true,
                    ..Default::default()
                },
            );
        }
    }

    /// Clip panel › the source's own section (titled by [`source_section_title`]).
    fn clip_source_rows(&mut self, ui: &mut egui::Ui, (li, ci): (usize, usize), live: bool) {
        let clip_id = self.comp.layers[li].clips[ci].id;
        // Source (generator) clip: its params.
        let res = self.comp.resolution();
        let live_src = match self.comp.layers[li].clips[ci].source().cloned() {
            Some(lavmfx_core::sources::ClipSource::Ndi(n)) => Some(("NDI", n, lavmfx_media::ndi::runtime_error())),
            Some(lavmfx_core::sources::ClipSource::Share(n)) => {
                Some((lavmfx_media::share::backend(), n, lavmfx_media::share::unavailable()))
            }
            Some(lavmfx_core::sources::ClipSource::Capture(d)) => Some(("Capture Device", d, None)),
            _ => None,
        };
        if let Some((kind, name, unavailable)) = live_src {
            section(ui, kind, |ui| {
                ui.label(format!("Source: {name}"));
                let clip_id = self.comp.layers[li].clips[ci].id;
                let rx = self
                    .playing
                    .iter()
                    .flatten()
                    .chain(self.preview.as_ref())
                    .filter(|pb| pb.slot.clip == clip_id)
                    .find_map(|pb| pb.live.as_ref());
                let playing = self
                    .playing
                    .iter()
                    .flatten()
                    .chain(self.preview.as_ref())
                    .any(|pb| pb.slot.clip == clip_id);
                let line = match (rx.map(|r| r.status()), unavailable) {
                    (_, Some(e)) => e,
                    (None, None) if playing => format!("Waiting for \"{name}\" (retrying)"),
                    (None, None) => "Not playing (trigger the clip to connect)".into(),
                    (Some(st), None) => match (&st.error, st.live) {
                        (Some(e), true) => format!("Receiving {}×{} · {:.0} fps · {e}", st.width, st.height, st.fps),
                        (Some(e), false) => format!("Error: {e}"),
                        (None, true) => format!("Receiving {}×{} · {:.2} fps", st.width, st.height, st.fps),
                        (None, false) if st.width > 0 => "No frames (source stopped?)".into(),
                        (None, false) => "Connecting…".into(),
                    },
                };
                ui.label(RichText::new(line).weak());
            });
        }
        // Folder clip: where it reads, what it plays, order and image length.
        if let Some(lavmfx_core::sources::ClipSource::Folder(dir)) = self.comp.layers[li].clips[ci].source().cloned() {
            let line = match self.clip_target(li, live).filter(|p| p.slot.clip == clip_id) {
                None => "Not playing".to_owned(),
                Some(pb) => match pb.folder.as_ref() {
                    None => "Preview shows no folder clips; trigger it".to_owned(),
                    Some(f) => match (&f.error, pb.folder_position(), pb.folder_file()) {
                        (Some(e), ..) => e.clone(),
                        (None, Some((i, n)), Some(file)) => format!(
                            "{i} / {n} · {}",
                            file.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()
                        ),
                        (None, ..) if f.playlist.items.is_empty() => "Scanning…".to_owned(),
                        (None, ..) => "Opening…".to_owned(),
                    },
                },
            };
            let sec = widgets::section_header(ui, ("folder-section", clip_id), "Folder", true, true);
            if sec.open {
                ui.add(egui::Label::new(dir.as_str()).truncate())
                    .on_hover_text(dir.as_str());
                ui.horizontal(|ui| {
                    self.folder_skip_buttons(ui, li, live, clip_id);
                    ui.add(egui::Label::new(RichText::new(&line).small().weak()).truncate())
                        .on_hover_text(&line);
                });
                if let Some(params) = self.comp.layers[li].clips[ci]
                    .video
                    .as_mut()
                    .and_then(|v| v.sourceparams.as_mut())
                {
                    for (k, p) in params.iter_mut() {
                        effects_ui::param_widget(ui, k, p, ("folder", clip_id), None);
                    }
                }
                ui.label(
                    RichText::new("Videos play to their end; files added to the folder join in.")
                        .small()
                        .weak(),
                );
            }
        }
        if self.stack_section(ui, li, ci, live) {
            // The clip is on screen: its file takes over from the stack.
            match &mut self.clip_panel_bin {
                Some((_, trigger)) => *trigger = true,
                None => self.trigger_now(li, ci),
            }
        }
        let clip = &mut self.comp.layers[li].clips[ci];
        if let Some(v) = clip.video.as_mut()
            && let Some(lavmfx_core::sources::ClipSource::Generator(name)) = v.source.clone()
            && let Some(params) = v.sourceparams.as_mut()
        {
            let title = name
                .strip_prefix(lavmfx_core::isf::PREFIX)
                .or_else(|| name.strip_prefix(lavmfx_core::ffgl::PREFIX))
                .unwrap_or(&name);
            let sec = widgets::section_header(ui, ("src-section", clip_id), title, true, true);
            if sec.open {
                // Slice Outline clips made before its switch existed get it here (off).
                if name == lavmfx_core::sources::SLICE_OUTLINE
                    && !params.contains_key(lavmfx_core::sources::OUTLINE_FREE_FX)
                {
                    let id = self.comp.ids.alloc();
                    params.insert(
                        lavmfx_core::sources::OUTLINE_FREE_FX.into(),
                        lavmfx_core::Param::Bool(lavmfx_core::BoolParam::new(id, false)),
                    );
                }
                for (k, p) in params.iter_mut() {
                    effects_ui::param_widget(ui, k, p, ("src", clip_id), effects_ui::soft_range(k, res));
                }
                if let Some((_, s)) = lavmfx_core::isf::get(&name) {
                    if let Some(e) = &s.error {
                        ui.label(RichText::new(format!("ISF shader doesn't run: {e}")).weak());
                    }
                } else if let Some((_, p)) = lavmfx_core::ffgl::get(&name) {
                    if let Some(e) = &p.error {
                        ui.label(RichText::new(format!("FFGL plugin doesn't run: {e}")).weak());
                    }
                } else if lavmfx_core::ffgl::is_ffgl(&name) {
                    ui.label(RichText::new("FFGL plugin not installed (Preferences › Video).").weak());
                } else if lavmfx_core::isf::is_isf(&name) {
                    ui.label(RichText::new("ISF shader not installed (Preferences › Video).").weak());
                } else if !lavmfx_core::sources::spec(&name).is_some_and(|s| s.is_rendered()) {
                    ui.label(RichText::new("Not rendered yet (needs slices / other layers).").weak());
                }
            }
        }
    }

    /// The playback the clip panel controls: the layer's live clip, or the preview.
    fn clip_target(&mut self, li: usize, live: bool) -> Option<&mut Playback> {
        if live {
            self.playing.get_mut(li)?.as_mut()
        } else {
            self.preview.as_mut()
        }
    }

    // ------------------------------------------------------------------ UI

    fn menu_bar(&mut self, ui: &mut egui::Ui) {
        egui::MenuBar::new().ui(ui, |ui| {
            widgets::bar_menu(ui, "LAVMFX", |ui| {
                ui.label(RichText::new("LAVMFX").strong());
                ui.label(RichText::new("Live Audio Visual Mapping FX Mixer\nsay \u{201c}love-me-FX\u{201d}").weak());
                ui.separator();
                if ui.button("About LAVMFX…").clicked() {
                    self.about_open = true;
                    ui.close();
                }
                ui.separator();
                if ui.button("Preferences…    Ctrl+,").clicked() {
                    self.prefs_win.open = true;
                    ui.close();
                }
                if ui.button("Quit").clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
            widgets::bar_menu(ui, "Composition", |ui| {
                if ui
                    .add_enabled(self.can_undo(), egui::Button::new("Undo    Ctrl+Z"))
                    .clicked()
                {
                    self.undo(false);
                }
                if ui
                    .add_enabled(self.can_redo(), egui::Button::new("Redo    Ctrl+Shift+Z"))
                    .clicked()
                {
                    self.undo(true);
                }
                ui.separator();
                let rec = if self.recording() { "Stop Recording    Ctrl+R" } else { "Start Recording    Ctrl+R" };
                if ui
                    .button(rec)
                    .on_hover_text("Record the composition to a file (Preferences › Recording); the recording is added to the deck")
                    .clicked()
                {
                    self.toggle_recording();
                    ui.close();
                }
                if ui.button("Snapshot    Ctrl+P").on_hover_text("Save a PNG of the composition").clicked() {
                    self.snapshot();
                    ui.close();
                }
                ui.separator();
                if ui.button("New").clicked() {
                    self.new_composition();
                }
                if ui
                    .button("Open…")
                    .on_hover_text("LAVMFX compositions (.lavmfx) or imported .avc compositions")
                    .clicked()
                {
                    self.open_composition_dialog();
                    ui.close();
                }
                let mut open = None;
                ui.menu_button("Open Recent", |ui| {
                    if self.prefs.recent.is_empty() {
                        ui.label(RichText::new("No recent compositions").weak());
                    }
                    for r in &self.prefs.recent {
                        let name = Path::new(r)
                            .file_name()
                            .map_or(r.clone(), |n| n.to_string_lossy().into_owned());
                        if ui.button(name).on_hover_text(r).clicked() {
                            open = Some(PathBuf::from(r));
                            ui.close();
                        }
                    }
                    if !self.prefs.recent.is_empty() {
                        ui.separator();
                        if ui.button("Clear Recent").clicked() {
                            self.prefs.recent.clear();
                            let _ = self.prefs.save();
                            ui.close();
                        }
                    }
                });
                if let Some(p) = open {
                    if p.exists() {
                        self.load(&p);
                    } else {
                        self.status = format!("Not found: {}", p.display());
                        self.prefs.recent.retain(|r| Path::new(r) != p);
                        let _ = self.prefs.save();
                    }
                }
                if ui.button("Save    Ctrl+S").clicked() {
                    self.save();
                }
                if ui.button("Save As…    Ctrl+Shift+S").clicked() {
                    self.save_as_dialog();
                    ui.close();
                }
                ui.separator();
                if ui.button("Open video…    Ctrl+O").clicked() {
                    self.open_dialog();
                    ui.close();
                }
                ui.separator();
                if ui
                    .button("Media Manager…")
                    .on_hover_text("Every file the clips use: find missing files, relink them, fix paths")
                    .clicked()
                {
                    self.open_media_manager();
                    ui.close();
                }
                if ui
                    .button("Reset All Clip Durations")
                    .on_hover_text(format!(
                        "Every clip on every deck and in every Media Bin. {}",
                        clipboard::RESET_DURATION_HOVER
                    ))
                    .clicked()
                {
                    self.reset_durations(|_| true);
                    ui.close();
                }
            });
            widgets::bar_menu(ui, "Layer", |ui| {
                let li = self.selected_layer.filter(|&l| l < self.comp.layers.len());
                let ctx = self.layer_menu_ctx(li);
                if let Some(a) = structure::layer_menu(ui, li, &ctx) {
                    self.apply_grid(a);
                }
            });
            widgets::bar_menu(ui, "Column", |ui| {
                if let Some(a) = structure::column_menu(ui, self.focus_column(), self.comp.columns.len()) {
                    self.apply_grid(a);
                }
            });
            widgets::bar_menu(ui, "Clip", |ui| self.clip_menu(ui));
            widgets::bar_menu(ui, "Output", |ui| self.output_menu(ui));
            widgets::bar_menu(ui, "Shortcuts", |ui| {
                if ui.button("Edit Keyboard…    Ctrl+K").clicked() {
                    self.start_learn(shortcuts::LearnKind::Keyboard);
                    ui.close();
                }
                if ui.button("Edit MIDI…    Ctrl+M").clicked() {
                    self.start_learn(shortcuts::LearnKind::Midi);
                    ui.close();
                }
                if ui.button("Edit DMX…    Ctrl+D").clicked() {
                    self.start_learn(shortcuts::LearnKind::Dmx);
                    ui.close();
                }
                if ui.button("Edit Gamepad…    Ctrl+G").clicked() {
                    self.start_learn(shortcuts::LearnKind::Gamepad);
                    ui.close();
                }
            });
            widgets::bar_menu(ui, "View", |ui| self.view_menu(ui));
            widgets::bar_menu(ui, "Help", |ui| self.help_menu(ui));
        });
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if let Some(rec) = self.recording_label() {
                ui.label(RichText::new(rec).strong().color(theme::cur().danger));
                ui.separator();
            }
            self.updater.chip(ui);
            ui.label(format!("{:.0} fps", self.fps.fps));
            ui.separator();
            self.load_meters(ui);
            ui.label(&self.gpu_summary);
            if let Some((short, details)) = &self.gpu_warning {
                ui.label(RichText::new(short).strong().color(theme::cur().pending))
                    .on_hover_text(details);
            }
            ui.separator();
            ui.label(format!("{:.1} BPM", self.clock.bpm));
            let n = self.playing.iter().flatten().count();
            if n > 0 {
                ui.separator();
                ui.label(format!("{n} layer{} playing", if n == 1 { "" } else { "s" }));
            }
            ui.separator();
            // File name only; the full path on hover.
            match &self.path {
                Some(p) => {
                    let name = p
                        .file_name()
                        .map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into());
                    ui.add(egui::Label::new(name).truncate())
                        .on_hover_text(p.display().to_string());
                }
                None => {
                    ui.label("unsaved");
                }
            }
            if !self.status.is_empty() {
                ui.separator();
                ui.add(egui::Label::new(RichText::new(&self.status).weak()).truncate())
                    .on_hover_text(&self.status);
            }
        });
    }

    /// CPU, GPU and RAM meters (each left out where it can't be read).
    fn load_meters(&self, ui: &mut egui::Ui) {
        use widgets::MeterIcon;
        let gb = |b: u64| b as f64 / (1u64 << 30) as f64;
        let l = self.sysload.get();
        let mut any = false;
        if let Some(cpu) = l.cpu {
            widgets::status_meter(ui, MeterIcon::Cpu, cpu, "CPU: all cores, whole system");
            any = true;
        }
        if let Some(gpu) = l.gpu {
            let mut hover = format!("GPU: {}", self.gpu_summary);
            if let Some((used, total)) = l.vram {
                hover += &format!("\nVideo memory: {:.1} of {:.1} GB", gb(used), gb(total));
            }
            widgets::status_meter(ui, MeterIcon::Gpu, gpu, &hover);
            any = true;
        }
        if let Some((used, total)) = l.ram.filter(|r| r.1 > 0) {
            let pct = 100.0 * used as f32 / total as f32;
            let hover = format!("RAM: {:.1} of {:.1} GB in use, whole system", gb(used), gb(total));
            widgets::status_meter(ui, MeterIcon::Ram, pct, &hover);
            any = true;
        }
        if any {
            ui.separator();
        }
    }

    fn clip_grid(&mut self, ui: &mut egui::Ui) {
        let active = self.comp.active_deck();
        // Deck tabs
        let mut switch_to = None;
        let mut remove = None;
        let mut rename_deck = None;
        let n_decks = self.comp.decks.len();
        ui.horizontal(|ui| {
            for (i, deck) in self.comp.decks.iter().enumerate() {
                let r = ui.selectable_label(i == active, &deck.name.value);
                let target = LearnTarget::Address(format!("/composition/decks/{}/select", i + 1));
                learn_target(ui, r.rect, target.clone());
                if r.clicked() {
                    switch_to = Some(i);
                }
                r.context_menu(|ui| {
                    ui.label(RichText::new(&deck.name.value).weak());
                    signals_ui::unlink_items(ui, &target);
                    if ui.button("Rename…").clicked() {
                        rename_deck = Some(i);
                        ui.close();
                    }
                    if ui.add_enabled(n_decks > 1, egui::Button::new("Remove")).clicked() {
                        remove = Some(i);
                        ui.close();
                    }
                });
                if n_decks > 1 {
                    let x = egui::Button::new(RichText::new("×").small()).frame(false);
                    if ui.add(x).on_hover_text("Remove deck (its clips too)").clicked() {
                        remove = Some(i);
                    }
                }
            }
            if ui.small_button("+").on_hover_text("Add deck").clicked() {
                let n = self.comp.decks.len() + 1;
                switch_to = Some(self.comp.add_deck(&format!("Deck {n}")));
            }
        });
        if let Some(i) = switch_to {
            self.select_deck(i);
        }
        if let Some(i) = remove {
            self.remove_deck(i);
        }
        if let Some(i) = rename_deck {
            self.apply_grid(structure::GridAction::Rename(structure::RenameTarget::Deck(i)));
        }
        ui.separator();

        self.ensure_layers();
        self.slot_rects.clear();
        self.header_rects.clear();
        let bins = self.bin_list();
        self.layer_rows.clear();
        self.group_bands.clear();
        let mods = ui.input(|i| i.modifiers);
        let mut select = None;
        let mut trigger = None;
        let mut picked_layer = None;
        let mut launch = None;
        let mut clear = None;
        let mut eject = None;
        let mut menu = None;
        let mut drag_start = None;
        let mut direction = None;
        let mut skip = None;
        let mut grid_action = None;
        let mut preview = None;
        let mut marquee_start = false;
        egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
            self.grid_view = ui.clip_rect();
            // Middle-button drag pans the grid.
            let pan = widgets::middle_pan(ui, "grid", ui.clip_rect());
            if pan != egui::Vec2::ZERO {
                ui.scroll_with_delta(pan);
            }
            // The header column (composition cell, group bands, layer headers)
            // stays at the left edge when the grid scrolls sideways.
            let view = self.view;
            let origin = ui.max_rect().min;
            let sx = (ui.clip_rect().left() - origin.x).max(0.0);
            let pin_w = header_extra_w(view, ui.spacing().item_spacing.x);
            self.grid_pin = origin.x + sx + pin_w;
            self.grid_origin = origin;
            // Drag on empty grid space: box selection (widgets on top win).
            let bg = ui.interact(
                ui.clip_rect(),
                ui.scope_id().with("grid-bg"),
                egui::Sense::click_and_drag(),
            );
            marquee_start |= bg.drag_started();
            // Composition row (crossfader) + column headers: click = launch column.
            ui.horizontal(|ui| {
                let w = pin_w;
                pinned_cell(ui, vec2(w, 18.0), sx, |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    ui.label(RichText::new("Composition").small().strong());
                    if view.crossfader {
                        let cf = &mut self.comp.crossfader;
                        if ui.small_button("A").on_hover_text("Crossfader to A").clicked() {
                            cf.phase.set(-1.0);
                        }
                        ui.spacing_mut().slider_width = (ui.available_width() - 22.0).max(20.0);
                        let mut v = cf.phase.value;
                        let r = widgets::balance_slider(ui, &mut v, -1.0..=1.0)
                            .on_hover_text("Crossfader (double-click: centre)");
                        cf.phase.set(if r.double_clicked() { 0.0 } else { v });
                        signals_ui::fader_target(ui, &r, &mut cf.phase, Some(0.0));
                        if ui.small_button("B").on_hover_text("Crossfader to B").clicked() {
                            cf.phase.set(1.0);
                        }
                    }
                });
                for (ci, col) in self.comp.columns.iter().enumerate() {
                    let next = egui::Rect::from_min_size(ui.cursor().min, vec2(CLIP_W, 18.0));
                    if !ui.is_rect_visible(next) {
                        ui.allocate_space(vec2(CLIP_W, 18.0));
                        continue;
                    }
                    let lit = self.launched_column == Some((active, ci));
                    let mut b = egui::Button::new(RichText::new(&col.name.value).small());
                    if lit {
                        b = b.fill(theme::cur().accent).selected(true);
                    }
                    let r = ui
                        .add_sized([CLIP_W, 18.0], b)
                        .on_hover_text("Launch column (right-click: column menu)");
                    let target = LearnTarget::Address(format!("/composition/columns/{}/connect", ci + 1));
                    learn_target(ui, r.rect, target.clone());
                    if r.clicked() {
                        launch = Some(ci);
                    }
                    let n = self.comp.columns.len();
                    r.context_menu(|ui| {
                        signals_ui::unlink_items(ui, &target);
                        if let Some(a) = structure::column_menu(ui, Some(ci), n) {
                            grid_action = Some(a);
                        }
                    });
                }
            });
            // Layers, top-most first
            let n = self.comp.layers.len();
            for li in (0..n).rev() {
                let queued: Vec<usize> = (0..self.comp.columns.len())
                    .filter(|&c| self.is_queued(li, c))
                    .collect();
                // Group band above a group's top layer; folded groups hide their layers.
                let group = self.comp.group_of(li);
                if let Some(gi) = group {
                    if li + 1 == n || self.comp.group_of(li + 1) != Some(gi) {
                        let sel = self.selected_group == Some(gi);
                        let b = group_band(ui, gi, &mut self.comp.layergroups[gi], sel, view, sx);
                        self.group_bands.push((b.rect, li));
                        if b.select {
                            // The selected layer stays (Layer and Group panels are separate).
                            self.selected_group = Some(gi);
                            self.focus_tab = Some(dock::Tab::Group);
                        }
                        if b.menu.is_some() {
                            grid_action = b.menu;
                        }
                    }
                    if self.comp.layergroups[gi].folded {
                        continue;
                    }
                }
                let row = ui.horizontal(|ui| {
                    let playing = self.playing[li].as_ref().filter(|p| p.slot.deck == active);
                    let progress = playing.map(|p| (p.slot.col, p.offset() / p.duration().max(1e-6)));
                    let opening = self.opening[li]
                        .as_ref()
                        .filter(|o| o.slot.deck == active)
                        .map(|o| o.slot.col);
                    let dir = self.playing_direction(li);
                    let menu_ctx = self.layer_menu_ctx(Some(li));
                    let any_playing = self.playing[li].is_some();
                    let layer_selected = self.selected_layer == Some(li);
                    // The whole header (buttons, blend menu, faders, transition):
                    // a click anywhere on it selects the layer.
                    let cell = egui::Rect::from_min_size(ui.cursor().min + vec2(sx, 0.0), vec2(pin_w, CLIP_H));
                    if widgets::pressed_in(ui, cell) && !layer_selected {
                        picked_layer = Some(li);
                    }
                    self.header_rects.push((cell.intersect(ui.clip_rect()), li));
                    let ids = &mut self.comp.ids;
                    let layer = &mut self.comp.layers[li];
                    let h = pinned_cell(ui, vec2(pin_w, CLIP_H), sx, |ui| {
                        layer_header(ui, li, &menu_ctx, layer, ids, any_playing, dir, layer_selected, view)
                    });
                    if h.clear {
                        clear = Some(li);
                    }
                    if h.menu.is_some() {
                        grid_action = h.menu;
                    }
                    if h.drag {
                        self.layer_drag = Some(li);
                    }
                    if h.select {
                        self.focus_tab = Some(dock::Tab::Layer);
                        picked_layer = Some(li);
                    }
                    if let Some(d) = h.direction {
                        direction = Some((li, d));
                    }
                    if let Some(f) = h.skip {
                        skip = Some((li, f));
                    }
                    for (ci, clip) in layer.clips.iter().enumerate() {
                        let next = egui::Rect::from_min_size(ui.cursor().min, vec2(CLIP_W, CLIP_H));
                        // Off screen (most slots of a big composition): keep the place
                        // and the rect (drops, box selection, tablet paging use it), but
                        // no widgets, menus or painting. Building every slot cost
                        // ~17 ms a frame on 8 × 400 slots.
                        if !ui.is_rect_visible(next)
                            && self.reveal != Some((li, ci))
                            && self.clip_drag != Some((li, ci))
                        {
                            let (_, whole) = ui.allocate_space(vec2(CLIP_W, CLIP_H));
                            self.slot_rects.push((whole, (li, ci)));
                            continue;
                        }
                        // Thumbnails only for slots with a file.
                        let path = clip.video_path().filter(|_| !clip.is_missing());
                        let audio_only = path.is_some_and(|p| lavmfx_media::is_audio_file(Path::new(p)));
                        let thumb = path
                            .filter(|_| !audio_only)
                            .and_then(|p| self.thumbs.get(p))
                            .map(|t| (t.id(), t.size_vec2()));
                        let wave = path.and_then(|p| self.waves.get(p));
                        let state = SlotState {
                            selected: self.selection.contains(&(li, ci)),
                            focused: self.selected_clip == Some((li, ci)),
                            progress: progress.filter(|(c, _)| *c == ci).map(|(_, f)| f as f32),
                            opening: opening == Some(ci) || queued.contains(&ci),
                        };
                        let (pick, name) = clip_slot(ui, (li, ci), clip, thumb, wave.as_deref(), audio_only, state);
                        let target =
                            LearnTarget::Address(format!("/composition/layers/{}/clips/{}/connect", li + 1, ci + 1));
                        learn_target(ui, pick.rect, target.clone());
                        // Thumbnail: trigger (empty slot: select). Name strip: select.
                        // Thumbnail: select (+ preview on a plain click). Name strip: trigger live.
                        if pick.clicked() {
                            select = Some((li, ci));
                            if !clip.is_empty() && !mods.command && !mods.shift {
                                preview = Some((li, ci));
                            }
                        }
                        if pick.drag_started() {
                            if clip.is_empty() {
                                marquee_start = true;
                            } else {
                                drag_start = Some((li, ci));
                            }
                        }
                        if name.as_ref().is_some_and(egui::Response::clicked) {
                            trigger = Some((li, ci));
                            if !mods.command && !mods.shift {
                                select = Some((li, ci));
                            }
                        }
                        let can_paste = !self.clipboard.is_empty();
                        if let Some(a) =
                            clipboard::slot_menu(&pick, Some(clip), can_paste, &bins, &target).or_else(|| {
                                name.as_ref()
                                    .and_then(|n| clipboard::slot_menu(n, Some(clip), can_paste, &bins, &target))
                            })
                        {
                            menu = Some(((li, ci), a));
                        }
                        let whole = egui::Rect::from_min_size(pick.rect.min, vec2(CLIP_W, CLIP_H));
                        if self.reveal == Some((li, ci)) {
                            // Minimal scroll: the row is on screen already, so only x moves.
                            // Room for the pinned headers on its left, so it isn't under them.
                            let room = whole.with_min_x(whole.left() - pin_w);
                            ui.scroll_to_rect(room, None);
                            self.reveal = None;
                        }
                        self.slot_rects.push((whole, (li, ci)));
                    }
                });
                if let Some(gi) = group {
                    let r = row.response.rect.translate(vec2(sx, 0.0));
                    let stripe = egui::Rect::from_min_max(r.left_top(), pos2(r.left() + 3.0, r.bottom()));
                    ui.painter().rect_filled(stripe, 0.0, group_color(gi));
                }
                self.layer_rows.push((row.response.rect, li));
            }
            // The tablet paged its window: scroll here so its lowest layer is at
            // the bottom and its first column right of the headers.
            if std::mem::take(&mut self.remote.grid_pending) {
                let (l, c) = self.remote.grid_off;
                if let Some((r, _)) = self.slot_rects.iter().find(|(_, s)| *s == (l, c)) {
                    let view = ui.clip_rect();
                    let to = egui::Rect::from_min_size(pos2(r.left() - pin_w, r.bottom() - view.height()), view.size());
                    ui.scroll_to_rect_animation(to, Some(egui::Align::Min), egui::style::ScrollAnimation::none());
                }
            }
        });
        self.sync_tablet_grid();
        if marquee_start && let Some(p) = ui.input(|i| i.pointer.press_origin()) {
            let base = if mods.command || mods.shift {
                self.selection.clone()
            } else {
                BTreeSet::new()
            };
            self.grid_marquee = Some(Marquee {
                start: p - self.grid_origin,
                base,
            });
        }
        self.marquee_feedback(ui);
        self.layer_drag_feedback(ui);
        let targets = self.drag_targets();
        for (rect, slot) in &self.slot_rects {
            if targets.contains(slot) {
                let accent = theme::cur().drop;
                ui.painter().rect_filled(*rect, 3.0, accent.gamma_multiply(0.25));
                ui.painter()
                    .rect_stroke(*rect, 3.0, egui::Stroke::new(2.0, accent), egui::StrokeKind::Inside);
            }
        }
        if let Some(li) = picked_layer {
            self.pick_layer(li);
        }
        if let Some(slot) = select {
            self.click_select(slot, mods);
            self.selected_layer = Some(slot.0);
        }
        if let Some((li, ci)) = trigger {
            self.trigger(li, ci);
        }
        if let Some(ci) = launch {
            self.launch_column(ci);
        }
        if let Some(li) = clear {
            self.stop_layer(li);
        }
        if let Some((li, d)) = direction {
            self.set_direction(li, d);
        }
        if let Some((li, fwd)) = skip {
            let a = if fwd { "connectnextclip" } else { "connectprevclip" };
            self.control(
                &format!("/composition/layers/{}/{a}", li + 1),
                lavmfx_core::control::Value::Trigger,
            );
        }
        if let Some(a) = grid_action {
            self.apply_grid(a);
        }
        if let Some((li, ci)) = preview {
            self.preview_clip(li, ci);
        }
        if let Some((slot, a)) = menu {
            eject = self.slot_menu_action(slot, a, ui.ctx());
        }
        if let Some(slot) = eject {
            if self.selection.contains(&slot) {
                self.eject_selection();
            } else {
                self.eject(slot.0, slot.1);
            }
        }
        if let Some(slot) = drag_start {
            // Dragging an unselected clip drags just that one.
            if !self.selection.contains(&slot) {
                self.select_only(slot);
            }
            self.clip_drag = Some(slot);
        }
        self.clip_drag_feedback(ui);
    }

    /// The clip grid's view (lowest mostly-visible layer, first column right
    /// of the headers) changed by scrolling here: the tablet window follows.
    fn sync_tablet_grid(&mut self) {
        if self.grid_view.is_negative() {
            return;
        }
        let view = self.grid_view.with_min_x(self.grid_pin.max(self.grid_view.left()));
        let shown = self.slot_rects.iter().filter(|(r, _)| view.contains(r.center()));
        let low = shown.clone().map(|(_, s)| s.0).min();
        let first = shown.map(|(_, s)| s.1).min();
        let (Some(l), Some(c)) = (low, first) else { return };
        if self.remote.grid_seen != Some((l, c)) {
            self.remote.grid_seen = Some((l, c));
            self.remote.grid_off = (l, c);
        }
    }

    /// While a box selection is dragged on the grid: the box, and every
    /// filled slot it touches selected (added to what was selected before
    /// when Ctrl / Shift was held at the start).
    fn marquee_feedback(&mut self, ui: &mut egui::Ui) {
        let Some(m) = &self.grid_marquee else { return };
        let (pos, down) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down()));
        let Some(pos) = pos.filter(|_| down) else {
            self.grid_marquee = None;
            return;
        };
        let rect = egui::Rect::from_two_pos(self.grid_origin + m.start, pos);
        let mut sel = m.base.clone();
        for (r, (l, c)) in &self.slot_rects {
            let filled = self
                .comp
                .layers
                .get(*l)
                .and_then(|x| x.clips.get(*c))
                .is_some_and(|x| !x.is_empty());
            if filled && r.right() > self.grid_pin && r.intersects(rect) {
                sel.insert((*l, *c));
            }
        }
        if !self.selected_clip.is_some_and(|s| sel.contains(&s)) {
            self.selected_clip = sel.iter().next().copied();
        }
        if let Some((l, _)) = self.selected_clip {
            self.selected_layer = Some(l);
        }
        self.selection = sel;
        self.bin_keys = None;
        let accent = theme::cur().accent;
        let painter = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("grid-marquee"),
        ));
        let shown = rect.intersect(self.grid_view.with_min_x(self.grid_pin.max(self.grid_view.left())));
        painter.rect_filled(shown, 0.0, accent.gamma_multiply(0.12));
        painter.rect_stroke(shown, 0.0, egui::Stroke::new(1.0, accent), egui::StrokeKind::Inside);
        ui.ctx().request_repaint();
    }

    /// While a layer name strip is dragged: a line where the layer would
    /// land; on release, move it there.
    fn layer_drag_feedback(&mut self, ui: &mut egui::Ui) {
        let Some(from) = self.layer_drag else { return };
        let (pos, down) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down()));
        let Some(pos) = pos else { return };
        let Some(&(last, _)) = self.layer_rows.last() else {
            return;
        };
        // First row (top-down) whose middle is below the pointer: drop above it.
        let (gap, mut y) = self
            .layer_rows
            .iter()
            .find(|(r, _)| pos.y < r.center().y)
            .map_or((0, last.bottom()), |&(r, li)| (li + 1, r.top()));
        // Right above a group's top layer the pointer is over its band: upper
        // half = outside (above the group), lower half = inside.
        let band = self.group_bands.iter().find(|(_, top)| gap == top + 1).map(|(r, _)| *r);
        let above_band = band.is_some_and(|r| pos.y < r.center().y);
        if let (Some(r), true) = (band, above_band) {
            y = r.top();
        }
        let groups: Vec<Option<usize>> = (0..self.comp.layers.len()).map(|l| self.comp.group_of(l)).collect();
        let target = structure::drop_group(&groups, from, gap, above_band);
        let to = structure::drop_index(from, gap);
        let regroup = groups.get(from).copied().flatten() != target;
        if down {
            if to != from || regroup {
                let accent = target.map_or(theme::cur().drop, group_color);
                let x = (last.left(), ui.clip_rect().right().min(last.right()));
                ui.painter().hline(x.0..=x.1, y, egui::Stroke::new(3.0, accent));
            }
            let name = &self.comp.layers[from].name.value;
            let into = target.map_or(String::new(), |g| {
                format!(" into {}", self.comp.layergroups[g].name.value)
            });
            egui::Tooltip::always_open(ui.ctx().clone(), ui.layer_id(), egui::Id::unique("layer-drag"), pos)
                .show(|ui| ui.label(format!("Move {name}{into}")));
            ui.ctx().request_repaint();
        } else {
            self.layer_drag = None;
            if to != from || regroup {
                self.move_layer(from, to);
                let id = target.map(|g| self.comp.layergroups[g].id);
                self.comp.layers[to].group = id;
                self.comp.prune_groups();
                self.status = format!("Moved layer to position {}", to + 1);
            }
        }
    }

    /// While a clip drag is active: show where it would land (slot borders
    /// for overwrite, a line in the gap for insert) and a label at the
    /// pointer; on release, drop (Ctrl = copy).
    fn clip_drag_feedback(&mut self, ui: &mut egui::Ui) {
        let Some(from) = self.clip_drag else { return };
        let gap = ui.spacing().item_spacing.x;
        let (pos, released, copy) = ui.input(|i| {
            // Alt or Ctrl held while dragging = copy.
            (
                i.pointer.latest_pos(),
                i.pointer.any_released(),
                i.modifiers.alt || i.modifiers.command,
            )
        });
        // Over a timeline track (or its new-track row) the timeline takes the drop.
        let frame = ui.ctx().cumulative_frame_nr();
        let on_timeline = pos.and_then(|p| self.tl_view.drop_at(p, frame));
        let on_bin = pos.filter(|_| on_timeline.is_none()).and_then(|p| self.bin_drops.at(p));
        let at = pos
            .filter(|_| on_timeline.is_none() && on_bin.is_none())
            .and_then(|p| self.drop_at(p, gap));
        if released {
            self.clip_drag = None;
            if let Some(t) = on_bin {
                // Dropped on a Media Bin: copies go there.
                let sources = self.drag_sources(from);
                self.grid_clips_to_bin(&sources, t);
            } else if let Some((track, t)) = on_timeline {
                // Dropped on a timeline track: the clip goes on the show there.
                let sources = self.drag_sources(from);
                self.timeline_add_grid_clips(track, t, &sources);
            } else if let Some(at) = at {
                self.move_clips(from, at, copy);
            }
            return;
        }
        let sources = self.drag_sources(from);
        let landing = at.and_then(|at| self.drop_targets(&sources, from, at));
        let accent = if copy { theme::cur().accent } else { theme::cur().drop };
        let painter = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("clip-drag"),
        ));
        let rect_of = |slot: (usize, usize)| self.slot_rects.iter().find(|(_, s)| *s == slot).map(|(r, _)| *r);
        match (at, &landing) {
            (Some(DropAt::On(..)), Some(targets)) => {
                for t in targets {
                    if let Some(r) = rect_of(*t) {
                        painter.rect_filled(r, 3.0, accent.gamma_multiply(0.2));
                        painter.rect_stroke(r, 3.0, egui::Stroke::new(2.5, accent), egui::StrokeKind::Inside);
                    }
                }
            }
            (Some(DropAt::Between(_, k)), Some(targets)) => {
                let rows: BTreeSet<usize> = targets.iter().map(|t| t.0).collect();
                for l in rows {
                    // Gap left of slot k, or right of the last slot.
                    let x_y = rect_of((l, k))
                        .map(|r| (r.left() - gap / 2.0, r.y_range()))
                        .or_else(|| {
                            k.checked_sub(1)
                                .and_then(|c| rect_of((l, c)))
                                .map(|r| (r.right() + gap / 2.0, r.y_range()))
                        });
                    if let Some((x, y)) = x_y {
                        painter.vline(x, y, egui::Stroke::new(3.0, accent));
                        painter.circle_filled(pos2(x, y.min), 3.5, accent);
                        painter.circle_filled(pos2(x, y.max), 3.5, accent);
                    }
                }
            }
            _ => {}
        }
        if let Some(p) = pos {
            let n = sources.len();
            let name = self
                .comp
                .layers
                .get(from.0)
                .and_then(|l| l.clips.get(from.1))
                .map(|c| c.name.value.clone())
                .unwrap_or_default();
            let what = if n == 1 { name } else { format!("{n} clips") };
            let verb = match (copy, at) {
                _ if on_bin.is_some() => "Copy to bin:",
                (true, Some(DropAt::Between(..))) => "Insert copy of",
                (false, Some(DropAt::Between(..))) => "Insert",
                (true, _) => "Copy",
                (false, _) => "Move",
            };
            let note = if at.is_some() && landing.is_none() {
                " (doesn't fit)"
            } else {
                ""
            };
            let galley = painter.layout_no_wrap(
                format!("{verb} {what}{note}"),
                egui::FontId::proportional(13.0),
                theme::cur().overlay_text,
            );
            let at = p + vec2(14.0, 14.0);
            painter.rect_filled(
                egui::Rect::from_min_size(at, galley.size()).expand(5.0),
                4.0,
                theme::cur().overlay,
            );
            painter.galley(at, galley, theme::cur().overlay_text);
        }
        ui.ctx().request_repaint();
    }

    fn composition_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Name").weak());
            ui.text_edit_singleline(&mut self.comp.name.value);
        });
        let mut launch = None;
        // Drag or right-click a section's band to put it elsewhere (saved with the composition).
        let show_dash = widgets::dashboards_shown(ui.ctx());
        let mut srt = widgets::Sorted::begin(ui, "Composition");
        if show_dash {
            srt.item(ui, "Dashboard", |ui| {
                widgets::dashboard_section(ui, &mut self.comp.dashboard, &mut self.comp.ids, "comp", true)
            });
        }
        srt.item(ui, "Composition", |ui| {
            section(ui, "Composition", |ui| {
                resolution_row(ui, &mut self.comp);
                param_row(
                    ui,
                    "Master",
                    &mut self.comp.master,
                    RowOpts {
                        animate: true,
                        hover: "Composition master: dims the output",
                        ..Default::default()
                    },
                );
                param_row(
                    ui,
                    "Speed",
                    &mut self.comp.speed,
                    RowOpts {
                        animate: true,
                        hover: "Playback speed of every clip, up to 10 times (right-click: 100 %)",
                        ..Default::default()
                    },
                );
                widgets::choice_row_hover(
                    ui,
                    "Clip Beat Snap",
                    "clipbeatsnap",
                    &mut self.comp.clipbeatsnap,
                    |_| true,
                    "Clip Beat Snap: launched clips and columns wait for the music. With 1 Bar they start on the \
                 next bar, with 4 Bars on the next line of 4 bars (up to 8 s at 120 BPM), with None at \
                 once. Clips set to \"Composition Determined\" (the default) and \
                 Media Bins on Trigger: Composition follow it.",
                );
                let deck = self.comp.active_deck();
                let cells: Vec<_> = self.comp.columns[..lavmfx_core::control::column_slots(&self.comp)]
                    .iter()
                    .enumerate()
                    .map(|(i, c)| widgets::SlotCell {
                        name: &c.name.value,
                        empty: false,
                        on: self.launched_column == Some((deck, i)),
                    })
                    .collect();
                launch = widgets::slot_strip(
                    ui,
                    "Columns",
                    &cells,
                    "Click: launch it. Map a pad to a cell to launch that column; drop a signal on the row, or map \
                     a fader to its name, to sweep over the columns",
                    LearnTarget::Address("/composition/column".into()),
                    |i| Some(LearnTarget::Address(format!("/composition/columns/{}/connect", i + 1))),
                );
            })
        });
        if let Some(a) = self.comp.audio.as_mut().filter(|_| self.view.audio_controls) {
            let ids = &mut self.comp.ids;
            srt.item(ui, "Audio", |ui| {
                section(ui, "Audio", |ui| {
                    widgets::audio_rows(ui, a, false);
                    audio_fx_ui::audio_fx_rows(ui, a, ids, "comp");
                })
            });
        }
        if self.view.crossfader {
            srt.item(ui, "Crossfader", |ui| {
                section(ui, "Crossfader", |ui| {
                    let cf = &mut self.comp.crossfader;
                    param_row(
                        ui,
                        "Phase",
                        &mut cf.phase,
                        RowOpts {
                            animate: true,
                            hover: "−1 = side A, +1 = side B",
                            ..Default::default()
                        },
                    );
                    choice_row(ui, "Curve", "cf-curve", &mut cf.curve, |_| true);
                    choice_row(ui, "Behaviour", "cf-behaviour", &mut cf.behaviour, |b| b == "Cut");
                })
            });
        }
        let mut groups_act = GroupsAct::None;
        srt.item(ui, "Groups", |ui| groups_act = self.comp_groups_section(ui));
        srt.item(ui, "Effects", |ui| {
            effects_ui::effects_section(ui, &mut self.comp, FxTarget::Composition)
        });
        srt.end(ui);
        if let Some(ci) = launch {
            self.launch_column(ci);
        }
        match groups_act {
            GroupsAct::None => {}
            GroupsAct::Send(a) => {
                self.control(&a, lavmfx_core::control::Value::Trigger);
            }
            GroupsAct::Drag(from, to) => self.drag_group(from, to),
            GroupsAct::Open(g) => {
                self.selected_group = Some(g);
                self.focus_tab = Some(dock::Tab::Group);
            }
        }
    }

    /// Group `from` dragged onto group `to`'s row: it steps up or down
    /// until it stands where `to` stood, the grid following each step.
    fn drag_group(&mut self, from: usize, to: usize) {
        let place = |c: &lavmfx_core::Composition, g| c.groups_top_first().iter().position(|&x| x == g);
        let (Some(a), Some(b)) = (place(&self.comp, from), place(&self.comp, to)) else {
            return;
        };
        // Top first: a smaller place is higher in the grid.
        let up = b < a;
        for _ in 0..self.comp.layers.len() {
            if place(&self.comp, from) == Some(b) || self.comp.group_step(from, up).is_none() {
                break;
            }
            self.apply_grid(structure::GridAction::MoveGroup(from, up));
        }
    }

    /// The Composition panel's Groups section: the layer groups top first,
    /// as in the grid. Click: select one; double-click: its Group panel;
    /// drag the grip, or ▲ ▼, to move a group (its layers) in the grid.
    fn comp_groups_section(&mut self, ui: &mut egui::Ui) -> GroupsAct {
        /// A group row being dragged (its group index).
        #[derive(Clone, Copy)]
        struct GroupDrag(usize);
        let mut act = GroupsAct::None;
        let sec = widgets::section_header(ui, "Groups", "Groups", true, false);
        let sel = self.selected_group.filter(|&g| g < self.comp.layergroups.len());
        {
            let mut right = widgets::band_right(ui, sec.header, 120.0);
            let mut button = |ui: &mut egui::Ui, text: &str, address: &str, enabled: bool, hover: &str| {
                let r = ui.add_enabled(enabled, egui::Button::new(text)).on_hover_text(hover);
                if r.clicked() {
                    act = GroupsAct::Send(address.to_owned());
                }
                signals_ui::button_target(ui, &r, LearnTarget::Address(address.to_owned()));
            };
            button(
                &mut right,
                "+",
                "/composition/newgroup",
                true,
                "A new group with the selected layer (it leaves its group); with none selected, with a new \
                 empty layer",
            );
            button(
                &mut right,
                "−",
                "/composition/selectedgroup/ungroup",
                sel.is_some(),
                "Ungroup the selected group (its layers stay)",
            );
            let step = |up| sel.and_then(|g| self.comp.group_step(g, up)).is_some();
            button(
                &mut right,
                "▼",
                "/composition/selectedgroup/movedown",
                step(false),
                "Move the selected group down in the grid, past the group or layer below it",
            );
            button(
                &mut right,
                "▲",
                "/composition/selectedgroup/moveup",
                step(true),
                "Move the selected group up in the grid, past the group or layer above it",
            );
        }
        if !sec.open {
            return act;
        }
        ui.add_space(2.0);
        let order = self.comp.groups_top_first();
        if order.is_empty() {
            ui.label(RichText::new("No groups: + makes one").weak());
        }
        let pal = theme::pal(ui);
        let dragging = egui::DragAndDrop::payload::<GroupDrag>(ui.ctx()).map(|d| d.0);
        for (place, &g) in order.iter().enumerate() {
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), theme::ROW_H), egui::Sense::hover());
            let grip = egui::Rect::from_min_size(row.min, vec2(16.0, row.height()));
            let handle = ui.interact(
                grip,
                egui::Id::unique(("comp-group-grip", self.comp.layergroups[g].id)),
                egui::Sense::drag(),
            );
            handle.dnd_set_drag_payload(GroupDrag(g));
            let lit = handle.hovered() || handle.dragged();
            widgets::drag_grip(
                ui.painter(),
                grip.center(),
                if lit { pal.text_strong } else { pal.text_weak },
            );
            if handle.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            } else {
                handle
                    .on_hover_cursor(egui::CursorIcon::Grab)
                    .on_hover_text("Drag: move the group up or down in the grid, with its layers");
            }
            let rest = row.with_min_x(grip.right() + 2.0);
            let own = self.comp.layergroups[g].name.value.trim();
            let name = if own.is_empty() {
                format!("Group {}", g + 1)
            } else {
                own.to_owned()
            };
            // Its layers in the grid at the right, small and dim.
            let span = match self.comp.group_span(g) {
                Some((lo, top)) if lo == top => format!("L{}", lo + 1),
                Some((lo, top)) => format!("L{}–L{}", lo + 1, top + 1),
                None => String::new(),
            };
            let address = format!("/composition/layergroups/{}/select", g + 1);
            let button = egui::Button::selectable(sel == Some(g), name.as_str());
            let right = RichText::new(span.as_str()).small().color(pal.text_weak);
            let r = ui.put(rest, button.truncate().right_text(right)).on_hover_text(format!(
                "{name} (group {}, layers {span})\nClick: select it. Double-click: its Group panel",
                g + 1
            ));
            if r.double_clicked() {
                act = GroupsAct::Open(g);
            } else if r.clicked() {
                act = GroupsAct::Send(address.clone());
            }
            signals_ui::button_target(ui, &r, LearnTarget::Address(address));
            // A dragged row over this one: a line where it lands.
            if let Some(from) = dragging.filter(|&f| f != g)
                && ui.ctx().pointer_hover_pos().is_some_and(|p| row.contains(p))
            {
                let from_place = order.iter().position(|&x| x == from).unwrap_or(place);
                // Rows are top first: going up lands above this row.
                let y = if from_place > place { row.top() } else { row.bottom() };
                ui.painter().hline(row.x_range(), y, egui::Stroke::new(2.0, pal.drop));
                if ui.input(|i| i.pointer.any_released())
                    && egui::DragAndDrop::take_payload::<GroupDrag>(ui.ctx()).is_some()
                {
                    act = GroupsAct::Drag(from, g);
                }
            }
        }
        ui.add_space(2.0);
        act
    }

    /// "Rename…" dialog for a layer, group or deck.
    fn rename_dialog(&mut self, ctx: &egui::Context) {
        let Some((target, text)) = &mut self.rename else { return };
        let what = match target {
            structure::RenameTarget::Layer(_) => "layer",
            structure::RenameTarget::Group(_) => "group",
            structure::RenameTarget::Deck(_) => "deck",
        };
        let mut ok = false;
        let r = egui::Modal::new(egui::Id::unique("rename")).show(ctx, |ui| {
            ui.heading(format!("Rename {what}"));
            let edit = ui.add(egui::TextEdit::singleline(text).desired_width(240.0));
            if ui.memory(|m| m.focused().is_none()) {
                edit.request_focus();
            }
            ok = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.horizontal(|ui| {
                ok |= ui.button("OK").clicked();
                if ui.button("Cancel").clicked() {
                    ui.close();
                }
            });
        });
        if ok {
            let (target, text) = self.rename.take().unwrap();
            let name = text.trim().to_owned();
            if !name.is_empty() {
                let slot = match target {
                    structure::RenameTarget::Layer(l) => self.comp.layers.get_mut(l).map(|x| &mut x.name.value),
                    structure::RenameTarget::Group(g) => self.comp.layergroups.get_mut(g).map(|x| &mut x.name.value),
                    structure::RenameTarget::Deck(d) => self.comp.decks.get_mut(d).map(|x| &mut x.name.value),
                };
                if let Some(v) = slot {
                    *v = name;
                }
            }
        } else if r.should_close() {
            self.rename = None;
        }
    }

    /// The group Group panel `m` is pinned to, where it is now (None: not
    /// pinned, or the group is gone).
    fn group_pin(&self, m: usize) -> Option<usize> {
        let id = self.group_pins.get(m).copied().flatten()?;
        self.comp.layergroups.iter().position(|g| g.id == id)
    }

    /// The layer Layer panel `m` is pinned to, where it is now: a pin
    /// follows its layer when layers move (None: not pinned, or it's gone).
    fn layer_pin(&self, m: usize) -> Option<usize> {
        let id = self.layer_pins.get(m).copied().flatten()?;
        self.comp.layers.iter().position(|l| l.id == id)
    }

    /// The group Group panel `m` shows: its pin, else the selected group.
    fn group_of_panel(&self, m: usize) -> Option<usize> {
        self.group_pin(m)
            .or(self.selected_group)
            .filter(|&g| g < self.comp.layergroups.len())
    }

    /// The layer Layer panel `m` shows: its pin, else the selected layer.
    fn layer_of_panel(&self, m: usize) -> Option<usize> {
        self.layer_pin(m)
            .or(self.selected_layer)
            .filter(|&l| l < self.comp.layers.len())
    }

    /// The picker at the top of a Layer / Group panel: follow the
    /// selection, or pin one layer / group.
    fn panel_pin_picker(&mut self, ui: &mut egui::Ui, m: usize, group: bool) {
        let (kind, count, cur) = if group {
            ("Group", self.comp.layergroups.len(), self.group_pin(m))
        } else {
            ("Layer", self.comp.layers.len(), self.layer_pin(m))
        };
        let name = |i: usize| {
            let n = if group {
                self.comp.layergroups.get(i).map(|g| &g.name.value)
            } else {
                self.comp.layers.get(i).map(|l| &l.name.value)
            };
            preview::numbered(kind, i, n)
        };
        let follow = format!("Selected {}", kind.to_lowercase());
        let mut pick = cur;
        let r = egui::ComboBox::from_id_salt(("panel-pin", group, m))
            .width(ui.available_width().min(220.0))
            .selected_text(cur.map_or(follow.clone(), name))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut pick, None, &follow)
                    .on_hover_text(format!("Show whichever {} is selected", kind.to_lowercase()));
                for i in 0..count {
                    ui.selectable_value(&mut pick, Some(i), name(i));
                }
            })
            .response
            .on_hover_text(format!(
                "What this panel shows: the selected {}, or always the one picked here \
                 (View › Panels › New {kind} Panel opens another). Map it: a fader sweeps the list, \
                 a button steps",
                kind.to_lowercase()
            ));
        signals_ui::button_target(ui, &r, LearnTarget::Address(choices::panel_address(m, group)));
        if pick != cur {
            self.set_panel_pin(m, group, pick);
        }
    }

    /// Pin Layer panel `m` (Group panel: `group`) to layer / group `pick`,
    /// or (`None`) have it follow the selection.
    pub(super) fn set_panel_pin(&mut self, m: usize, group: bool, pick: Option<usize>) {
        let (pins, id) = if group {
            let id = pick.and_then(|g| self.comp.layergroups.get(g)).map(|g| g.id);
            (&mut self.group_pins, id)
        } else {
            let id = pick.and_then(|l| self.comp.layers.get(l)).map(|l| l.id);
            (&mut self.layer_pins, id)
        };
        if let Some(p) = pins.get_mut(m) {
            *p = id;
        }
    }

    /// The layer groups as a strip of cells, the selected one lit: a click
    /// selects one. The strip is a control of its own (`/composition/group`):
    /// a signal dropped on it, or a fader / knob mapped to it, sweeps over
    /// the groups; a mapped button or key steps to the next one.
    fn group_select_strip(&mut self, ui: &mut egui::Ui) {
        if self.comp.layergroups.is_empty() {
            return;
        }
        let cells: Vec<_> = (self.comp.layergroups.iter().enumerate())
            .map(|(i, g)| widgets::SlotCell {
                name: &g.name.value,
                empty: false,
                on: self.selected_group == Some(i),
            })
            .collect();
        let picked = widgets::slot_strip(
            ui,
            "Groups",
            &cells,
            "Click: select it. Map a pad to a cell to select that group; drop a signal on the row, or map a \
             fader to its name, to sweep over the groups (a button mapped there steps to the next one)",
            LearnTarget::Address("/composition/group".into()),
            |i| {
                Some(LearnTarget::Address(format!(
                    "/composition/layergroups/{}/select",
                    i + 1
                )))
            },
        );
        if picked.is_some() {
            self.selected_group = picked;
        }
    }

    /// The Group panel's + and − (right to left: − first): a new group
    /// (with the selected layer when it's in none, else with a new layer);
    /// ungroup the shown one. Returns the control address a click sends:
    /// a mapped key, MIDI note or signal sends the same.
    fn group_buttons(&self, ui: &mut egui::Ui, base: Option<&str>) -> Option<String> {
        let mut send = None;
        if let Some(base) = base {
            let a = format!("{base}/ungroup");
            let r = ui.button("−").on_hover_text(
                "Ungroup: dissolve the group, its layers stay (Delete with layers, below, removes them too)",
            );
            if r.clicked() {
                send = Some(a.clone());
            }
            signals_ui::button_target(ui, &r, LearnTarget::Address(a));
        }
        let sel = self.selected_layer.filter(|&l| l < self.comp.layers.len());
        let hover = match sel {
            Some(l) if self.comp.group_of(l).is_none() => format!(
                "New group with the selected layer ({})",
                preview::numbered("Layer", l, Some(&self.comp.layers[l].name.value))
            ),
            Some(l) => format!(
                "New group with the selected layer ({}): it leaves its group",
                preview::numbered("Layer", l, Some(&self.comp.layers[l].name.value))
            ),
            None => "New group with a new empty layer on top (no layer is selected)".to_owned(),
        };
        let a = "/composition/newgroup".to_owned();
        let r = ui.button("+").on_hover_text(hover);
        if r.clicked() {
            send = Some(a.clone());
        }
        signals_ui::button_target(ui, &r, LearnTarget::Address(a));
        send
    }

    /// Group panel `m`: its layer group's name, blending, transition
    /// (applies to all its layers), transport (its playing clips) and layers.
    fn group_tab(&mut self, ui: &mut egui::Ui, m: usize) {
        let view_cf = self.view.crossfader;
        let view_audio = self.view.audio_controls;
        // Mapped from a panel that follows the selection, a control acts on
        // whichever group is selected; from a pinned one, on that group.
        let base = match (self.group_pin(m), self.group_of_panel(m)) {
            (Some(g), _) => Some(format!("/composition/layergroups/{}", g + 1)),
            (None, Some(_)) => Some("/composition/selectedgroup".to_owned()),
            (None, None) => None,
        };
        let mut send = None;
        ui.horizontal(|ui| {
            // The picker left, as in the Layer panel; + and − at the right.
            let room = (ui.available_width() - 64.0).max(80.0);
            ui.allocate_ui(vec2(room, theme::ROW_H), |ui| self.panel_pin_picker(ui, m, true));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                send = self.group_buttons(ui, base.as_deref());
            });
        });
        if let Some(a) = send {
            self.control(&a, lavmfx_core::control::Value::Trigger);
            return;
        }
        if self.group_pin(m).is_none() {
            self.group_select_strip(ui);
        }
        let Some(gi) = self.group_of_panel(m) else {
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "No group selected: + makes one, or click a group's name in the grid (Layer menu › \
                         Group › New Group groups a layer).",
                    )
                    .weak(),
                )
                .wrap(),
            );
            return;
        };
        let members = self.comp.group_members(gi);
        let mixers = self.mixer_notes(self.comp.layergroups[gi].id);
        let mixer = &mut self.mixer;
        let ids = &mut self.comp.ids;
        // Transition: shown from the first layer, written to all of them.
        let mut transition = members.first().map(|&l| self.comp.layers[l].transition.clone());
        let g = &mut self.comp.layergroups[gi];
        ui.horizontal(|ui| {
            ui.label(RichText::new("Name").weak());
            ui.text_edit_singleline(&mut g.name.value);
        });
        // Drag or right-click a section's band to put it elsewhere (saved with the composition).
        let show_dash = widgets::dashboards_shown(ui.ctx());
        let mut srt = widgets::Sorted::begin(ui, "Group");
        if show_dash {
            srt.item(ui, "Dashboard", |ui| {
                widgets::dashboard_section(ui, &mut g.dashboard, ids, ("group", g.id), true)
            });
        }
        srt.item(ui, "Group", |ui| {
            // A copy, as the section's rows need the rest of it.
            let mut blend = g.blend_mode_mut(ids).cloned();
            let (mut bypassed, mut solo, mut folded) = (g.bypassed.value, g.solo.value, g.folded);
            let mut states = [
                (&mut bypassed, "B", "Bypass: hide all layers of the group"),
                (&mut solo, "S", "Solo: show only soloed layers / groups"),
                (&mut folded, "F", "Folded: hide the group's layers in the grid"),
            ];
            let combo = blend.as_mut().map(|b| widgets::RowCombo {
                name: "Blend Mode",
                id: egui::Id::unique(("group-blend", gi)),
                param: b,
                ready: blend_ready,
            });
            widgets::section_with_states(ui, "Group", combo, &mut states, |ui| {
                param_row(
                    ui,
                    "Master",
                    &mut g.master,
                    RowOpts {
                        animate: true,
                        hover: "Group master",
                        ..Default::default()
                    },
                );
                mixer.notes(ui, &mixers);
                param_row(
                    ui,
                    "Speed",
                    g.speed_mut(ids),
                    RowOpts {
                        hover: "Playback speed of the group's clips",
                        ..Default::default()
                    },
                );
                // The group's own video opacity: Master does the same job, so it
                // only shows when a saved or remote-set value would dim the
                // group unseen.
                if let Some(o) = g.video.as_mut().map(|v| &mut v.opacity)
                    && (o.value < o.max || moved_by_itself(o))
                {
                    param_row(ui, "Opacity", o, leftover_opacity());
                }
                if view_cf {
                    choice_row(ui, "Crossfader", ("group-cf", gi), &mut g.crossfadergroup, |_| true);
                }
                if let Some(t) = &mut transition {
                    param_row(
                        ui,
                        "Transition",
                        &mut t.duration,
                        RowOpts {
                            wheel: Some(Wheel::Log { smallest: 0.05 }),
                            hover: "Transition time of every layer in the group",
                            combo: Some(widgets::RowCombo {
                                name: "Fade Mode",
                                id: egui::Id::unique(("group-trans", gi)),
                                param: &mut t.blend_mode,
                                ready: blend_ready,
                            }),
                            ..Default::default()
                        },
                    );
                }
            });
            (g.bypassed.value, g.solo.value, g.folded) = (bypassed, solo, folded);
            if let (Some(b), Some(to)) = (blend, g.blend_mode_mut(ids))
                && *to != b
            {
                *to = b;
            }
        });
        if let Some(a) = g.audio.as_mut().filter(|_| view_audio) {
            srt.item(ui, "Audio", |ui| {
                section(ui, "Audio", |ui| {
                    widgets::audio_rows(ui, a, true);
                    audio_fx_ui::audio_fx_rows(ui, a, ids, ("group", gi));
                })
            });
        }
        if let (Some(t), Some(&first)) = (transition, members.first())
            && t != self.comp.layers[first].transition
        {
            for &l in &members {
                let lt = &mut self.comp.layers[l].transition;
                lt.duration.set(t.duration.value);
                lt.blend_mode.select_value(&t.blend_mode.value);
            }
        }
        // Transport: direction / stop for the group's playing clips.
        let playing: Vec<usize> = members
            .iter()
            .copied()
            .filter(|&l| self.playing.get(l).is_some_and(Option::is_some))
            .collect();
        let mut dir = None;
        let mut stop = false;
        srt.item(ui, "Transport", |ui| {
            section(ui, "Transport", |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(widgets::SUB_INDENT);
                    let live = !playing.is_empty();
                    for (i, (icon, hover)) in [
                        (TransportIcon::Back, "Play all backward"),
                        (TransportIcon::Pause, "Pause all"),
                        (TransportIcon::Forward, "Play all forward"),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let on = live && playing.iter().all(|&l| self.playing_direction(l) == Some(i as i32));
                        if transport_icon(ui, icon, on).on_hover_text(hover).clicked() && live {
                            dir = Some(i);
                        }
                    }
                    if ui
                        .add_enabled(live, egui::Button::new("Stop"))
                        .on_hover_text("Clear every layer of the group")
                        .clicked()
                    {
                        stop = true;
                    }
                    ui.label(RichText::new(format!("{} playing", playing.len())).weak().small());
                });
            })
        });
        if let Some(d) = dir {
            for &l in &playing {
                self.set_direction(l, d);
            }
        }
        if stop {
            for &l in &playing {
                self.stop_layer(l);
            }
        }
        let mut layer_act = GroupLayersAct::None;
        let base = base.unwrap_or_else(|| format!("/composition/layergroups/{}", gi + 1));
        srt.item(ui, "Layers", |ui| {
            layer_act = self.group_layers_section(ui, gi, &base, &members);
            ui.horizontal(|ui| {
                if ui.button("Rename…").clicked() {
                    self.apply_grid(structure::GridAction::Rename(structure::RenameTarget::Group(gi)));
                }
                let all = members.len() >= self.comp.layers.len();
                for (text, seg, enabled, hover) in [
                    ("Ungroup", "ungroup", true, "Dissolve the group; its layers stay"),
                    (
                        "Delete with layers",
                        "delete",
                        !all,
                        "Remove the group and its layers (Ctrl+Z brings them back)",
                    ),
                ] {
                    let a = format!("{base}/{seg}");
                    let r = ui.add_enabled(enabled, egui::Button::new(text)).on_hover_text(hover);
                    let r = r.on_disabled_hover_text("These are all the layers: a composition keeps at least one");
                    if r.clicked() {
                        layer_act = GroupLayersAct::Send(a.clone());
                    }
                    signals_ui::button_target(ui, &r, LearnTarget::Address(a));
                }
            });
        });
        srt.item(ui, "Effects", |ui| {
            effects_ui::effects_section(ui, &mut self.comp, FxTarget::Group(gi))
        });
        srt.end(ui);
        match layer_act {
            GroupLayersAct::None => {}
            GroupLayersAct::Send(a) => {
                self.control(&a, lavmfx_core::control::Value::Trigger);
            }
            GroupLayersAct::Move(from, to) => self.apply_grid(structure::GridAction::MoveLayer(from, to)),
            GroupLayersAct::Open(l) => {
                self.pick_layer(l);
                self.focus_tab = Some(dock::Tab::Layer);
            }
        }
    }

    /// A Group panel's Layers section: its layers top first, as in the grid.
    /// Click: select one; double-click: its Layer panel; drag the grip:
    /// reorder. In the band (all mappable): ▲ ▼ move the selected layer, −
    /// takes it out, + brings it in (or a new layer), ▾ lists the others.
    /// Returns the control address to send, or a drag's move.
    fn group_layers_section(&mut self, ui: &mut egui::Ui, gi: usize, base: &str, members: &[usize]) -> GroupLayersAct {
        /// A layer row being dragged (its layer index).
        #[derive(Clone, Copy)]
        struct RowDrag(usize);
        let mut act = GroupLayersAct::None;
        let sec = widgets::section_header(ui, "Layers", "Layers", true, false);
        let sel = self.selected_layer.filter(|&l| l < self.comp.layers.len());
        let member = sel.filter(|l| members.contains(l));
        {
            let mut right = widgets::band_right(ui, sec.header, 140.0);
            let id = self.comp.layergroups[gi].id;
            let others: Vec<usize> = (0..self.comp.layers.len())
                .rev()
                .filter(|&l| self.comp.layers[l].group != Some(id))
                .collect();
            right
                .add_enabled_ui(!others.is_empty(), |ui| {
                    ui.menu_button("▾", |ui| {
                        ui.label(RichText::new("Move into the group").weak().small());
                        for &l in &others {
                            let layer = &self.comp.layers[l];
                            let mut text = preview::numbered("Layer", l, Some(&layer.name.value));
                            if let Some(g) = self.comp.group_of(l) {
                                text += &format!("  (from {})", self.comp.layergroups[g].name.value);
                            }
                            let r = ui.button(text).on_hover_text(format!(
                                "It moves next to the group. Map it: {base}/addlayer/{}",
                                l + 1
                            ));
                            if r.clicked() {
                                act = GroupLayersAct::Send(format!("{base}/addlayer/{}", l + 1));
                                ui.close();
                            }
                        }
                    })
                })
                .response
                .on_hover_text("Move another layer into the group");
            let mut button = |ui: &mut egui::Ui, text: &str, address: String, enabled: bool, hover: &str| {
                let r = ui.add_enabled(enabled, egui::Button::new(text)).on_hover_text(hover);
                if r.clicked() {
                    act = GroupLayersAct::Send(address.clone());
                }
                signals_ui::button_target(ui, &r, LearnTarget::Address(address));
            };
            let add_hover = match sel {
                Some(l) if member.is_none() => format!(
                    "Move the selected layer ({}) into the group, next to it",
                    preview::numbered("Layer", l, Some(&self.comp.layers[l].name.value))
                ),
                _ => "A new empty layer on top of the group (with a layer selected that isn't in it: that one \
                      moves in)"
                    .to_owned(),
            };
            button(&mut right, "+", format!("{base}/addlayer"), true, &add_hover);
            let on_sel = |seg: &str| format!("/composition/selectedlayer/{seg}");
            button(
                &mut right,
                "−",
                on_sel("ungroup"),
                member.is_some(),
                "Take the selected layer out of the group (from the middle it moves above the group)",
            );
            let step = |up| member.and_then(|l| self.comp.step_index(l, up)).is_some();
            button(
                &mut right,
                "▼",
                on_sel("movedown"),
                step(false),
                "Move the selected layer down",
            );
            button(
                &mut right,
                "▲",
                on_sel("moveup"),
                step(true),
                "Move the selected layer up",
            );
        }
        if !sec.open {
            return act;
        }
        ui.add_space(2.0);
        let pal = theme::pal(ui);
        let dragging = egui::DragAndDrop::payload::<RowDrag>(ui.ctx()).map(|d| d.0);
        for &l in members.iter().rev() {
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), theme::ROW_H), egui::Sense::hover());
            let grip = egui::Rect::from_min_size(row.min, vec2(16.0, row.height()));
            let handle = ui.interact(
                grip,
                egui::Id::unique(("group-layer-grip", self.comp.layers[l].id)),
                egui::Sense::drag(),
            );
            handle.dnd_set_drag_payload(RowDrag(l));
            let lit = handle.hovered() || handle.dragged();
            widgets::drag_grip(
                ui.painter(),
                grip.center(),
                if lit { pal.text_strong } else { pal.text_weak },
            );
            if handle.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            } else {
                handle
                    .on_hover_cursor(egui::CursorIcon::Grab)
                    .on_hover_text("Drag: move the layer up or down in the group (the grid follows)");
            }
            let rest = row.with_min_x(grip.right() + 2.0);
            // The layer's own name, as the grid shows it (its position, which
            // changes when layers move, is in the hover).
            let own = self.comp.layers[l].name.value.trim();
            let name = if own.is_empty() {
                format!("Layer {}", l + 1)
            } else {
                own.to_owned()
            };
            // The grid position at the right, small and dim; it takes the
            // spare width, so the name sits left.
            let button = egui::Button::selectable(self.selected_layer == Some(l), name.as_str());
            let pos = RichText::new((l + 1).to_string()).small().color(pal.text_weak);
            let r = ui.put(rest, button.truncate().right_text(pos)).on_hover_text(format!(
                "{name} (layer {} in the grid)\nClick: select it. Double-click: its Layer panel",
                l + 1
            ));
            if r.double_clicked() {
                act = GroupLayersAct::Open(l);
            } else if r.clicked() {
                act = GroupLayersAct::Send(format!("/composition/layers/{}/select", l + 1));
            }
            signals_ui::button_target(
                ui,
                &r,
                LearnTarget::Address(format!("/composition/layers/{}/select", l + 1)),
            );
            // A dragged row over this one: a line where it lands.
            if let Some(from) = dragging.filter(|&f| f != l)
                && ui.ctx().pointer_hover_pos().is_some_and(|p| row.contains(p))
            {
                // Rows are top first: going up lands above this row.
                let y = if from < l { row.top() } else { row.bottom() };
                ui.painter().hline(row.x_range(), y, egui::Stroke::new(2.0, pal.drop));
                if ui.input(|i| i.pointer.any_released())
                    && egui::DragAndDrop::take_payload::<RowDrag>(ui.ctx()).is_some()
                {
                    act = GroupLayersAct::Move(from, l);
                }
            }
        }
        ui.add_space(2.0);
        act
    }

    /// Layer panel `m`: settings of its layer (pinned, or the selected one).
    fn layer_panel(&mut self, ui: &mut egui::Ui, m: usize) {
        let view_cf = self.view.crossfader;
        let view_audio = self.view.audio_controls;
        self.panel_pin_picker(ui, m, false);
        let Some(li) = self.layer_of_panel(m) else {
            ui.add(egui::Label::new(RichText::new("Click a layer name to see its settings.").weak()).wrap());
            return;
        };
        let deck = self.comp.active_deck();
        let playing = self
            .playing
            .get(li)
            .and_then(Option::as_ref)
            .filter(|p| p.slot.deck == deck)
            .map(|p| p.slot.col);
        let mut launch = None;
        let mixers = self.mixer_notes(self.comp.layers[li].id);
        let mixer = &mut self.mixer;
        let ids = &mut self.comp.ids;
        let layer = &mut self.comp.layers[li];
        ui.horizontal(|ui| {
            ui.label(RichText::new("Name").weak());
            ui.text_edit_singleline(&mut layer.name.value);
        });
        // Drag or right-click a section's band to put it elsewhere (saved with the composition).
        let show_dash = widgets::dashboards_shown(ui.ctx());
        let mut srt = widgets::Sorted::begin(ui, "Layer");
        if show_dash {
            srt.item(ui, "Dashboard", |ui| {
                widgets::dashboard_section(ui, &mut layer.dashboard, ids, ("layer", layer.id), true)
            });
        }
        srt.item(ui, "Layer", |ui| {
            // A copy, as the section's rows need the rest of it.
            let mut blend = layer.blend_mode_mut(ids).cloned();
            let (mut video, mut audio) = (!layer.video_off, !layer.audio_off);
            let (mut bypassed, mut solo) = (layer.bypassed.value, layer.solo.value);
            let mut ignore_column = layer.ignorecolumntrigger.value;
            // I A V S B (A only with View › Audio controls).
            let mut states = vec![(
                &mut ignore_column,
                "I",
                "Ignore column: column launches skip this layer",
            )];
            if view_audio {
                states.push((&mut audio, "A", "Audio: play this layer's audio"));
            }
            states.extend([
                (&mut video, "V", "Video: show this layer's video"),
                (&mut solo, "S", "Solo: show only soloed layers"),
                (&mut bypassed, "B", "Bypass: hide this layer"),
            ]);
            let combo = blend.as_mut().map(|b| widgets::RowCombo {
                name: "Blend Mode",
                id: egui::Id::unique(("layer-blend", li)),
                param: b,
                ready: blend_ready,
            });
            widgets::section_with_states(ui, "Layer", combo, &mut states, |ui| {
                param_row(
                    ui,
                    "Master",
                    &mut layer.master,
                    RowOpts {
                        animate: true,
                        ..Default::default()
                    },
                );
                mixer.notes(ui, &mixers);
                let n = lavmfx_core::control::clip_slots(layer);
                if n > 0 {
                    let cells: Vec<_> = layer.clips[..n]
                        .iter()
                        .enumerate()
                        .map(|(i, c)| widgets::SlotCell {
                            name: &c.name.value,
                            empty: c.is_empty(),
                            on: playing == Some(i),
                        })
                        .collect();
                    launch = widgets::slot_strip(
                        ui,
                        "Clips",
                        &cells,
                        "Click: play it. Map a pad to a cell to play that clip; drop a signal on the row, or map a \
                         fader to its name, to sweep over this layer's clips",
                        LearnTarget::Address(format!("/composition/layers/{}/clip", li + 1)),
                        |i| {
                            Some(LearnTarget::Address(format!(
                                "/composition/layers/{}/clips/{}/connect",
                                li + 1,
                                i + 1
                            )))
                        },
                    );
                }
                // Video opacity: the V fader in the grid.
                if let Some(o) = layer.video.as_mut().map(|v| &mut v.track.opacity) {
                    param_row(
                        ui,
                        "Opacity",
                        o,
                        RowOpts {
                            animate: true,
                            hover: "Video opacity, on top of Master: the V fader in the grid",
                            ..Default::default()
                        },
                    );
                }
                if view_cf {
                    choice_row(ui, "Crossfader", ("layer-cf", li), &mut layer.crossfadergroup, |_| true);
                }
                param_row(
                    ui,
                    "Transition",
                    &mut layer.transition.duration,
                    RowOpts {
                        wheel: Some(Wheel::Log { smallest: 0.05 }),
                        hover: "Fade time when a new clip starts or the layer is cleared (0 = cut)",
                        combo: Some(widgets::RowCombo {
                            name: "Fade Mode",
                            id: egui::Id::unique(("layer-trans", li)),
                            param: &mut layer.transition.blend_mode,
                            ready: blend_ready,
                        }),
                        ..Default::default()
                    },
                );
            });
            (layer.video_off, layer.audio_off) = (!video, !audio);
            (layer.bypassed.value, layer.solo.value) = (bypassed, solo);
            layer.ignorecolumntrigger.value = ignore_column;
            if let (Some(b), Some(to)) = (blend, layer.blend_mode_mut(ids))
                && *to != b
            {
                *to = b;
            }
        });
        if let Some(a) = layer.audio.as_mut().filter(|_| view_audio) {
            srt.item(ui, "Audio", |ui| {
                section(ui, "Audio", |ui| {
                    widgets::audio_rows(ui, a, true);
                    audio_fx_ui::audio_fx_rows(ui, a, ids, ("layer", li));
                })
            });
        }
        srt.item(ui, "Autopilot", |ui| {
            section(ui, "Autopilot", |ui| {
                widgets::autopilot_buttons(ui, li, layer, ids);
                ui.label(
                    RichText::new("Moves on when a clip has played its Loops (Clip panel › Autopilot).")
                        .weak()
                        .small(),
                );
            })
        });
        srt.item(ui, "Transform", |ui| {
            effects_ui::transform_block(ui, &mut self.comp, FxTarget::Layer(li))
        });
        srt.item(ui, "Effects", |ui| {
            effects_ui::effects_section(ui, &mut self.comp, FxTarget::Layer(li))
        });
        srt.end(ui);
        if let Some(ci) = launch {
            self.trigger(li, ci);
        }
    }

    /// The composition as the outputs get it (a preview monitor set to
    /// Composition).
    pub(super) fn composition_view(&mut self, ui: &mut egui::Ui) {
        let (cw, ch) = self.compositor.size();
        let aspect = cw as f32 / ch as f32;
        let w = ui.available_width();
        let h = (w / aspect).min(ui.available_height());
        let size = vec2(h * aspect, h);
        let (rect, r) = ui.allocate_exact_size(size, egui::Sense::hover());
        ui.painter().image(
            self.comp_tex,
            rect,
            egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
        // Output › Show Mouse Pointer: the pointer here, in composition pixels.
        if self.outputs.show_pointer
            && let Some(m) = r.hover_pos()
        {
            let q = (m - rect.min) / rect.size();
            self.outputs.pointer = Some(crate::output::Pointer::Comp([q.x * cw as f32, q.y * ch as f32]));
        }
    }

    /// Files dropped on a clip slot load there (following files fill the
    /// slots to the right); dropped elsewhere they go to [`Self::default_target`].
    ///
    /// X11 drag-and-drop carries no position and the pointer is grabbed during
    /// the drag, so the drop is held until the pointer position updates
    /// (right after the drop) or a short timeout.
    fn handle_drops(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let (dropped, mut pos): (Vec<PathBuf>, _) = ctx.input(|i| {
            (
                i.raw.dropped_files.iter().map(|f| f.path().to_owned()).collect(),
                i.pointer.latest_pos(),
            )
        });
        // Where the pointer really is (asked from the window system): use it
        // at once instead of waiting for the pointer to move.
        let mut known = false;
        if !dropped.is_empty() {
            let sys = crate::drop_pos::pointer(frame, ctx.pixels_per_point());
            log::info!("dropped {} file(s) at {sys:?}", dropped.len());
            self.pending_drop = Some((dropped, Instant::now(), pos));
            if sys.is_some() {
                pos = sys;
                known = true;
            }
        }
        let Some((_, since, pos_at_drop)) = &self.pending_drop else {
            return;
        };
        let moved = known || (pos.is_some() && pos != *pos_at_drop);
        let timed_out = since.elapsed().as_millis() > 400;
        if !moved && !timed_out {
            ctx.request_repaint();
            return;
        }
        let (files, ..) = self.pending_drop.take().unwrap();
        // Dropped on a Media Bin: the files join its page.
        if moved && let Some(t) = pos.and_then(|p| self.bin_drops.at(p)) {
            self.files_to_bin(&files, t);
            return;
        }
        // Dropped on a timeline track: the files go there one after another.
        let frame = ctx.cumulative_frame_nr();
        if moved && let Some((track, mut t)) = pos.and_then(|p| self.tl_view.drop_at(p, frame)) {
            for f in &files {
                if self.timeline_add_file(track, t, f) {
                    t = self.comp.timeline.tracks[track].end().max(t);
                }
            }
            return;
        }
        let slot = if moved { pos.and_then(|p| self.slot_at(p)) } else { None };
        // Dropped on a stack clip: the files join its list.
        if let Some((li, ci)) = slot
            && self.add_to_stack(li, ci, &files)
        {
            return;
        }
        let target = slot.unwrap_or_else(|| self.drop_fallback());
        self.load_files(&files, target);
    }

    /// Where dropped files go when the slot under the pointer isn't known:
    /// the first empty slot of the selected clip's layer (else the bottom
    /// layer), never over a clip.
    fn drop_fallback(&self) -> (usize, usize) {
        let li = self
            .selected_clip
            .map_or(0, |(li, _)| li)
            .min(self.comp.layers.len().saturating_sub(1));
        let ci = self
            .comp
            .layers
            .get(li)
            .and_then(|l| l.clips.iter().position(|c| c.is_empty()));
        (li, ci.unwrap_or(self.comp.columns.len()))
    }

    fn is_stack(&self, li: usize, ci: usize) -> bool {
        self.comp
            .layers
            .get(li)
            .and_then(|l| l.clips.get(ci))
            .is_some_and(|c| c.stack_files().is_some())
    }

    /// Append the media files among `files` to the stack clip at (li, ci);
    /// false when that slot isn't a stack.
    fn add_to_stack(&mut self, li: usize, ci: usize, files: &[PathBuf]) -> bool {
        let Some(list) = self
            .comp
            .layers
            .get_mut(li)
            .and_then(|l| l.clips.get_mut(ci))
            .and_then(|c| c.stack_files_mut())
        else {
            return false;
        };
        let add = media_paths(files);
        self.status = format!("Added {} file(s) to the stack", add.len());
        list.extend(add);
        true
    }

    /// Previous / next file of the folder or stack clip `clip_id`, when it
    /// plays (in the layer, or in the preview when not `live`).
    fn folder_skip_buttons(&mut self, ui: &mut egui::Ui, li: usize, live: bool, clip_id: Id) {
        let pb = self.clip_target(li, live).filter(|p| p.slot.clip == clip_id);
        let enabled = pb
            .as_ref()
            .and_then(|p| p.folder.as_ref())
            .is_some_and(|f| f.playlist.items.len() > 1);
        let mut step = None;
        for (s, icon, hover) in [
            (-1, widgets::Icon::PrevClip, "Previous file"),
            (1, widgets::Icon::NextClip, "Next file"),
        ] {
            let r = widgets::icon_button(ui, icon, false, vec2(30.0, 22.0), enabled);
            let hover = if enabled {
                hover
            } else {
                "Trigger the clip to skip files"
            };
            if r.on_hover_text(hover).clicked() && enabled {
                step = Some(s);
            }
        }
        if let (Some(s), Some(pb)) = (step, self.clip_target(li, live).filter(|p| p.slot.clip == clip_id)) {
            pb.folder_skip(s);
        }
    }

    /// Clip panel › Stack: the files in play order (move, remove, add more)
    /// and the order / image length params. × in the band turns the stack back
    /// into an ordinary clip; true when that clip is on screen.
    fn stack_section(&mut self, ui: &mut egui::Ui, li: usize, ci: usize, live: bool) -> bool {
        let clip_id = self.comp.layers[li].clips[ci].id;
        let Some(files) = self.comp.layers[li].clips[ci].stack_files().map(<[String]>::to_vec) else {
            return false;
        };
        let playing = self
            .clip_target(li, live)
            .filter(|p| p.slot.clip == clip_id)
            .and_then(|pb| pb.folder_file());
        let sec = widgets::section_header(ui, ("stack-section", clip_id), "Stack", true, true);
        {
            let ui = &mut widgets::band_right(ui, sec.header, 30.0);
            let cell = vec2(24.0, sec.header.height() - 2.0);
            let keep = playing
                .clone()
                .filter(|p| files.iter().any(|f| p.as_os_str() == f.as_str()))
                .or_else(|| files.first().map(PathBuf::from));
            let hover = match &keep {
                Some(p) => format!("Remove the stack: an ordinary clip again, playing {}", file_name(p)),
                None => "Remove the stack: add a file first, or clear the clip".into(),
            };
            if widgets::icon_button(ui, widgets::Icon::Close, false, cell, keep.is_some())
                .on_hover_text(hover)
                .clicked()
                && let Some(path) = keep
            {
                return self.unstack(li, ci, &path) && live;
            }
        }
        if !sec.open {
            return false;
        }
        if files.len() > 1 {
            ui.horizontal(|ui| {
                self.folder_skip_buttons(ui, li, live, clip_id);
            });
        }
        let mut action: Option<(usize, i32)> = None; // (row, -1 up / +1 down / 0 remove)
        for (i, f) in files.iter().enumerate() {
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(i + 1 < files.len(), egui::Button::new("↓").small())
                    .on_hover_text("Later")
                    .clicked()
                {
                    action = Some((i, 1));
                }
                if ui
                    .add_enabled(i > 0, egui::Button::new("↑").small())
                    .on_hover_text("Earlier")
                    .clicked()
                {
                    action = Some((i, -1));
                }
                if ui.small_button("×").on_hover_text("Remove from the stack").clicked() {
                    action = Some((i, 0));
                }
                let name = Path::new(f)
                    .file_name()
                    .map_or_else(|| f.clone(), |n| n.to_string_lossy().into_owned());
                let now = playing.as_deref().is_some_and(|p| p.as_os_str() == f.as_str());
                let text = if now {
                    RichText::new(name).strong()
                } else {
                    RichText::new(name)
                };
                ui.add(egui::Label::new(text).truncate()).on_hover_text(f.as_str());
            });
        }
        if let Some((i, d)) = action
            && let Some(list) = self.comp.layers[li].clips[ci].stack_files_mut()
        {
            match d {
                0 => {
                    list.remove(i);
                }
                -1 => list.swap(i, i - 1),
                _ => list.swap(i, i + 1),
            }
        }
        ui.horizontal(|ui| {
            let busy = self.stack_picker.is_some();
            if ui.add_enabled(!busy, egui::Button::new("Add files…")).clicked() {
                let (tx, rx) = mpsc::channel();
                std::thread::spawn(move || {
                    let files = rfd::FileDialog::new()
                        .set_title("Add to the stack")
                        .add_filter(
                            "Video and image",
                            &[lavmfx_media::VIDEO_EXTENSIONS, lavmfx_media::IMAGE_EXTENSIONS].concat(),
                        )
                        .pick_files()
                        .unwrap_or_default();
                    let _ = tx.send(files);
                });
                self.stack_picker = Some((clip_id, rx));
            }
            ui.label(RichText::new("or drop files on the slot").small().weak());
        });
        if let Some(params) = self.comp.layers[li].clips[ci]
            .video
            .as_mut()
            .and_then(|v| v.sourceparams.as_mut())
        {
            for (k, p) in params.iter_mut() {
                effects_ui::param_widget(ui, k, p, ("stack", clip_id), None);
            }
        }
        if files.is_empty() {
            ui.label(RichText::new("Empty: add videos or images.").small().weak());
        }
        false
    }

    /// Turn the stack at (li, ci) into an ordinary clip playing `path`; false
    /// (and the stack stays) when the file can't be opened.
    fn unstack(&mut self, li: usize, ci: usize, path: &Path) -> bool {
        let info = match probe_media(path) {
            Ok(i) => i,
            Err(e) => {
                self.status = e;
                return false;
            }
        };
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let bpm = self.clock.bpm;
        let (clip, ids) = (&mut self.comp.layers[li].clips[ci], &mut self.comp.ids);
        if !clip.unstack(ids, &stem, playback::file_info(&info)) {
            return false;
        }
        self.prefs.apply_clip_defaults(clip, ids, bpm);
        if info.is_still {
            clip.set_still_transport(ids, bpm);
        }
        self.status = format!("Stack removed: the clip plays {}", file_name(path));
        true
    }

    /// The Add files… dialog of a stack answered: append to that clip.
    fn poll_stack_picker(&mut self) {
        let Some((id, rx)) = &self.stack_picker else { return };
        match rx.try_recv() {
            Ok(files) => {
                let id = *id;
                self.stack_picker = None;
                // A grid clip, or a Media Bin's and the copy it plays as.
                let add = media_paths(&files);
                self.status = format!("Added {} file(s) to the stack", add.len());
                let playing = self.comp.timeline.staged.iter_mut().find(|c| c.id == id);
                if let Some(list) = playing.and_then(|c| c.stack_files_mut()) {
                    list.extend(add.iter().cloned());
                }
                let clip = self.comp.all_clips_mut().find(|c| c.id == id);
                if let Some(list) = clip.and_then(|c| c.stack_files_mut()) {
                    list.extend(add);
                }
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(_) => self.stack_picker = None,
        }
    }

    fn slot_at(&self, p: egui::Pos2) -> Option<(usize, usize)> {
        self.slot_rects
            .iter()
            .find(|(r, _)| p.x >= self.grid_pin && self.grid_view.contains(p) && r.contains(p))
            .map(|(_, s)| *s)
    }

    /// Slots the dragged files would fill (the hovered slot and the ones to its right).
    fn drag_targets(&self) -> Vec<(usize, usize)> {
        let Some((p, n)) = self.drag else { return Vec::new() };
        let Some((li, ci)) = self.slot_at(p) else {
            return Vec::new();
        };
        (ci..ci + n.max(1)).map(|c| (li, c)).collect()
    }

    /// Label next to the pointer while files are dragged over the window.
    fn drop_hint(&self, ctx: &egui::Context) {
        let n = ctx.input(|i| i.raw.hovered_files.len());
        if n == 0 {
            return;
        }
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("drop-hint"),
        ));
        let font = egui::FontId::proportional(15.0);
        let (pos, text) = match self.drag {
            Some((p, _)) => {
                let text = match self.slot_at(p) {
                    Some((li, ci)) if self.is_stack(li, ci) => format!("Add {n} to the stack"),
                    Some((li, ci)) if n == 1 => format!("Load into layer {} · clip {}", li + 1, ci + 1),
                    Some((li, ci)) => format!("Load {n} clips into layer {} from clip {}", li + 1, ci + 1),
                    None => "Drop on a clip slot".to_string(),
                };
                (p + vec2(16.0, 16.0), text)
            }
            None => {
                // No pointer position (e.g. Wayland): centred hint.
                let r = ctx.content_rect();
                painter.rect_filled(r, 0.0, theme::cur().overlay.gamma_multiply(0.5));
                (r.center(), "Drop on a clip slot to load".to_string())
            }
        };
        let galley = painter.layout_no_wrap(text, font, theme::cur().overlay_text);
        let rect = egui::Rect::from_min_size(pos, galley.size()).expand(6.0);
        painter.rect_filled(rect, 4.0, theme::cur().overlay);
        painter.galley(pos, galley, theme::cur().overlay_text);
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{Key, KeyboardShortcut, Modifiers};
        let prefs = KeyboardShortcut::new(Modifiers::COMMAND, Key::Comma);
        if ctx.input_mut(|i| i.consume_shortcut(&prefs)) {
            self.prefs_win.open = !self.prefs_win.open;
        }
        let save_as = KeyboardShortcut::new(Modifiers::COMMAND | Modifiers::SHIFT, Key::S);
        if ctx.input_mut(|i| i.consume_shortcut(&save_as)) {
            self.save_as_dialog();
        }
        let save = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
        let output = KeyboardShortcut::new(Modifiers::COMMAND | Modifiers::SHIFT, Key::O);
        if ctx.input_mut(|i| i.consume_shortcut(&save)) {
            self.save();
        }
        if ctx.input_mut(|i| i.consume_shortcut(&output)) {
            let m = if self.outputs.is_on() {
                OutputMode::Disabled
            } else {
                OutputMode::Windowed(0)
            };
            self.outputs.set_mode(m);
        }
        self.output_shortcuts(ctx);
        if ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::R))) {
            self.toggle_recording();
        }
        if ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::P))) {
            self.snapshot();
        }
        for (k, kind) in [
            (Key::K, shortcuts::LearnKind::Keyboard),
            (Key::M, shortcuts::LearnKind::Midi),
            (Key::D, shortcuts::LearnKind::Dmx),
            (Key::G, shortcuts::LearnKind::Gamepad),
        ] {
            if ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, k))) {
                if self.learn.as_ref().is_some_and(|l| l.kind == kind) {
                    self.learn = None;
                } else {
                    self.start_learn(kind);
                }
            }
        }
        let open = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
        if ctx.input_mut(|i| i.consume_shortcut(&open)) {
            self.open_dialog();
        }
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        // Delete over a control panel being edited: its selected control.
        self.surface_delete_key(ctx);
        self.clipboard_shortcuts(ctx);
        self.structure_shortcuts(ctx);
        // Arrows, Enter and Alt+Enter move in / play / preview a Media Bin's
        // clips when clips were selected there last.
        self.bin_key_nav(ctx);
        // Delete acts where clips were selected last: a Media Bin, else the grid.
        if let Some((bin, ids)) = self.bin_keys.clone() {
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Delete)) {
                self.remove_bin_clips(bin, &ids);
            }
        } else if !self.selection.is_empty() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Delete)) {
            self.eject_selection();
        }
        let redo = ctx.input_mut(|i| {
            i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z))
                || i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::Y))
        });
        if redo {
            self.undo(true);
        }
        if ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::Z))) {
            self.undo(false);
        }
        // Default map (Space = tap tempo, ←/→ = previous / next clip, Q…I, Shift+1…9…).
        self.key_shortcuts(ctx);
    }
}

impl eframe::App for LavmfxApp {
    /// Runs every frame, also while the main window is hidden. eframe runs no
    /// ui pass for a hidden window (minimized, covered, its display switched
    /// off by energy saving), and everything (playback, the compositor, the
    /// output windows) happens in that pass. A VJ app has to keep feeding its
    /// outputs then, so ask for the full frame anyway.
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        crate::present::apply(frame);
        if ctx.input(|i| i.viewport().visible()) == Some(false) {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
            ctx.request_repaint();
        }
    }

    /// Debug: `LAVMFX_SCREENSHOT_WHEEL="x,y"` keeps the pointer at x,y and scrolls down
    /// (with `LAVMFX_SCREENSHOT`), to check panel scrolling in self-screenshots;
    /// `LAVMFX_SCREENSHOT_WHEEL_RIGHT` scrolls right instead;
    /// `LAVMFX_SCREENSHOT_WHEEL_FROM=<seconds>` starts it that late (the pointer
    /// rests there first, as a hand would).
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        if std::env::var_os("LAVMFX_SCREENSHOT").is_some() {
            live::probe_keys(self.started, raw);
        }
        self.learn_raw_input(raw);
        if std::env::var_os("LAVMFX_SCREENSHOT").is_none() {
            return;
        }
        let Some((x, y)) = std::env::var("LAVMFX_SCREENSHOT_WHEEL").ok().and_then(|v| {
            v.split_once(',')
                .and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)))
        }) else {
            return;
        };
        let pos = egui::pos2(x, y);
        raw.events.push(egui::Event::PointerMoved(pos));
        let from = std::env::var("LAVMFX_SCREENSHOT_WHEEL_FROM")
            .ok()
            .and_then(|v| v.parse::<f64>().ok())
            .unwrap_or(0.0);
        if self.started.elapsed().as_secs_f64() < from {
            return;
        }
        raw.events.push(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: if std::env::var_os("LAVMFX_SCREENSHOT_WHEEL_RIGHT").is_some() {
                egui::vec2(-1.0, 0.0)
            } else {
                egui::vec2(0.0, -1.0)
            },
            modifiers: Default::default(),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
        });
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if let Ok(l) = std::env::var("LAVMFX_SCREENSHOT_LAYER")
            && let Ok(l) = l.parse::<usize>()
            && self.selected_layer.is_none()
        {
            self.selected_layer = Some(l);
            self.focus_tab = Some(dock::Tab::Layer);
        }
        prof::frame();
        // The composition's saved view: shown once after opening, then kept current.
        if std::mem::take(&mut self.restore_view) {
            self.apply_view_state(&ctx);
            self.take_layout_pins();
        } else {
            let folds = widgets::saved_folds(&ctx);
            if folds != self.comp.view_state.folds {
                self.comp.view_state.folds = folds;
            }
            let orders = widgets::saved_orders(&ctx);
            if orders != self.comp.view_state.orders {
                self.comp.view_state.orders = orders;
            }
        }
        widgets::guard_wheel(&ctx);
        prof::mark("before display check");
        if self.monitors_polled.is_none_or(|t| t.elapsed().as_secs_f32() > 2.0) {
            self.monitors_polled = Some(Instant::now());
            self.outputs.poll_monitors(frame);
        }
        prof::mark("display check");
        self.fps.tick();
        let (hovering, dropping) = ctx.input(|i| (i.raw.hovered_files.len(), !i.raw.dropped_files.is_empty()));
        self.drag = if hovering > 0 || dropping {
            let n = hovering.max(ctx.input(|i| i.raw.dropped_files.len()));
            ctx.input(|i| i.pointer.latest_pos())
                .filter(|_| ctx.input(|i| i.pointer.is_moving()))
                .map(|p| (p, n))
        } else {
            None
        };
        if self.theme_applied.as_ref() != Some(&self.prefs.appearance) {
            theme::apply(&ctx, &self.prefs.appearance);
            self.theme_applied = Some(self.prefs.appearance.clone());
        }
        self.audio.sync(&self.prefs.audio);
        if self.prefs_win.open {
            self.prefs_win.audio.status = self.audio.status();
            self.prefs_win.audio.out_status = self.audio.out_status();
            self.prefs_win.audio.spectrum = self.fft_external;
            let n = self.audio.external_channels().min(self.fft_channels.len());
            self.prefs_win.audio.channels = self.fft_channels[..if n > 1 { n } else { 0 }].to_vec();
            if std::mem::take(&mut self.prefs_win.audio.tune) {
                self.show_external_fft();
            }
        }
        if prefs::ffgl_rescan_wanted(false) {
            let _ = self.ffgl.reload(&self.prefs.folders.ffgl_plugins);
        }
        if prefs::show(&ctx, &mut self.prefs_win, &mut self.prefs) {
            self.prefs.apply_globals();
            if let Err(e) = self.prefs.save() {
                self.status = format!("Can't save preferences: {e}");
            }
        }
        self.about_window(&ctx);
        let (update_changed, update_msg) = self.updater.tick(&ctx, &mut self.prefs);
        if update_changed {
            let _ = self.prefs.save();
        }
        if let Some(m) = update_msg {
            self.status = m;
        }
        if self.updater.window(&ctx, &mut self.prefs) {
            let _ = self.prefs.save();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        prof::mark("prefs/audio sync");
        self.quit_confirmation(&ctx);
        self.learn_begin(&ctx);
        self.shortcuts(&ctx);
        self.handle_drops(&ctx, frame);
        self.poll_dialog();
        self.poll_composition_dialog();
        self.poll_save_dialog(&ctx);
        prof::mark("input/dialogs");
        self.thumbs.poll(&ctx);
        if self.waves.poll() {
            ctx.request_repaint();
        }
        prof::mark("thumbs");
        self.ensure_layers();
        // There is always an empty column on the far right.
        self.comp.ensure_spare_column();
        prof::mark("layers/spare column");
        self.tick_remote();
        prof::mark("remote (OSC/REST)");
        self.tick_schedule();
        prof::mark("schedule");
        self.tick_cues();
        prof::mark("cues");
        self.tick_midi(&ctx);
        self.tick_gamepad();
        self.tick_dmx_in();
        prof::mark("midi");
        self.lasers.tick(&self.outputs.setup, self.comp.bypassed.value);
        prof::mark("lasers");
        // A show render runs the tempo clock on its own (virtual) time.
        if !self.show_rendering() {
            self.tick_link();
        }
        self.tick_smpte();
        prof::mark("midi/link/smpte");
        self.tick_timeline();
        self.tick_timecode_out();
        self.tick_midi_clock();
        if !self.prefs.ableton_link && !self.follows_midi_clock() {
            // Our own beat again: nudges against another clock are forgotten.
            self.clock.unfollow();
        }
        prof::mark("timecode out/midi clock");
        prof::mark("timeline");
        self.tick_launches();
        self.tick_bins();
        self.poll_openings();
        self.tick_mixers();
        prof::mark("launches/openings");
        self.sync_resolution();
        // Parameter drive (P menu) before playback, so animated speeds apply this frame.
        let transitions = (0..self.comp.layers.len())
            .map(|li| {
                self.outgoing
                    .get(li)
                    .and_then(Option::as_ref)
                    .map_or(0.0, |o| o.progress() as f64)
            })
            .collect();
        if std::mem::take(&mut self.prefs_win.audio.retry) {
            self.audio.retry();
        }
        // Global FFT threshold first; each drive's own comes after.
        let thr = self.prefs.audio.fft_threshold;
        self.fft_external = self.audio.external();
        self.fft_channels = std::array::from_fn(|ch| self.audio.external_channel(ch));
        let fft_composition = self.audio.composition();
        let fft_layers = self.audio.layers(self.comp.layers.len());
        widgets::set_fft_channels(self.audio.external_channels());
        self.tick_beat();
        let gate = |s: &lavmfx_core::fft::Spectrum| lavmfx_core::fft::gate_spectrum(s, thr);
        // Signals first: parameters read this frame's outputs.
        self.fired = lavmfx_core::trigger::take();
        if std::mem::take(&mut self.resync_signals) {
            self.comp.signals.restart_all(self.clock.beats());
        }
        self.sync_layer_toggles();
        let external = gate(&self.fft_external);
        let tracks = self.comp.fft_tracks.get_or_insert_default();
        self.fft_levels.step(tracks, &external, self.last_wall_dt);
        self.comp.signals.set_fft(tracks, &self.fft_levels);
        self.signal_frame = self.comp.signals.step(&lavmfx_core::signal::SignalCtx {
            dt: self.last_dt,
            wall_dt: Some(self.last_wall_dt),
            beats: self.clock.beats(),
            tempo: self.comp.tempo_controller.tempo.value,
            fired: &self.fired,
            held: &lavmfx_core::trigger::held(),
            params: &self.tapped,
        });
        self.tick_signal_links();
        let mut wanted = self.comp.signals.param_sources();
        wanted.extend(self.sent_params());
        let taps = lavmfx_core::signal::Taps::new(wanted);
        let followers = lavmfx_core::fft::Followers::default();
        self.comp.drive(&lavmfx_core::drive::DriveFrame {
            dt: self.last_dt,
            wall_dt: Some(self.last_wall_dt),
            beats: self.clock.beats(),
            transitions,
            external,
            external_channels: self.fft_channels.map(|s| gate(&s)),
            fft_followers: Some(&followers),
            composition: gate(&fft_composition),
            layers: fft_layers.iter().map(gate).collect(),
            beat: self.beat_now,
            signals: Some(&self.signal_frame),
            taps: Some(&taps),
            staged_layers: self.staged_layers(),
        });
        self.fft_followers = followers.into_list();
        self.tapped = taps.into_values();
        prof::mark("drive");
        self.tick_senders();
        prof::mark("senders");
        self.tick_playback();
        self.tick_cue_seek();
        self.tick_autopilot();
        self.follow_active_clip();
        prof::mark("playback");
        self.tick_audio();
        self.tick_preview(self.last_dt);
        prof::mark("audio/preview");

        // Render the composition once per UI frame; every view samples this texture.
        self.compositor.set_groups(
            self.comp
                .group_mix()
                .into_iter()
                .map(|g| lavmfx_render::GroupDraw {
                    opacity: g.opacity,
                    blend: g.blend,
                })
                .collect(),
        );
        self.refresh_router_inputs();
        self.outputs.bypassed = self.bypassed_routes();
        self.outputs.outline = self.slice_outline();
        let mut extra = self.outputs.wanted_routes();
        // A routed clip on the Preview Monitor reads the main composition's copy.
        if let Some(pb) = &self.preview
            && let lavmfx_render::LayerInput::Route(r) = self.clip_input(Some(pb.slot))
        {
            extra.push(r);
        }
        // Preview monitors showing a layer or a group.
        extra.extend(self.preview_routes());
        self.compositor.set_extra_routes(extra);
        prof::mark("routes");
        let mut fx = self.fx_frame();
        self.apply_chase(&mut fx);
        self.isf.prepare(&self.gpu.device, &self.gpu.queue, &fx);
        self.ffgl.set_bpm(self.clock.bpm);
        self.compositor.set_effects(fx);
        prof::mark("fx_frame");
        let mut layer_draws = self.layer_draws();
        prof::mark("layer_draws");
        // The Slice Outline layer goes to the output only (rendered as a route).
        if let Some((li, _)) = self.outputs.outline
            && let Some(d) = layer_draws.get_mut(li)
        {
            d.opacity = 0.0;
        }
        for (li, d) in layer_draws.iter().enumerate() {
            if d.input != lavmfx_render::LayerInput::Frame {
                self.compositor.ensure_layer(&self.gpu.device, li);
            }
        }
        // Output › Show Test Card: the card replaces the composition picture.
        let card = self.outputs.test_card.then(|| self.compositor.size());
        if card != self.test_card_shown {
            self.test_card_shown = card;
            let sub = card.map(|(w, h)| test_card_subtitle(w, h)).unwrap_or_default();
            self.compositor
                .set_test_card(&self.gpu.queue, card.is_some(), "Test Card", &sub);
        }
        self.compositor.render(
            &self.gpu.device,
            &self.gpu.queue,
            FrameInput {
                time: self.comp_secs as f32,
                beat: self.clock.beats() as f32,
                // Blackout (composition bypassed): black picture, sound goes on.
                master: if self.comp.bypassed.value {
                    0.0
                } else {
                    self.comp.master.value as f32
                },
            },
            &layer_draws,
        );

        prof::mark("render");
        widgets::show_dashboards(ui.ctx(), self.view.dashboards);
        Panel::top("menu").show(ui, |ui| self.menu_bar(ui));
        if self.view.toolbar {
            Panel::top("toolbar").show(ui, |ui| self.toolbar(ui));
        }
        if self.prefs_dirty.is_some_and(|t| t.elapsed().as_secs_f32() > 1.0) {
            self.prefs_dirty = None;
            if let Err(e) = self.prefs.save() {
                self.status = format!("Can't save preferences: {e}");
            }
        }
        Panel::bottom("status").show(ui, |ui| self.status_bar(ui));
        self.grid_view = egui::Rect::NOTHING; // set again if the grid is drawn
        self.preview_fx_keep = false;
        prof::mark("menu/toolbar/status");
        self.math_request(&ctx);
        prof::mark("math request");
        self.publish_signals(&ctx);
        prof::mark("publish signals");
        self.publish_takeover(&ctx);
        self.bin_drops.new_frame();
        self.tick_surfaces(ui.ctx());
        self.tick_osc_query();
        egui::CentralPanel::no_frame().show(ui, |ui| dock::show(self, ui));
        self.apply_nudge();
        self.signal_drop(&ctx);
        self.loop_parameter_request(&ctx);
        self.calc_request(&ctx);
        self.send_request(&ctx);
        self.signal_link_edits(&ctx);
        self.colour_seq_request(&ctx);
        prof::mark("dock panels");
        // A click anywhere but the auditioned browser item / the FX toggle
        // switches the Preview Monitor effect off.
        if self.preview_fx_on && !self.preview_fx_keep && ctx.input(|i| i.pointer.primary_clicked()) {
            self.preview_fx_on = false;
        }
        self.effect_drop_on_grid(&ctx);
        self.bin_drag_release(&ctx);
        self.layout_dialog(&ctx);
        self.rename_dialog(&ctx);
        self.import_report_dialog(&ctx);
        self.show_render_window(&ctx);
        self.autosave_layout();

        self.drop_hint(&ctx);
        debug_screenshot(&ctx, self.started);
        self.outputs.render_all = self.screens_editor.is_some();
        prof::mark("dialogs");
        self.outputs.render(&self.gpu, &self.compositor);
        prof::mark("output windows render");
        self.live_out.configure(
            self.prefs.ndi.output.then_some(self.prefs.ndi.name.as_str()),
            self.prefs.share.output.then_some(self.prefs.share.name.as_str()),
            self.comp.resolution(),
        );
        self.tick_recording();
        self.tick_show_render(&ctx);
        self.tick_proxies();
        self.tick_render();
        self.tick_dmx();
        prof::mark("recording/render/dmx");
        self.live_out
            .tick(&self.gpu.device, &self.gpu.queue, self.compositor.texture());
        if self.prefs_win.open {
            self.prefs_win.ndi_status = self.live_out.status(crate::live_out::Kind::Ndi);
            self.prefs_win.share_status = self.live_out.status(crate::live_out::Kind::Share);
        }
        prof::mark("live out (NDI/shared/rec/DMX)");
        if let Some(st) = self.outputs.status.take() {
            self.status = st;
        }
        self.screens_editor_window(&ctx);
        self.media_manager_window(&ctx);
        self.slice_chase_window(&ctx);
        self.outputs.show(&ctx, self.comp_tex, self.fps.fps);
        self.learn_end(&ctx);
        prof::mark("outputs/editor");
        self.track_history(&ctx);
        prof::mark("history");
        // What follows is eframe drawing and presenting the windows; a stall
        // after this mark is in the GPU driver's present.
        prof::mark("ui end (present next)");
        ctx.request_repaint();
    }
}

// ---------------------------------------------------------------- widgets

const LAYER_HEADER_W: f32 = 176.0;
/// Width of the transition slider column right of the layer header.
const TRANSITION_W: f32 = 48.0;
/// Fader column right of the layer header: M / A / V faders (View › Audio
/// controls), else one wide master fader.
const AV_W: f32 = 3.0 * FADER_W + 2.0 * 2.0;
const FADER_W: f32 = 18.0;

/// Box selection on the clip grid.
struct Marquee {
    /// Where the drag started, relative to the grid's content origin (so
    /// the box keeps its corner when the grid scrolls).
    start: egui::Vec2,
    /// Selection to add the boxed slots to (Ctrl / Shift held at the start).
    base: BTreeSet<(usize, usize)>,
}

/// Lays out `add` in a `size` cell at the row's left that stays in view when
/// the grid scrolls sideways by `sx`. The rest of the row is clipped to the
/// cell's right, so slots slide under it instead of over it.
fn pinned_cell<R>(ui: &mut egui::Ui, size: egui::Vec2, sx: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let (_, rect) = ui.allocate_space(size);
    let rect = rect.translate(vec2(sx, 0.0));
    let mut cell = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    cell.set_width(size.x);
    let r = add(&mut cell);
    let clip = ui.clip_rect();
    ui.set_clip_rect(clip.with_min_x(clip.left().max(rect.right())));
    r
}

/// Width of the layer header plus its optional columns.
fn header_extra_w(view: dock::ViewOptions, gap: f32) -> f32 {
    LAYER_HEADER_W + AV_W + gap + if view.layer_transition { TRANSITION_W + gap } else { 0.0 }
}

/// Colour marking a layer group (band and member stripe).
fn group_color(gi: usize) -> Color32 {
    const C: [Color32; 4] = [
        Color32::from_rgb(200, 140, 60),
        Color32::from_rgb(110, 150, 230),
        Color32::from_rgb(170, 110, 210),
        Color32::from_rgb(90, 180, 120),
    ];
    C[gi % C.len()]
}

struct BandActions {
    select: bool,
    menu: Option<structure::GridAction>,
    /// The band's row (drop target while dragging layers).
    rect: egui::Rect,
}

/// Group row above its layers: fold arrow, name (click = settings,
/// right-click = Ungroup), B, S, master.
fn group_band(
    ui: &mut egui::Ui,
    gi: usize,
    g: &mut lavmfx_core::LayerGroup,
    selected: bool,
    view: dock::ViewOptions,
    sx: f32,
) -> BandActions {
    let mut out = BandActions {
        select: false,
        menu: None,
        rect: egui::Rect::NOTHING,
    };
    let gap = ui.spacing().item_spacing.x;
    let w = header_extra_w(view, gap);
    out.rect = ui
        .horizontal(|ui| {
            pinned_cell(ui, vec2(w, 20.0), sx, |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                ui.spacing_mut().button_padding = vec2(3.0, 0.0);
                let color = group_color(gi);
                // Fold arrow, drawn (▸ / ▾ aren't in the default font at small sizes).
                let (r, resp) = ui.allocate_exact_size(vec2(16.0, 18.0), egui::Sense::click());
                let c = r.center();
                let pts = if g.folded {
                    vec![
                        pos2(c.x - 3.0, c.y - 5.0),
                        pos2(c.x + 4.0, c.y),
                        pos2(c.x - 3.0, c.y + 5.0),
                    ]
                } else {
                    vec![
                        pos2(c.x - 5.0, c.y - 3.0),
                        pos2(c.x + 5.0, c.y - 3.0),
                        pos2(c.x, c.y + 4.0),
                    ]
                };
                ui.painter()
                    .add(egui::Shape::convex_polygon(pts, color, egui::Stroke::NONE));
                if resp
                    .on_hover_text(if g.folded { "Unfold group" } else { "Fold group" })
                    .clicked()
                {
                    g.folded = !g.folded;
                }
                let (fill, text) = if selected {
                    (color, theme::cur().on_accent)
                } else {
                    (color.gamma_multiply(0.35), ui.visuals().text_color())
                };
                let name = egui::Button::new(RichText::new(&g.name.value).strong().color(text))
                    .fill(fill)
                    .truncate();
                let r = ui
                    .add_sized([86.0, 18.0], name)
                    .on_hover_text("Click: group settings · right-click: group menu");
                out.select = r.clicked() || r.secondary_clicked();
                r.context_menu(|ui| {
                    if ui.button("Rename…").clicked() {
                        out.menu = Some(structure::GridAction::Rename(structure::RenameTarget::Group(gi)));
                        ui.close();
                    }
                    if ui.button("Ungroup").clicked() {
                        out.menu = Some(structure::GridAction::RemoveGroup(gi));
                        ui.close();
                    }
                });
                for (p, label, hover) in [(&mut g.bypassed, "B", "Bypass group"), (&mut g.solo, "S", "Solo group")] {
                    let r = widgets::toggle_box(ui, &mut p.value, label, hover, vec2(0.0, 0.0));
                    signals_ui::button_target(ui, &r, LearnTarget::Param(p.id));
                }
                ui.spacing_mut().slider_width = ui.available_width() - 4.0;
                let mut v = g.master.value;
                let r = wheel_slider(ui, &mut v, 0.0..=1.0, Wheel::Linear, false)
                    .on_hover_text("Group master (double-click: 100 %)");
                g.master.set(if r.double_clicked() { 1.0 } else { v });
                signals_ui::fader_target(ui, &r, &mut g.master, Some(1.0));
            });
        })
        .response
        .rect
        .translate(vec2(sx, 0.0));
    out
}

/// What was clicked in a layer header.
#[derive(Default)]
struct HeaderActions {
    clear: bool,
    select: bool,
    /// New play direction for the layer's playing clip (0 back, 1 pause, 2 forward).
    direction: Option<usize>,
    /// Previous (false) / next (true) clip button.
    skip: Option<bool>,
    /// Picked from the name strip's right-click menu.
    menu: Option<structure::GridAction>,
    /// The name strip started being dragged (reorder layers).
    drag: bool,
}

/// Layer controls left of its clips (layer header):
/// row 1 `X B S A/B blend`, row 2 master + mini transport, row 3 the name
/// strip (click = select, right-click = layer menu); then (View › Layer
/// transition) a vertical transition-time slider whose label opens the
/// transition mode.
#[allow(clippy::too_many_arguments)]
fn layer_header(
    ui: &mut egui::Ui,
    li: usize,
    menu_ctx: &structure::LayerMenuCtx,
    layer: &mut lavmfx_core::Layer,
    ids: &mut lavmfx_core::IdGen,
    playing: bool,
    direction: Option<i32>,
    selected: bool,
    view: dock::ViewOptions,
) -> HeaderActions {
    let mut out = HeaderActions::default();
    ui.allocate_ui_with_layout(
        vec2(LAYER_HEADER_W, CLIP_H),
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            ui.set_width(LAYER_HEADER_W);
            ui.spacing_mut().item_spacing = vec2(2.0, 1.0);
            ui.spacing_mut().interact_size.y = 16.0;
            ui.spacing_mut().button_padding = vec2(3.0, 0.0);
            // Block: big ✕ | B S A/B squares over the blend menu.
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
                let x = widgets::icon_button(ui, widgets::Icon::Close, false, vec2(30.0, 44.0), playing)
                    .on_hover_text("Clear layer (stop its clip)");
                let target = LearnTarget::Address(format!("/composition/layers/{}/clear", li + 1));
                signals_ui::button_target(ui, &x, target);
                out.clear = x.clicked();
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
                    ui.horizontal(|ui| {
                        let sq = vec2(34.0, 22.0);
                        let b = widgets::toggle_box(ui, &mut layer.bypassed.value, "B", "Bypass layer", sq);
                        signals_ui::button_target(ui, &b, LearnTarget::Param(layer.bypassed.id));
                        let s = widgets::toggle_box(ui, &mut layer.solo.value, "S", "Solo layer", sq);
                        signals_ui::button_target(ui, &s, LearnTarget::Param(layer.solo.id));
                        if !view.crossfader {
                            // Hidden (View › Crossfader): keep its space so B / S don't grow.
                            ui.allocate_space(vec2(ui.available_width(), 22.0));
                            return;
                        }
                        let g = &mut layer.crossfadergroup;
                        let mut ab = g.index > 0;
                        let label = ["A/B", "A", "B"].get(g.index as usize).copied().unwrap_or("A/B");
                        let before = ab;
                        let r = widgets::toggle_box(
                            ui,
                            &mut ab,
                            label,
                            "Crossfader side (click: none → A → B)",
                            vec2(ui.available_width(), 22.0),
                        );
                        signals_ui::button_target(ui, &r, LearnTarget::Param(g.id));
                        if ab != before {
                            // Any click cycles none → A → B.
                            g.select((g.index as usize + 1) % 3);
                        }
                    });
                    ui.spacing_mut().interact_size.y = 20.0;
                    ui.spacing_mut().combo_width = ui.available_width();
                    if let Some(b) = layer.blend_mode_mut(ids) {
                        let r = ui.scope(|ui| {
                            choice_combo_with(ui, ("hdr-blend", li), "Layer blend mode", b, |m| {
                                shader_blend(m).is_some()
                            });
                        });
                        learn_target(ui, r.response.rect, LearnTarget::Param(b.id));
                    }
                });
            });
            ui.horizontal(|ui| {
                // Master lives in the fader column (`layer_faders`).
                ui.set_min_height(20.0);
                if view.layer_transport {
                    for (i, (icon, hover)) in [
                        (widgets::Icon::Back, "Play backward"),
                        (widgets::Icon::Pause, "Pause"),
                        (widgets::Icon::Forward, "Play forward"),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let on = direction == Some(i as i32);
                        let r = widgets::icon_button(ui, icon, on, vec2(18.0, 16.0), direction.is_some());
                        if r.on_hover_text(hover).clicked() {
                            out.direction = Some(i);
                        }
                    }
                    ui.add_space(4.0);
                    for (fwd, icon, hover, a) in [
                        (false, widgets::Icon::PrevClip, "Previous clip (←)", "connectprevclip"),
                        (true, widgets::Icon::NextClip, "Next clip (→)", "connectnextclip"),
                    ] {
                        let r = widgets::icon_button(ui, icon, false, vec2(18.0, 16.0), true).on_hover_text(hover);
                        let target = LearnTarget::Address(format!("/composition/layers/{}/{a}", li + 1));
                        signals_ui::button_target(ui, &r, target);
                        if widgets::pressed(ui, &r) {
                            out.skip = Some(fwd);
                        }
                    }
                }
            });
            // Name strip: the whole width is the click target.
            let (fill, text) = if selected {
                (theme::cur().accent, theme::cur().on_accent)
            } else {
                (ui.visuals().widgets.inactive.weak_bg_fill, ui.visuals().text_color())
            };
            let name = egui::Button::new(RichText::new(&layer.name.value).strong().color(text))
                .fill(fill)
                .truncate();
            let r = ui
                .add_sized([LAYER_HEADER_W, NAME_H], name)
                .on_hover_text("Click: layer settings · drag: reorder · right-click: layer menu");
            let r = r.interact(egui::Sense::drag());
            let target = LearnTarget::Address(format!("/composition/layers/{}/select", li + 1));
            learn_target(ui, r.rect, target.clone());
            out.select = r.clicked() || r.secondary_clicked();
            out.drag = r.drag_started();
            r.context_menu(|ui| {
                signals_ui::unlink_items(ui, &target);
                out.menu = structure::layer_menu(ui, Some(li), menu_ctx);
            });
        },
    );
    layer_faders(ui, layer, view.audio_controls);
    if !view.layer_transition {
        return out;
    }
    // Transition time: vertical slider (wheel-friendly); its label opens the mode list.
    ui.allocate_ui_with_layout(
        vec2(TRANSITION_W, CLIP_H),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            // Full width even when the label is short, so slot columns line
            // up with the column headers (which reserve TRANSITION_W).
            ui.set_width(TRANSITION_W);
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.spacing_mut().button_padding = vec2(1.0, 0.0);
            ui.spacing_mut().slider_width = CLIP_H - 6.0;
            let d = &mut layer.transition.duration;
            let mut secs = d.value;
            let r = wheel_slider(ui, &mut secs, d.min..=d.max, Wheel::Log { smallest: 0.05 }, true)
                .on_hover_text("Transition time (0 = cut). Wheel: adjust, Shift: fine · right-click: reset");
            if r.changed() {
                d.set(secs);
            }
            signals_ui::fader_target(ui, &r, d, None);
            let t = if d.value <= 0.0 {
                "cut".to_owned()
            } else {
                format!("{:.1}s", d.value)
            };
            let mode = &mut layer.transition.blend_mode;
            let hover = format!("Transition mode: {}", mode.value);
            ui.menu_button(RichText::new(t).small().weak(), |ui| {
                egui::ScrollArea::vertical().max_height(400.0).show(ui, |ui| {
                    for i in 0..mode.options.len() {
                        let name = mode.options[i].clone();
                        let ok = shader_blend(&name).is_some();
                        let text = if ok {
                            RichText::new(&name)
                        } else {
                            RichText::new(&name).weak()
                        };
                        if ui.selectable_label(mode.index == i as i32, text).clicked() {
                            mode.select(i);
                            ui.close();
                        }
                    }
                });
            })
            .response
            .on_hover_text(hover);
        },
    );
    out
}

/// Fader column: with View › Audio controls three faders
/// **M** (master), **A** (volume, pink) and **V** (opacity, green), the letter
/// at each rail's foot; a click opens the value box, like every slider (the
/// layer's Video / Audio switches are in the Layer panel; off draws the fader
/// grey). Without audio controls: one **V** (video opacity)
/// fader as wide as the column, next to **M** while something moves the master (it used to be the master: imported layers
/// with opacity 0 couldn't be brought up from the header).
fn layer_faders(ui: &mut egui::Ui, layer: &mut lavmfx_core::Layer, audio_controls: bool) {
    let pal = theme::cur();
    ui.allocate_ui_with_layout(
        vec2(AV_W, CLIP_H),
        egui::Layout::left_to_right(egui::Align::Min),
        |ui| {
            ui.set_width(AV_W);
            ui.spacing_mut().item_spacing = vec2(2.0, 0.0);
            let h = CLIP_H - 2.0;
            let fader_w = FADER_W;
            let master = |ui: &mut egui::Ui, layer: &mut lavmfx_core::Layer, w: f32, label: &str, color| {
                let mut v = layer.master.value;
                let r = widgets::cap_fader(ui, &mut v, 0.0..=1.0, vec2(w, h), label, color).on_hover_text(format!(
                    "Layer master {:.0} % (double-click: 100 %)",
                    layer.master.value * 100.0
                ));
                layer.master.set(if r.double_clicked() { 1.0 } else { v });
                signals_ui::fader_target(ui, &r, &mut layer.master, Some(1.0));
                takeover::mark(ui, r.rect, layer.master.id, true, |t| t);
            };
            let opacity =
                |ui: &mut egui::Ui, layer: &mut lavmfx_core::Layer, w: f32| {
                    let v_col = if layer.video_off { pal.button } else { pal.accent };
                    let Some(o) = layer.video.as_mut().map(|v| &mut v.track.opacity) else {
                        ui.add_space(w);
                        return;
                    };
                    let mut v = o.value;
                    let r = widgets::cap_fader(ui, &mut v, o.min..=o.max, vec2(w, h), "V", v_col).on_hover_text(format!(
                    "Layer video opacity {:.0} %{} · click: type a value · double-click: 100 % · right-click: 50 %",
                    o.value * 100.0,
                    if layer.video_off { " · video off (Layer panel › V)" } else { "" }
                ));
                    o.set(if r.double_clicked() { o.max } else { v });
                    // Right-click: half way, a quick blend level (double-click is full).
                    let half = o.min + (o.max - o.min) * 0.5;
                    signals_ui::fader_target(ui, &r, o, Some(half));
                    takeover::mark(ui, r.rect, o.id, true, |t| t);
                };
            if !audio_controls {
                if moved_by_itself(&layer.master) {
                    // A signal or an animation moves the master: show it, or
                    // the layer would dim with nothing in the grid saying why.
                    let w = (AV_W - 2.0) * 0.5;
                    master(ui, layer, w, "M", pal.text);
                    opacity(ui, layer, w);
                } else {
                    opacity(ui, layer, AV_W);
                }
                return;
            }
            master(ui, layer, fader_w, "M", pal.text);
            // A: volume (dB); knob position = √(amplitude / max), 0 dB a bit below the middle.
            let a_col = if layer.audio_off { pal.button } else { pal.audio };
            if let Some(a) = layer.audio.as_mut() {
                let vol = &mut a.volume;
                let amp_max = 10f64.powf(vol.max / 20.0);
                let mut t = if vol.value <= vol.min {
                    0.0
                } else {
                    (10f64.powf(vol.value / 20.0) / amp_max).sqrt()
                };
                let r = widgets::cap_fader(ui, &mut t, 0.0..=1.0, vec2(fader_w, h), "A", a_col).on_hover_text(format!(
                    "Layer volume {:.1} dB{} · click: type a value · double-click: 0 dB",
                    vol.value,
                    if layer.audio_off {
                        " · audio off (Layer panel › A)"
                    } else {
                        ""
                    }
                ));
                signals_ui::fader_target(ui, &r, vol, Some(0.0));
                takeover::mark(ui, r.rect, vol.id, true, |t| {
                    let db = vol.min + t * (vol.max - vol.min);
                    if t <= 0.0 {
                        0.0
                    } else {
                        (10f64.powf(db / 20.0) / amp_max).sqrt()
                    }
                });
                if r.double_clicked() {
                    vol.set(0.0);
                } else if r.changed() {
                    let db = if t <= 1e-4 {
                        vol.min
                    } else {
                        20.0 * (t * t * amp_max).log10()
                    };
                    vol.set(db.clamp(vol.min, vol.max));
                }
            } else {
                ui.add_space(fader_w);
            }
            opacity(ui, layer, fader_w);
        },
    );
}

/// Something clicked in the clip panel, applied after drawing it.
enum ClipAction {
    /// Seek to seconds; `true` while still dragging.
    Scrub(f64, bool),
    Restart,
    Step(i32),
    Stop,
    Trigger,
}

/// Clock: `SS.cc`, or `M:SS.cc` from a minute on.
fn fmt_clock(s: f64) -> String {
    let s = s.max(0.0);
    if s < 60.0 {
        format!("{s:05.2}")
    } else {
        format!("{}:{:05.2}", (s / 60.0).floor() as u64, s % 60.0)
    }
}

/// Clip name over its thumbnail (dimmed), at the top of the Clip panel.
/// The clip's video-source box: thumbnail, file and format, and the
/// Resize buttons (Fit / Fill / Stretch / Original) in their own container.
fn video_container(ui: &mut egui::Ui, v: &mut lavmfx_core::VideoTrackClip, thumb: Option<egui::TextureId>) {
    egui::Frame::new()
        .fill(theme::cur().accent_dim)
        .corner_radius(3.0)
        .inner_margin(4.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let size = vec2(64.0, 36.0);
                let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                ui.painter().rect_filled(rect, 2.0, theme::cur().video_empty);
                if let Some(t) = thumb {
                    ui.painter().image(
                        t,
                        rect,
                        egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                }
                // Resize buttons, right-aligned in their own box.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    egui::Frame::new()
                        .fill(theme::cur().panel)
                        .corner_radius(3.0)
                        .inner_margin(2.0)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.x = 1.0;
                            let modes = [
                                ("Orig", 3, "Original size: 1 clip pixel = 1 composition pixel"),
                                ("Stretch", 2, "Stretch to the composition (ignores aspect)"),
                                ("Fill", 0, "Fill the composition, crop the overflow"),
                                ("Fit", 1, "Fit inside the composition, letterboxed"),
                            ];
                            for (label, idx, hover) in modes {
                                let on = v.resize.index == idx;
                                if ui
                                    .add(egui::Button::new(RichText::new(label).small()).selected(on))
                                    .on_hover_text(hover)
                                    .clicked()
                                {
                                    v.resize.select(idx as usize);
                                }
                            }
                        });
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        let (name, info) = match &v.fileinfo {
                            Some(f) => {
                                let name = Path::new(&f.path)
                                    .file_name()
                                    .map_or_else(|| f.path.clone(), |n| n.to_string_lossy().into_owned());
                                let fps = if f.framerate.denom > 0 && f.framerate.num > 0 {
                                    format!(" · {:.2} fps", f.framerate.num as f64 / f.framerate.denom as f64)
                                } else {
                                    String::new()
                                };
                                let info = if lavmfx_media::is_audio_file(Path::new(&f.path)) {
                                    format!("audio · {}", f.duration)
                                } else {
                                    format!("{}×{}{fps} · {}", f.width, f.height, f.duration)
                                };
                                (name, info)
                            }
                            None => ("(no file)".to_owned(), String::new()),
                        };
                        ui.add(egui::Label::new(RichText::new(name).strong()).truncate());
                        ui.add(egui::Label::new(RichText::new(info).small().weak()).truncate());
                    });
                });
            });
        });
}

fn clip_banner(ui: &mut egui::Ui, name: &mut String, thumb: Option<egui::TextureId>, wave: Option<&[f32]>, sub: &str) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, 34.0), egui::Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 2.0, theme::cur().video_empty);
    if let Some(t) = thumb {
        // Centre strip of the thumbnail, stretched across the banner.
        let aspect = rect.width() / rect.height() / (16.0 / 9.0);
        let h = (1.0 / aspect).min(1.0);
        let uv = egui::Rect::from_min_max(pos2(0.0, 0.5 - h / 2.0), pos2(1.0, 0.5 + h / 2.0));
        p.image(t, rect, uv, Color32::from_gray(150));
    }
    if let Some(peaks) = wave {
        // The clip's audio, pink (over the thumbnail when there is one).
        let a = if thumb.is_some() { 0.75 } else { 1.0 };
        crate::waves::paint(
            &p,
            rect.shrink2(vec2(0.0, 3.0)),
            peaks,
            theme::cur().audio.gamma_multiply(a),
        );
    }
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(vec2(6.0, 6.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.add(
        egui::TextEdit::singleline(name)
            .desired_width((w * 0.45).min(220.0))
            .text_color(theme::cur().overlay_text)
            .background_color(theme::cur().overlay),
    );
    child.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        egui::Frame::new()
            .fill(theme::cur().overlay)
            .corner_radius(2)
            .inner_margin(egui::Margin::symmetric(4, 1))
            .show(ui, |ui| {
                ui.label(RichText::new(sub).small().color(theme::cur().overlay_text))
            });
    });
}

/// Timeline: track with in/out ends and a position marker. Click or drag
/// to scrub. Returns (new position, still dragging).
fn timeline_bar(
    ui: &mut egui::Ui,
    pos: f64,
    dur: f64,
    enabled: bool,
    cues: &[lavmfx_core::cues::Cue],
    trim: &mut Option<lavmfx_core::transport::Trim>,
) -> Option<(f64, bool)> {
    use lavmfx_core::transport::{MIN_TRIM, Trim};
    let w = ui.available_width();
    let sense = if enabled {
        egui::Sense::click_and_drag()
    } else {
        egui::Sense::hover()
    };
    let (rect, r) = ui.allocate_exact_size(vec2(w, 30.0), sense);
    let p = ui.painter_at(rect.expand(2.0));
    let accent = theme::cur().accent;
    let track = egui::Rect::from_min_max(
        pos2(rect.left() + 6.0, rect.bottom() - 9.0),
        pos2(rect.right() - 6.0, rect.bottom() - 5.0),
    );
    p.rect_filled(track, 2.0, theme::cur().button);
    // In / out points: handles at the ends of the part that plays; drag
    // to trim, double-click to reset. The part outside is left dim.
    let span = trim.and_then(|t| t.span(dur)).unwrap_or((0.0, dur.max(0.0)));
    let x_of = |t: f64| {
        if dur > 0.0 {
            track.left() + (t / dur).clamp(0.0, 1.0) as f32 * track.width()
        } else {
            track.left()
        }
    };
    let (in_x, out_x) = (x_of(span.0), x_of(span.0 + span.1));
    if span.1 < dur {
        p.rect_filled(
            egui::Rect::from_x_y_ranges(in_x..=out_x, track.y_range()),
            2.0,
            accent.gamma_multiply(0.45),
        );
    }
    let mut handles = [(in_x, 1.0f32, "in"), (out_x, -1.0, "out")].map(|(x, dir, which)| {
        let hit = egui::Rect::from_center_size(pos2(x + 3.0 * dir, track.center().y), vec2(14.0, 20.0));
        let id = ui.make_persistent_id(("trim-handle", which));
        let r = if dur > 0.0 {
            ui.interact(hit, id, egui::Sense::click_and_drag())
                .on_hover_cursor(egui::CursorIcon::ResizeHorizontal)
                .on_hover_text(if dir > 0.0 {
                    "In point: drag to trim the start (double-click: the file's start)"
                } else {
                    "Out point: drag to trim the end (double-click: the file's end)"
                })
        } else {
            ui.interact(hit, id, egui::Sense::hover())
        };
        (x, dir, r)
    });
    for (x, dir, r) in &handles {
        let y = track.center().y;
        let s = if r.hovered() || r.dragged() { 1.35 } else { 1.0 };
        p.add(egui::Shape::convex_polygon(
            vec![
                pos2(*x, y - 6.0 * s),
                pos2(*x + 6.0 * s * dir, y + 4.0 * s),
                pos2(*x, y + 4.0 * s),
            ],
            accent,
            egui::Stroke::NONE,
        ));
    }
    if dur > 0.0 {
        let (mut start, mut end) = (span.0, span.0 + span.1);
        let t_at = |px: f32| ((px - track.left()) / track.width()).clamp(0.0, 1.0) as f64 * dur;
        let min = MIN_TRIM.min(dur);
        let mut changed = false;
        let [(_, _, rin), (_, _, rout)] = &mut handles;
        if rin.double_clicked() {
            (start, changed) = (0.0, true);
        } else if rin.dragged()
            && let Some(pp) = rin.interact_pointer_pos()
        {
            (start, changed) = (t_at(pp.x).min(end - min).max(0.0), true);
        }
        if rout.double_clicked() {
            (end, changed) = (dur, true);
        } else if rout.dragged()
            && let Some(pp) = rout.interact_pointer_pos()
        {
            (end, changed) = (t_at(pp.x).max(start + min).min(dur), true);
        }
        if changed {
            let t = Trim { start, end };
            *trim = t.span(dur).map(|_| t);
        }
    }
    let frac = if dur > 0.0 {
        (pos / dur).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    // Cue points: a tick with its number above the track.
    if dur > 0.0 {
        let pal = theme::cur();
        for (i, c) in cues.iter().enumerate() {
            let cx = track.left() + (c.time / dur).clamp(0.0, 1.0) as f32 * track.width();
            p.line_segment(
                [pos2(cx, track.top() - 7.0), pos2(cx, track.bottom())],
                (1.5, pal.pending),
            );
            p.text(
                pos2(cx + 2.0, track.top() - 7.0),
                egui::Align2::LEFT_BOTTOM,
                format!("{}", i + 1),
                egui::FontId::proportional(9.0),
                pal.pending,
            );
        }
    }
    let x = track.left() + frac * track.width();
    let top = rect.top() + 4.0;
    let marker = vec![
        pos2(x - 6.0, top),
        pos2(x + 6.0, top),
        pos2(x + 6.0, top + 14.0),
        pos2(x, top + 19.0),
        pos2(x - 6.0, top + 14.0),
    ];
    let c = if enabled { accent } else { theme::cur().text_weak };
    p.add(egui::Shape::convex_polygon(marker, c, egui::Stroke::NONE));
    let hit = r.dragged() || r.clicked() || r.drag_started();
    if !hit || dur <= 0.0 {
        return None;
    }
    let px = r.interact_pointer_pos()?.x;
    let f = ((px - track.left()) / track.width()).clamp(0.0, 1.0) as f64;
    Some((f * dur, r.dragged()))
}

/// Cue points under the timeline: ◀ / ▶ previous / next, + Cue (set one
/// at the playhead), then one button per cue (click: jump; right-click:
/// rename, move here, delete). Returns where to jump.
/// `addr`: the clip's control address (keyboard / MIDI learn targets).
fn cue_row(
    ui: &mut egui::Ui,
    cues: &mut Vec<lavmfx_core::cues::Cue>,
    pos: f64,
    playing: bool,
    addr: &str,
) -> Option<f64> {
    let learn = |ui: &egui::Ui, r: &egui::Response, tail: String| {
        learn_target(ui, r.rect, LearnTarget::Address(format!("{addr}/cues/{tail}")));
    };
    use lavmfx_core::cues;
    if !playing && cues.is_empty() {
        return None;
    }
    let mut jump = None;
    let mut remove = None;
    let mut move_here = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.label(RichText::new("Cue points").weak().small());
        let some = playing && !cues.is_empty();
        let r = ui
            .add_enabled(some, egui::Button::new(RichText::new("◀").small()))
            .on_hover_text("Previous cue");
        learn(ui, &r, "prev".into());
        if r.clicked() {
            jump = cues::prev(cues, pos).map(|c| c.time);
        }
        let r = ui
            .add_enabled(some, egui::Button::new(RichText::new("▶").small()))
            .on_hover_text("Next cue");
        learn(ui, &r, "next".into());
        if r.clicked() {
            jump = cues::next(cues, pos).map(|c| c.time);
        }
        let r = ui
            .add_enabled(playing, egui::Button::new(RichText::new("+ Cue").small()))
            .on_hover_text("Set a cue point at the playhead");
        learn(ui, &r, "add".into());
        if r.clicked() {
            cues::add(cues, pos);
        }
        for (i, c) in cues.iter_mut().enumerate() {
            let r = ui
                .add_enabled(playing, egui::Button::new(RichText::new(format!("{}", i + 1)).small()))
                .on_hover_text(format!(
                    "{} · {} (click: jump there; right-click: rename, move, delete)",
                    c.name,
                    fmt_clock(c.time)
                ))
                .on_disabled_hover_text(format!("{} · {} (play the clip to jump)", c.name, fmt_clock(c.time)));
            learn(ui, &r, format!("{}/jump", i + 1));
            if r.clicked() {
                jump = Some(c.time);
            }
            r.context_menu(|ui| {
                ui.add(egui::TextEdit::singleline(&mut c.name).desired_width(120.0));
                if ui
                    .add_enabled(playing, egui::Button::new("Move to the playhead"))
                    .clicked()
                {
                    move_here = Some(i);
                    ui.close();
                }
                if ui.button("Delete").clicked() {
                    remove = Some(i);
                    ui.close();
                }
            });
        }
    });
    if let Some(i) = remove.filter(|&i| i < cues.len()) {
        cues.remove(i);
    }
    if let Some(i) = move_here {
        cues::set(cues, i, pos);
    }
    jump
}

#[derive(Clone, Copy)]
enum TransportIcon {
    Back,
    Pause,
    Forward,
}

/// Clip panel ◀ ⏸ ▶ (big; selected = accent).
fn transport_icon(ui: &mut egui::Ui, icon: TransportIcon, on: bool) -> egui::Response {
    let icon = match icon {
        TransportIcon::Back => widgets::Icon::Back,
        TransportIcon::Pause => widgets::Icon::Pause,
        TransportIcon::Forward => widgets::Icon::Forward,
    };
    widgets::icon_button(ui, icon, on, vec2(30.0, 24.0), true)
}

/// Duration row: the clip's length at its current speed. Changing
/// it changes the speed (`duration = file length / speed`); /2 and *2 halve
/// and double it.
/// SMPTE transport: Offset = the timecode at which the clip is at its start
/// (typed or dragged as HH:MM:SS:FF; "Now" = the input's current timecode).
fn smpte_offset_row(
    ui: &mut egui::Ui,
    off: &mut lavmfx_core::RangeParam,
    fps: lavmfx_core::timecode::Fps,
    now: Option<lavmfx_core::timecode::TimecodeNow>,
) {
    use lavmfx_core::timecode::Timecode;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        widgets::label_cell(ui, |ui| {
            ui.add(egui::Label::new("Offset").selectable(false));
        });
        let mut v = off.value;
        let r = ui
            .add_sized(
                [96.0, 18.0],
                egui::DragValue::new(&mut v)
                    .range(off.min..=off.max)
                    .speed(1.0 / fps.rate())
                    .custom_formatter(move |s, _| Timecode::from_seconds(s, fps).display(fps))
                    .custom_parser(move |t| {
                        Timecode::parse(t)
                            .filter(|tc| tc.is_valid(fps))
                            .map(|tc| tc.seconds(fps))
                    }),
            )
            .on_hover_text("Timecode at which the clip starts (type HH:MM:SS:FF or drag)");
        if r.changed() {
            off.set(v);
        }
        if ui
            .add_enabled(now.is_some(), egui::Button::new(RichText::new("Now").small()))
            .on_hover_text("Start the clip at the current timecode")
            .clicked()
            && let Some(n) = now
        {
            off.set((n.secs * n.fps.rate()).floor() / n.fps.rate());
        }
        if let Some(n) = now {
            let t = n.secs - off.value;
            let text = if t < 0.0 {
                format!("starts in {}", fmt_clock(-t))
            } else {
                format!("clip time {}", fmt_clock(t))
            };
            ui.label(RichText::new(text).small().weak());
        }
    });
}

/// How long one pass takes at speed 1. A video or sound has its file's
/// length and is timed with Speed: the row only shows when it was given
/// another one (older saves, REST), with a button back.
fn duration_row(ui: &mut egui::Ui, file_dur: f64, duration: &mut lavmfx_core::RangeParam, timed_file: bool) {
    if file_dur <= 0.0 {
        return;
    }
    if duration.value <= 0.0 {
        duration.set(file_dur);
    }
    if timed_file && (duration.value - file_dur).abs() < 1e-3 {
        return;
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        widgets::label_cell(ui, |ui| {
            ui.add(egui::Label::new("Duration").selectable(false))
                .on_hover_text("Time one pass takes at speed 1 (double-click: the file's length)")
                .double_clicked()
                .then(|| duration.set(file_dur));
        });
        let cur = duration.value;
        let mut d = cur;
        ui.add_sized(
            [64.0, 18.0],
            egui::DragValue::new(&mut d)
                .range(0.001..=604_800.0)
                .speed(0.01)
                .suffix(" s")
                .max_decimals(3),
        );
        let fine = ui.input(|i| i.modifiers.shift);
        let step = if fine { 0.01 } else { 0.1 };
        ui.spacing_mut().button_padding = vec2(2.0, 0.0);
        let btn = |ui: &mut egui::Ui, t: &str, hover: &str| {
            ui.add_sized([26.0, 18.0], egui::Button::new(RichText::new(t).small()))
                .on_hover_text(hover)
                .clicked()
        };
        if btn(ui, "−", "Shorter (Shift: fine)") {
            d = cur - step;
        }
        if btn(ui, "+", "Longer (Shift: fine)") {
            d = cur + step;
        }
        if btn(ui, "/2", "Half the duration (plays twice as fast)") {
            d = cur / 2.0;
        }
        if btn(ui, "*2", "Double the duration (plays half as fast)") {
            d = cur * 2.0;
        }
        if timed_file
            && ui
                .add(egui::Button::new(RichText::new("File length").small()))
                .on_hover_text("Back to the file's own length")
                .clicked()
        {
            d = file_dur;
        }
        if (d - cur).abs() > 1e-9 && d > 0.0 {
            duration.set(d.max(0.001));
        }
    });
}

/// Drop position of a clip drag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DropAt {
    /// On slot (layer, column): overwrite.
    On(usize, usize),
    /// Between slots in a layer: insert before this column index.
    Between(usize, usize),
}

#[derive(Clone, Copy)]
struct SlotState {
    selected: bool,
    focused: bool,
    /// Playing here, at this fraction of the clip.
    progress: Option<f32>,
    opening: bool,
}

/// Height of the name strip (the trigger handle) under each thumbnail.
const NAME_H: f32 = 18.0;

/// One clip slot: the thumbnail area (trigger / drag handle) and, for
/// filled slots, the name strip below it (select handle). Returns
/// (thumbnail response, name-strip response).
#[allow(clippy::too_many_arguments)]
fn clip_slot(
    ui: &mut egui::Ui,
    (li, ci): (usize, usize),
    clip: &lavmfx_core::Clip,
    thumb: Option<(egui::TextureId, egui::Vec2)>,
    wave: Option<&[f32]>,
    audio_only: bool,
    s: SlotState,
) -> (egui::Response, Option<egui::Response>) {
    let (rect, _) = ui.allocate_exact_size(vec2(CLIP_W, CLIP_H), egui::Sense::hover());
    let pick_rect = egui::Rect::from_min_max(rect.min, pos2(rect.right(), rect.bottom() - NAME_H));
    let name_rect = egui::Rect::from_min_max(pos2(rect.left(), rect.bottom() - NAME_H), rect.max);
    let id = ui.scope_id().with(("slot", li, ci));
    let empty = clip.is_empty();
    let pick = ui.interact(if empty { rect } else { pick_rect }, id, egui::Sense::click_and_drag());
    let name = (!empty).then(|| ui.interact(name_rect, id.with("name"), egui::Sense::click()));
    if !ui.is_rect_visible(rect) {
        return (pick, name);
    }

    let p = ui.painter_at(rect.expand(1.0));
    let base = if empty { theme::cur().field } else { theme::cur().button };
    p.rect_filled(rect, 3.0, if pick.hovered() { base.gamma_multiply(1.4) } else { base });
    if let Some((tex, size)) = thumb {
        // Fit inside the thumbnail area, keeping the aspect ratio.
        let inner = pick_rect.shrink(2.0);
        let scale = (inner.width() / size.x).min(inner.height() / size.y);
        let img = egui::Rect::from_center_size(inner.center(), size * scale);
        p.image(
            tex,
            img,
            egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }
    if audio_only {
        // Audio clip: its waveform instead of a thumbnail, pink.
        let inner = pick_rect.shrink2(vec2(4.0, 6.0));
        p.rect_filled(pick_rect.shrink(2.0), 2.0, theme::cur().video_empty);
        match wave {
            Some(peaks) => crate::waves::paint(&p, inner, peaks, theme::cur().audio),
            None => {
                p.text(
                    pick_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "AUDIO",
                    egui::FontId::proportional(13.0),
                    theme::cur().audio,
                );
            }
        }
    }
    if thumb.is_none()
        && let Some(src) = clip.source()
    {
        // Source / effect clip: a badge instead of a thumbnail.
        let label = bin_ui::source_badge(src);
        p.text(
            pick_rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(13.0),
            theme::cur().text,
        );
    }
    if let Some(name) = &name {
        // Vivid while playing, desaturated otherwise.
        let mut fill = if s.progress.is_some() {
            theme::cur().accent
        } else if s.opening {
            theme::cur().pending
        } else {
            theme::cur().band
        };
        if name.hovered() {
            fill = fill.gamma_multiply(1.3);
        }
        p.rect_filled(
            name_rect,
            egui::CornerRadius {
                nw: 0,
                ne: 0,
                sw: 3,
                se: 3,
            },
            fill,
        );
        if let Some(peaks) = wave {
            // The clip's audio track as a pink waveform in its title strip.
            let c = if s.progress.is_some() {
                theme::cur().audio
            } else {
                theme::cur().audio.gamma_multiply(0.7)
            };
            crate::waves::paint(&p, name_rect.shrink2(vec2(1.0, 2.0)), peaks, c);
        }
        let text = if s.progress.is_some() {
            theme::cur().on_accent
        } else {
            theme::cur().text
        };
        let galley = p.layout(
            clip.name.value.clone(),
            egui::FontId::proportional(10.5),
            text,
            name_rect.width() - 8.0,
        );
        let row = galley.rows.first().map(|r| r.rect().height()).unwrap_or(10.0);
        p.with_clip_rect(name_rect.shrink2(vec2(4.0, 0.0))).galley(
            pos2(name_rect.left() + 4.0, name_rect.center().y - row / 2.0),
            galley,
            text,
        );
        if let Some(frac) = s.progress {
            let mut bar = pick_rect;
            bar.set_top(bar.bottom() - 3.0);
            bar.set_width(bar.width() * frac.clamp(0.0, 1.0));
            p.rect_filled(bar, 0.0, theme::cur().on_accent.gamma_multiply(0.6));
        }
    }
    if clip.is_missing() {
        let red = theme::cur().danger;
        p.text(
            pick_rect.center(),
            egui::Align2::CENTER_CENTER,
            "missing",
            egui::FontId::proportional(11.0),
            red,
        );
        p.rect_stroke(rect, 3.0, egui::Stroke::new(1.5, red), egui::StrokeKind::Inside);
    }
    if s.selected {
        let c = if s.focused {
            theme::cur().text_strong
        } else {
            theme::cur().accent
        };
        p.rect_stroke(rect, 3.0, egui::Stroke::new(2.0, c), egui::StrokeKind::Inside);
    }
    let pick = if empty {
        pick.on_hover_text("Empty slot: drop a video or audio file here")
    } else if clip.is_missing() {
        pick.on_hover_text(format!(
            "File not found:\n{}\n(drop a video or audio file here to replace it)",
            clip.video_path().unwrap_or_default()
        ))
    } else {
        pick.on_hover_text(
            "Click: preview (Preview Monitor) · drag onto a slot: overwrite, between slots: insert (Alt/Ctrl while dragging: copy)",
        )
    };
    let name = name.map(|n| {
        n.on_hover_text(format!(
            "{}\nClick: play live · Ctrl/Shift-click on the thumbnail: multi-select",
            clip.name.value
        ))
    });
    (pick, name)
}

/// (playdirection, playmode, playmodeaway, speed) of either transport kind.
/// BPM Sync fields of a clip transport (see [`beats_rows`]).
struct SyncFields<'a> {
    beats: &'a mut lavmfx_core::RangeParam,
    mode: &'a mut lavmfx_core::ChoiceParam,
    bpm: &'a mut Option<lavmfx_core::RangeParam>,
    beatloop: &'a mut lavmfx_core::ChoiceParam,
}

/// How a clip transport sets its loop length.
enum Length<'a> {
    /// Timeline: Duration in seconds (at speed 1).
    Seconds(&'a mut lavmfx_core::RangeParam),
    /// BPM Sync: beats or clip BPM.
    Beats(SyncFields<'a>),
}

#[allow(clippy::type_complexity)]
fn transport_controls_mut(
    t: &mut lavmfx_core::Transport,
) -> (
    &mut lavmfx_core::ChoiceParam,
    &mut lavmfx_core::ChoiceParam,
    &mut lavmfx_core::ChoiceParam,
    &mut lavmfx_core::RangeParam,
    Length<'_>,
    Option<&mut lavmfx_core::RangeParam>,
    Option<&mut lavmfx_core::RangeParam>,
    &mut lavmfx_core::model::RandomControls,
) {
    match t {
        lavmfx_core::Transport::Timeline(t) => {
            let c = &mut t.controls;
            (
                &mut c.playdirection,
                &mut c.playmode,
                &mut c.playmodeaway,
                &mut c.speed,
                Length::Seconds(&mut c.duration),
                c.smpteoffset.as_mut(),
                c.crossfade.as_mut(),
                &mut c.random,
            )
        }
        lavmfx_core::Transport::BpmSync(t) => {
            let c = &mut t.controls;
            (
                &mut c.playdirection,
                &mut c.playmode,
                &mut c.playmodeaway,
                &mut c.speed,
                Length::Beats(SyncFields {
                    beats: &mut c.duration,
                    mode: &mut c.syncmode,
                    bpm: &mut c.bpm,
                    beatloop: &mut c.beatloop,
                }),
                None,
                c.crossfade.as_mut(),
                &mut c.random,
            )
        }
    }
}

/// Play mode Random: how often it jumps, how far, and how unevenly.
/// `len` = seconds of file the clip plays.
fn random_rows(ui: &mut egui::Ui, r: &mut lavmfx_core::model::RandomControls, len: f64) {
    let (Some(interval), Some(distance), Some(randomness)) = (&mut r.interval, &mut r.distance, &mut r.randomness)
    else {
        return;
    };
    let beats = interval.view.as_ref().and_then(|v| v.display_units) == Some(lavmfx_core::DisplayUnits::Beats);
    let note = match interval.value {
        v if v <= 0.0 => "every frame",
        _ if beats => "beats",
        _ => "",
    };
    param_row(
        ui,
        "Interval",
        interval,
        RowOpts {
            animate: true,
            hover: "Time from one jump to the next; the clip plays on in between. 0 jumps every frame, \
                    without sound",
            halves: true,
            note,
            ..Default::default()
        },
    );
    let note = if len > 0.0 {
        format!("{:.2} s", distance.value * len * 0.5)
    } else {
        String::new()
    };
    param_row(
        ui,
        "Distance",
        distance,
        RowOpts {
            animate: true,
            hover: "How far it jumps from where it is. 100 % reaches the whole clip: half of it either way, \
                    going round at its ends",
            note: &note,
            ..Default::default()
        },
    );
    param_row(
        ui,
        "Random",
        randomness,
        RowOpts {
            animate: true,
            hover: "0 %: every jump is the full Distance onward. 50 %: any length up to it, onward. \
                    100 %: any length, onward or back",
            ..Default::default()
        },
    );
}

/// BPM Sync rows: Beats (− + /2 *2, resulting loop time and speed) or the
/// clip's BPM, then Sync Mode and Beat Loop (only Off works yet).
fn beats_rows(ui: &mut egui::Ui, f: SyncFields<'_>, file_s: f64, bpm: f64, clip_id: Id) {
    let by_bpm = f.mode.value == "BPM";
    if by_bpm && let Some(p) = f.bpm.as_mut() {
        param_row(
            ui,
            "Clip BPM",
            p,
            RowOpts {
                hover: "Tempo the clip was made at; it plays at composition BPM ÷ clip BPM",
                ..Default::default()
            },
        );
    } else {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            widgets::label_cell(ui, |ui| {
                ui.add(egui::Label::new("Beats").selectable(false));
            });
            let b = &mut *f.beats;
            let mut v = b.value;
            ui.add_sized(
                [64.0, 18.0],
                egui::DragValue::new(&mut v)
                    .range(b.min..=b.max)
                    .speed(0.1)
                    .max_decimals(3),
            )
            .on_hover_text("Loop length: the whole file plays in this many beats");
            ui.spacing_mut().button_padding = vec2(2.0, 0.0);
            let btn = |ui: &mut egui::Ui, t: &str, hover: &str| {
                ui.add_sized([26.0, 18.0], egui::Button::new(RichText::new(t).small()))
                    .on_hover_text(hover)
                    .clicked()
            };
            if btn(ui, "−", "One beat shorter") {
                v -= 1.0;
            }
            if btn(ui, "+", "One beat longer") {
                v += 1.0;
            }
            if btn(ui, "/2", "Half the beats (double speed)") {
                v /= 2.0;
            }
            if btn(ui, "*2", "Double the beats (half speed)") {
                v *= 2.0;
            }
            if v != b.value && v > 0.0 {
                b.set(v);
            }
        });
    }
    // What that means right now.
    let rate = if by_bpm {
        bpm / f.bpm.as_ref().map_or(120.0, |b| b.value).max(1e-3)
    } else if file_s > 0.0 {
        file_s / (f.beats.value * 60.0 / bpm.max(1e-3))
    } else {
        1.0
    };
    ui.horizontal(|ui| {
        ui.add_space(widgets::SUB_INDENT);
        let loop_s = if rate > 0.0 { file_s / rate } else { 0.0 };
        ui.label(
            RichText::new(format!("loop {loop_s:.2} s · {rate:.2}× at {bpm:.1} BPM"))
                .small()
                .weak(),
        );
    });
    choice_row(ui, "Sync Mode", ("syncmode", clip_id), f.mode, |_| true);
    choice_row(ui, "Beat Loop", ("beatloop", clip_id), f.beatloop, |m| m == "Off");
}

fn transport_position_mut(t: &mut lavmfx_core::Transport) -> &mut lavmfx_core::RangeParam {
    match t {
        lavmfx_core::Transport::Timeline(t) => &mut t.position,
        lavmfx_core::Transport::BpmSync(t) => &mut t.position,
    }
}

#[derive(Default)]
struct FpsCounter {
    last: Option<Instant>,
    frames: u32,
    fps: f32,
}

impl FpsCounter {
    fn tick(&mut self) {
        let now = Instant::now();
        let last = *self.last.get_or_insert(now);
        self.frames += 1;
        let dt = now.duration_since(last).as_secs_f32();
        if dt >= 0.5 {
            self.fps = self.frames as f32 / dt;
            self.frames = 0;
            self.last = Some(now);
        }
    }
}

/// Test card's second line: "1920 x 1080  16:9" (or "2.35:1" style).
fn test_card_subtitle(w: u32, h: u32) -> String {
    fn gcd(a: u32, b: u32) -> u32 {
        if b == 0 { a } else { gcd(b, a % b) }
    }
    let g = gcd(w, h).max(1);
    let (a, b) = (w / g, h / g);
    let aspect = if a <= 32 && b <= 32 {
        format!("{a}:{b}")
    } else {
        format!("{:.2}:1", w as f32 / h.max(1) as f32)
    };
    format!("{w} x {h}  {aspect}")
}

fn sanitize(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if s.is_empty() { "untitled".into() } else { s }
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Title of the Clip panel section a source gets (`None`: it has none).
fn source_section_title(s: &lavmfx_core::sources::ClipSource) -> Option<String> {
    use lavmfx_core::sources::ClipSource;
    Some(match s {
        ClipSource::Ndi(_) => "NDI".into(),
        ClipSource::Share(_) => lavmfx_media::share::backend().into(),
        ClipSource::Capture(_) => "Capture Device".into(),
        ClipSource::Folder(_) => "Folder".into(),
        ClipSource::Stack(_) => "Stack".into(),
        ClipSource::Generator(name) => name
            .strip_prefix(lavmfx_core::isf::PREFIX)
            .or_else(|| name.strip_prefix(lavmfx_core::ffgl::PREFIX))
            .unwrap_or(name)
            .into(),
        ClipSource::Effect => return None,
    })
}

/// Blend modes that render as themselves (the others as Alpha).
fn blend_ready(m: &str) -> bool {
    shader_blend(m).is_some()
}

/// An animation or a signal sets this parameter.
fn moved_by_itself(p: &lavmfx_core::RangeParam) -> bool {
    p.is_driven() || p.has_inputs()
}

/// The video opacity row Layer / Group panels show only when it matters.
fn leftover_opacity() -> RowOpts<'static> {
    RowOpts {
        animate: true,
        hover: "Video opacity, on top of Master. Hidden while nothing uses it",
        ..Default::default()
    }
}

/// Composition size presets (name, width, height).
const RESOLUTIONS: &[(&str, u32, u32)] = &[
    ("HD 720p", 1280, 720),
    ("Full HD 1080p", 1920, 1080),
    ("QHD 1440p", 2560, 1440),
    ("4K UHD", 3840, 2160),
    ("Portrait 1080×1920", 1080, 1920),
    ("Square 1080", 1080, 1080),
    ("XGA 4:3", 1024, 768),
];

/// `Resolution  [w] × [h]  Presets` row; changes apply on the next frame.
fn resolution_row(ui: &mut egui::Ui, comp: &mut Composition) {
    let (mut w, mut h) = comp.resolution();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        widgets::label_cell(ui, |ui| {
            ui.label("Resolution");
        });
        let mut changed = ui
            .add_sized([56.0, 18.0], egui::DragValue::new(&mut w).range(16..=8192).speed(4.0))
            .on_hover_text("Composition width (px)")
            .changed();
        ui.label("×");
        changed |= ui
            .add_sized([56.0, 18.0], egui::DragValue::new(&mut h).range(16..=8192).speed(4.0))
            .on_hover_text("Composition height (px)")
            .changed();
        ui.menu_button("Presets", |ui| {
            for (name, pw, ph) in RESOLUTIONS {
                if ui.button(format!("{name}  ({pw}×{ph})")).clicked() {
                    (w, h) = (*pw, *ph);
                    changed = true;
                    ui.close();
                }
            }
        });
        if changed {
            comp.set_resolution(w, h);
        }
    });
}

/// What the clip at `slot` receives live (NDI / shared video), if anything.
fn clip_live_source(comp: &Composition, slot: Slot) -> Option<lavmfx_core::sources::ClipSource> {
    use lavmfx_core::sources::ClipSource;
    match comp.clip(slot.deck, slot.layer, slot.col)?.source()? {
        s @ (ClipSource::Ndi(_) | ClipSource::Share(_) | ClipSource::Capture(_)) => Some(s.clone()),
        _ => None,
    }
}

/// Debug aid: with `LAVMFX_SCREENSHOT=file.ppm`, save the main window 5 s
/// after start (binary PPM; no image dependency); `LAVMFX_SCREENSHOT_SECS=n`:
/// n s (time to send it controls first).
fn debug_screenshot(ctx: &egui::Context, started: Instant) {
    let Some(path) = std::env::var_os("LAVMFX_SCREENSHOT") else {
        return;
    };
    let secs = std::env::var("LAVMFX_SCREENSHOT_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(5);
    static REQUESTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if started.elapsed().as_secs() >= secs && !REQUESTED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(
            move |img| {
                let [w, h] = img.size;
                let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
                out.extend(img.pixels.iter().flat_map(|p| [p.r(), p.g(), p.b()]));
                match std::fs::write(&path, out) {
                    Ok(()) => log::info!("screenshot saved to {}", PathBuf::from(&path).display()),
                    Err(e) => log::warn!("screenshot: {e}"),
                }
            },
        )));
    }
}

/// File info of a media file, or why it can't be a clip (status text).
fn probe_media(path: &Path) -> Result<lavmfx_media::MediaInfo, String> {
    if !lavmfx_media::is_media_file(path) && path.extension().is_some() {
        return Err(format!("Not a video, image or audio file: {}", path.display()));
    }
    lavmfx_media::probe(path).map_err(|e| format!("Can't open: {e}"))
}

/// The media files among `files`, as a stack lists them.
fn media_paths(files: &[PathBuf]) -> Vec<String> {
    files
        .iter()
        .filter(|f| lavmfx_media::is_media_file(f))
        .map(|f| f.to_string_lossy().into_owned())
        .collect()
}

/// Put a probed media file into `clip` (keeps its id), with Preferences ›
/// Defaults (transport, play mode, direction) applied.
fn load_media(
    clip: &mut lavmfx_core::Clip,
    ids: &mut lavmfx_core::IdGen,
    prefs: &prefs::Preferences,
    bpm: f64,
    path: &Path,
    info: &lavmfx_media::MediaInfo,
) {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    clip.load_video(ids, &stem, playback::file_info(info));
    prefs.apply_clip_defaults(clip, ids, bpm);
    if info.is_still {
        clip.set_still_transport(ids, bpm);
    }
}

/// What the Composition panel's Groups section asks for.
enum GroupsAct {
    None,
    /// Send this control address (a click does what a mapped control does).
    Send(String),
    /// Group `.0` dragged onto group `.1`'s row.
    Drag(usize, usize),
    /// Select this group and show its Group panel.
    Open(usize),
}

/// What a Group panel's Layers section asks for.
enum GroupLayersAct {
    None,
    /// Send this control address (a click does what a mapped control does).
    Send(String),
    /// Move layer `.0` to index `.1` (a dragged row).
    Move(usize, usize),
    /// Select this layer and show its Layer panel.
    Open(usize),
}

#[cfg(test)]
mod tests {
    #[test]
    fn test_card_subtitle_names_the_aspect() {
        assert_eq!(super::test_card_subtitle(1920, 1080), "1920 x 1080  16:9");
        assert_eq!(super::test_card_subtitle(1024, 768), "1024 x 768  4:3");
        assert_eq!(super::test_card_subtitle(2048, 871), "2048 x 871  2.35:1");
    }

    #[test]
    fn blend_mode_lists_match() {
        assert_eq!(
            lavmfx_core::mix::SHADER_BLENDS.len() as u32,
            lavmfx_render::BLEND_MODE_COUNT
        );
    }
}

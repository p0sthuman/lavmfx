//! Timeline panel (docked): the show timeline's tracks, clips and cue marks
//! drawn against show time ([`lavmfx_core::timeline`]).
//!
//! Top bar: play / stop, back to the start, the playhead's time, loop,
//! time source and offset, snapping, + Track. Below: the ruler (click =
//! playhead, drag = loop region), the Cues lane (parameter-cue marks) and
//! one row per track. Clips: drag to move (onto another track too), drag an
//! edge to trim, a top corner to set a fade, Alt-click splits; right-click
//! for more. Wheel scrolls in time, Ctrl + wheel zooms around the pointer;
//! the scroll bars and a middle-button drag move the view.
//! Files dropped from the system and clips dragged from the grid land on
//! the track under the pointer. Edits change the composition directly; the
//! undo history takes a step when the interaction ends.

use eframe::egui::{self, Color32, Pos2, Rect, RichText, Sense, Stroke, Vec2, pos2, vec2};
use lavmfx_core::timeline::{self, MIN_CLIP_SECS, TimeSource, TlClip, TlSource};

use super::{LavmfxApp, theme, widgets};

const HEADER_W: f32 = 132.0;
const RULER_H: f32 = 20.0;
/// How far left of 0 s the ruler still takes a press.
const RULER_LEAD_PX: f32 = 12.0;
const CUES_H: f32 = 20.0;
const TRACK_H: f32 = 44.0;
const LANE_H: f32 = 36.0;
/// The row under the tracks where a drop makes a new track.
const NEW_TRACK_H: f32 = 22.0;
/// Pointer distance (px) at which an edge or fade handle is grabbed.
const EDGE_PX: f32 = 6.0;
/// Pointer distance (px) at which snapping pulls.
const SNAP_PX: f32 = 8.0;
/// Thickness of the scroll bars.
const SCROLLBAR_W: f32 = 10.0;
const MIN_PX_PER_SEC: f32 = 2.0;
const MAX_PX_PER_SEC: f32 = 800.0;

/// Beat grid snapping.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Snap {
    Off,
    Bars,
    #[default]
    Beats,
    Half,
    Quarter,
}

impl Snap {
    pub(super) const ALL: [(Snap, &str); 5] = [
        (Snap::Off, "Off"),
        (Snap::Bars, "Bars"),
        (Snap::Beats, "Beats"),
        (Snap::Half, "1/2 beat"),
        (Snap::Quarter, "1/4 beat"),
    ];

    /// Beats per grid step (`None` = off).
    fn division(self) -> Option<f64> {
        match self {
            Snap::Off => None,
            Snap::Bars => Some(4.0),
            Snap::Beats => Some(1.0),
            Snap::Half => Some(0.5),
            Snap::Quarter => Some(0.25),
        }
    }

    fn name(self) -> &'static str {
        Snap::ALL.iter().find(|(s, _)| *s == self).map_or("", |(_, n)| n)
    }
}

/// What a drag in the panel does.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Drag {
    /// Move a clip; `grab` = show seconds from its start to the pointer.
    Move {
        id: u64,
        grab: f64,
    },
    TrimStart(u64),
    TrimEnd(u64),
    FadeIn(u64),
    FadeOut(u64),
    Mark(u64),
    /// Loop region from `anchor` to the pointer.
    Region {
        anchor: f64,
    },
    /// A key of an animation lane (lane id, key index; `rect` = the lane's
    /// area, for the value of range keys).
    Key {
        lane: u64,
        key: usize,
        rect: Rect,
    },
}

/// Panel state (not saved).
pub struct TimelineView {
    /// Zoom.
    pub px_per_sec: f32,
    /// Show time at the left edge of the track area.
    pub scroll: f64,
    /// Pixels the tracks and lanes are scrolled up.
    scroll_y: f32,
    pub snap: Snap,
    drag: Option<Drag>,
    pub selected: Option<u64>,
    /// Track rows on screen (for drops from the grid and the system); the
    /// last one may be the new-track row, with index = number of tracks.
    rows: Vec<(Rect, usize)>,
    /// Frame the rows were laid out in: older rows mean the panel is hidden.
    rows_frame: u64,
    /// Left edge and width of the track area last frame.
    x0: f32,
    width: f32,
    /// "+ Lane" open.
    lane_pick: Option<LanePick>,
}

/// "+ Lane" picker state.
struct LanePick {
    text: String,
    /// Every parameter address, sorted.
    all: Vec<String>,
    /// Narrow the list to the selected clip's parameters.
    narrow: bool,
}

impl Default for TimelineView {
    fn default() -> Self {
        Self {
            px_per_sec: 40.0,
            scroll: 0.0,
            scroll_y: 0.0,
            snap: Snap::default(),
            drag: None,
            selected: None,
            rows: Vec::new(),
            rows_frame: 0,
            x0: 0.0,
            width: 600.0,
            lane_pick: None,
        }
    }
}

impl TimelineView {
    fn x_of(&self, t: f64) -> f32 {
        self.x0 + ((t - self.scroll) * f64::from(self.px_per_sec)) as f32
    }

    fn t_of(&self, x: f32) -> f64 {
        self.scroll + f64::from(x - self.x0) / f64::from(self.px_per_sec)
    }

    /// Zoom by `factor` keeping the time under `x` in place.
    fn zoom_at(&mut self, x: f32, factor: f32) {
        let t = self.t_of(x);
        self.px_per_sec = (self.px_per_sec * factor).clamp(MIN_PX_PER_SEC, MAX_PX_PER_SEC);
        self.scroll = (t - f64::from(x - self.x0) / f64::from(self.px_per_sec)).max(0.0);
    }

    /// Zoom, scroll and snap, to save with the composition.
    pub fn saved(&self) -> lavmfx_core::viewstate::TimelineView {
        lavmfx_core::viewstate::TimelineView {
            px_per_sec: self.px_per_sec,
            scroll: self.scroll,
            snap: format!("{:?}", self.snap),
        }
    }

    /// Take the zoom, scroll and snap saved with a composition.
    pub fn restore(&mut self, v: &lavmfx_core::viewstate::TimelineView) {
        if v.px_per_sec.is_finite() {
            self.px_per_sec = v.px_per_sec.clamp(MIN_PX_PER_SEC, MAX_PX_PER_SEC);
        }
        if v.scroll.is_finite() {
            self.scroll = v.scroll.max(0.0);
        }
        if let Some((s, _)) = Snap::ALL.iter().find(|(s, _)| format!("{s:?}") == v.snap) {
            self.snap = *s;
        }
    }

    /// (track, show time) under a screen point, from the latest layout
    /// (this frame's or last frame's; none while the panel is hidden). The
    /// track index may be one past the last track: the new-track row.
    pub fn drop_at(&self, p: Pos2, frame: u64) -> Option<(usize, f64)> {
        if self.rows_frame + 1 < frame {
            return None;
        }
        let &(_, track) = self.rows.iter().find(|(r, _)| r.contains(p))?;
        Some((track, self.t_of(p.x).max(0.0)))
    }
}

/// "m:ss.cc" (and hours when needed).
pub fn fmt_time(t: f64) -> String {
    let t = t.max(0.0);
    let cs = (t * 100.0).round() as u64;
    let (h, m, s, c) = (cs / 360_000, cs / 6000 % 60, cs / 100 % 60, cs % 100);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}.{c:02}")
    } else {
        format!("{m}:{s:02}.{c:02}")
    }
}

/// Seconds between ruler labels for a zoom: the smallest "nice" step with
/// labels at least `min_px` apart.
fn ruler_step(px_per_sec: f32, min_px: f32) -> f64 {
    const STEPS: [f64; 12] = [0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 300.0, 600.0];
    STEPS
        .iter()
        .copied()
        .find(|s| *s as f32 * px_per_sec >= min_px)
        .unwrap_or(1800.0)
}

/// Pick `t` up to the nearest snap point within `tol` seconds.
fn snapped(t: f64, points: &[f64], grid: Option<(f64, f64)>, tol: f64) -> f64 {
    let on_point = timeline::snap_to_points(t, points, tol);
    if on_point != t {
        return on_point;
    }
    match grid {
        Some((bpm, div)) => timeline::snap(t, bpm, div, tol),
        None => t,
    }
}

impl LavmfxApp {
    /// Display name of a timeline clip, and whether it's sound only.
    fn tl_clip_label(&self, c: &TlClip) -> (String, bool) {
        let stem = |p: &str| {
            std::path::Path::new(p)
                .file_stem()
                .map_or_else(|| p.to_owned(), |s| s.to_string_lossy().into_owned())
        };
        let audio = match &c.source {
            TlSource::File(p) => lavmfx_media::is_audio_file(std::path::Path::new(p)),
            _ => false,
        };
        let name = if !c.name.is_empty() {
            c.name.clone()
        } else {
            match &c.source {
                TlSource::File(p) => stem(p),
                TlSource::Generator(n) => n.clone(),
                TlSource::Grid(id) => match timeline::find_grid_clip(&self.comp, *id) {
                    Some(g) => {
                        let place = if self.comp.find_bin_clip(*id).is_some() {
                            "bin"
                        } else {
                            "grid"
                        };
                        match g.name.value.as_str() {
                            "" => format!("{place} clip"),
                            name => format!("{place}: {name}"),
                        }
                    }
                    None => "clip (gone)".into(),
                },
            }
        };
        (name, audio)
    }

    /// Cue points (file seconds) for a timeline clip: its grid clip's, or for
    /// a file those of a grid clip playing the same file.
    fn tl_cue_points(&self, c: &TlClip) -> Vec<f64> {
        let grid = match &c.source {
            TlSource::Grid(id) => timeline::find_grid_clip(&self.comp, *id),
            TlSource::File(p) => self
                .comp
                .layers
                .iter()
                .flat_map(|l| l.clips.iter())
                .find(|g| g.video_path() == Some(p.as_str()) && !g.cues.is_empty()),
            TlSource::Generator(_) => None,
        };
        grid.map(|g| g.cues.iter().map(|q| q.time).collect())
            .unwrap_or_default()
    }

    /// Add a media file to track `track` at show time `at` (length from the
    /// file: 5 s for images, 10 s when it can't be read).
    pub(super) fn timeline_add_file(&mut self, track: usize, at: f64, path: &std::path::Path) -> bool {
        if !lavmfx_media::is_media_file(path) {
            return false;
        }
        let length = match lavmfx_media::probe(path) {
            Ok(i) if i.is_still => 5.0,
            Ok(i) if i.duration.as_secs_f64() > 0.0 => i.duration.as_secs_f64(),
            _ => 10.0,
        };
        let Some(track) = self.timeline_track_for_drop(track) else {
            return false;
        };
        let clip = TlClip {
            source: TlSource::File(path.to_string_lossy().into_owned()),
            start: at,
            length,
            ..TlClip::default()
        };
        let added = self.comp.timeline.add_clip(track, clip);
        if let Some((_, id)) = added {
            self.tl_view.selected = Some(id);
        }
        added.is_some()
    }

    /// Put grid clips (layer, column) of the active deck on track `track`,
    /// one after another from `at` (empty slots are skipped).
    pub(super) fn timeline_add_grid_clips(&mut self, mut track: usize, mut at: f64, slots: &[(usize, usize)]) {
        let mut added = 0;
        for &slot in slots {
            if let Some((ti, end)) = self.timeline_add_grid(track, at, slot) {
                (track, at) = (ti, end);
                added += 1;
            }
        }
        self.status = match added {
            0 => "Empty slots can't go on the timeline".into(),
            1 => "Grid clip added to the timeline".into(),
            n => format!("{n} grid clips added to the timeline"),
        };
    }

    /// Put grid clip (layer, column) of the active deck on track `track` at
    /// `at`; the track it went on and the clip's end.
    fn timeline_add_grid(&mut self, track: usize, at: f64, (li, ci): (usize, usize)) -> Option<(usize, f64)> {
        let id = self.comp.layers.get(li).and_then(|l| l.clips.get(ci))?.id;
        self.timeline_add_clip_by_id(track, at, id)
    }

    /// Put Media Bin clips `ids` on track `track`, one after another from
    /// `at` (as grid clips go; the new-track row makes one track for all).
    pub(super) fn timeline_add_bin_clips(&mut self, mut track: usize, mut at: f64, ids: &[lavmfx_core::Id]) {
        let mut added = 0;
        for &id in ids {
            if let Some((ti, end)) = self.timeline_add_clip_by_id(track, at, id) {
                (track, at) = (ti, end);
                added += 1;
            }
        }
        self.status = match added {
            0 => "Empty slots can't go on the timeline".into(),
            1 => "Media Bin clip added to the timeline".into(),
            n => format!("{n} Media Bin clips added to the timeline"),
        };
    }

    /// Put the grid or bin clip `id` on track `track` at `at`; the track it
    /// went on and the clip's end.
    fn timeline_add_clip_by_id(&mut self, track: usize, at: f64, id: lavmfx_core::Id) -> Option<(usize, f64)> {
        let g = timeline::find_grid_clip(&self.comp, id)?;
        if g.video_path().is_none() && g.source().is_none() {
            return None;
        }
        let secs = g.file_seconds();
        let length = if g.source().is_some() || secs <= 0.0 {
            10.0
        } else {
            secs
        };
        let track = self.timeline_track_for_drop(track)?;
        let clip = TlClip {
            source: TlSource::Grid(id),
            start: at,
            length,
            ..TlClip::default()
        };
        let end = at + length;
        let (_, id) = self.comp.timeline.add_clip(track, clip)?;
        self.tl_view.selected = Some(id);
        Some((track, end))
    }

    /// A new track, playing on the first layer no other track uses (none
    /// when every layer has one); its index.
    fn timeline_new_track(&mut self) -> usize {
        let used: Vec<_> = self.comp.timeline.tracks.iter().filter_map(|t| t.layer).collect();
        let layer = self.comp.layers.iter().map(|l| l.id).find(|id| !used.contains(id));
        self.comp.timeline.add_track(layer)
    }

    /// The track a drop lands on: `track`, or a new one for the new-track row.
    fn timeline_track_for_drop(&mut self, track: usize) -> Option<usize> {
        let n = self.comp.timeline.tracks.len();
        match track.cmp(&n) {
            std::cmp::Ordering::Less => Some(track),
            std::cmp::Ordering::Equal => Some(self.timeline_new_track()),
            std::cmp::Ordering::Greater => None,
        }
    }

    /// Open the "+ Lane" picker.
    pub(super) fn timeline_open_lane_pick(&mut self) {
        let mut all: Vec<String> = lavmfx_core::control::param_addresses(&self.comp)
            .into_values()
            .collect();
        all.sort();
        self.tl_view.lane_pick = Some(LanePick {
            text: String::new(),
            all,
            narrow: true,
        });
    }

    pub(super) fn timeline_panel(&mut self, ui: &mut egui::Ui) {
        self.timeline_bar(ui);
        self.timeline_lane_picker(ui);
        ui.add_space(2.0);
        self.timeline_body(ui);
    }

    fn timeline_bar(&mut self, ui: &mut egui::Ui) {
        use super::shortcuts::LearnTarget;
        ui.horizontal_wrapped(|ui| {
            let size = vec2(22.0, 20.0);
            let playing = self.tl_run.playing();
            let play = widgets::icon_button(
                ui,
                if playing {
                    widgets::Icon::Pause
                } else {
                    widgets::Icon::Forward
                },
                playing,
                size,
                true,
            )
            .on_hover_text(if playing {
                "Stop the timeline"
            } else {
                "Play the timeline"
            });
            super::signals_ui::button_target(ui, &play, LearnTarget::Address("/composition/timeline/toggle".into()));
            if play.clicked() {
                self.timeline_cmd(lavmfx_core::control::TimelineCmd::Toggle);
            }
            let back = widgets::icon_button(ui, widgets::Icon::PrevClip, false, size, true)
                .on_hover_text("Back to the start (of the loop region while looping)");
            super::signals_ui::button_target(ui, &back, LearnTarget::Address("/composition/timeline/restart".into()));
            if back.clicked() {
                self.timeline_cmd(lavmfx_core::control::TimelineCmd::Restart);
            }
            ui.label(RichText::new(fmt_time(self.tl_run.transport.time)).monospace().strong())
                .on_hover_text("Playhead (show time)");
            let mut looping = self.comp.timeline.looping;
            let r = widgets::toggle_box(
                ui,
                &mut looping,
                "LOOP",
                "Loop the region set on the ruler (drag on the ruler to set it)",
                vec2(44.0, 20.0),
            );
            super::signals_ui::button_target(ui, &r, LearnTarget::Address("/composition/timeline/loop".into()));
            if r.clicked() {
                self.comp.timeline.looping = looping;
            }
            ui.separator();
            let tl = &mut self.comp.timeline;
            let r = egui::ComboBox::from_id_salt("tl-source")
                .width(96.0)
                .selected_text(tl.source.name())
                .show_ui(ui, |ui| {
                    for (s, name) in TimeSource::ALL {
                        ui.selectable_value(&mut tl.source, s, name);
                    }
                })
                .response
                .on_hover_text(
                    "Where show time comes from: the timeline's own clock, SMPTE 1 timecode, or the \
                     tempo clock's beats (follows Ableton Link)",
                );
            let a = "/composition/timeline/source".to_owned();
            super::signals_ui::button_target(ui, &r, LearnTarget::Address(a));
            if tl.source != TimeSource::Internal {
                ui.add(
                    egui::DragValue::new(&mut tl.offset)
                        .speed(0.1)
                        .range(-86_400.0..=86_400.0)
                        .prefix("offset ")
                        .suffix(" s"),
                )
                .on_hover_text("Show time = timecode (or beat seconds) − offset");
            }
            ui.separator();
            let v = &mut self.tl_view;
            let r = egui::ComboBox::from_id_salt("tl-snap")
                .width(76.0)
                .selected_text(format!("Snap: {}", v.snap.name()))
                .show_ui(ui, |ui| {
                    for (s, name) in Snap::ALL {
                        ui.selectable_value(&mut v.snap, s, name);
                    }
                })
                .response
                .on_hover_text(
                    "Snap to the beat grid at the current tempo. Clip edges, marks, the playhead and \
                     the file's cue points always snap.",
                );
            let a = "/lavmfx/timeline/snap".to_owned();
            super::signals_ui::button_target(ui, &r, LearnTarget::Address(a));
            if ui
                .button("Fit")
                .on_hover_text("Zoom to show the whole timeline")
                .clicked()
            {
                let end = self.comp.timeline.end().max(10.0);
                let w = self.tl_view.width.max(100.0);
                self.tl_view.px_per_sec = (w / end as f32 * 0.95).clamp(MIN_PX_PER_SEC, MAX_PX_PER_SEC);
                self.tl_view.scroll = 0.0;
            }
            let mut proxy = self.proxies.on;
            if widgets::toggle_box(
                ui,
                &mut proxy,
                "PROXY",
                "Timeline clips play their low-res proxies (Make proxies) while you edit. The grid, the \
                 sound and Render… always use the originals. Off when the app starts.",
                vec2(52.0, 20.0),
            )
            .clicked()
            {
                self.proxies.on = proxy;
                // Clips on screen open again, from their proxy or original.
                if self.tl_run.playing() {
                    self.timeline_seek(self.tl_run.transport.time);
                }
            }
            if let Some(p) = self.proxies.progress_label() {
                ui.label(RichText::new(format!("Proxies {p}")).small())
                    .on_hover_text("Making proxies in the background");
                if ui.small_button("×").on_hover_text("Stop making proxies").clicked() {
                    self.proxies.cancel();
                }
            } else if ui
                .button("Make proxies")
                .on_hover_text(
                    "Make low-res copies (540 lines, Motion JPEG) of the timeline's heavy video files, in \
                     the background, for smooth editing with PROXY on",
                )
                .clicked()
            {
                self.make_timeline_proxies();
            }
            if ui
                .button("Render…")
                .on_hover_text(
                    "Render the show to a movie file, frame by frame (the loop region while looping). \
                     Format, frame rate and sound: Preferences › Recording.",
                )
                .clicked()
            {
                self.start_show_render();
            }
            if ui
                .button("+ Lane")
                .on_hover_text(
                    "A parameter animation lane: keyframes for one parameter. With a clip selected on the \
                 timeline, the list shows that clip's parameters.",
                )
                .clicked()
            {
                self.timeline_open_lane_pick();
            }
            if ui
                .button("+ Track")
                .on_hover_text("A new track, playing on the first layer no other track uses")
                .clicked()
            {
                self.timeline_new_track();
            }
        });
    }

    fn timeline_body(&mut self, ui: &mut egui::Ui) {
        let pal = theme::pal(ui);
        let ntracks = self.comp.timeline.tracks.len();
        let nlanes = self.comp.timeline.lanes.len();
        let want_h = RULER_H + CUES_H + TRACK_H * ntracks as f32 + NEW_TRACK_H + LANE_H * nlanes as f32 + TRACK_H;
        let avail = ui.available_size();
        let (full, _) = ui.allocate_exact_size(vec2(avail.x, avail.y.max(want_h.min(240.0))), Sense::hover());
        ui.painter_at(full).rect_filled(full, 0.0, pal.ground);
        // The scroll bars take the right and bottom edges.
        let outer = Rect::from_min_max(full.min, full.max - vec2(SCROLLBAR_W, SCROLLBAR_W));
        let painter = ui.painter_at(outer);
        let content = Rect::from_min_max(pos2(outer.min.x + HEADER_W, outer.min.y), outer.max);
        self.tl_view.x0 = content.min.x;
        self.tl_view.width = content.width();
        let tracks_top = outer.min.y + RULER_H + CUES_H;
        let tracks_area = Rect::from_min_max(pos2(outer.min.x, tracks_top), outer.max);
        let total_h = TRACK_H * ntracks as f32 + NEW_TRACK_H + LANE_H * nlanes as f32;

        // Middle-button drag moves the view in time and down the rows.
        let pan = widgets::middle_pan(ui, "timeline", outer);
        if pan != Vec2::ZERO {
            self.tl_view.scroll =
                (self.tl_view.scroll - f64::from(pan.x) / f64::from(self.tl_view.px_per_sec)).max(0.0);
            self.tl_view.scroll_y -= pan.y;
        }
        self.tl_view.scroll_y = self
            .tl_view
            .scroll_y
            .clamp(0.0, (total_h - tracks_area.height()).max(0.0));

        // Wheel: scroll in time; Ctrl + wheel zooms around the pointer.
        if ui.rect_contains_pointer(content) {
            let (wheel, zoom, pointer) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta(), i.pointer.hover_pos()));
            if zoom != 1.0
                && let Some(p) = pointer
            {
                self.tl_view.zoom_at(p.x, zoom);
            } else if wheel != Vec2::ZERO {
                let d = if wheel.x.abs() > wheel.y.abs() {
                    wheel.x
                } else {
                    wheel.y
                };
                self.tl_view.scroll =
                    (self.tl_view.scroll - f64::from(d) / f64::from(self.tl_view.px_per_sec)).max(0.0);
            }
        }

        let ruler = Rect::from_min_size(content.min, vec2(content.width(), RULER_H));
        let cues = Rect::from_min_size(pos2(content.min.x, ruler.max.y), vec2(content.width(), CUES_H));

        // Snap helpers.
        let bpm = self.clock.bpm;
        let grid = self.tl_view.snap.division().map(|d| (bpm, d));
        let tol = f64::from(SNAP_PX / self.tl_view.px_per_sec);
        let playhead = self.tl_run.transport.time;

        self.timeline_ruler(ui, &painter, ruler, grid, tol);
        self.timeline_cues_lane(ui, &painter, cues, outer, grid, tol);

        // Track rows (scrolled; drawn and hit-tested inside the track area only).
        let tpaint = ui.painter_at(tracks_area);
        let saved_clip = ui.clip_rect();
        ui.set_clip_rect(saved_clip.intersect(tracks_area));
        let rows_top = tracks_top - self.tl_view.scroll_y;
        let mut rows = Vec::new();
        let mut remove_track = None;
        for ti in 0..ntracks {
            let y = rows_top + TRACK_H * ti as f32;
            if y > outer.max.y {
                break;
            }
            if y + TRACK_H <= tracks_top {
                continue;
            }
            let row = Rect::from_min_max(
                pos2(content.min.x, y),
                pos2(content.max.x, (y + TRACK_H).min(outer.max.y)),
            );
            let head = Rect::from_min_max(pos2(outer.min.x, y), pos2(content.min.x, row.max.y));
            rows.push((row, ti));
            tpaint.rect_filled(row.shrink2(vec2(0.0, 1.0)), 0.0, pal.panel);
            if self.timeline_track_header(ui, head, ti) {
                remove_track = Some(ti);
            }
        }
        // The new-track row: a drop there makes a track.
        let after = rows_top + TRACK_H * ntracks as f32;
        let clip_dragged =
            self.clip_drag.is_some() || egui::DragAndDrop::has_payload_of_type::<super::bin_ui::BinClipDrag>(ui.ctx());
        let dragging = clip_dragged || ui.input(|i| !i.raw.hovered_files.is_empty());
        if after < outer.max.y {
            let new_row = Rect::from_min_max(
                pos2(content.min.x, after),
                pos2(content.max.x, (after + NEW_TRACK_H).min(outer.max.y)),
            );
            let mut drop_rows = rows.clone();
            drop_rows.push((new_row, ntracks));
            self.tl_view.rows = drop_rows;
            let hint = if dragging {
                "Drop here for a new track"
            } else if ntracks == 0 {
                "+ Track adds a track; drop files, grid clips or Media Bin clips on it, or here"
            } else {
                ""
            };
            if dragging {
                tpaint.rect_stroke(
                    new_row.shrink(1.0),
                    theme::RADIUS as f32,
                    Stroke::new(1.0, pal.drop.gamma_multiply(0.6)),
                    egui::StrokeKind::Inside,
                );
            }
            if !hint.is_empty() {
                tpaint.text(
                    pos2(content.min.x + 8.0, new_row.center().y),
                    egui::Align2::LEFT_CENTER,
                    hint,
                    egui::FontId::proportional(12.0),
                    pal.text_weak,
                );
            }
        } else {
            self.tl_view.rows = rows.clone();
        }
        self.tl_view.rows_frame = ui.ctx().cumulative_frame_nr();

        // Animation lanes, below the tracks.
        let remove_lane = self.timeline_lanes(ui, &tpaint, outer, content, after + NEW_TRACK_H, grid, tol);

        // Clips.
        let mut action: Option<ClipAction> = None;
        for &(row, ti) in &rows {
            for ci in 0..self.comp.timeline.tracks[ti].clips.len() {
                let c = self.comp.timeline.tracks[ti].clips[ci].clone();
                let (x1, x2) = (self.tl_view.x_of(c.start), self.tl_view.x_of(c.end()));
                if x2 < content.min.x || x1 > content.max.x {
                    continue;
                }
                let r = Rect::from_min_max(
                    pos2(x1.max(content.min.x - 2.0), row.min.y + 3.0),
                    pos2(x2, row.max.y - 3.0),
                );
                if let Some(a) = self.timeline_clip(ui, &tpaint, r, &c, ti) {
                    action = Some(a);
                }
            }
        }
        if let Some(a) = action {
            self.timeline_clip_action(a);
        }

        // Dragging.
        self.timeline_drag(ui, grid, tol);

        // Grid or bin clip being dragged over a track: where it would land.
        if clip_dragged
            && let Some(p) = ui.input(|i| i.pointer.latest_pos())
            && let Some((ti, t)) = self.tl_view.drop_at(p, ui.ctx().cumulative_frame_nr())
        {
            let x = self.tl_view.x_of(t);
            if let Some(&(row, _)) = self.tl_view.rows.iter().find(|(_, i)| *i == ti) {
                tpaint.rect_filled(row, 0.0, pal.drop.gamma_multiply(0.12));
                tpaint.line_segment([pos2(x, row.min.y), pos2(x, row.max.y)], Stroke::new(2.0, pal.drop));
            }
        }
        ui.set_clip_rect(saved_clip);
        self.timeline_scrollbars(ui, full, outer, tracks_area, total_h);

        // Playhead and loop region on top.
        let tl = &self.comp.timeline;
        if let Some(r) = tl.region {
            let (a, b) = (self.tl_view.x_of(r.start), self.tl_view.x_of(r.end));
            let col = if tl.looping { pal.accent } else { pal.text_weak };
            for x in [a, b] {
                if x >= content.min.x && x <= content.max.x {
                    painter.line_segment(
                        [pos2(x, ruler.min.y), pos2(x, outer.max.y)],
                        Stroke::new(1.0, col.gamma_multiply(0.5)),
                    );
                }
            }
        }
        let px = self.tl_view.x_of(playhead);
        if px >= content.min.x && px <= content.max.x {
            painter.line_segment(
                [pos2(px, ruler.min.y), pos2(px, outer.max.y)],
                Stroke::new(1.5, pal.accent),
            );
        }
        // Keep the playhead in view while playing.
        if self.tl_run.playing() && self.tl_view.drag.is_none() && px > content.max.x - 20.0 {
            self.tl_view.scroll = playhead - f64::from(content.width() * 0.1 / self.tl_view.px_per_sec);
        }
        if self.tl_run.playing() {
            ui.ctx().request_repaint();
        }

        if let Some(li) = remove_lane
            && li < self.comp.timeline.lanes.len()
        {
            self.comp.timeline.lanes.remove(li);
        }
        // Deleted at the end, so this frame's rows still match the tracks.
        if let Some(ti) = remove_track
            && ti < self.comp.timeline.tracks.len()
        {
            self.comp.timeline.tracks.remove(ti);
        }
        // Delete the selected clip with Delete / Backspace while the pointer is over the panel.
        if ui.rect_contains_pointer(outer)
            && !ui.ctx().egui_wants_keyboard_input()
            && ui.input(|i| i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace))
            && let Some(id) = self.tl_view.selected.take()
        {
            self.comp.timeline.remove_clip(id);
        }
    }

    /// The horizontal (time) and vertical (rows) scroll bars.
    fn timeline_scrollbars(&mut self, ui: &mut egui::Ui, full: Rect, outer: Rect, tracks_area: Rect, total_h: f32) {
        let v = &self.tl_view;
        let span = f64::from(v.width / v.px_per_sec);
        let end = self
            .comp
            .timeline
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .map(TlClip::end)
            .fold(self.tl_run.transport.time, f64::max);
        let total_t = (end + span * 0.25).max(v.scroll + span);
        let h_rect = Rect::from_min_max(pos2(outer.min.x + HEADER_W, outer.max.y), pos2(outer.max.x, full.max.y));
        if let Some(off) = scrollbar(ui, "tl-hbar", h_rect, true, self.tl_view.scroll, span, total_t) {
            self.tl_view.scroll = off.max(0.0);
        }
        let v_rect = Rect::from_min_max(pos2(outer.max.x, tracks_area.min.y), pos2(full.max.x, outer.max.y));
        let off = f64::from(self.tl_view.scroll_y);
        if let Some(off) = scrollbar(
            ui,
            "tl-vbar",
            v_rect,
            false,
            off,
            f64::from(tracks_area.height()),
            f64::from(total_h.max(tracks_area.height())),
        ) {
            self.tl_view.scroll_y = off as f32;
        }
    }

    fn timeline_ruler(
        &mut self,
        ui: &mut egui::Ui,
        painter: &egui::Painter,
        ruler: Rect,
        grid: Option<(f64, f64)>,
        tol: f64,
    ) {
        let pal = theme::pal(ui);
        painter.rect_filled(ruler, 0.0, pal.band);
        // Loop region band.
        if let Some(r) = self.comp.timeline.region {
            let band = Rect::from_min_max(
                pos2(self.tl_view.x_of(r.start).max(ruler.min.x), ruler.max.y - 5.0),
                pos2(self.tl_view.x_of(r.end).min(ruler.max.x), ruler.max.y),
            );
            if band.width() > 0.0 {
                let col = if self.comp.timeline.looping {
                    pal.accent
                } else {
                    pal.text_weak
                };
                painter.rect_filled(band, 0.0, col);
            }
        }
        // Beats (faint) when there's room, labelled seconds.
        let bpm = self.clock.bpm;
        if bpm > 0.0 {
            let beat = 60.0 / bpm;
            if beat as f32 * self.tl_view.px_per_sec >= 6.0 {
                let first = (self.tl_view.scroll / beat).floor() as i64;
                let last = (self.tl_view.t_of(ruler.max.x) / beat).ceil() as i64;
                for b in first.max(0)..=last {
                    let x = self.tl_view.x_of(b as f64 * beat);
                    let h = if b % 4 == 0 { 6.0 } else { 3.0 };
                    painter.line_segment(
                        [pos2(x, ruler.max.y - h), pos2(x, ruler.max.y)],
                        Stroke::new(1.0, pal.text_weak.gamma_multiply(0.5)),
                    );
                }
            }
        }
        let step = ruler_step(self.tl_view.px_per_sec, 64.0);
        let first = (self.tl_view.scroll / step).floor() as i64;
        let last = (self.tl_view.t_of(ruler.max.x) / step).ceil() as i64;
        for k in first.max(0)..=last {
            let t = k as f64 * step;
            let x = self.tl_view.x_of(t);
            painter.line_segment(
                [pos2(x, ruler.min.y + 2.0), pos2(x, ruler.max.y)],
                Stroke::new(1.0, pal.text_weak),
            );
            let label = if step < 1.0 {
                format!("{t:.2}")
            } else {
                fmt_time(t).trim_end_matches(".00").to_owned()
            };
            painter.text(
                pos2(x + 3.0, ruler.min.y + 2.0),
                egui::Align2::LEFT_TOP,
                label,
                egui::FontId::proportional(11.0),
                pal.text_weak,
            );
        }
        // The hit area reaches a little left of 0 s, so a press right at the
        // start still lands on the ruler (times left of 0 count as 0).
        let hit = Rect::from_min_max(pos2(ruler.min.x - RULER_LEAD_PX, ruler.min.y), ruler.max);
        let r = ui
            .interact(hit, ui.scope_id().with("tl-ruler"), Sense::click_and_drag())
            .on_hover_text("Click: move the playhead · drag: set the loop region");
        let points = [0.0, self.tl_run.transport.time];
        if r.clicked()
            && let Some(p) = r.interact_pointer_pos()
        {
            let t = snapped(self.tl_view.t_of(p.x).max(0.0), &points, grid, tol);
            self.timeline_seek(t);
        }
        // Anchor the region where the button went down: by the time egui
        // reports the drag the pointer has already moved a few pixels.
        if r.drag_started()
            && let Some(p) = ui.input(|i| i.pointer.press_origin()).or(r.interact_pointer_pos())
        {
            let anchor = snapped(self.tl_view.t_of(p.x).max(0.0), &points, grid, tol);
            self.tl_view.drag = Some(Drag::Region { anchor });
        }
    }

    /// Move the playhead (what plays there starts at the next tick).
    pub(super) fn timeline_seek(&mut self, t: f64) {
        self.tl_run.transport.seek(t);
    }

    fn timeline_cues_lane(
        &mut self,
        ui: &mut egui::Ui,
        painter: &egui::Painter,
        lane: Rect,
        outer: Rect,
        grid: Option<(f64, f64)>,
        tol: f64,
    ) {
        let pal = theme::pal(ui);
        painter.rect_filled(lane, 0.0, pal.panel);
        let head = Rect::from_min_max(pos2(outer.min.x, lane.min.y), pos2(lane.min.x, lane.max.y));
        painter.text(
            pos2(head.min.x + 6.0, head.center().y),
            egui::Align2::LEFT_CENTER,
            "Cues",
            egui::FontId::proportional(12.0),
            pal.text_weak,
        );
        ui.interact(head, ui.scope_id().with("tl-cues-head"), Sense::hover())
            .on_hover_text(
                "Parameter cue marks: each recalls its cue (with the cue's fade) when the playhead passes it",
            );
        // Empty lane: right-click adds a mark.
        let bg = ui.interact(lane, ui.scope_id().with("tl-cues"), Sense::click());
        let at = bg
            .interact_pointer_pos()
            .or(ui.input(|i| i.pointer.hover_pos()))
            .map(|p| self.tl_view.t_of(p.x).max(0.0));
        let cue_names: Vec<(u64, String)> = self.comp.cuelist.cues.iter().map(|c| (c.id, c.name.clone())).collect();
        bg.context_menu(|ui| {
            if cue_names.is_empty() {
                ui.label("No parameter cues yet (Parameter Cues panel › + Cue)");
                return;
            }
            ui.label(RichText::new("Add mark").weak());
            for (id, name) in &cue_names {
                if ui.button(name).clicked() {
                    let t = snapped(at.unwrap_or(0.0), &[self.tl_run.transport.time], grid, tol);
                    self.comp.timeline.add_mark(t, *id);
                    ui.close();
                }
            }
        });
        // Marks.
        let marks = self.comp.timeline.marks.clone();
        for m in marks {
            let x = self.tl_view.x_of(m.time);
            if x < lane.min.x - 4.0 || x > lane.max.x + 80.0 {
                continue;
            }
            let c = pos2(x, lane.center().y);
            let name = self
                .comp
                .cuelist
                .index_of(m.cue)
                .map(|i| self.comp.cuelist.cues[i].name.clone());
            let col = if name.is_some() { pal.accent } else { pal.danger };
            let d = 5.0;
            painter.add(egui::Shape::convex_polygon(
                vec![
                    pos2(c.x, c.y - d),
                    pos2(c.x + d, c.y),
                    pos2(c.x, c.y + d),
                    pos2(c.x - d, c.y),
                ],
                col,
                Stroke::NONE,
            ));
            let label = name.clone().unwrap_or_else(|| "cue deleted".into());
            let room = 120.0_f32.min(lane.max.x - (x + 8.0));
            if room > 16.0 {
                let galley = fit_text(painter, &label, room, pal.text);
                painter.galley(pos2(x + 8.0, lane.center().y - galley.size().y / 2.0), galley, pal.text);
            }
            let hit = Rect::from_center_size(c, vec2(12.0, CUES_H));
            let r = ui
                .interact(hit, ui.scope_id().with(("tl-mark", m.id)), Sense::click_and_drag())
                .on_hover_text(format!(
                    "{label} at {} · drag to move · right-click to change",
                    fmt_time(m.time)
                ));
            if r.drag_started() {
                self.tl_view.drag = Some(Drag::Mark(m.id));
            }
            r.context_menu(|ui| {
                ui.label(RichText::new("Recall cue").weak());
                for (id, n) in &cue_names {
                    if ui.selectable_label(*id == m.cue, n).clicked() {
                        if let Some(mk) = self.comp.timeline.marks.iter_mut().find(|x| x.id == m.id) {
                            mk.cue = *id;
                        }
                        ui.close();
                    }
                }
                ui.separator();
                if ui.button("Delete mark").clicked() {
                    self.comp.timeline.remove_mark(m.id);
                    ui.close();
                }
            });
        }
    }

    /// Track `ti`'s header; true when its × was pressed.
    fn timeline_track_header(&mut self, ui: &mut egui::Ui, head: Rect, ti: usize) -> bool {
        let pal = theme::pal(ui);
        ui.painter().rect_filled(head.shrink2(vec2(0.0, 1.0)), 0.0, pal.band);
        // No layer, then each layer: the list a mapped control sweeps too.
        let layers = self.track_layer_options();
        let mut remove = false;
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(head.shrink(3.0))
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        // Two rows have to fit the header.
        let gap = 2.0;
        child.spacing_mut().item_spacing.y = gap;
        child.spacing_mut().interact_size.y = (TRACK_H - 6.0 - gap) / 2.0;
        let tr = &mut self.comp.timeline.tracks[ti];
        child.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut tr.name)
                    .desired_width(HEADER_W - 50.0)
                    .font(egui::TextStyle::Small),
            )
            .on_hover_text("Track name");
            if ui
                .add(egui::Button::new(RichText::new("×").small()).frame(false))
                .on_hover_text("Delete this track and its clips")
                .clicked()
            {
                remove = true;
            }
        });
        child.horizontal(|ui| {
            let cur = (layers.iter())
                .find(|(l, _)| *l == tr.layer)
                .map_or("No layer", |(_, n)| n.as_str());
            let r = egui::ComboBox::from_id_salt(("tl-layer", tr.id))
                .width(HEADER_W - 44.0)
                .selected_text(RichText::new(cur).small())
                .show_ui(ui, |ui| {
                    for (id, n) in &layers {
                        ui.selectable_value(&mut tr.layer, *id, n);
                    }
                })
                .response
                .on_hover_text("The layer this track plays on");
            let addr = format!("/composition/timeline/tracks/{}/layer", ti + 1);
            super::signals_ui::button_target(ui, &r, super::shortcuts::LearnTarget::Address(addr));
            let mut on = tr.mute;
            widgets::toggle_box(
                ui,
                &mut on,
                "M",
                "Mute: the layer is left alone (its grid clip keeps playing)",
                vec2(20.0, 18.0),
            );
            tr.mute = on;
        });
        remove
    }

    /// Select a timeline clip; one that plays a grid clip of the active deck
    /// or a Media Bin clip selects that clip too, so the Clip panel shows it.
    fn timeline_select(&mut self, c: &TlClip) {
        self.tl_view.selected = Some(c.id);
        let TlSource::Grid(id) = c.source else { return };
        let slot = self
            .comp
            .layers
            .iter()
            .enumerate()
            .find_map(|(li, l)| l.clips.iter().position(|g| g.id == id).map(|ci| (li, ci)));
        if let Some(slot) = slot {
            self.select_only(slot);
        } else if self.comp.find_bin_clip(id).is_some() {
            self.selected_bin_clip = Some(id);
            self.selected_clip = None;
            self.selection.clear();
        }
    }

    /// Draw one clip and handle its pointer input.
    fn timeline_clip(
        &mut self,
        ui: &mut egui::Ui,
        painter: &egui::Painter,
        r: Rect,
        c: &TlClip,
        ti: usize,
    ) -> Option<ClipAction> {
        let pal = theme::pal(ui);
        let selected = self.tl_view.selected == Some(c.id);
        let (label, audio) = self.tl_clip_label(c);
        let missing = match &c.source {
            TlSource::File(p) => !std::path::Path::new(p).exists(),
            TlSource::Grid(id) => timeline::find_grid_clip(&self.comp, *id).is_none(),
            TlSource::Generator(_) => false,
        };
        let fill = if missing {
            pal.danger.gamma_multiply(0.5)
        } else if audio {
            pal.audio.gamma_multiply(0.45)
        } else {
            pal.accent_dim
        };
        painter.rect_filled(r, theme::RADIUS as f32, fill);
        if selected {
            painter.rect_stroke(
                r,
                theme::RADIUS as f32,
                Stroke::new(1.5, pal.text_strong),
                egui::StrokeKind::Inside,
            );
        }
        // Fades: a line from the corner.
        let (fi, fo) = c.fades();
        let shade = Color32::from_black_alpha(90);
        if fi > 0.0 {
            let x = self.tl_view.x_of(c.start + fi);
            painter.add(egui::Shape::convex_polygon(
                vec![r.left_top(), pos2(x, r.top()), r.left_bottom()],
                shade,
                Stroke::NONE,
            ));
        }
        if fo > 0.0 {
            let x = self.tl_view.x_of(c.end() - fo);
            painter.add(egui::Shape::convex_polygon(
                vec![pos2(x, r.top()), r.right_top(), r.right_bottom()],
                shade,
                Stroke::NONE,
            ));
        }
        // Cue points of its file: ticks.
        for t in c.cue_times(&self.tl_cue_points(c)) {
            let x = self.tl_view.x_of(t);
            painter.line_segment(
                [pos2(x, r.bottom() - 7.0), pos2(x, r.bottom())],
                Stroke::new(1.0, pal.text_strong),
            );
        }
        // Name.
        let text = if audio { format!("♪ {label}") } else { label.clone() };
        let room = r.width() - 8.0;
        if room > 12.0 {
            let g = fit_text(painter, &text, room, pal.text_strong);
            painter.galley(pos2(r.left() + 4.0, r.top() + 3.0), g, pal.text_strong);
        }
        let r_in = ui.interact(r, ui.scope_id().with(("tl-clip", c.id)), Sense::click_and_drag());
        let hover = format!(
            "{text}\n{} – {} ({:.2} s){}{}",
            fmt_time(c.start),
            fmt_time(c.end()),
            c.length,
            if c.in_point > 0.0 {
                format!(" · from {:.2} s of the file", c.in_point)
            } else {
                String::new()
            },
            if (c.speed - 1.0).abs() > 1e-6 {
                format!(" · speed {:.2}", c.speed)
            } else {
                String::new()
            },
        );
        let r_in = r_in.on_hover_text(hover);
        // Where the pointer is on the clip decides the grab.
        let (x_fi, x_fo) = (self.tl_view.x_of(c.start + fi), self.tl_view.x_of(c.end() - fo));
        let zone = |p: Pos2| {
            let near_top = p.y < r.top() + 10.0;
            if near_top && (p.x - x_fi).abs() < EDGE_PX && r.width() > 24.0 {
                Some(Drag::FadeIn(c.id))
            } else if near_top && (p.x - x_fo).abs() < EDGE_PX && r.width() > 24.0 {
                Some(Drag::FadeOut(c.id))
            } else if (p.x - r.left()).abs() < EDGE_PX {
                Some(Drag::TrimStart(c.id))
            } else if (p.x - r.right()).abs() < EDGE_PX {
                Some(Drag::TrimEnd(c.id))
            } else {
                None
            }
        };
        if let Some(p) = r_in.hover_pos() {
            match zone(p) {
                Some(Drag::TrimStart(_) | Drag::TrimEnd(_)) => {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal)
                }
                Some(_) => ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand),
                None => {}
            }
        }
        if r_in.drag_started()
            && let Some(p) = r_in.interact_pointer_pos()
        {
            let grab = self.tl_view.t_of(p.x) - c.start;
            let d = zone(p).unwrap_or(Drag::Move { id: c.id, grab });
            self.timeline_select(c);
            self.tl_view.drag = Some(d);
        }
        if r_in.clicked() {
            self.timeline_select(c);
            if ui.input(|i| i.modifiers.alt)
                && let Some(p) = r_in.interact_pointer_pos()
            {
                return Some(ClipAction::Split(ti, c.id, self.tl_view.t_of(p.x)));
            }
        }
        let mut act = None;
        let cue_points = self.tl_cue_points(c);
        let mut speed = c.speed;
        let mut fade = (c.fade_in, c.fade_out);
        let mut name = c.name.clone();
        r_in.context_menu(|ui| {
            ui.label(RichText::new(&label).strong());
            if ui.button("Split at the playhead").clicked() {
                act = Some(ClipAction::Split(ti, c.id, self.tl_run.transport.time));
                ui.close();
            }
            ui.horizontal(|ui| {
                ui.label("Name");
                ui.add(
                    egui::TextEdit::singleline(&mut name)
                        .desired_width(120.0)
                        .hint_text("from the source"),
                );
            });
            ui.add(
                egui::DragValue::new(&mut speed)
                    .range(timeline::MIN_SPEED..=timeline::MAX_SPEED)
                    .speed(0.01)
                    .prefix("speed "),
            );
            ui.horizontal(|ui| {
                ui.add(
                    egui::DragValue::new(&mut fade.0)
                        .range(0.0..=600.0)
                        .speed(0.05)
                        .prefix("fade in ")
                        .suffix(" s"),
                );
                ui.add(
                    egui::DragValue::new(&mut fade.1)
                        .range(0.0..=600.0)
                        .speed(0.05)
                        .prefix("fade out ")
                        .suffix(" s"),
                );
            });
            if !cue_points.is_empty() {
                ui.menu_button("Start at cue point", |ui| {
                    for (i, t) in cue_points.iter().enumerate() {
                        if ui.button(format!("Cue {} ({:.2} s)", i + 1, t)).clicked() {
                            act = Some(ClipAction::InPoint(c.id, *t));
                            ui.close();
                        }
                    }
                });
            }
            ui.separator();
            if ui.button("Delete clip").clicked() {
                act = Some(ClipAction::Delete(c.id));
                ui.close();
            }
        });
        if speed != c.speed || fade != (c.fade_in, c.fade_out) || name != c.name {
            act = Some(ClipAction::Props {
                id: c.id,
                speed,
                fade,
                name,
            });
        }
        act
    }

    fn timeline_clip_action(&mut self, a: ClipAction) {
        let tl = &mut self.comp.timeline;
        match a {
            ClipAction::Split(ti, id, t) => {
                if let Some(ci) = tl.tracks.get(ti).and_then(|tr| tr.index_of(id))
                    && tl.split(ti, ci, t).is_none()
                {
                    self.status = "Too close to the clip's edge to split".into();
                }
            }
            ClipAction::Delete(id) => {
                tl.remove_clip(id);
                if self.tl_view.selected == Some(id) {
                    self.tl_view.selected = None;
                }
            }
            ClipAction::InPoint(id, t) => {
                if let Some((ti, ci)) = tl.find_clip(id) {
                    tl.tracks[ti].clips[ci].in_point = t.max(0.0);
                }
            }
            ClipAction::Props { id, speed, fade, name } => {
                if let Some((ti, ci)) = tl.find_clip(id) {
                    let c = &mut tl.tracks[ti].clips[ci];
                    c.speed = speed.clamp(timeline::MIN_SPEED, timeline::MAX_SPEED);
                    c.fade_in = fade.0.max(0.0);
                    c.fade_out = fade.1.max(0.0);
                    c.name = name;
                }
            }
        }
    }

    /// Follow the running drag.
    fn timeline_drag(&mut self, ui: &mut egui::Ui, grid: Option<(f64, f64)>, tol: f64) {
        let Some(drag) = self.tl_view.drag else { return };
        let (pos, down) = ui.input(|i| (i.pointer.hover_pos(), i.pointer.primary_down()));
        if !down {
            self.tl_view.drag = None;
            return;
        }
        let Some(p) = pos else { return };
        let t = self.tl_view.t_of(p.x).max(0.0);
        let playhead = self.tl_run.transport.time;
        // Snap points: other clips' edges, marks, the playhead.
        let points_except = |tl: &timeline::Timeline, skip: u64| -> Vec<f64> {
            let mut v: Vec<f64> = tl
                .tracks
                .iter()
                .flat_map(|tr| tr.clips.iter())
                .filter(|c| c.id != skip)
                .flat_map(|c| [c.start, c.end()])
                .collect();
            v.extend(tl.marks.iter().map(|m| m.time));
            v.push(playhead);
            v.push(0.0);
            v
        };
        match drag {
            Drag::Move { id, grab } => {
                let Some((ti, ci)) = self.comp.timeline.find_clip(id) else {
                    return;
                };
                let c = self.comp.timeline.tracks[ti].clips[ci].clone();
                let points = points_except(&self.comp.timeline, id);
                // Snap the start, else the end, else a cue point of the file.
                let start = (t - grab).max(0.0);
                let s1 = snapped(start, &points, grid, tol);
                let s2 = snapped(start + c.length, &points, grid, tol) - c.length;
                let cues: Vec<f64> = self
                    .tl_cue_points(&c)
                    .iter()
                    .map(|q| (q - c.in_point) / c.speed.max(timeline::MIN_SPEED))
                    .collect();
                let s3 = cues
                    .iter()
                    .map(|off| snapped(start + off, &points, grid, tol) - off)
                    .find(|s| (s - start).abs() > 1e-9);
                let new_start = if s1 != start {
                    s1
                } else if (s2 - start).abs() > 1e-9 {
                    s2
                } else {
                    s3.unwrap_or(start)
                };
                let to = self
                    .tl_view
                    .drop_at(p, ui.ctx().cumulative_frame_nr())
                    .map(|(t2, _)| t2)
                    .filter(|t2| *t2 < self.comp.timeline.tracks.len())
                    .unwrap_or(ti);
                self.comp.timeline.move_to_track(id, to, new_start.max(0.0));
            }
            Drag::TrimStart(id) | Drag::TrimEnd(id) => {
                let Some((ti, ci)) = self.comp.timeline.find_clip(id) else {
                    return;
                };
                let mut points = points_except(&self.comp.timeline, id);
                let c = self.comp.timeline.tracks[ti].clips[ci].clone();
                points.extend(c.cue_times(&self.tl_cue_points(&c)));
                let t = snapped(t, &points, grid, tol);
                let tr = &mut self.comp.timeline.tracks[ti];
                if matches!(drag, Drag::TrimStart(_)) {
                    tr.trim_start(ci, t);
                } else {
                    tr.trim_end(ci, t);
                }
            }
            Drag::FadeIn(id) | Drag::FadeOut(id) => {
                let Some((ti, ci)) = self.comp.timeline.find_clip(id) else {
                    return;
                };
                let c = &mut self.comp.timeline.tracks[ti].clips[ci];
                if matches!(drag, Drag::FadeIn(_)) {
                    c.fade_in = (t - c.start).clamp(0.0, c.length);
                } else {
                    c.fade_out = (c.end() - t).clamp(0.0, c.length);
                }
            }
            Drag::Mark(id) => {
                let mut points = points_except(&self.comp.timeline, u64::MAX);
                let own = self.comp.timeline.marks.iter().find(|m| m.id == id).map(|m| m.time);
                points.retain(|x| Some(*x) != own);
                let t = snapped(t, &points, grid, tol);
                self.comp.timeline.move_mark(id, t);
            }
            Drag::Key { lane, key, rect } => {
                let Some(l) = self.comp.timeline.lanes.iter_mut().find(|l| l.id == lane) else {
                    return;
                };
                let Some(k) = l.keys.get_mut(key) else { return };
                if let lavmfx_core::showcues::CueValue::Float(v) = &mut k.value {
                    *v = f64::from(1.0 - (p.y - rect.top() - 4.0) / (rect.height() - 8.0)).clamp(0.0, 1.0);
                }
                let mut points: Vec<f64> = vec![playhead, 0.0];
                points.extend(self.comp.timeline.marks.iter().map(|m| m.time));
                let t = snapped(t, &points, grid, tol);
                if let Some(l) = self.comp.timeline.lanes.iter_mut().find(|l| l.id == lane)
                    && let Some(j) = l.move_key(key, t)
                {
                    self.tl_view.drag = Some(Drag::Key { lane, key: j, rect });
                }
            }
            Drag::Region { anchor } => {
                let t = snapped(t, &points_except(&self.comp.timeline, u64::MAX), grid, tol);
                let (a, b) = if t < anchor { (t, anchor) } else { (anchor, t) };
                if b - a >= MIN_CLIP_SECS {
                    self.comp.timeline.region = Some(timeline::Region { start: a, end: b });
                }
            }
        }
    }
}

impl LavmfxApp {
    /// "+ Lane": pick the parameter by searching its address. With a clip
    /// selected on the timeline, only that clip's parameters are listed
    /// (its track's layer for file and generator clips), unless "All" is on.
    fn timeline_lane_picker(&mut self, ui: &mut egui::Ui) {
        use lavmfx_core::timeline::{ParamScope, in_scope, param_scope};
        let scope = self
            .tl_view
            .selected
            .map_or(ParamScope::None, |id| param_scope(&self.comp, id));
        let clip_name = self
            .tl_view
            .selected
            .and_then(|id| self.comp.timeline.clip(id))
            .map(|c| self.tl_clip_label(c).0);
        let Some(pick) = &mut self.tl_view.lane_pick else {
            return;
        };
        let mut chosen = None;
        let mut close = false;
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.horizontal(|ui| {
                // Room for the scope switch and Cancel on the right.
                let w = (ui.available_width() - 160.0).max(120.0);
                let r = ui
                    .allocate_ui(vec2(w, ui.spacing().interact_size.y), |ui| {
                        widgets::search_field(ui, &mut pick.text, "Parameter address, e.g. opacity")
                    })
                    .inner;
                r.request_focus();
                if scope != ParamScope::None {
                    let (label, tip) = match &scope {
                        ParamScope::Clip(_) => (
                            "This clip",
                            "List only the parameters of the clip selected on the timeline (its grid clip)",
                        ),
                        _ => (
                            "This layer",
                            "The selected clip is a file or generator: it has no parameters of its own, so \
                             the list shows those of its track's layer",
                        ),
                    };
                    let mut narrow = pick.narrow;
                    if widgets::toggle_box(ui, &mut narrow, label, tip, vec2(78.0, 20.0)).clicked() {
                        pick.narrow = narrow;
                    }
                }
                if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    close = true;
                }
            });
            let scope = if pick.narrow { scope.clone() } else { ParamScope::None };
            let words: Vec<String> = pick.text.to_lowercase().split_whitespace().map(str::to_owned).collect();
            let hits: Vec<&String> = pick
                .all
                .iter()
                .filter(|a| in_scope(a, &scope) && address_matches(a, &words))
                .collect();
            let what = match (&scope, &clip_name) {
                (ParamScope::Clip(_), Some(n)) => format!(" of {n}"),
                (ParamScope::Layer(p), _) => format!(" of {}", p.trim_matches('/').replace('/', " ")),
                _ => String::new(),
            };
            ui.label(RichText::new(format!("{} parameters{what}", hits.len())).small().weak());
            if hits.is_empty() {
                ui.label(RichText::new("No parameter matches").weak());
                return;
            }
            // The scope's part of the address is the same on every row: shown once above.
            let prefix = match &scope {
                ParamScope::Clip(p) | ParamScope::Layer(p) => p.as_str(),
                ParamScope::None => "/composition/",
            };
            let row_h = ui.spacing().interact_size.y;
            egui::ScrollArea::vertical()
                .id_salt("tl-lane-pick")
                .max_height(180.0)
                .auto_shrink([false, true])
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
                .show_rows(ui, row_h, hits.len(), |ui, range| {
                    for a in &hits[range] {
                        let short = a.strip_prefix(prefix).unwrap_or(a).replace('/', " › ");
                        if ui
                            .add(egui::Button::selectable(false, short).truncate())
                            .on_hover_text(a.as_str())
                            .clicked()
                        {
                            chosen = Some((*a).clone());
                        }
                    }
                });
        });
        if let Some(a) = chosen {
            self.comp.timeline.add_lane(&a);
            close = true;
        }
        if close {
            self.tl_view.lane_pick = None;
        }
    }

    /// The current value of `address` as a key value.
    fn tl_current_value(&mut self, address: &str) -> Option<lavmfx_core::showcues::CueValue> {
        let sel = self.control_selection();
        let v = lavmfx_core::control::read(&mut self.comp, &sel, address)?;
        lavmfx_core::showcues::CueValue::from_value(v)
    }

    /// Animation lane rows from `top`; the index of a lane whose × was pressed.
    #[allow(clippy::too_many_arguments)]
    fn timeline_lanes(
        &mut self,
        ui: &mut egui::Ui,
        painter: &egui::Painter,
        outer: Rect,
        content: Rect,
        top: f32,
        grid: Option<(f64, f64)>,
        tol: f64,
    ) -> Option<usize> {
        use lavmfx_core::showcues::{CueValue, Curve};
        let pal = theme::pal(ui);
        let mut remove = None;
        for li in 0..self.comp.timeline.lanes.len() {
            let y = top + LANE_H * li as f32;
            if y > outer.max.y {
                break;
            }
            if y + LANE_H <= outer.min.y + RULER_H + CUES_H {
                continue;
            }
            let row = Rect::from_min_max(
                pos2(content.min.x, y),
                pos2(content.max.x, (y + LANE_H).min(outer.max.y)),
            );
            let head = Rect::from_min_max(pos2(outer.min.x, y), pos2(content.min.x, row.max.y));
            let lane = self.comp.timeline.lanes[li].clone();
            painter.rect_filled(row.shrink2(vec2(0.0, 1.0)), 0.0, pal.field);
            painter.rect_filled(head.shrink2(vec2(0.0, 1.0)), 0.0, pal.band);
            // Header: the address without "/composition/", in full on hover.
            // A grid clip's lane: its name and the parameter.
            let sel = lavmfx_core::control::Selection::default();
            let clip_lane = lavmfx_core::control::split_clip_address(&lane.address, &sel).and_then(|(l, c, rest)| {
                let g = self.comp.layers.get(l)?.clips.get(c)?;
                let name = if g.name.value.is_empty() {
                    format!("Clip {}", c + 1)
                } else {
                    g.name.value.clone()
                };
                Some(format!("{name} › {}", rest.join(" ")))
            });
            let short = clip_lane.unwrap_or_else(|| lane.address.trim_start_matches("/composition/").replace('/', " "));
            let g = fit_text(painter, &short, HEADER_W - 8.0, pal.text);
            painter.galley(pos2(head.min.x + 4.0, head.min.y + 3.0), g, pal.text);
            ui.interact(
                Rect::from_min_size(head.min, vec2(HEADER_W, 16.0)),
                ui.scope_id().with(("tl-lane-h", lane.id)),
                Sense::hover(),
            )
            .on_hover_text(format!("Animation lane: {}", lane.address));
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(Rect::from_min_max(pos2(head.min.x + 3.0, head.min.y + 16.0), head.max))
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            child.spacing_mut().interact_size.y = 16.0;
            let mut mute = lane.mute;
            widgets::toggle_box(
                &mut child,
                &mut mute,
                "M",
                "Mute: the lane doesn't move the parameter",
                vec2(20.0, 16.0),
            );
            if child
                .add(egui::Button::new(RichText::new("+ key").small()))
                .on_hover_text("A key at the playhead with the parameter's current value")
                .clicked()
                && let Some(v) = self.tl_current_value(&lane.address)
            {
                let t = self.tl_run.transport.time;
                self.comp.timeline.lanes[li].add_key(t, v, Curve::Linear);
            }
            if child
                .add(egui::Button::new(RichText::new("×").small()).frame(false))
                .on_hover_text("Delete this lane")
                .clicked()
            {
                remove = Some(li);
            }
            self.comp.timeline.lanes[li].mute = mute;

            // Body: a range lane draws its curve; other kinds their steps.
            let inner = row.shrink2(vec2(0.0, 4.0));
            let y_of = |v: f64| inner.bottom() - (v as f32) * inner.height();
            let is_range = lane.keys.iter().any(|k| matches!(k.value, CueValue::Float(_)));
            let col = if lane.mute { pal.text_weak } else { pal.accent };
            if is_range {
                let mut pts = Vec::new();
                let mut x = content.min.x;
                while x <= content.max.x {
                    if let Some(CueValue::Float(v)) = lane.value_at(self.tl_view.t_of(x)) {
                        pts.push(pos2(x, y_of(v)));
                    }
                    x += 3.0;
                }
                painter.add(egui::Shape::line(pts, Stroke::new(1.5, col)));
            }
            let bg = ui.interact(row, ui.scope_id().with(("tl-lane", lane.id)), Sense::click());
            if bg.double_clicked()
                && let Some(p) = bg.interact_pointer_pos()
            {
                let t = snapped(
                    self.tl_view.t_of(p.x).max(0.0),
                    &[self.tl_run.transport.time],
                    grid,
                    tol,
                );
                let current = self.tl_current_value(&lane.address);
                let range = is_range || (lane.keys.is_empty() && matches!(current, Some(CueValue::Float(_))));
                let v = if range {
                    Some(CueValue::Float(
                        f64::from((inner.bottom() - p.y) / inner.height()).clamp(0.0, 1.0),
                    ))
                } else {
                    lane.value_at(t).or(current)
                };
                if let Some(v) = v {
                    self.comp.timeline.lanes[li].add_key(t, v, Curve::Linear);
                }
            }
            bg.on_hover_text("Double-click: add a key (range parameters: at that height)");
            for (ki, k) in lane.keys.iter().enumerate() {
                let x = self.tl_view.x_of(k.time);
                if x < content.min.x - 6.0 || x > content.max.x + 6.0 {
                    continue;
                }
                let (c, label) = match &k.value {
                    CueValue::Float(v) => (pos2(x, y_of(*v)), format!("{:.0} %", v * 100.0)),
                    CueValue::Bool(b) => (pos2(x, inner.center().y), if *b { "on".into() } else { "off".into() }),
                    CueValue::Int(i) => (pos2(x, inner.center().y), i.to_string()),
                    CueValue::Text(t) => (pos2(x, inner.center().y), t.clone()),
                };
                painter.circle_filled(c, 4.0, col);
                if !is_range {
                    let g = fit_text(painter, &label, 80.0, pal.text);
                    painter.galley(pos2(x + 6.0, c.y - g.size().y / 2.0), g, pal.text);
                }
                let r = ui
                    .interact(
                        Rect::from_center_size(c, vec2(10.0, 10.0)),
                        ui.scope_id().with(("tl-key", lane.id, ki)),
                        Sense::click_and_drag(),
                    )
                    .on_hover_text(format!(
                        "{label} at {} · {} · drag to move · right-click for more",
                        fmt_time(k.time),
                        k.curve.name()
                    ));
                if r.drag_started() {
                    self.tl_view.drag = Some(Drag::Key {
                        lane: lane.id,
                        key: ki,
                        rect: row,
                    });
                }
                let mut value = k.value.clone();
                let mut curve = k.curve;
                let mut delete = false;
                r.context_menu(|ui| {
                    ui.label(RichText::new("Curve into this key").weak());
                    for (cv, name) in Curve::ALL {
                        ui.radio_value(&mut curve, cv, name);
                    }
                    ui.separator();
                    match &mut value {
                        CueValue::Float(v) => {
                            let mut pct = *v * 100.0;
                            ui.add(
                                egui::DragValue::new(&mut pct)
                                    .range(0.0..=100.0)
                                    .speed(0.5)
                                    .suffix(" %"),
                            );
                            *v = pct / 100.0;
                        }
                        CueValue::Bool(b) => {
                            ui.checkbox(b, "On");
                        }
                        CueValue::Int(i) => {
                            ui.add(egui::DragValue::new(i).speed(0.1));
                        }
                        CueValue::Text(t) => {
                            ui.text_edit_singleline(t);
                        }
                    }
                    ui.separator();
                    if ui.button("Delete key").clicked() {
                        delete = true;
                        ui.close();
                    }
                });
                let l = &mut self.comp.timeline.lanes[li];
                if delete {
                    if ki < l.keys.len() {
                        l.keys.remove(ki);
                    }
                } else if let Some(kk) = l.keys.get_mut(ki)
                    && (kk.value != value || kk.curve != curve)
                {
                    kk.value = value;
                    kk.curve = curve;
                }
            }
        }
        remove
    }
}

/// One-shot clip edits from the panel.
enum ClipAction {
    Split(usize, u64, f64),
    Delete(u64),
    InPoint(u64, f64),
    Props {
        id: u64,
        speed: f64,
        fade: (f64, f64),
        name: String,
    },
}

/// Whether an address holds every search word (case ignored).
fn address_matches(address: &str, words: &[String]) -> bool {
    let a = address.to_lowercase();
    words.iter().all(|w| a.contains(w.to_lowercase().as_str()))
}

/// A one-line label cut to `width` with "…".
fn fit_text(painter: &egui::Painter, text: &str, width: f32, color: Color32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), egui::FontId::proportional(12.0), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(1.0));
    painter.layout_job(job)
}

/// A scroll bar in `rect`: the thumb shows `view` of `total` starting at
/// `offset`. Returns the new offset when the user dragged or clicked it.
fn scrollbar(
    ui: &mut egui::Ui,
    id: &str,
    rect: Rect,
    horizontal: bool,
    offset: f64,
    view: f64,
    total: f64,
) -> Option<f64> {
    let pal = theme::pal(ui);
    let axis = |p: Pos2| if horizontal { p.x } else { p.y };
    let (start, len) = if horizontal {
        (rect.min.x, rect.width())
    } else {
        (rect.min.y, rect.height())
    };
    let range = (total - view).max(0.0);
    let thumb = if total > 0.0 {
        ((view / total) as f32 * len).clamp(24.0_f32.min(len), len)
    } else {
        len
    };
    let travel = (len - thumb).max(1.0);
    let thumb_at = |off: f64| {
        start
            + if range > 0.0 {
                (off / range).clamp(0.0, 1.0) as f32 * travel
            } else {
                0.0
            }
    };
    let r = ui.interact(rect, ui.scope_id().with(id), Sense::click_and_drag());
    let mut new = None;
    if (r.drag_started() || r.clicked())
        && let Some(p) = r.interact_pointer_pos()
    {
        let t = thumb_at(offset);
        if axis(p) < t || axis(p) > t + thumb {
            new = Some(f64::from(axis(p) - thumb / 2.0 - start) / f64::from(travel) * range);
        }
    }
    if r.dragged() {
        let d = if horizontal { r.drag_delta().x } else { r.drag_delta().y };
        new = Some(new.unwrap_or(offset) + f64::from(d) / f64::from(travel) * range);
    }
    let cur = new.map_or(offset, |n| n.clamp(0.0, range));
    let t = thumb_at(cur);
    let thumb_rect = if horizontal {
        Rect::from_min_max(pos2(t, rect.min.y), pos2(t + thumb, rect.max.y))
    } else {
        Rect::from_min_max(pos2(rect.min.x, t), pos2(rect.max.x, t + thumb))
    };
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 0.0, pal.field);
    let col = if r.dragged() || r.hovered() {
        pal.accent_dim
    } else {
        pal.button
    };
    p.rect_filled(thumb_rect.shrink(1.0), 3.0, col);
    new.map(|n| n.clamp(0.0, range))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_maps_and_zooms() {
        let mut v = TimelineView {
            x0: 100.0,
            px_per_sec: 50.0,
            scroll: 2.0,
            ..TimelineView::default()
        };
        assert!((v.x_of(4.0) - 200.0).abs() < 1e-4);
        assert!((v.t_of(200.0) - 4.0).abs() < 1e-9);
        v.zoom_at(200.0, 2.0);
        assert!((v.px_per_sec - 100.0).abs() < 1e-4);
        assert!((v.t_of(200.0) - 4.0).abs() < 1e-6, "the time under the pointer stays");
        let saved = v.saved();
        let mut back = TimelineView {
            snap: Snap::Off,
            ..TimelineView::default()
        };
        back.restore(&saved);
        assert_eq!(
            (back.px_per_sec, back.scroll, back.snap),
            (v.px_per_sec, v.scroll, v.snap)
        );
        v.zoom_at(100.0, 1e6);
        assert!((v.px_per_sec - MAX_PX_PER_SEC).abs() < 1e-4);
        v.rows = vec![(Rect::from_min_max(pos2(100.0, 50.0), pos2(500.0, 94.0)), 3)];
        v.rows_frame = 10;
        assert_eq!(v.drop_at(pos2(120.0, 60.0), 10).map(|d| d.0), Some(3));
        assert_eq!(
            v.drop_at(pos2(120.0, 60.0), 11).map(|d| d.0),
            Some(3),
            "last frame's rows"
        );
        assert_eq!(v.drop_at(pos2(120.0, 60.0), 12), None, "panel hidden: no drops");
        assert_eq!(v.drop_at(pos2(120.0, 20.0), 10), None);
    }

    #[test]
    fn address_search() {
        let w = |s: &str| s.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
        assert!(address_matches(
            "/composition/layers/1/video/opacity",
            &w("Opac layers")
        ));
        assert!(!address_matches(
            "/composition/layers/1/video/opacity",
            &w("opacity blur")
        ));
        assert!(address_matches("/composition/x", &[]));
    }

    #[test]
    fn times_and_ruler() {
        assert_eq!(fmt_time(0.0), "0:00.00");
        assert_eq!(fmt_time(83.456), "1:23.46");
        assert_eq!(fmt_time(3723.0), "1:02:03.00");
        assert_eq!(ruler_step(40.0, 64.0), 2.0);
        assert_eq!(ruler_step(400.0, 64.0), 0.25);
        assert_eq!(ruler_step(2.0, 64.0), 60.0);
    }

    #[test]
    fn snapping_prefers_points() {
        // 120 BPM grid (beats every 0.5 s); a clip edge at 1.13.
        let grid = Some((120.0, 1.0));
        assert!((snapped(1.1, &[1.13], grid, 0.1) - 1.13).abs() < 1e-9);
        assert!((snapped(1.45, &[], grid, 0.1) - 1.5).abs() < 1e-9);
        assert!((snapped(1.3, &[], grid, 0.1) - 1.3).abs() < 1e-9);
        assert!((snapped(1.45, &[], None, 0.1) - 1.45).abs() < 1e-9);
    }
}

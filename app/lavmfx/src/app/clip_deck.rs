//! The Clip panel's main block: header, timeline, playback, speed, cue
//! points, picture and autopilot in rows of [`theme::ROW_H`], beside upright
//! Opacity and Volume faders. Names are inside the controls, and rows for a
//! play mode or transport type are only there while it is chosen.

use super::*;
use widgets::{Icon, param_inputs};

/// Gap between the block's cells.
const GAP: f32 = 2.0;
const FADER_W: f32 = 20.0;
const HEADER_H: f32 = 24.0;
const TIMELINE_H: f32 = 34.0;
/// Rows narrower than this break into two.
const WIDE: f32 = 380.0;
/// − + /2 *2 and similar small buttons.
const SMALL_W: f32 = 24.0;
const SNAP_W: f32 = 212.0;

/// What the playback says about the clip this frame.
#[derive(Clone, Copy)]
struct Now {
    pos: f64,
    dur: f64,
    /// It has a playback (live or preview): it can be scrubbed.
    active: bool,
}

/// The part of the file a clip plays, for [`timeline_bar`].
struct Bar<'a> {
    now: Now,
    cues: &'a [lavmfx_core::cues::Cue],
    trim: &'a mut Option<Trim>,
    wave: Option<&'a [f32]>,
}

use lavmfx_core::transport::{MIN_TRIM, PlayMode, Trim};

impl LavmfxApp {
    /// Draws the block for clip `ci` of layer `li`; `live`: it plays on its
    /// layer (else the preview is what the buttons move).
    pub(super) fn clip_deck(
        &mut self,
        ui: &mut egui::Ui,
        (li, ci): (usize, usize),
        live: bool,
        thumb: Option<egui::TextureId>,
        wave: Option<&[f32]>,
    ) -> Option<ClipAction> {
        let mut action = None;
        let clip_id = self.comp.layers[li].clips[ci].id;
        let bin = self.clip_panel_bin.as_ref().map(|(label, _)| label.clone());
        let grid_clip = bin.is_none();
        let place = bin.unwrap_or_else(|| format!("L{} · C{}", li + 1, ci + 1));
        let opening = self
            .opening
            .get(li)
            .and_then(Option::as_ref)
            .is_some_and(|o| o.slot.clip == clip_id);
        let bpm = self.clock.bpm;
        let audio_controls = self.view.audio_controls;
        let pb = self.clip_target(li, live).filter(|p| p.slot.clip == clip_id);
        let details = pb.as_deref().map(|p| playback_details(p, live));
        let played = pb.map(|p| (p.offset(), p.duration()));

        let clip = &mut self.comp.layers[li].clips[ci];
        let ids = &mut self.comp.ids;
        if let Some(lavmfx_core::Transport::BpmSync(t)) = clip.transport.as_mut() {
            t.controls.ensure_bpm(ids);
        }
        if let Some(t) = clip.transport.as_mut() {
            t.ensure_crossfade(ids);
            t.ensure_random(ids);
        }
        if let Some(kind) = header(ui, clip, &place, details, thumb, opening) {
            clip.set_transport_type(ids, kind, bpm);
        }
        // Transport SMPTE 1 / 2: input, its timecode now, its frame rate.
        let smpte = match clip.transporttype.index {
            i @ (2 | 3) => Some(i as usize - 2),
            _ => None,
        };
        let smpte_now = smpte.and_then(|k| self.smpte.now[k]);
        let smpte_fps = smpte_now.map_or(self.prefs.audio.smpte_fps, |n| n.fps);

        let file_s = clip.file_seconds();
        let (pos, dur) = played.unwrap_or((0.0, file_s));
        let now = Now {
            pos,
            dur: if dur > 0.0 { dur } else { file_s },
            active: played.is_some(),
        };
        let timed_file = clipboard::timed_file(clip);
        // A generator or live input has no file to move in.
        use lavmfx_core::sources::ClipSource as S;
        let has_timeline = match clip.source() {
            None | Some(S::Folder(_) | S::Stack(_)) => true,
            Some(_) => !clip.cues.is_empty() || clip.trim.is_some(),
        };

        ui.scope(|ui| {
            ui.spacing_mut().item_spacing = vec2(GAP, GAP);
            ui.spacing_mut().button_padding.x = 3.0;
            let has_volume = audio_controls && clip.audio.is_some();
            let faders = usize::from(clip.video.is_some()) + usize::from(has_volume);
            let top = ui.cursor().min;
            let full = ui.available_width();
            let left = faders as f32 * (FADER_W + GAP);
            // The rows first: the faders are as tall as they turn out.
            let area = egui::Rect::from_min_size(top + vec2(left, 0.0), vec2((full - left).max(60.0), 1.0));
            let mut rows = ui.new_child(egui::UiBuilder::new().max_rect(area).id_salt(("clip-deck", clip_id)));
            {
                let ui = &mut rows;
                let wide = ui.available_width() >= WIDE;
                let mut snap = grid_clip.then_some(&mut clip.beatsnap);
                if let Some(t) = clip.transport.as_mut() {
                    let (dir, mode, away, speed, length, offset, crossfade, random) = transport_controls_mut(t);
                    if has_timeline {
                        let mut bar = Bar {
                            now,
                            cues: &clip.cues,
                            trim: &mut clip.trim,
                            wave,
                        };
                        if let Some((t, dragging)) = timeline_row(ui, &mut bar, wide) {
                            action = Some(ClipAction::Scrub(t, dragging));
                        }
                    }
                    let mut buttons = |ui: &mut egui::Ui| {
                        if has_timeline && !wide {
                            trim_button(ui, true, now, &mut clip.trim, theme::ROW_H);
                        }
                        if let Some(k) = smpte {
                            ui.label(RichText::new(format!("Follows SMPTE {}", k + 1)).weak())
                                .on_hover_text("Clip time = timecode − offset. Direction and speed don't apply.");
                        } else if let Some(i) = direction_buttons(ui, dir.index) {
                            dir.select(i);
                            if !now.active && i != 1 {
                                action = Some(ClipAction::Trigger);
                            }
                        }
                        if let Some(a) = step_buttons(ui, now.active, live, opening) {
                            action = Some(a);
                        }
                        if has_timeline && !wide {
                            trim_button(ui, false, now, &mut clip.trim, theme::ROW_H);
                        }
                    };
                    let mut modes = |ui: &mut egui::Ui| {
                        let w = (ui.available_width() - GAP) / 2.0;
                        choice_cell(ui, ("playmode", clip_id), "", "Play mode", mode, w);
                        let hover = "When triggered again";
                        choice_cell(ui, ("playmodeaway", clip_id), "again", hover, away, w);
                    };
                    if wide {
                        ui.horizontal(|ui| {
                            buttons(ui);
                            modes(ui);
                        });
                    } else {
                        ui.horizontal_wrapped(|ui| buttons(ui));
                        ui.horizontal(|ui| modes(ui));
                    }
                    let play_mode = PlayMode::from_option(&mode.value);
                    let played_s = clip.trim.and_then(|t| t.span(file_s)).map_or(file_s, |(_, len)| len);
                    // Under SMPTE the timecode says where the clip is: nothing jumps.
                    if smpte.is_none() && play_mode == PlayMode::Random {
                        extra(ui, |ui| random_rows(ui, random, played_s, wide));
                    }
                    if play_mode == PlayMode::LoopCrossfade
                        && let Some(xf) = crossfade
                    {
                        extra(ui, |ui| {
                            let hover = "Seconds at the loop point where the clip's end fades into its start \
                                         (at most half the clip)";
                            param_cell(ui, "Crossfade", xf, hover, false, "");
                            param_inputs(ui, xf);
                        });
                    }
                    if let (Some(_), Some(off)) = (smpte, offset) {
                        extra(ui, |ui| smpte_offset_row(ui, off, smpte_fps, smpte_now));
                    } else {
                        let pass = pass_seconds(&length, file_s, played_s, bpm, speed.value);
                        let note = pass.map_or_else(String::new, |s| format!("{s:.2} s"));
                        let hover = "Clip speed, and how long one pass takes (right-click: 1)";
                        param_cell(ui, "Speed", speed, hover, timed_file, &note);
                        param_inputs(ui, speed);
                        match length {
                            Length::Beats(sync) => {
                                extra(ui, |ui| beats_rows(ui, sync, played_s, bpm, clip_id, wide));
                            }
                            Length::Seconds(d) => {
                                // Without cue points, Beat Snap goes at the end of this row.
                                let with = if has_timeline || !wide { None } else { snap.take() };
                                snap = duration_row(ui, file_s, d, timed_file, with, clip_id).or(snap);
                            }
                        }
                    }
                }
                if clip.transport.is_some() && has_timeline {
                    ui.horizontal_top(|ui| {
                        let with = if wide { snap.take() } else { None };
                        let used = if with.is_some() { SNAP_W + GAP } else { 0.0 };
                        let addr = format!("/composition/layers/{}/clips/{}", li + 1, ci + 1);
                        cell(ui, ui.available_width() - used, |ui| {
                            if let Some(t) = cue_row(ui, &mut clip.cues, now.pos, now.active, &addr) {
                                action = Some(ClipAction::Scrub(t, false));
                            }
                        });
                        if let Some(p) = with {
                            snap_cell(ui, p, clip_id, SNAP_W);
                        }
                    });
                }
                if let Some(p) = snap {
                    snap_cell(ui, p, clip_id, ui.available_width());
                }
                picture_row(ui, clip, ids, wide);
                autopilot_row(ui, clip, ids);
            }
            let height = rows.min_rect().height();
            let mut x = top.x;
            let mut next = || {
                let r = egui::Rect::from_min_size(pos2(x, top.y), vec2(FADER_W, height));
                x += FADER_W + GAP;
                r
            };
            if let Some(v) = clip.video.as_mut() {
                let look = widgets::Rail::opacity();
                widgets::rail_fader(ui, next(), "Opacity", &mut v.track.opacity, look);
            }
            if let Some(a) = clip.audio.as_mut().filter(|_| has_volume) {
                widgets::rail_fader(ui, next(), "Volume", &mut a.track.volume, widgets::Rail::volume());
            }
            ui.advance_cursor_after_rect(egui::Rect::from_min_size(top, vec2(full, height)));
            // An animated or linked fader also gets its row, with the range handles.
            if let Some(v) = clip.video.as_mut() {
                moved_row(ui, "Opacity", &mut v.track.opacity, None);
            }
            if let Some(a) = clip.audio.as_mut().filter(|_| has_volume) {
                moved_row(ui, "Volume", &mut a.track.volume, Some((-60.0, 12.0)));
            }
        });
        ui.add_space(GAP);
        action
    }
}

/// Decoder, codec and frame rate of what plays, for the header's hover text.
fn playback_details(pb: &Playback, live: bool) -> String {
    let preview = if live { "" } else { "preview · " };
    match pb.info() {
        Some(i) if lavmfx_media::is_audio_file(&i.path) => format!("{preview}audio only · {}", i.codec),
        Some(i) if i.is_still => format!("{preview}{}×{} · {} · still image", i.width, i.height, i.codec),
        Some(i) => format!(
            "{preview}{}×{} · {} · {:.2} fps · {} · showing {:.0} fps",
            i.width,
            i.height,
            i.codec,
            i.fps(),
            i.decode_path,
            pb.shown_fps()
        ),
        None => format!("{preview}no file · rendered live · {:.0} fps", pb.shown_fps()),
    }
}

/// Size and frame rate of the clip's file, or what it is without one.
fn short_info(clip: &lavmfx_core::Clip) -> String {
    let Some(f) = clip.video.as_ref().and_then(|v| v.fileinfo.as_ref()) else {
        return if clip.source().is_some() {
            "source".into()
        } else {
            String::new()
        };
    };
    if lavmfx_media::is_audio_file(Path::new(&f.path)) {
        return "audio".into();
    }
    let size = format!("{}×{}", f.width, f.height);
    if f.framerate.num > 0 && f.framerate.denom > 0 {
        let fps = f.framerate.num as f64 / f.framerate.denom as f64;
        let digits = if (fps - fps.round()).abs() < 0.005 { 0 } else { 2 };
        format!("{size} · {fps:.digits$} fps")
    } else {
        size
    }
}

/// Clip name, format, place and transport type over the dimmed thumbnail.
/// Returns the transport type picked.
fn header(
    ui: &mut egui::Ui,
    clip: &mut lavmfx_core::Clip,
    place: &str,
    details: Option<String>,
    thumb: Option<egui::TextureId>,
    opening: bool,
) -> Option<usize> {
    let pal = theme::cur();
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEADER_H), egui::Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, theme::RADIUS as f32, pal.band);
    if let Some(t) = thumb {
        // Centre strip of the thumbnail across the header.
        let h = (rect.height() / rect.width() * (16.0 / 9.0)).min(1.0);
        let uv = egui::Rect::from_min_max(pos2(0.0, 0.5 - h / 2.0), pos2(1.0, 0.5 + h / 2.0));
        p.image(t, rect, uv, Color32::from_gray(110));
    }
    let info = short_info(clip);
    let mut hover: Vec<String> = details.into_iter().collect();
    if let Some(path) = clip.video_path() {
        hover.push(path.to_owned());
    }
    let mut picked = None;
    let mut ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(vec2(2.0, 1.0)))
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    ui.spacing_mut().item_spacing.x = 4.0;
    if clip.transport.is_some() {
        let mut kind = clip.transporttype.clone();
        ui.spacing_mut().combo_width = 88.0;
        if choice_combo_with(&mut ui, ("transporttype", clip.id), "Transport type", &mut kind, |t| {
            matches!(t, "Timeline" | "BPM Sync" | "SMPTE 1" | "SMPTE 2")
        }) {
            picked = Some(kind.index.max(0) as usize);
        }
    }
    let tag = |ui: &mut egui::Ui, text: &str| {
        egui::Frame::new()
            .fill(pal.overlay)
            .corner_radius(theme::RADIUS)
            .inner_margin(egui::Margin::symmetric(4, 1))
            .show(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(text).small().color(pal.overlay_text)).truncate())
            })
            .inner
    };
    tag(&mut ui, place);
    if opening {
        ui.spinner();
    }
    // The name has at least half of what's left; the format gives way first.
    if !info.is_empty() && ui.available_width() > 210.0 {
        let r = tag(&mut ui, &info);
        if !hover.is_empty() {
            r.on_hover_text(hover.join("\n"));
        }
    }
    let name = egui::TextEdit::singleline(&mut clip.name.value)
        .desired_width(ui.available_width() - 8.0)
        .text_color(pal.overlay_text)
        .background_color(pal.overlay);
    let r = ui.add(name);
    if !r.has_focus() && !hover.is_empty() {
        r.on_hover_text(hover.join("\n"));
    }
    picked
}

/// `body` in a box `w` wide, one row tall unless it needs more.
fn cell<R>(ui: &mut egui::Ui, w: f32, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let w = w.max(10.0);
    let layout = egui::Layout::left_to_right(egui::Align::Min);
    ui.allocate_ui_with_layout(vec2(w, theme::ROW_H), layout, |ui| {
        ui.set_width(w);
        body(ui)
    })
    .inner
}

/// Rows a play mode or transport type adds, marked with a line at the left.
fn extra(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui)) {
    let r = ui.vertical(body).response.rect;
    let x = r.left() - GAP;
    let mark = egui::Rect::from_x_y_ranges(x..=x + GAP, r.y_range());
    ui.painter().rect_filled(mark, 0.0, theme::cur().accent);
}

fn small_button(ui: &mut egui::Ui, text: &str, w: f32, enabled: bool, hover: &str) -> egui::Response {
    let b = egui::Button::new(RichText::new(text).small()).min_size(vec2(w, theme::ROW_H));
    ui.add_enabled(enabled, b)
        .on_hover_text(hover)
        .on_disabled_hover_text(hover)
}

fn choice_cell(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    name: &str,
    hover: &str,
    p: &mut lavmfx_core::ChoiceParam,
    w: f32,
) -> bool {
    widgets::named_combo(ui, id, name, hover, p, |_| true, w)
}

fn snap_cell(ui: &mut egui::Ui, p: &mut lavmfx_core::ChoiceParam, clip_id: Id, w: f32) {
    let hover = "Beat Snap: the clip starts on the next bar or beat";
    choice_cell(ui, ("beatsnap", clip_id), "snap", hover, p, w);
}

/// A parameter with its name on the slider. Its animation and inputs
/// ([`param_inputs`]) are the caller's to draw, under the row.
fn param_cell(ui: &mut egui::Ui, name: &str, p: &mut lavmfx_core::RangeParam, hover: &str, halves: bool, note: &str) {
    param_row(
        ui,
        name,
        p,
        RowOpts {
            animate: true,
            inline: true,
            hover,
            halves,
            note,
            ..Default::default()
        },
    );
}

fn moved_row(ui: &mut egui::Ui, name: &str, p: &mut lavmfx_core::RangeParam, soft: Option<(f64, f64)>) {
    if moved_by_itself(p) {
        param_row(
            ui,
            name,
            p,
            RowOpts {
                animate: true,
                inline: true,
                soft,
                ..Default::default()
            },
        );
        param_inputs(ui, p);
    }
}

fn timeline_row(ui: &mut egui::Ui, bar: &mut Bar<'_>, wide: bool) -> Option<(f64, bool)> {
    ui.horizontal(|ui| {
        if wide {
            trim_button(ui, true, bar.now, bar.trim, TIMELINE_H);
        }
        let w = ui.available_width() - if wide { SMALL_W + GAP } else { 0.0 };
        let hit = timeline_bar(ui, w, bar);
        if wide {
            trim_button(ui, false, bar.now, bar.trim, TIMELINE_H);
        }
        hit
    })
    .inner
}

/// Sets the in (`start`) or out point at the playhead.
fn trim_button(ui: &mut egui::Ui, start: bool, now: Now, trim: &mut Option<Trim>, h: f32) {
    let (icon, hover) = if start {
        (Icon::TrimIn, "In point at the playhead (right-click: the file's start)")
    } else {
        (Icon::TrimOut, "Out point at the playhead (right-click: the file's end)")
    };
    let on = now.active && now.dur > 0.0;
    let r = widgets::icon_button(ui, icon, false, vec2(SMALL_W, h), on).on_hover_text(hover);
    let end = if start { 0.0 } else { now.dur };
    let at = if r.clicked() {
        now.pos
    } else if r.secondary_clicked() {
        end
    } else {
        return;
    };
    *trim = if start {
        Trim::with_in(*trim, now.dur, at)
    } else {
        Trim::with_out(*trim, now.dur, at)
    };
}

/// ◀ ⏸ ▶: the one picked, if any.
fn direction_buttons(ui: &mut egui::Ui, now: i32) -> Option<usize> {
    let mut picked = None;
    let all = [
        (Icon::Back, 22.0, "Play backward"),
        (Icon::Pause, 26.0, "Pause (Space)"),
        (Icon::Forward, 30.0, "Play forward"),
    ];
    for (i, (icon, w, hover)) in all.into_iter().enumerate() {
        let r = widgets::icon_button(ui, icon, now == i as i32, vec2(w, theme::ROW_H), true);
        if r.on_hover_text(hover).clicked() {
            picked = Some(i);
        }
    }
    picked
}

/// Restart, frame steps, Stop, and Trigger for a clip that isn't on its layer.
fn step_buttons(ui: &mut egui::Ui, active: bool, live: bool, opening: bool) -> Option<ClipAction> {
    let mut action = None;
    let size = vec2(20.0, theme::ROW_H);
    let mut icon = |ui: &mut egui::Ui, icon, hover: &str, a: ClipAction| {
        let r = widgets::icon_button(ui, icon, false, size, active);
        if r.on_hover_text(hover).clicked() {
            action = Some(a);
        }
    };
    icon(ui, Icon::PrevClip, "Restart", ClipAction::Restart);
    icon(ui, Icon::StepBack, "Previous frame (Left)", ClipAction::Step(-1));
    icon(ui, Icon::StepForward, "Next frame (Right)", ClipAction::Step(1));
    let trigger = !live && !opening;
    if active || !trigger {
        let hover = if live { "Stop layer" } else { "Stop the preview" };
        icon(ui, Icon::Stop, hover, ClipAction::Stop);
    }
    if trigger && small_button(ui, "Trigger", 44.0, true, "Play it on its layer").clicked() {
        action = Some(ClipAction::Trigger);
    }
    action
}

/// Waveform, in / out handles, numbered cue points and the playhead, with
/// the time beside it and what is left at the right. Click or drag to scrub.
/// Returns (new position, still dragging).
fn timeline_bar(ui: &mut egui::Ui, w: f32, bar: &mut Bar<'_>) -> Option<(f64, bool)> {
    let pal = theme::cur();
    let Now { pos, dur, active } = bar.now;
    let sense = if active {
        egui::Sense::click_and_drag()
    } else {
        egui::Sense::hover()
    };
    let (rect, r) = ui.allocate_exact_size(vec2(w.max(40.0), TIMELINE_H), sense);
    let p = ui.painter_at(rect);
    p.rect_filled(rect, theme::RADIUS as f32, pal.field);
    if let Some(peaks) = bar.wave {
        crate::waves::paint(&p, rect.shrink2(vec2(0.0, 3.0)), peaks, pal.audio.gamma_multiply(0.6));
    }
    let x_of = |t: f64| {
        let f = if dur > 0.0 { (t / dur).clamp(0.0, 1.0) } else { 0.0 };
        rect.left() + f as f32 * rect.width()
    };
    let t_at = |x: f32| ((x - rect.left()) / rect.width()).clamp(0.0, 1.0) as f64 * dur;
    let (start, len) = bar.trim.and_then(|t| t.span(dur)).unwrap_or((0.0, dur.max(0.0)));
    let end = start + len;
    // What doesn't play is dimmed.
    for (a, b) in [(rect.left(), x_of(start)), (x_of(end), rect.right())] {
        if b - a > 0.5 && dur > 0.0 {
            p.rect_filled(
                egui::Rect::from_x_y_ranges(a..=b, rect.y_range()),
                0.0,
                pal.ground.gamma_multiply(0.8),
            );
        }
    }
    let font = egui::FontId::proportional(9.0);
    for (i, c) in bar.cues.iter().enumerate().filter(|_| dur > 0.0) {
        let x = x_of(c.time);
        p.vline(x, rect.y_range(), (1.0, pal.pending));
        let g = p.layout_no_wrap(format!("{}", i + 1), font.clone(), pal.on_accent);
        let flag = egui::Rect::from_min_size(pos2(x, rect.top()), g.size() + vec2(5.0, 0.0));
        p.rect_filled(flag, 0.0, pal.pending);
        p.galley(flag.min + vec2(2.5, 0.0), g, pal.on_accent);
    }
    if dur > 0.0 {
        // In / out handles: grabbed at the bottom, so the rest still scrubs.
        for is_in in [true, false] {
            let (x, d) = if is_in { (x_of(start), 1.0) } else { (x_of(end), -1.0) };
            let hit = egui::Rect::from_two_pos(
                pos2(x - 3.0 * d, rect.bottom() - 16.0),
                pos2(x + 11.0 * d, rect.bottom()),
            );
            let id = ui.make_persistent_id(("trim-handle", is_in));
            let h = ui
                .interact(hit, id, egui::Sense::click_and_drag())
                .on_hover_cursor(egui::CursorIcon::ResizeHorizontal)
                .on_hover_text(if is_in {
                    "In point: drag to trim the start (double-click: the file's start)"
                } else {
                    "Out point: drag to trim the end (double-click: the file's end)"
                });
            let s = if h.hovered() || h.dragged() { 12.0 } else { 9.0 };
            p.rect_filled(
                egui::Rect::from_two_pos(pos2(x, rect.top()), pos2(x + 2.0 * d, rect.bottom())),
                0.0,
                pal.accent,
            );
            p.add(egui::Shape::convex_polygon(
                vec![
                    pos2(x, rect.bottom() - s),
                    pos2(x + s * d, rect.bottom()),
                    pos2(x, rect.bottom()),
                ],
                pal.accent,
                egui::Stroke::NONE,
            ));
            let to = if h.double_clicked() {
                Some(if is_in { 0.0 } else { dur })
            } else if h.dragged() {
                // Held against the other end instead of jumping past it.
                let min = MIN_TRIM.min(dur);
                h.interact_pointer_pos().map(|q| {
                    let t = t_at(q.x);
                    if is_in {
                        t.min(end - min).max(0.0)
                    } else {
                        t.max(start + min).min(dur)
                    }
                })
            } else {
                None
            };
            if let Some(t) = to {
                let t = if is_in {
                    Trim { start: t, end }
                } else {
                    Trim { start, end: t }
                };
                *bar.trim = t.span(dur).map(|_| t);
            }
        }
    }
    let x = x_of(pos).clamp(rect.left() + 1.0, rect.right() - 1.0);
    let head = if active { pal.text_strong } else { pal.text_weak };
    p.vline(x, rect.y_range(), (2.0, head));
    let font = egui::FontId::proportional(11.0);
    let time = |text: String, right: bool, x: f32| {
        let g = p.layout_no_wrap(text, font.clone(), pal.overlay_text);
        let size = g.size() + vec2(6.0, 0.0);
        let x = if right { x - size.x } else { x };
        let b = egui::Rect::from_min_size(pos2(x, rect.bottom() - size.y - 1.0), size);
        (b, g)
    };
    let (mut at, g) = time(fmt_clock(pos), false, x + 3.0);
    if at.right() > rect.right() - 12.0 {
        at = at.translate(vec2(-at.width() - 6.0, 0.0));
    }
    let (rest, rest_g) = time(format!("−{}", fmt_clock(end - pos)), true, rect.right() - 12.0);
    let boxes = [(at, g), (rest, rest_g)];
    let both = !boxes[0].0.expand(3.0).intersects(boxes[1].0) && dur > 0.0;
    for (b, g) in boxes.into_iter().take(if both { 2 } else { 1 }) {
        p.rect_filled(b, theme::RADIUS as f32, pal.overlay);
        p.galley(b.min + vec2(3.0, 0.0), g, pal.overlay_text);
    }
    if dur <= 0.0 || !(r.dragged() || r.clicked() || r.drag_started()) {
        return None;
    }
    Some((t_at(r.interact_pointer_pos()?.x), r.dragged()))
}

/// Cue points: previous, set one at the playhead, next, then a button each
/// (click: jump; right-click: rename, move here, delete). Returns where to
/// jump. `addr`: the clip's control address (keyboard / MIDI learn targets).
fn cue_row(
    ui: &mut egui::Ui,
    cues: &mut Vec<lavmfx_core::cues::Cue>,
    pos: f64,
    playing: bool,
    addr: &str,
) -> Option<f64> {
    use lavmfx_core::cues;
    let learn = |ui: &egui::Ui, r: &egui::Response, tail: String| {
        learn_target(ui, r.rect, LearnTarget::Address(format!("{addr}/cues/{tail}")));
    };
    let mut jump = None;
    let mut remove = None;
    let mut move_here = None;
    ui.horizontal_wrapped(|ui| {
        let some = playing && !cues.is_empty();
        let r = small_button(ui, "◀", 18.0, some, "Previous cue point");
        learn(ui, &r, "prev".into());
        if r.clicked() {
            jump = cues::prev(cues, pos).map(|c| c.time);
        }
        let r = small_button(ui, "+ Cue", 44.0, playing, "Set a cue point at the playhead");
        learn(ui, &r, "add".into());
        if r.clicked() {
            cues::add(cues, pos);
        }
        let r = small_button(ui, "▶", 18.0, some, "Next cue point");
        learn(ui, &r, "next".into());
        if r.clicked() {
            jump = cues::next(cues, pos).map(|c| c.time);
        }
        for (i, c) in cues.iter_mut().enumerate() {
            let tip = if playing {
                "click: jump there; right-click: rename, move, delete"
            } else {
                "play the clip to jump"
            };
            let hover = format!("{} · {} ({tip})", c.name, fmt_clock(c.time));
            let r = small_button(ui, &format!("{}", i + 1), 22.0, playing, &hover);
            learn(ui, &r, format!("{}/jump", i + 1));
            if r.clicked() {
                jump = Some(c.time);
            }
            r.context_menu(|ui| {
                ui.add(egui::TextEdit::singleline(&mut c.name).desired_width(120.0));
                let b = egui::Button::new("Move to the playhead");
                if ui.add_enabled(playing, b).clicked() {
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

/// Blend mode and how the picture fits the composition.
fn picture_row(ui: &mut egui::Ui, clip: &mut lavmfx_core::Clip, ids: &mut lavmfx_core::IdGen, wide: bool) {
    const FITS: [(&str, i32, f32, &str); 4] = [
        ("Fit", 1, 30.0, "Fit inside the composition, letterboxed"),
        ("Fill", 0, 30.0, "Fill the composition, crop the overflow"),
        ("Stretch", 2, 48.0, "Stretch to the composition (ignores aspect)"),
        ("Orig", 3, 34.0, "Original size: 1 clip pixel = 1 composition pixel"),
    ];
    let clip_id = clip.id;
    if clip.video.is_none() {
        return;
    }
    ui.horizontal(|ui| {
        let fits: f32 = if wide {
            FITS.iter().map(|f| f.2 + GAP).sum()
        } else {
            70.0 + GAP
        };
        let w = ui.available_width() - fits;
        if let Some(b) = clip.blend_mode_mut(ids) {
            let ready =
                |m: &str| m == lavmfx_core::mix::LAYER_DETERMINED_BLEND || lavmfx_core::mix::shader_blend(m).is_some();
            widgets::named_combo(ui, ("clipblend", clip_id), "blend", "Blend mode", b, ready, w);
        }
        let Some(v) = clip.video.as_mut() else { return };
        if !wide {
            choice_cell(
                ui,
                ("clipfit", clip_id),
                "",
                "Size in the composition",
                &mut v.resize,
                70.0,
            );
            return;
        }
        let r = ui.horizontal(|ui| {
            for (label, i, w, hover) in FITS {
                let b = egui::Button::new(RichText::new(label).small()).selected(v.resize.index == i);
                let r = ui.add_sized([w, theme::ROW_H], b).on_hover_text(hover);
                if r.clicked() {
                    v.resize.select(i as usize);
                }
            }
        });
        learn_target(ui, r.response.rect, LearnTarget::Param(v.resize.id));
    });
}

/// What the layer's autopilot does after this clip.
fn autopilot_row(ui: &mut egui::Ui, clip: &mut lavmfx_core::Clip, ids: &mut lavmfx_core::IdGen) {
    let clip_id = clip.id;
    let ap = clip.autopilot_mut(ids);
    ui.horizontal(|ui| {
        let hover = "Autopilot: what the layer does after this clip";
        let w = (ui.available_width() - 132.0).max(60.0);
        choice_cell(ui, ("ap-action", clip_id), "then", hover, &mut ap.action, w);
        let hover = "How many times the clip plays before the layer's autopilot moves on \
                     (a still image plays 4 beats each time). The change waits for the next bar.";
        ui.add_space(3.0);
        widgets::count_field(ui, "loops", &mut ap.loops, hover);
    });
    param_inputs(ui, &mut ap.loops);
}

/// Buttons after a length: − + (Shift: fine), /2 and *2. The new length.
fn length_buttons(ui: &mut egui::Ui, cur: f64, step: f64, what: &str) -> Option<f64> {
    let step = if ui.input(|i| i.modifiers.shift) {
        step / 10.0
    } else {
        step
    };
    let mut to = None;
    for (text, v, hover) in [
        ("−", cur - step, format!("Shorter by {step} {what}")),
        ("+", cur + step, format!("Longer by {step} {what}")),
        ("/2", cur / 2.0, "Half as long (plays twice as fast)".into()),
        ("*2", cur * 2.0, "Twice as long (plays half as fast)".into()),
    ] {
        if small_button(ui, text, SMALL_W, true, &hover).clicked() {
            to = Some(v);
        }
    }
    to.filter(|v| *v > 0.0)
}

/// How long one pass takes at speed 1, for clips that aren't timed by a file
/// (a still, a generator). A video or sound has its file's length and is
/// timed with Speed: the row only shows when it was given another one (older
/// saves, REST), with a button back. `snap` goes at the row's end; it comes
/// back when there is no row.
fn duration_row<'a>(
    ui: &mut egui::Ui,
    file_dur: f64,
    duration: &mut lavmfx_core::RangeParam,
    timed_file: bool,
    snap: Option<&'a mut lavmfx_core::ChoiceParam>,
    clip_id: Id,
) -> Option<&'a mut lavmfx_core::ChoiceParam> {
    if file_dur <= 0.0 {
        return snap;
    }
    if duration.value <= 0.0 {
        duration.set(file_dur);
    }
    if timed_file && (duration.value - file_dur).abs() < 1e-3 {
        return snap;
    }
    let fill = snap.is_some();
    let body = |ui: &mut egui::Ui| {
        let cur = duration.value;
        let mut d = cur;
        let field = egui::DragValue::new(&mut d)
            .range(0.001..=604_800.0)
            .speed(0.01)
            .prefix("Duration ")
            .suffix(" s")
            .max_decimals(3);
        let r = ui
            .add_sized([118.0, theme::ROW_H], field)
            .on_hover_text("Time one pass takes at speed 1 (right-click: the usual length)");
        if r.secondary_clicked() {
            d = file_dur;
        }
        if let Some(v) = length_buttons(ui, cur, 0.1, "s") {
            d = v;
        }
        if timed_file && small_button(ui, "File length", 60.0, true, "Back to the file's own length").clicked() {
            d = file_dur;
        }
        if (d - cur).abs() > 1e-9 {
            duration.set(d.max(0.001));
        }
        if let Some(p) = snap {
            snap_cell(ui, p, clip_id, ui.available_width());
        }
    };
    // Beat Snap fills the row; a wrapped one would say it has endless room.
    if fill {
        ui.horizontal(body);
    } else {
        ui.horizontal_wrapped(body);
    }
    None
}

/// SMPTE transport: the timecode at which the clip is at its start (typed or
/// dragged as HH:MM:SS:FF; "Now" = the input's current timecode).
fn smpte_offset_row(
    ui: &mut egui::Ui,
    off: &mut lavmfx_core::RangeParam,
    fps: lavmfx_core::timecode::Fps,
    now: Option<lavmfx_core::timecode::TimecodeNow>,
) {
    use lavmfx_core::timecode::Timecode;
    ui.horizontal(|ui| {
        let mut v = off.value;
        let field = egui::DragValue::new(&mut v)
            .range(off.min..=off.max)
            .speed(1.0 / fps.rate())
            .prefix("Offset ")
            .custom_formatter(move |s, _| Timecode::from_seconds(s, fps).display(fps))
            .custom_parser(move |t| {
                Timecode::parse(t)
                    .filter(|tc| tc.is_valid(fps))
                    .map(|tc| tc.seconds(fps))
            });
        let r = ui
            .add_sized([130.0, theme::ROW_H], field)
            .on_hover_text("Timecode at which the clip starts (type HH:MM:SS:FF or drag)");
        if r.changed() {
            off.set(v);
        }
        let hover = "Start the clip at the current timecode";
        if small_button(ui, "Now", 34.0, now.is_some(), hover).clicked()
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
            ui.add(egui::Label::new(RichText::new(text).small().weak()).truncate());
        }
    });
}

/// Seconds one pass takes at `speed` (`None` when it never ends or there is
/// no length to go by). `file_s`: the whole file, `played_s`: its played part.
fn pass_seconds(length: &Length<'_>, file_s: f64, played_s: f64, bpm: f64, speed: f64) -> Option<f64> {
    let rate = speed
        * match length {
            Length::Seconds(d) if d.value > 0.0 && file_s > 0.0 => file_s / d.value,
            Length::Seconds(_) => 1.0,
            Length::Beats(f) => beats_rate(f, played_s, bpm),
        };
    (played_s > 0.0 && rate > 0.0).then(|| played_s / rate)
}

/// How fast BPM Sync plays the clip at speed 1.
fn beats_rate(f: &SyncFields<'_>, played_s: f64, bpm: f64) -> f64 {
    if f.mode.value == "BPM" {
        bpm / f.bpm.as_ref().map_or(120.0, |b| b.value).max(1e-3)
    } else if played_s > 0.0 {
        played_s / (f.beats.value * 60.0 / bpm.max(1e-3))
    } else {
        1.0
    }
}

/// BPM Sync: the loop's beats or the clip's own BPM, what sets the length,
/// and Beat Loop (only Off works yet).
fn beats_rows(ui: &mut egui::Ui, f: SyncFields<'_>, played_s: f64, bpm: f64, clip_id: Id, wide: bool) {
    let rate = beats_rate(&f, played_s, bpm);
    let means = format!("{rate:.2}× at {bpm:.1} BPM");
    let by_bpm = f.mode.value == "BPM";
    let SyncFields {
        beats,
        mode,
        bpm: own,
        beatloop,
    } = f;
    let mut lists = |ui: &mut egui::Ui| {
        let w = (ui.available_width() - GAP) / 2.0;
        let hover = "Sync mode: the loop lasts a number of beats, or the clip has a tempo of its own";
        choice_cell(ui, ("syncmode", clip_id), "sync", hover, mode, w);
        widgets::named_combo(
            ui,
            ("beatloop", clip_id),
            "loop",
            "Beat Loop",
            beatloop,
            |m| m == "Off",
            w,
        );
    };
    let mut own = own.as_mut().filter(|_| by_bpm);
    let mut length = |ui: &mut egui::Ui| {
        if let Some(p) = own.as_deref_mut() {
            let hover = format!("Tempo the clip was made at; it plays at composition BPM ÷ clip BPM: {means}");
            let w = if wide {
                ui.available_width() * 0.5
            } else {
                ui.available_width()
            };
            cell(ui, w, |ui| param_cell(ui, "Clip BPM", p, &hover, false, ""));
            return;
        }
        let mut v = beats.value;
        let field = egui::DragValue::new(&mut v)
            .range(beats.min..=beats.max)
            .speed(0.1)
            .prefix("Beats ")
            .max_decimals(3);
        ui.add_sized([80.0, theme::ROW_H], field)
            .on_hover_text(format!("The clip plays in this many beats: {means}"));
        if let Some(n) = length_buttons(ui, beats.value, 1.0, "beats") {
            v = n;
        }
        if v != beats.value && v > 0.0 {
            beats.set(v);
        }
    };
    if wide {
        ui.horizontal(|ui| {
            length(ui);
            lists(ui);
        });
    } else {
        ui.horizontal(length);
        ui.horizontal(lists);
    }
    if let Some(p) = own {
        param_inputs(ui, p);
    }
}

/// Play mode Random: how often it jumps, how far, and how unevenly.
/// `len` = seconds of file the clip plays.
fn random_rows(ui: &mut egui::Ui, r: &mut lavmfx_core::model::RandomControls, len: f64, wide: bool) {
    let (Some(interval), Some(distance), Some(randomness)) = (&mut r.interval, &mut r.distance, &mut r.randomness)
    else {
        return;
    };
    let beats = interval.view.as_ref().and_then(|v| v.display_units) == Some(lavmfx_core::DisplayUnits::Beats);
    let every = match interval.value {
        v if v <= 0.0 => "every frame",
        _ if beats => "beats",
        _ => "",
    };
    let far = if len > 0.0 {
        format!("{:.2} s", distance.value * len * 0.5)
    } else {
        String::new()
    };
    let mut cells = [
        (
            "Interval",
            interval,
            every,
            "Time from one jump to the next; the clip plays on in between. 0 jumps every frame, without sound",
        ),
        (
            "Distance",
            distance,
            far.as_str(),
            "How far it jumps from where it is. 100 % reaches the whole clip: half of it either way, \
             going round at its ends",
        ),
        (
            "Random",
            randomness,
            "",
            "0 %: every jump is the full Distance onward. 50 %: any length up to it, onward. \
             100 %: any length, onward or back",
        ),
    ];
    if wide {
        ui.horizontal(|ui| {
            let w = (ui.available_width() - 2.0 * GAP) / 3.0;
            for (name, p, note, hover) in &mut cells {
                cell(ui, w, |ui| param_cell(ui, name, p, hover, false, note));
            }
        });
    }
    for (name, p, note, hover) in &mut cells {
        if !wide {
            param_cell(ui, name, p, hover, *name == "Interval", note);
        }
        param_inputs(ui, p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The note on Speed: one pass of the played part, at the speed it plays.
    #[test]
    fn a_pass_lasts_what_the_transport_makes_of_it() {
        let mut ids = lavmfx_core::IdGen::default();
        let mut d = lavmfx_core::RangeParam::new(ids.alloc(), 0.0, 1e6, 8.0);
        let pass = |d: &mut lavmfx_core::RangeParam, played, speed| {
            pass_seconds(&Length::Seconds(d), 8.0, played, 120.0, speed)
        };
        assert_eq!(pass(&mut d, 8.0, 1.0), Some(8.0));
        assert_eq!(pass(&mut d, 4.0, 2.0), Some(2.0), "trimmed to half, twice as fast");
        assert_eq!(pass(&mut d, 8.0, 0.0), None, "never ends");
        d.set(4.0);
        assert_eq!(pass(&mut d, 8.0, 1.0), Some(4.0), "given another length");

        let mut t = lavmfx_core::TransportBpmSync::new(&mut ids, 8.0, 8.0);
        let c = &mut t.controls;
        let sync = Length::Beats(SyncFields {
            beats: &mut c.duration,
            mode: &mut c.syncmode,
            bpm: &mut c.bpm,
            beatloop: &mut c.beatloop,
        });
        // 8 beats at 120 BPM last 4 s, however long the file is.
        assert_eq!(pass_seconds(&sync, 8.0, 8.0, 120.0, 1.0), Some(4.0));
        assert_eq!(pass_seconds(&sync, 8.0, 2.0, 120.0, 2.0), Some(2.0));
    }
}

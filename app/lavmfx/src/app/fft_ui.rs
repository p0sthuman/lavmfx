//! Audio analysis: the spectrum with its Low / Mid / High tracks and the FFT
//! input settings. The External FFT panel has them all; Preferences › Audio
//! picks the input and its level.

use eframe::egui::{self, Color32, RichText, pos2, vec2};
use std::sync::Arc;

use lavmfx_core::fft::{self, Spectrum, Track, TrackId, Tracks};
use lavmfx_core::signal::{Signals, fft_id};

use super::{prefs, theme};

/// Input gain range (log).
pub const GAIN_MIN: f64 = 0.1;
pub const GAIN_MAX: f64 = 40.0;
/// Height of the frequency axis under a spectrum.
pub const AXIS_H: f32 = 14.0;
/// Height of the [`height_handle`].
pub const HANDLE_H: f32 = 8.0;
/// Least and most height the handle gives the spectrum.
const SPECTRUM_H: std::ops::RangeInclusive<f32> = 60.0..=1200.0;

/// A handle to drag for the spectrum's height (`h` now): the new height
/// while dragged, `Some(None)` on a double-click (back to filling the panel).
pub fn height_handle(ui: &mut egui::Ui, h: f32) -> Option<Option<f32>> {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), HANDLE_H), egui::Sense::click_and_drag());
    let r = r
        .on_hover_cursor(egui::CursorIcon::ResizeVertical)
        .on_hover_text("Drag: the spectrum's height. Double-click: fill the panel again");
    let pal = theme::cur();
    let grip = if r.hovered() || r.dragged() {
        pal.text
    } else {
        pal.text_weak
    };
    let c = rect.center();
    for dy in [-1.5, 1.5] {
        ui.painter().line_segment(
            [pos2(c.x - 16.0, c.y + dy), pos2(c.x + 16.0, c.y + dy)],
            egui::Stroke::new(1.0, grip),
        );
    }
    if r.double_clicked() {
        return Some(None);
    }
    let dy = r.drag_delta().y;
    (r.dragged() && dy != 0.0).then(|| Some((h + dy).clamp(*SPECTRUM_H.start(), *SPECTRUM_H.end())))
}
/// Least room between two of its labels.
const AXIS_LABEL_GAP: f32 = 26.0;

/// Spectrum bars in `rect`; bands below `thr` (the global threshold) are dim.
pub fn spectrum(ui: &egui::Ui, rect: egui::Rect, s: &Spectrum, thr: f64) {
    ui.painter_at(rect).rect_filled(rect, 2.0, theme::cur().field);
    columns(&ui.painter_at(rect), rect);
    bars(ui, rect, s, thr);
}

/// The bands as faint columns, full height, for the bars to rise in. Left out
/// where they'd be too thin to tell apart (the toolbar's meter).
pub fn columns(painter: &egui::Painter, rect: egui::Rect) {
    let w = rect.width() / fft::BANDS as f32;
    if w < 4.0 {
        return;
    }
    let col = theme::cur().accent.gamma_multiply(0.12);
    for i in 0..fft::BANDS {
        let x = rect.left() + i as f32 * w;
        let column = egui::Rect::from_x_y_ranges(x + 0.5..=x + w - 0.5, rect.top() + 1.0..=rect.bottom() - 1.0);
        painter.rect_filled(column, 0.0, col);
    }
}

/// The bars and threshold line of [`spectrum`], without its background.
fn bars(ui: &egui::Ui, rect: egui::Rect, s: &Spectrum, thr: f64) {
    let pal = theme::cur();
    let color = pal.accent;
    let painter = ui.painter_at(rect);
    let w = rect.width() / s.len() as f32;
    for (i, v) in s.iter().enumerate() {
        let h = v.clamp(0.0, 1.0) * (rect.height() - 2.0);
        let x = rect.left() + i as f32 * w;
        let col = if f64::from(*v) < thr {
            color.gamma_multiply(0.35)
        } else {
            color
        };
        painter.rect_filled(
            egui::Rect::from_min_max(
                pos2(x + 0.5, rect.bottom() - 1.0 - h),
                pos2(x + w - 0.5, rect.bottom() - 1.0),
            ),
            0.0,
            col,
        );
    }
    if thr > 0.0 {
        // Dashed threshold line, as on the FFT controls' meter.
        let y = rect.bottom() - 1.0 - thr.clamp(0.0, 1.0) as f32 * (rect.height() - 2.0);
        let mut x = rect.left();
        while x < rect.right() {
            painter.line_segment(
                [pos2(x, y), pos2((x + 4.0).min(rect.right()), y)],
                egui::Stroke::new(1.0, pal.text),
            );
            x += 7.0;
        }
    }
}

/// The frequency axis, a row as wide as the panel.
pub fn axis(ui: &mut egui::Ui) {
    let pal = theme::cur();
    let (axis, _) = ui.allocate_exact_size(vec2(ui.available_width(), AXIS_H), egui::Sense::hover());
    // Narrow panel: a label that would touch the one before it is left out.
    let mut last_x = f32::NEG_INFINITY;
    for (f, label) in [
        (50.0, "50"),
        (100.0, "100"),
        (200.0, "200"),
        (500.0, "500"),
        (1000.0, "1k"),
        (2000.0, "2k"),
        (5000.0, "5k"),
        (10_000.0, "10k"),
    ] {
        let x = axis.left() + fft::pos_of(f) as f32 * axis.width();
        if x - last_x < AXIS_LABEL_GAP || x > axis.right() - AXIS_LABEL_GAP / 2.0 {
            continue;
        }
        last_x = x;
        ui.painter().text(
            pos2(x, axis.center().y),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(10.0),
            pal.text_weak,
        );
    }
}

/// `f` as text: "46 Hz", "3.8 kHz".
pub fn hz(f: f64) -> String {
    if f < 1000.0 {
        format!("{f:.0} Hz")
    } else {
        format!("{:.1} kHz", f / 1000.0)
    }
}

/// Once a frame, before the panels: the tracks, for parameter rows.
pub fn publish(ctx: &egui::Context, tracks: Tracks) {
    ctx.data_mut(|d| d.insert_temp(tracks_key(), Arc::new(tracks)));
}

/// The tracks last [`publish`]ed.
pub fn tracks(ctx: &egui::Context) -> Arc<Tracks> {
    ctx.data(|d| d.get_temp(tracks_key())).unwrap_or_default()
}

fn tracks_key() -> egui::Id {
    egui::Id::unique("lavmfx-fft-tracks")
}

/// "Low · 46 Hz (20 Hz – 243 Hz)".
pub fn describe(name: &str, t: &Track) -> String {
    let (lo, hi) = t.range();
    format!(
        "{name} · {} ({} – {})",
        hz(fft::freq_at(t.centre)),
        hz(fft::freq_at(lo)),
        hz(fft::freq_at(hi))
    )
}

/// A track's hump over `rect` (the whole axis), filled and outlined.
pub fn hump(painter: &egui::Painter, rect: egui::Rect, t: &Track, fill: Color32, line: Color32) {
    const N: usize = 48;
    let (lo, hi) = t.range();
    let mut mesh = egui::Mesh::default();
    let mut top = Vec::with_capacity(N + 1);
    for i in 0..=N {
        let x = lo + (hi - lo) * i as f64 / N as f64;
        let px = rect.left() + x as f32 * rect.width();
        let at = pos2(px, rect.bottom() - t.weight(x) as f32 * (rect.height() - 2.0));
        mesh.colored_vertex(at, fill);
        mesh.colored_vertex(pos2(px, rect.bottom()), fill);
        top.push(at);
        if i > 0 {
            let k = 2 * i as u32;
            mesh.add_triangle(k - 2, k - 1, k);
            mesh.add_triangle(k - 1, k, k + 1);
        }
    }
    painter.add(mesh);
    painter.add(egui::Shape::line(top, egui::Stroke::new(1.0, line)));
}

/// The track a press at `x` (0..1) grabs: of those under it the one with the
/// nearest middle, else simply the nearest.
fn grabbed(tracks: &Tracks, x: f64) -> TrackId {
    let far = |t: &Track| (t.weight(x) <= 0.0, (t.centre - x).abs());
    tracks
        .list()
        .into_iter()
        .min_by(|a, b| far(a.2).partial_cmp(&far(b.2)).unwrap_or(std::cmp::Ordering::Equal))
        .map_or(TrackId::Low, |(id, _, _)| id)
}

/// The spectrum with the tracks on it, `height` high: drag a
/// track left / right to tune it, up / down to make it wider / narrower
/// (Shift: fine), double-click or right-click it to reset it.
pub fn track_editor(ui: &mut egui::Ui, height: f32, s: &Spectrum, thr: f64, tracks: &mut Tracks, bus: &Signals) {
    let pal = theme::cur();
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), height), egui::Sense::click_and_drag());
    let x_at = |p: egui::Pos2| f64::from((p.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0);
    let key = r.id.with("track");
    let held: Option<TrackId> = ui.data(|d| d.get_temp(key));
    if r.drag_started()
        && let Some(p) = ui.input(|i| i.pointer.press_origin())
    {
        let t = grabbed(tracks, x_at(p));
        ui.data_mut(|d| d.insert_temp(key, t));
    }
    let hot = if r.dragged() {
        ui.data(|d| d.get_temp(key)).or(held)
    } else {
        r.hover_pos().map(|p| grabbed(tracks, x_at(p)))
    };
    if let Some(p) = hot
        && let Some(t) = tracks.get_mut(p)
    {
        if r.dragged() {
            let fine = if ui.input(|i| i.modifiers.shift) { 0.1 } else { 1.0 };
            let d = r.drag_delta();
            *t = t.moved(
                f64::from(d.x / rect.width().max(1.0)) * fine,
                f64::from(-d.y / rect.height().max(1.0)) * fine,
            );
        } else if r.double_clicked() || r.secondary_clicked() {
            // Low, Mid and High: back to their place; one of the user's own:
            // its first width. Gain, Smooth and Fall have their own boxes.
            let to = Tracks::default().get(p).copied().unwrap_or(Track {
                width: Tracks::NEW_WIDTH,
                ..*t
            });
            *t = Track {
                gain: t.gain,
                smooth: t.smooth,
                fall: t.fall,
                ..to
            };
        }
        ui.ctx().set_cursor_icon(egui::CursorIcon::Move);
    }

    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 2.0, pal.field);
    columns(&painter, rect);
    for (p, _, t) in tracks.list() {
        let on = hot == Some(p);
        let tone = if on { 0.34 } else { 0.16 };
        let line = if on { pal.text_strong } else { pal.text_weak };
        hump(&painter, rect, t, pal.text_strong.gamma_multiply(tone), line);
    }
    bars(ui, rect, s, thr);
    // Each track's level (what a parameter following it reads) as a line
    // across its middle half, like the output line under a parameter, and
    // its name on top.
    let mut names: Vec<egui::Rect> = Vec::new();
    for (p, name, t) in tracks.list() {
        let x = |v: f64| rect.left() + v.clamp(0.0, 1.0) as f32 * rect.width();
        let (a, b) = (x(t.centre - t.width / 4.0), x(t.centre + t.width / 4.0));
        let y = rect.bottom() - 1.0 - bus.output(fft_id(p)).unwrap_or(0.0) as f32 * (rect.height() - 2.0);
        painter.line_segment([pos2(a, y), pos2(b, y)], egui::Stroke::new(2.0, pal.text_strong));
        let g = painter.layout_no_wrap(name.into(), egui::FontId::proportional(12.0), pal.text_strong);
        let half = g.size().x / 2.0 + 3.0;
        let mid = x(t.centre).clamp(rect.left() + half, (rect.right() - half).max(rect.left() + half));
        // Under a name that's there already, when tracks lie close.
        let mut at = egui::Rect::from_min_size(pos2(mid - g.size().x / 2.0, rect.top() + 4.0), g.size());
        while names.iter().any(|n| n.expand2(vec2(3.0, -1.0)).intersects(at)) {
            at = at.translate(vec2(0.0, g.size().y));
        }
        names.push(at);
        painter.galley(at.min, g, pal.text_strong);
    }
    if let Some((_, name, t)) = hot.and_then(|p| tracks.list().into_iter().find(|t| t.0 == p)) {
        let text = format!(
            "{}\nDrag left / right: frequency · up / down: width (Shift: fine) · double-click: reset\n\
             Every parameter set to this track follows it",
            describe(name, t)
        );
        r.on_hover_ui(|ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            for l in text.lines() {
                ui.label(l);
            }
        });
    }
    ui.ctx().request_repaint();
}

/// Height of one of the [`track_rows`].
const ROW_H: f32 = 20.0;

/// Height of the [`track_rows`] of `n` tracks.
pub fn rows_height(ui: &egui::Ui, n: usize) -> f32 {
    (n as f32 + 1.0) * (ROW_H + ui.spacing().item_spacing.y)
}

/// What [`track_rows`] asks for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TrackEdit {
    Add,
    Remove(TrackId),
}

/// "+ Track", then a row per track: its ≡ to drag onto parameters, name (the
/// user's own: double-click renames), level now, gain, smooth, fall, and how many
/// controls follow it.
pub fn track_rows(
    ui: &mut egui::Ui,
    tracks: &mut Tracks,
    bus: &Signals,
    used: impl Fn(TrackId) -> usize,
) -> Option<TrackEdit> {
    let pal = theme::pal(ui);
    let mut edit = None;
    let room = tracks.custom.len() < Tracks::MAX_CUSTOM;
    let add = ui.horizontal(|ui| {
        ui.set_min_height(ROW_H);
        ui.add_enabled(room, egui::Button::new(RichText::new("+ Track").small()))
            .on_hover_text("Add a track of your own, e.g. for the kick or the voice: drag it on the spectrum")
            .on_disabled_hover_text(format!("{} is the most", Tracks::MAX_CUSTOM))
            .clicked()
    });
    if add.inner {
        edit = Some(TrackEdit::Add);
    }
    // The names over the boxes go in once the rows show where those are.
    let head = add.response.rect;
    let mut columns = None;
    let ids: Vec<(TrackId, String)> = tracks.list().iter().map(|t| (t.0, t.1.to_owned())).collect();
    for (id, name) in ids {
        let signal = fft_id(id);
        let users = used(id);
        ui.horizontal(|ui| {
            ui.set_min_height(ROW_H);
            ui.spacing_mut().item_spacing.x = 4.0;
            let follow = match users {
                0 => "Nothing follows it yet".to_owned(),
                1 => "1 control follows it".to_owned(),
                n => format!("{n} controls follow it"),
            };
            super::signals_ui::drag_handle(
                ui,
                signal,
                &bus.name_of(signal).unwrap_or_else(|| name.clone()),
                &format!("Drag onto any slider, button, clip or parameter: it follows {name}\n{follow}"),
            );
            const NAME_W: f32 = 62.0;
            let custom = match id {
                TrackId::Custom(n) => tracks.custom.iter_mut().find(|c| c.id == n),
                _ => None,
            };
            if let Some(c) = custom {
                super::signals_ui::name_field(ui, bus, signal, &mut c.name, "track", NAME_W);
            } else {
                let label = egui::Label::new(RichText::new(&name).strong()).selectable(false);
                super::signals_ui::left_cell(ui, NAME_W, label);
            }
            // What's right of the name: level, gain, smooth, fall, users, ×.
            const GAIN_W: f32 = 48.0;
            const SMOOTH_W: f32 = 58.0;
            const FALL_W: f32 = 52.0;
            let room = ui.available_width() - GAIN_W - SMOOTH_W - FALL_W - 2.0 * 16.0 - 6.0 * 4.0;
            super::signals_ui::meter(ui, bus.output(signal).unwrap_or(0.0), false, room.max(24.0));
            if let Some(t) = tracks.get_mut(id) {
                ui.spacing_mut().interact_size.x = GAIN_W;
                let gain = egui::DragValue::new(&mut t.gain)
                    .range(0.0..=fft::GAIN_MAX)
                    .speed(0.01)
                    .custom_formatter(|v, _| format!("{v:.2}×"))
                    .custom_parser(number);
                let hover = format!(
                    "Gain of {name}, for everything that follows it (each parameter's own Gain comes on top)\n\
                     Drag, or click to type · right-click: reset"
                );
                let r = ui.add(gain).on_hover_text(hover);
                let gain_x = r.rect.left();
                if r.secondary_clicked() {
                    t.gain = 1.0;
                }
                ui.spacing_mut().interact_size.x = SMOOTH_W;
                // In seconds; stored on the scale of `smooth_time`.
                let smooth = egui::DragValue::from_get_set(|v: Option<f64>| {
                    if let Some(v) = v {
                        t.smooth = (v.max(0.0) / fft::SMOOTH_MAX_S).sqrt();
                    }
                    fft::smooth_time(t.smooth)
                })
                .range(0.0..=fft::smooth_time(fft::SMOOTH_UI_MAX))
                .speed(0.001)
                .custom_formatter(|v, _| if v < 0.0005 { "Off".into() } else { format!("{v:.3} s") })
                .custom_parser(number);
                let hover = format!(
                    "Smooth of {name}: evens out its level, up and down alike, for everything that follows it \
                     (each parameter's own Smooth comes on top)\nDrag, or click to type · right-click: off"
                );
                let r = ui.add(smooth).on_hover_text(hover);
                let smooth_x = r.rect.left();
                if r.secondary_clicked() {
                    t.smooth = 0.0;
                }
                ui.spacing_mut().interact_size.x = FALL_W;
                // In seconds; stored on the scale of `fall_time`.
                let fall = egui::DragValue::from_get_set(|v: Option<f64>| {
                    if let Some(v) = v {
                        t.fall = (v.max(0.0) / fft::FALL_MAX_S).sqrt();
                    }
                    fft::fall_time(t.fall)
                })
                .range(0.0..=fft::FALL_MAX_S)
                .speed(0.01)
                .custom_formatter(|v, _| if v < 0.005 { "Off".into() } else { format!("{v:.2} s") })
                .custom_parser(number);
                let hover = format!(
                    "Fall of {name}: jumps up at once, sinks back slowly (seconds from full to nothing), for everything \
                     that follows it (each parameter's own Fall comes on top)\nDrag, or click to type · right-click: off"
                );
                let r = ui.add(fall).on_hover_text(hover);
                columns = Some([(gain_x, "Gain"), (smooth_x, "Smooth"), (r.rect.left(), "Fall")]);
                if r.secondary_clicked() {
                    t.fall = 0.0;
                }
            }
            let n = if users > 0 { users.to_string() } else { String::new() };
            ui.add_sized(
                [16.0, 16.0],
                egui::Label::new(RichText::new(n).small().color(pal.text_weak)).selectable(false),
            )
            .on_hover_text(follow);
            if let TrackId::Custom(_) = id {
                use super::widgets::{Icon, icon_button};
                if icon_button(ui, Icon::Close, false, vec2(16.0, 16.0), true)
                    .on_hover_text("Remove this track (what follows it keeps this band as its own)")
                    .clicked()
                {
                    edit = Some(TrackEdit::Remove(id));
                }
            }
        });
    }
    if let Some(columns) = columns {
        for (x, text) in columns {
            let font = egui::TextStyle::Small.resolve(ui.style());
            let at = pos2(x, head.center().y);
            ui.painter()
                .text(at, egui::Align2::LEFT_CENTER, text, font, pal.text_weak);
        }
    }
    edit
}

/// Leading number of `t` ("2.5×", "-42 dB").
fn number(t: &str) -> Option<f64> {
    let t = t.trim().replace(',', ".");
    let end = t
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+')))
        .unwrap_or(t.len());
    t[..end].parse().ok()
}

/// How a setting's slider runs and reads.
#[derive(Clone, Copy)]
enum Setting {
    Gain,
    Threshold,
    Fan,
}

impl Setting {
    fn slider(self, v: &mut f64) -> egui::Slider<'_> {
        let off = |v: f64, t: String| if v <= 0.0 { "Off".to_owned() } else { t };
        match self {
            Setting::Gain => egui::Slider::new(v, GAIN_MIN..=GAIN_MAX)
                .logarithmic(true)
                .custom_formatter(|v, _| format!("{v:.2}×"))
                .custom_parser(number),
            Setting::Threshold => egui::Slider::new(v, 0.0..=0.95)
                .custom_formatter(move |v, _| off(v, format!("{:.0} dB", fft::DB_FLOOR * (1.0 - v))))
                .custom_parser(|t| Some(1.0 - number(t)? / fft::DB_FLOOR)),
            Setting::Fan => egui::Slider::new(v, 0.0..=1.0)
                .custom_formatter(move |v, _| off(v, format!("{:.0} %", v * 100.0)))
                .custom_parser(|t| Some(number(t)? / 100.0)),
        }
    }
}

/// The FFT input settings as rows: input device, channel, gain, threshold,
/// and with `tuning` fan noise. True when Refresh was clicked.
pub fn settings(
    ui: &mut egui::Ui,
    salt: &str,
    devs: &lavmfx_audio::Devices,
    a: &mut prefs::Audio,
    tuning: bool,
) -> bool {
    let mut refresh = false;
    let width = ui.available_width();
    egui::Grid::new(("fft-settings", salt))
        .num_columns(2)
        .min_col_width(60.0)
        .spacing([8.0, 4.0])
        .show(ui, |ui| {
            let name = |ui: &mut egui::Ui, t: &str| ui.label(RichText::new(t).weak());
            name(ui, "Input");
            // The menu leaves room for Refresh, so a narrow panel cuts the device name, not the button.
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 64.0).max(40.0);
                ui.allocate_ui(vec2(w, ui.spacing().interact_size.y), |ui| {
                    let default = devs.default_input.as_deref();
                    prefs::device_combo(
                        ui,
                        &format!("fft-dev-{salt}"),
                        &devs.inputs,
                        default,
                        &mut a.input_device,
                    );
                });
                refresh = ui
                    .small_button("Refresh")
                    .on_hover_text("List devices again and reopen the input")
                    .clicked();
            });
            ui.end_row();
            name(ui, "Channel");
            prefs::fft_input_combo(ui, salt, devs, a);
            ui.end_row();
            // Slider + its value fit what the names leave of a narrow panel (a
            // grid cell only knows its column's width so far).
            ui.spacing_mut().slider_width = (width - 140.0).clamp(40.0, 260.0);
            let row = |ui: &mut egui::Ui, label: &str, v: &mut f64, default: f64, kind: Setting, hover: &str| {
                name(ui, label).on_hover_text(hover);
                let hover = format!("{hover}\nRight-click: reset");
                if ui.add(kind.slider(v)).on_hover_text(hover).secondary_clicked() {
                    *v = default;
                }
                ui.end_row();
            };
            row(
                ui,
                "Gain",
                &mut a.fft_gain,
                1.0,
                Setting::Gain,
                "Level of the FFT input",
            );
            row(
                ui,
                "Threshold",
                &mut a.fft_threshold,
                0.0,
                Setting::Threshold,
                "Quieter sound (ambient noise) is ignored by every FFT-driven parameter; the same knob as THRESH in the toolbar",
            );
            if !tuning {
                return;
            }
            row(
                ui,
                "Fan noise",
                &mut a.fan_noise,
                0.0,
                Setting::Fan,
                "Removes steady noise (laptop fans, hum) from the input: the quietest level of each band over the \
                 last seconds is learned and gated out. Sounds held longer than about 4 s get weaker",
            );
        });
    refresh
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_grabs_the_track_under_it() {
        let mut t = Tracks::default();
        assert_eq!(grabbed(&t, 0.0), TrackId::Low);
        assert_eq!(grabbed(&t, 0.5), TrackId::Mid);
        assert_eq!(grabbed(&t, 1.0), TrackId::High);
        // Under a wide track, though the middle of a narrow one is nearer.
        t.mid = Track {
            centre: 0.5,
            width: 0.06,
            gain: 1.0,
            smooth: 0.0,
            fall: 0.0,
        };
        t.high.width = 1.2;
        assert_eq!(grabbed(&t, 0.6), TrackId::High);
        // Under none: the nearest.
        t.high.width = 0.06;
        assert_eq!(grabbed(&t, 0.6), TrackId::Mid);
    }

    #[test]
    fn typed_settings() {
        assert_eq!(number(" 2,5×"), Some(2.5));
        assert_eq!(number("-42 dB"), Some(-42.0));
        assert_eq!(number("Off"), None);
    }

    /// Dragging in the editor: right and up = higher and wider, only the
    /// track grabbed; a double-click puts it back.
    #[test]
    fn dragging_tunes_a_track() {
        let ctx = egui::Context::default();
        let mut tracks = Tracks::default();
        let before = tracks.clone();
        let mut t = 0.0;
        let mut frame = |at: egui::Pos2, press: Option<bool>, tracks: &mut Tracks| {
            t += 1.0 / 60.0;
            let mut events = vec![egui::Event::PointerMoved(at)];
            events.extend(press.map(|pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            }));
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 200.0))),
                time: Some(t),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                track_editor(ui, 150.0, &fft::SILENT, 0.0, tracks, &Signals::default())
            });
            out.textures_delta.clear();
        };
        let (a, b) = (pos2(60.0, 100.0), pos2(140.0, 80.0));
        frame(a, None, &mut tracks);
        frame(a, Some(true), &mut tracks);
        for k in 1..=5 {
            frame(a.lerp(b, k as f32 / 5.0), None, &mut tracks);
        }
        frame(b, Some(false), &mut tracks);
        assert!(tracks.low.centre > before.low.centre + 0.1, "{tracks:?}");
        assert!(tracks.low.width > before.low.width + 0.05, "{tracks:?}");
        assert_eq!((tracks.mid, tracks.high), (before.mid, before.high));
    }
}

//! Audio analysis: the spectrum with its Low / Mid / High tracks and the FFT
//! input settings. The External FFT panel has them all; Preferences › Audio
//! picks the input and its level.

use eframe::egui::{self, Color32, RichText, pos2, vec2};
use lavmfx_core::fft::{self, FftBand, Preset, Spectrum, Track, Tracks};

use super::{prefs, theme};

/// Input gain range (log).
pub const GAIN_MIN: f64 = 0.1;
pub const GAIN_MAX: f64 = 40.0;
/// Height of the frequency axis under a spectrum.
pub const AXIS_H: f32 = 14.0;
/// Least room between two of its labels.
const AXIS_LABEL_GAP: f32 = 26.0;
/// Width of a track's level meter.
const METER_W: f32 = 7.0;

/// Spectrum bars in `rect`; bands below `thr` (the global threshold) are dim.
pub fn spectrum(ui: &egui::Ui, rect: egui::Rect, s: &Spectrum, thr: f64) {
    spectrum_in(ui, rect, s, thr, theme::cur().accent);
}

/// [`spectrum`] with bars in `color`.
fn spectrum_in(ui: &egui::Ui, rect: egui::Rect, s: &Spectrum, thr: f64, color: Color32) {
    let pal = theme::cur();
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 2.0, pal.field);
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

/// "Low · 46 Hz (20 Hz – 243 Hz)".
pub fn describe(p: Preset, t: &Track) -> String {
    let name = Preset::ALL.iter().find(|(q, _, _)| *q == p).map_or("", |(_, _, n)| n);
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
fn grabbed(tracks: &Tracks, x: f64) -> Preset {
    let far = |p: Preset| {
        let t = tracks.get(p);
        (t.weight(x) <= 0.0, (t.centre - x).abs())
    };
    let mut all = Preset::ALL.map(|(p, _, _)| p);
    all.sort_by(|a, b| far(*a).partial_cmp(&far(*b)).unwrap_or(std::cmp::Ordering::Equal));
    all[0]
}

/// The spectrum with the Low / Mid / High tracks on it, `height` high: drag a
/// track left / right to tune it, up / down to make it wider / narrower
/// (Shift: fine), double-click or right-click it to reset it.
pub fn track_editor(ui: &mut egui::Ui, height: f32, s: &Spectrum, thr: f64, tracks: &mut Tracks) {
    let pal = theme::cur();
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), height), egui::Sense::click_and_drag());
    let x_at = |p: egui::Pos2| f64::from((p.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0);
    let key = r.id.with("track");
    let held: Option<Preset> = ui.data(|d| d.get_temp(key));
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
    if let Some(p) = hot {
        let t = tracks.get_mut(p);
        if r.dragged() {
            let fine = if ui.input(|i| i.modifiers.shift) { 0.1 } else { 1.0 };
            let d = r.drag_delta();
            *t = t.moved(
                f64::from(d.x / rect.width().max(1.0)) * fine,
                f64::from(-d.y / rect.height().max(1.0)) * fine,
            );
        } else if r.double_clicked() || r.secondary_clicked() {
            *t = *Tracks::default().get(p);
        }
        ui.ctx().set_cursor_icon(egui::CursorIcon::Move);
    }

    // Quieter bars: the tracks' own meters stand out on them.
    spectrum_in(ui, rect, s, thr, pal.field.lerp_to_gamma(pal.accent, 0.5));
    let painter = ui.painter_at(rect);
    let gated = fft::gate_spectrum(s, thr);
    for (p, _, name) in Preset::ALL {
        let t = tracks.get(p);
        let on = hot == Some(p);
        let tone = if on { 0.34 } else { 0.16 };
        let line = if on { pal.text_strong } else { pal.text_weak };
        hump(&painter, rect, t, pal.text_strong.gamma_multiply(tone), line);
        // What a parameter following it reads, on its middle line.
        let mut b = FftBand::default();
        b.set_preset(p);
        let level = b.level(&gated, tracks) as f32;
        let x = (rect.left() + t.centre as f32 * rect.width())
            .clamp(rect.left() + METER_W / 2.0, rect.right() - METER_W / 2.0);
        let rail = egui::Rect::from_x_y_ranges(x - METER_W / 2.0..=x + METER_W / 2.0, rect.y_range());
        painter.rect_filled(rail, 0.0, pal.ground);
        let mut fill = rail.shrink2(vec2(1.0, 0.0));
        fill.min.y = rail.bottom() - level * rail.height();
        painter.rect_filled(fill, 0.0, pal.accent);
        // The name beside it, on the side with room.
        let left = rect.right() - x < 40.0;
        let (at, align) = if left {
            (x - METER_W, egui::Align2::RIGHT_TOP)
        } else {
            (x + METER_W, egui::Align2::LEFT_TOP)
        };
        let font = egui::FontId::proportional(12.0);
        painter.text(pos2(at, rect.top() + 4.0), align, name, font, pal.text_strong);
    }
    if let Some(p) = hot {
        let text = format!(
            "{}\nDrag left / right: frequency · up / down: width (Shift: fine) · double-click: reset\n\
             Every parameter set to this track follows it",
            describe(p, tracks.get(p))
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

/// Height of the [`track_chips`] row.
pub const CHIPS_H: f32 = 26.0;

/// The tracks as chips to drag onto parameters, each with its level now and
/// how many parameters and buttons follow it (`used`).
pub fn track_chips(ui: &mut egui::Ui, levels: [f64; 3], used: [usize; 3]) {
    let pal = theme::pal(ui);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let w = ((ui.available_width() - 8.0) / 3.0).clamp(54.0, 150.0);
        for (k, (p, _, name)) in Preset::ALL.into_iter().enumerate() {
            let id = lavmfx_core::signal::fft_id(p);
            let r = ui
                .dnd_drag_source(
                    egui::Id::unique(("fft-chip", id)),
                    super::signals_ui::SignalDrag(id),
                    |ui| {
                        let (rect, _) = ui.allocate_exact_size(vec2(w, CHIPS_H), egui::Sense::hover());
                        let q = ui.painter();
                        q.rect_filled(rect, 4.0, pal.button);
                        // The level, along the bottom.
                        let bar = rect.shrink2(vec2(4.0, 0.0));
                        let x = bar.left() + levels[k].clamp(0.0, 1.0) as f32 * bar.width();
                        q.rect_filled(
                            egui::Rect::from_min_max(
                                pos2(bar.left(), rect.bottom() - 4.0),
                                pos2(x, rect.bottom() - 1.0),
                            ),
                            1.0,
                            pal.accent,
                        );
                        super::signals_ui::grip(q, rect.left_center() + vec2(13.0, -1.0), pal.accent);
                        q.text(
                            rect.left_center() + vec2(25.0, -1.0),
                            egui::Align2::LEFT_CENTER,
                            name,
                            egui::FontId::proportional(13.0),
                            pal.text_strong,
                        );
                        if used[k] > 0 {
                            q.text(
                                rect.right_center() + vec2(-6.0, -1.0),
                                egui::Align2::RIGHT_CENTER,
                                used[k],
                                egui::FontId::proportional(11.0),
                                pal.text_weak,
                            );
                        }
                    },
                )
                .response
                .on_hover_text(format!(
                    "Drag onto any slider, button, clip or parameter: it follows {name}\n{}",
                    match used[k] {
                        0 => "Nothing follows it yet".to_owned(),
                        1 => "1 control follows it".to_owned(),
                        n => format!("{n} controls follow it"),
                    }
                ));
            if r.dragged() {
                super::effects_ui::drag_label(ui.ctx(), &format!("FFT {name}"));
            }
        }
    });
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
    Smooth,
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
            Setting::Smooth => egui::Slider::new(v, 0.0..=1.0)
                .custom_formatter(move |v, _| off(v, format!("{:.2} s", fft::smooth_time(v))))
                .custom_parser(|t| Some((number(t)?.max(0.0) / fft::SMOOTH_MAX_S).sqrt())),
            Setting::Fan => egui::Slider::new(v, 0.0..=1.0)
                .custom_formatter(move |v, _| off(v, format!("{:.0} %", v * 100.0)))
                .custom_parser(|t| Some(number(t)? / 100.0)),
        }
    }
}

/// The FFT input settings as rows: input device, channel, gain, threshold,
/// and with `tuning` smooth and fan noise. True when Refresh was clicked.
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
                "Smooth",
                &mut a.fft_smooth,
                0.0,
                Setting::Smooth,
                "Evens out every FFT spectrum, up and down alike (a parameter's Fall only slows the way down); \
                 its own Smooth adds to it",
            );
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
        assert_eq!(grabbed(&t, 0.0), Preset::Low);
        assert_eq!(grabbed(&t, 0.5), Preset::Mid);
        assert_eq!(grabbed(&t, 1.0), Preset::High);
        // Under a wide track, though the middle of a narrow one is nearer.
        t.mid = Track {
            centre: 0.5,
            width: 0.06,
        };
        t.high.width = 1.2;
        assert_eq!(grabbed(&t, 0.6), Preset::High);
        // Under none: the nearest.
        t.high.width = 0.06;
        assert_eq!(grabbed(&t, 0.6), Preset::Mid);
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
        let before = tracks;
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
            let mut out = ctx.run_ui(input, |ui| track_editor(ui, 150.0, &fft::SILENT, 0.0, tracks));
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

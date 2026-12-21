//! The toolbar row (beat lamp, BPM, −/+, nudge, /2, ×2, TAP, RESYNC,
//! PAUSE, BLACKOUT … FFT GAIN + input meter) and the External FFT panel.

use std::time::Instant;

use eframe::egui::{self, RichText, vec2};

use super::fft_ui::{self, GAIN_MAX, GAIN_MIN};
use super::{LavmfxApp, dock, theme, widgets};

/// Toolbar button height.
const H: f32 = 26.0;
/// External FFT panel: height of each input channel's spectrum strip.
const CHANNEL_STRIP_H: f32 = 18.0;
/// External FFT panel: height of the settings and the status line.
const SETTINGS_H: f32 = 190.0;

fn gain_to_knob(g: f64) -> f64 {
    ((g.max(GAIN_MIN) / GAIN_MIN).ln() / (GAIN_MAX / GAIN_MIN).ln()).clamp(0.0, 1.0)
}
fn knob_to_gain(t: f64) -> f64 {
    GAIN_MIN * (GAIN_MAX / GAIN_MIN).powf(t)
}

fn btn(ui: &mut egui::Ui, text: &str, hover: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(text).strong()).min_size(vec2(36.0, H)))
        .on_hover_text(hover)
}

impl LavmfxApp {
    /// Fixed row under the menu bar (View › Toolbar).
    pub(super) fn toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            let sz = vec2(H, H);
            if widgets::icon_button(ui, widgets::Icon::Undo, false, sz, self.can_undo())
                .on_hover_text("Undo (Ctrl+Z)")
                .clicked()
            {
                self.undo(false);
            }
            if widgets::icon_button(ui, widgets::Icon::Redo, false, sz, self.can_redo())
                .on_hover_text("Redo (Ctrl+Shift+Z)")
                .clicked()
            {
                self.undo(true);
            }
            ui.add_space(6.0);
            // Beat lamp: 4 squares (2×2), the current beat lit, going round
            // clockwise (1 top-left, 2 top-right, 3 bottom-right, 4 bottom-left).
            // Bar . beat shows on hover (the lamp is the only counter).
            let (rect, lamp) = ui.allocate_exact_size(vec2(H, H), egui::Sense::hover());
            let pal = theme::cur();
            let (bar, beat) = self.clock.bar_beat();
            let pulse = if self.clock.paused() {
                0.0
            } else {
                (-(self.clock.beats().fract()) * 6.0).exp() as f32
            };
            let inner = rect.shrink(0.5);
            let half = inner.size() / 2.0;
            for i in 0..4 {
                let (col, row) = [(0, 0), (1, 0), (1, 1), (0, 1)][i];
                let min = inner.min + vec2(col as f32 * half.x, row as f32 * half.y);
                let cell = egui::Rect::from_min_size(min, half).shrink(1.0);
                let lit = !self.clock.paused() && i as i64 == beat - 1;
                let c = if lit {
                    // Full accent, a touch brighter at the beat's start.
                    pal.accent.lerp_to_gamma(pal.text_strong, 0.35 * pulse)
                } else {
                    pal.field
                };
                ui.painter().rect_filled(cell, 1.5, c);
            }
            lamp.on_hover_text(format!("Bar {bar} . beat {beat} (4/4)"));
            ui.add_space(6.0);

            let t = &mut self.comp.tempo_controller.tempo;
            let mut bpm = None;
            ui.label(RichText::new("BPM").strong());
            let mut v = t.value;
            if ui
                .add_sized(
                    [64.0, H],
                    egui::DragValue::new(&mut v)
                        .range(20.0..=500.0)
                        .speed(0.1)
                        .max_decimals(2),
                )
                .on_hover_text("Composition tempo (drag, or click to type)")
                .changed()
            {
                bpm = Some(v);
            }
            if btn(ui, "−", "Tempo −1 BPM").clicked() {
                bpm = Some(t.value.round() - 1.0);
            }
            if btn(ui, "+", "Tempo +1 BPM").clicked() {
                bpm = Some(t.value.round() + 1.0);
            }
            // Nudge: slower/faster while held (Preferences › Defaults › Tempo nudge range).
            let n = self.prefs.defaults.tempo_nudge;
            let back = btn(ui, "<", "Nudge back: slower while held");
            let fwd = btn(ui, ">", "Nudge forward: faster while held");
            let nudge = if back.is_pointer_button_down_on() {
                -n
            } else if fwd.is_pointer_button_down_on() {
                n
            } else {
                0.0
            };
            self.clock.set_nudge(nudge);
            if btn(ui, "/2", "Half tempo").clicked() {
                bpm = Some(t.value / 2.0);
            }
            if btn(ui, "×2", "Double tempo").clicked() {
                bpm = Some(t.value * 2.0);
            }
            // TAP flashes on every tap (click or Space).
            let flash = self
                .tap_flash
                .map_or(0.0, |t| (1.0 - t.elapsed().as_secs_f32() / 0.18).max(0.0));
            let fill = ui
                .visuals()
                .widgets
                .inactive
                .weak_bg_fill
                .lerp_to_gamma(pal.accent, flash);
            let text = ui.visuals().text_color().lerp_to_gamma(pal.on_accent, flash);
            let tap = ui
                .add(
                    egui::Button::new(RichText::new("TAP").strong().color(text))
                        .fill(fill)
                        .min_size(vec2(36.0, H)),
                )
                .on_hover_text("Tap in time (2+ taps set the BPM; each tap lands on a beat). Key: Space");
            super::signals_ui::button_target(
                ui,
                &tap,
                super::shortcuts::LearnTarget::Address("/composition/tempocontroller/tempotap".into()),
            );
            if tap.clicked() {
                bpm = self.clock.tap();
                self.tap_flash = Some(Instant::now());
            }
            if let Some(b) = bpm {
                t.set(b);
                self.clock.set_bpm(t.value);
            }
            // Follow the tempo detected on the External FFT input.
            let detected = match self.audio.detected_tempo() {
                Some(d) => format!("detected now: {d:.1} BPM"),
                None if self.audio_input_off() => "no FFT input: choose one in the External FFT panel".into(),
                None => "no steady beat detected yet".into(),
            };
            let before = self.prefs.audio.follow_tempo;
            widgets::toggle_box(
                ui,
                &mut self.prefs.audio.follow_tempo,
                "AUTO",
                &format!("Follow the tempo detected on the External FFT input ({detected})"),
                vec2(40.0, H),
            );
            if self.prefs.audio.follow_tempo != before {
                self.prefs_dirty = Some(Instant::now());
            }
            let rs = btn(ui, "RESYNC", "Restart the beat at bar 1");
            super::signals_ui::button_target(
                ui,
                &rs,
                super::shortcuts::LearnTarget::Address("/composition/tempocontroller/resync".into()),
            );
            if rs.clicked() {
                self.resync();
            }
            let mut paused = self.clock.paused();
            widgets::toggle_box(
                ui,
                &mut paused,
                "PAUSE",
                "Stop the beat clock (BPM-synced clips and animations hold)",
                vec2(56.0, H),
            );
            if paused != self.clock.paused() {
                self.clock.set_paused(paused);
            }
            // Blackout = composition bypassed: the picture goes black, sound goes on.
            let mut black = self.comp.bypassed.value;
            let r = widgets::toggle_box(
                ui,
                &mut black,
                "BLACKOUT",
                "Black picture on every output (sound keeps playing); also /composition/bypassed",
                vec2(84.0, H),
            );
            super::signals_ui::button_target(ui, &r, super::shortcuts::LearnTarget::Param(self.comp.bypassed.id));
            if black != self.comp.bypassed.value {
                self.comp.bypassed.value = black;
            }
            // Ableton Link: on/off + peers.
            let mut link = self.prefs.ableton_link;
            let peers = self.link_peers();
            let label = match peers {
                Some(n) => format!("LINK {n}"),
                None => "LINK".into(),
            };
            let hover = match peers {
                Some(1) => "Ableton Link on: 1 other app in the session".to_owned(),
                Some(n) => format!("Ableton Link on: {n} other apps in the session"),
                None => "Ableton Link: share tempo and beat with other apps on the network".to_owned(),
            };
            widgets::toggle_box(ui, &mut link, &label, &hover, vec2(60.0, H));
            if link != self.prefs.ableton_link {
                self.prefs.ableton_link = link;
                self.prefs_dirty = Some(Instant::now());
            }
            // MIDI clock in: a lamp, only with an input chosen for it.
            if let Some((on, hover)) = self.midi_clock_lamp() {
                let pal = theme::cur();
                let c = if on { pal.accent } else { pal.text_weak };
                ui.label(RichText::new("MIDI CLOCK").small().strong().color(c))
                    .on_hover_text(hover);
            }
            // Record: click to start, again to stop → clip in the deck.
            let mut rec = self.recording();
            let label = self.recording_label().map_or("REC".to_owned(), |l| l.replace("● ", ""));
            let hover = format!(
                "Record the composition ({}). Click again to stop: the recording is added to the deck. Ctrl+R",
                self.prefs.recording.preset
            );
            widgets::toggle_box(
                ui,
                &mut rec,
                &label,
                &hover,
                vec2(if self.recording() { 150.0 } else { 48.0 }, H),
            );
            if rec != self.recording() {
                self.toggle_recording();
            }

            // Right: FFT GAIN knob + input meter (click: External FFT panel).
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let (rect, r) = ui.allocate_exact_size(vec2(64.0, H), egui::Sense::click());
                fft_ui::spectrum(ui, rect, &self.fft_external, self.prefs.audio.fft_threshold);
                if r.on_hover_text(format!("{} (click: External FFT panel)", self.audio.status()))
                    .clicked()
                {
                    self.show_external_fft();
                }
                let a = &mut self.prefs.audio;
                let mut k = gain_to_knob(a.fft_gain);
                let r = widgets::value_knob(ui, "", &mut k, (0.0, 1.0), gain_to_knob(1.0));
                let g = knob_to_gain(k);
                if (g - a.fft_gain).abs() > 1e-6 {
                    a.fft_gain = g;
                    self.prefs_dirty = Some(Instant::now());
                }
                r.on_hover_text(format!("Audio FFT input gain {:.2}×", a.fft_gain));
                ui.add(egui::Label::new(RichText::new("FFT GAIN").small().strong()).extend());
                if widgets::thresh_knob(ui, &mut a.fft_threshold, "").changed() {
                    self.prefs_dirty = Some(Instant::now());
                }
                ui.add(egui::Label::new(RichText::new("THRESH").small().strong()).extend());
                if self.audio_input_off() {
                    ui.label(RichText::new("no FFT input").small().weak());
                }
            });
        });
    }

    /// Bring the External FFT panel to the front, opening it if needed.
    pub(super) fn show_external_fft(&mut self) {
        if !dock::is_open(&self.dock, dock::Tab::ExternalFft) {
            dock::toggle_tab(&mut self.dock, dock::Tab::ExternalFft);
        }
        dock::focus_tab(&mut self.dock, dock::Tab::ExternalFft);
    }

    /// Controls that follow each FFT track: parameters, and buttons and
    /// switches linked to its signal.
    pub(super) fn fft_used(&self) -> [usize; 3] {
        let mut n = self.fft_followers;
        for l in &self.comp.signal_links {
            if let Some(p) = lavmfx_core::signal::fft_track(l.signal) {
                n[p as usize] += 1;
            }
        }
        n
    }

    pub(super) fn audio_input_off(&self) -> bool {
        self.prefs.audio.fft_input == 0
    }

    /// External FFT panel: the Low / Mid / High tracks to drag onto
    /// parameters, the spectrum to tune them on, and the input settings.
    /// Fits a tall, narrow dock as well as a wide one. The Signal Editor
    /// shows it too when an FFT track is selected and the panel isn't in view.
    pub(super) fn external_fft_panel(&mut self, ui: &mut egui::Ui) {
        let devs = self
            .prefs_win
            .audio
            .devices
            .get_or_insert_with(lavmfx_audio::list)
            .clone();
        let before = self.prefs.audio.clone();
        // The spectrum comes first and takes the height the rest leaves, so a
        // tall (docked beside the Effects browser) panel gets a tall one and a
        // low one still shows the tracks.
        let gap = ui.spacing().item_spacing.y;
        // One small strip per input channel when the input has more than one.
        let chans = self.audio.external_channels();
        let chans = if chans > 1 { chans } else { 0 };
        let strips = if chans > 0 {
            4.0 + chans as f32 * (CHANNEL_STRIP_H + gap)
        } else {
            0.0
        };
        let h = (ui.available_height() - fft_ui::AXIS_H - fft_ui::CHIPS_H - 3.0 * gap - strips - SETTINGS_H).max(90.0);
        let thr = self.prefs.audio.fft_threshold;
        let levels = lavmfx_core::fft::Preset::ALL
            .map(|(p, _, _)| self.comp.signals.output(lavmfx_core::signal::fft_id(p)).unwrap_or(0.0));
        fft_ui::track_chips(ui, levels, self.fft_used());
        let tracks = self.comp.fft_tracks.get_or_insert_default();
        fft_ui::track_editor(ui, h, &self.fft_external, thr, tracks);
        fft_ui::axis(ui);
        if chans > 0 {
            ui.add_space(4.0);
            for (ch, cs) in self.fft_channels.iter().enumerate().take(chans) {
                ui.horizontal(|ui| {
                    ui.add_sized(
                        vec2(22.0, CHANNEL_STRIP_H),
                        egui::Label::new(RichText::new(format!("{}", ch + 1)).small().strong()),
                    )
                    .on_hover_text(format!(
                        "Input channel {} (an External FFT drive can follow it: Channel)",
                        ch + 1
                    ));
                    let (r, _) = ui.allocate_exact_size(
                        vec2(ui.available_width().max(8.0), CHANNEL_STRIP_H),
                        egui::Sense::hover(),
                    );
                    fft_ui::spectrum(ui, r, cs, thr);
                });
            }
        }
        ui.add_space(4.0);
        let a = &mut self.prefs.audio;
        if fft_ui::settings(ui, "panel", &devs, a, true) {
            self.prefs_win.audio.devices = None;
            self.prefs_win.audio.retry = true;
        }
        let status = self.audio.status();
        ui.add(egui::Label::new(RichText::new(&status).small().weak()).truncate())
            .on_hover_text(&status);
        if self.prefs.audio != before {
            self.prefs_dirty = Some(Instant::now());
        }
    }
}

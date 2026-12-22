//! The toolbar row (beat lamp, BPM, −/+, nudge, /2, ×2, TAP, RESYNC,
//! PAUSE, BLACKOUT … FFT GAIN + input meter) and the External FFT panel.

use std::time::Instant;

use eframe::egui::{self, RichText, vec2};

use lavmfx_core::control::TempoCmd;

use super::fft_ui::{self, GAIN_MAX, GAIN_MIN};
use super::shortcuts::LearnTarget;
use super::{LavmfxApp, dock, theme, widgets};

/// Toolbar button height.
const H: f32 = 26.0;
/// External FFT panel: height of the settings and the status line.
const SETTINGS_H: f32 = 166.0;

fn gain_to_knob(g: f64) -> f64 {
    ((g.max(GAIN_MIN) / GAIN_MIN).ln() / (GAIN_MAX / GAIN_MIN).ln()).clamp(0.0, 1.0)
}
fn knob_to_gain(t: f64) -> f64 {
    GAIN_MIN * (GAIN_MAX / GAIN_MIN).powf(t)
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
            // The beat lamp is the only counter (bar . beat on hover).
            self.beat_lamp(ui, H);
            ui.add_space(6.0);
            // The same controls as the Clock panel (`clock_ui`).
            ui.label(RichText::new("BPM").strong());
            self.bpm_field(ui, vec2(64.0, H), None);
            let b = vec2(36.0, H);
            self.tempo_button(ui, "−", "Tempo −1 BPM", TempoCmd::Minus, b);
            self.tempo_button(ui, "+", "Tempo +1 BPM", TempoCmd::Plus, b);
            self.nudge_button(ui, -1.0, b);
            self.nudge_button(ui, 1.0, b);
            self.tempo_button(ui, "/2", "Half tempo", TempoCmd::Halve, b);
            self.tempo_button(ui, "×2", "Double tempo", TempoCmd::Double, b);
            self.tap_button(ui, b, None);
            self.auto_toggle(ui, vec2(40.0, H));
            self.resync_button(ui, b);
            self.pause_toggle(ui, vec2(56.0, H));
            // Blackout = composition bypassed: the picture goes black, sound goes on.
            let mut black = self.comp.bypassed.value;
            let r = widgets::toggle_box(
                ui,
                &mut black,
                "BLACKOUT",
                "Black picture on every output (sound keeps playing); also /composition/bypassed",
                vec2(84.0, H),
            );
            super::signals_ui::button_target(ui, &r, LearnTarget::Param(self.comp.bypassed.id));
            if black != self.comp.bypassed.value {
                self.comp.bypassed.value = black;
            }
            self.link_toggle(ui, vec2(60.0, H));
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
            let r = widgets::toggle_box(
                ui,
                &mut rec,
                &label,
                &hover,
                vec2(if self.recording() { 150.0 } else { 48.0 }, H),
            );
            super::signals_ui::button_target(ui, &r, LearnTarget::Address("/composition/record".into()));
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
            self.edit_dock(move |d| dock::toggle_tab(d, dock::Tab::ExternalFft));
        }
        self.edit_dock(move |d| dock::focus_tab(d, dock::Tab::ExternalFft));
    }

    /// How many controls follow FFT track `t`: parameters, and buttons and
    /// switches linked to its signal.
    pub(super) fn fft_users(&self, t: lavmfx_core::fft::TrackId) -> usize {
        let signal = lavmfx_core::signal::fft_id(t);
        self.fft_followers.iter().filter(|f| f.0 == t).count()
            + self.comp.signal_links.iter().filter(|l| l.signal == signal).count()
    }

    pub(super) fn audio_input_off(&self) -> bool {
        self.prefs.audio.fft_input == 0
    }

    /// External FFT panel: the spectrum to tune the tracks on, a row per
    /// track to drag onto parameters, and the input settings.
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
        // The spectrum comes first. Unless its handle set a height, it takes
        // what the rest leaves of the panel's visible room (not of the scrolled
        // content, which would keep the height it once had), so a tall panel
        // gets a tall one and a low one still shows the tracks.
        let gap = ui.spacing().item_spacing.y;
        let mut tracks = self.comp.fft_tracks.clone().unwrap_or_default();
        let rows = fft_ui::rows_height(ui, tracks.list().len());
        let room = ui.clip_rect().bottom() - ui.cursor().top();
        let fill = (room - fft_ui::AXIS_H - fft_ui::HANDLE_H - rows - 4.0 * gap - SETTINGS_H).max(90.0);
        let h = self.prefs.fft_panel_height.unwrap_or(fill);
        let thr = self.prefs.audio.fft_threshold;
        fft_ui::track_editor(ui, h, &self.fft_external, thr, &mut tracks, &self.comp.signals);
        fft_ui::axis(ui);
        if let Some(set) = fft_ui::height_handle(ui, h) {
            self.prefs.fft_panel_height = set;
            self.prefs_dirty = Some(Instant::now());
        }
        let edit = fft_ui::track_rows(ui, &mut tracks, &self.comp.signals, |t| self.fft_users(t));
        if self.comp.fft_tracks.as_ref() != Some(&tracks) {
            self.comp.fft_tracks = Some(tracks);
        }
        match edit {
            Some(fft_ui::TrackEdit::Add) => {
                self.comp.add_fft_track();
            }
            Some(fft_ui::TrackEdit::Remove(t)) => self.comp.remove_fft_track(t, &self.fft_followers),
            None => {}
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

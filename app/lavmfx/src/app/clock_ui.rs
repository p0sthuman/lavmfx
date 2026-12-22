//! The beat clock's controls and the Clock panel (View › Panels › Clock).
//!
//! The toolbar and the Clock panel are built from the same controls here:
//! the same functions change the tempo and each control carries the same
//! control address, so a key, MIDI or OSC mapping learnt on one works on the
//! other, and both can be in view at once. The panel is the bigger, easier
//! to hit one (a stage laptop with the toolbar hidden), and it also says
//! where the beat comes from.

use std::time::Instant;

use eframe::egui::{self, Color32, FontId, RichText, Vec2, vec2};

use lavmfx_core::control::TempoCmd;

use super::shortcuts::LearnTarget;
use super::{LavmfxApp, prefs, theme, widgets};

/// Height of the Clock panel's button rows.
const ROW: f32 = 30.0;
/// Height of its TAP button.
const TAP_H: f32 = 48.0;
/// Beats in a bar: the whole app counts in 4/4 (Beat Snap, Link, MIDI clock).
const BAR: i64 = 4;

/// Control address of a tempo command (`/composition/tempocontroller/…`).
fn tempo_address(c: TempoCmd) -> String {
    let seg = match c {
        TempoCmd::Minus => "tempominus",
        TempoCmd::Plus => "tempoplus",
        TempoCmd::Halve => "tempohalve",
        TempoCmd::Double => "tempodouble",
        TempoCmd::Pull(_) => "tempopull",
        TempoCmd::Push(_) => "tempopush",
        TempoCmd::ToggleAuto => "autotempo",
        TempoCmd::TogglePause => "pause",
        TempoCmd::ToggleLink => "link",
    };
    format!("/composition/tempocontroller/{seg}")
}

/// A key, MIDI or OSC can be learnt on `r`, and signals linked to it.
fn learn(ui: &egui::Ui, r: &egui::Response, address: &str) {
    super::signals_ui::button_target(ui, r, LearnTarget::Address(address.into()));
}

/// A strong-text button at least `size` big.
fn button(ui: &mut egui::Ui, text: &str, hover: &str, size: Vec2) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(text).strong()).min_size(size))
        .on_hover_text(hover)
}

/// Width of each of `n` buttons sharing a row `w` wide.
fn share(ui: &egui::Ui, w: f32, n: usize) -> f32 {
    let gap = ui.spacing().item_spacing.x;
    ((w - gap * (n as f32 - 1.0)) / n as f32).floor().max(24.0)
}

/// Where the beat comes from now.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum BeatSource {
    Paused,
    /// Ableton Link, with this many other apps in the session.
    Link(u64),
    /// The MIDI clock of this input.
    MidiClock(String),
    /// The tempo detected on the External FFT input (AUTO).
    Audio,
    /// Our own clock (typed, tapped).
    Internal,
}

impl BeatSource {
    pub(super) fn label(&self) -> String {
        match self {
            BeatSource::Paused => "Paused".into(),
            BeatSource::Link(0) => "Ableton Link (no other app yet)".into(),
            BeatSource::Link(1) => "Ableton Link (1 other app)".into(),
            BeatSource::Link(n) => format!("Ableton Link ({n} other apps)"),
            BeatSource::MidiClock(dev) => format!("MIDI clock from {dev}"),
            BeatSource::Audio => "Audio tempo (AUTO)".into(),
            BeatSource::Internal => "Internal".into(),
        }
    }
}

/// The order the app follows them in: Link sets the beat over a MIDI clock
/// coming in, and a MIDI clock over the detected audio tempo.
fn beat_source(paused: bool, link: Option<u64>, midi_clock: Option<&str>, auto: bool) -> BeatSource {
    match (link, midi_clock) {
        _ if paused => BeatSource::Paused,
        (Some(n), _) => BeatSource::Link(n),
        (None, Some(dev)) => BeatSource::MidiClock(dev.to_owned()),
        _ if auto => BeatSource::Audio,
        _ => BeatSource::Internal,
    }
}

/// Bar position (0–1) of continuous beat position `beats`.
fn bar_phase(beats: f64) -> f64 {
    beats.rem_euclid(BAR as f64) / BAR as f64
}

impl LavmfxApp {
    /// A tempo command from the toolbar, the Clock panel or a control
    /// address (key, MIDI, OSC, REST).
    pub(super) fn tempo_cmd(&mut self, c: TempoCmd) {
        let t = &mut self.comp.tempo_controller.tempo;
        let bpm = match c {
            TempoCmd::Minus => t.value.round() - 1.0,
            TempoCmd::Plus => t.value.round() + 1.0,
            TempoCmd::Halve => t.value / 2.0,
            TempoCmd::Double => t.value * 2.0,
            TempoCmd::Pull(on) | TempoCmd::Push(on) => {
                let dir = if matches!(c, TempoCmd::Pull(_)) { -1.0 } else { 1.0 };
                if on {
                    self.held_nudge = dir;
                } else if self.held_nudge == dir {
                    self.held_nudge = 0.0;
                }
                // At once, also when no frame is drawn soon; `apply_nudge` keeps it.
                self.clock.set_nudge(self.held_nudge * self.prefs.defaults.tempo_nudge);
                return;
            }
            TempoCmd::ToggleAuto => {
                self.prefs.audio.follow_tempo = !self.prefs.audio.follow_tempo;
                self.prefs_dirty = Some(Instant::now());
                return;
            }
            TempoCmd::TogglePause => {
                self.clock.set_paused(!self.clock.paused());
                return;
            }
            TempoCmd::ToggleLink => {
                self.prefs.ableton_link = !self.prefs.ableton_link;
                self.prefs_dirty = Some(Instant::now());
                return;
            }
        };
        t.set(bpm);
        self.clock.set_bpm(t.value);
    }

    /// Once a frame, after the toolbar and the panels: the nudge held on a
    /// button there, else one held by a key, MIDI note or OSC message.
    pub(super) fn apply_nudge(&mut self) {
        let dir = if self.nudge_on_screen != 0.0 {
            self.nudge_on_screen
        } else {
            self.held_nudge
        };
        self.nudge_on_screen = 0.0;
        self.clock.set_nudge(dir * self.prefs.defaults.tempo_nudge);
    }

    /// Where the beat comes from now.
    pub(super) fn beat_source(&self) -> BeatSource {
        let midi = self
            .follows_midi_clock()
            .then_some(self.prefs.midi_devices.clock_in.as_deref())
            .flatten();
        beat_source(
            self.clock.paused(),
            self.link_peers(),
            midi,
            self.prefs.audio.follow_tempo,
        )
    }

    /// Colour of a beat cell: the beat now in the accent, a touch brighter
    /// at its start.
    pub(super) fn beat_colour(&self, lit: bool) -> Color32 {
        let pal = theme::cur();
        if !lit {
            return pal.field;
        }
        let pulse = (-(self.clock.beats().fract()) * 6.0).exp() as f32;
        pal.accent.lerp_to_gamma(pal.text_strong, 0.35 * pulse)
    }

    /// The beat in the bar (1–4), None while paused.
    fn lit_beat(&self) -> Option<i64> {
        (!self.clock.paused()).then(|| self.clock.bar_beat().1)
    }

    /// The tempo, to drag or type; `font` makes it bigger.
    pub(super) fn bpm_field(&mut self, ui: &mut egui::Ui, size: Vec2, font: Option<FontId>) -> egui::Response {
        let t = &mut self.comp.tempo_controller.tempo;
        let mut v = t.value;
        let r = ui
            .scope(|ui| {
                ui.style_mut().override_font_id = font;
                ui.add_sized(
                    size,
                    egui::DragValue::new(&mut v)
                        .range(20.0..=500.0)
                        .speed(0.1)
                        .max_decimals(2),
                )
            })
            .inner
            .on_hover_text("Composition tempo (drag, or click to type)");
        if r.changed() {
            t.set(v);
            self.clock.set_bpm(t.value);
        }
        r
    }

    /// A button that runs tempo command `c` on a click, mappable.
    pub(super) fn tempo_button(&mut self, ui: &mut egui::Ui, text: &str, hover: &str, c: TempoCmd, size: Vec2) {
        let r = button(ui, text, hover, size);
        learn(ui, &r, &tempo_address(c));
        if r.clicked() {
            self.tempo_cmd(c);
        }
    }

    /// Nudge: slower (`dir` −1) or faster (+1) while held (Preferences ›
    /// Defaults › Tempo nudge range).
    pub(super) fn nudge_button(&mut self, ui: &mut egui::Ui, dir: f64, size: Vec2) {
        let (text, hover, c) = if dir < 0.0 {
            ("<", "Nudge back: slower while held", TempoCmd::Pull(true))
        } else {
            (">", "Nudge forward: faster while held", TempoCmd::Push(true))
        };
        let r = button(ui, text, hover, size);
        learn(ui, &r, &tempo_address(c));
        if r.is_pointer_button_down_on() {
            self.nudge_on_screen = dir;
        }
    }

    /// TAP: flashes on every tap (click or Space).
    pub(super) fn tap_button(&mut self, ui: &mut egui::Ui, size: Vec2, font: Option<FontId>) {
        let pal = theme::pal(ui);
        let flash = self
            .tap_flash
            .map_or(0.0, |t| (1.0 - t.elapsed().as_secs_f32() / 0.18).max(0.0));
        let fill = ui
            .visuals()
            .widgets
            .inactive
            .weak_bg_fill
            .lerp_to_gamma(pal.accent, flash);
        let colour = ui.visuals().text_color().lerp_to_gamma(pal.on_accent, flash);
        let mut text = RichText::new("TAP").strong().color(colour);
        if let Some(f) = font {
            text = text.font(f);
        }
        let tap = ui
            // Sized, so its text stays centred in a wide button.
            .add_sized(size, egui::Button::new(text).fill(fill))
            .on_hover_text("Tap in time (2+ taps set the BPM; each tap lands on a beat). Key: Space");
        learn(ui, &tap, "/composition/tempocontroller/tempotap");
        if tap.clicked() {
            if let Some(b) = self.clock.tap() {
                let t = &mut self.comp.tempo_controller.tempo;
                t.set(b);
                self.clock.set_bpm(t.value);
            }
            self.tap_flash = Some(Instant::now());
        }
    }

    /// What the External FFT input's tempo detection says now.
    fn detected_text(&self) -> String {
        match self.audio.detected_tempo() {
            Some(d) => format!("detected now: {d:.1} BPM"),
            None if self.audio_input_off() => "no FFT input: choose one in the External FFT panel".into(),
            None => "no steady beat detected yet".into(),
        }
    }

    /// AUTO: follow the tempo detected on the External FFT input.
    pub(super) fn auto_toggle(&mut self, ui: &mut egui::Ui, size: Vec2) {
        let hover = format!(
            "Follow the tempo detected on the External FFT input ({})",
            self.detected_text()
        );
        let before = self.prefs.audio.follow_tempo;
        let r = widgets::toggle_box(ui, &mut self.prefs.audio.follow_tempo, "AUTO", &hover, size);
        learn(ui, &r, &tempo_address(TempoCmd::ToggleAuto));
        if self.prefs.audio.follow_tempo != before {
            self.prefs_dirty = Some(Instant::now());
        }
    }

    /// RESYNC: bar 1 now.
    pub(super) fn resync_button(&mut self, ui: &mut egui::Ui, size: Vec2) {
        let r = button(ui, "RESYNC", "Restart the beat at bar 1", size);
        learn(ui, &r, "/composition/tempocontroller/resync");
        if r.clicked() {
            self.resync();
        }
    }

    /// PAUSE: stop the beat clock.
    pub(super) fn pause_toggle(&mut self, ui: &mut egui::Ui, size: Vec2) {
        let mut paused = self.clock.paused();
        let r = widgets::toggle_box(
            ui,
            &mut paused,
            "PAUSE",
            "Stop the beat clock (BPM-synced clips and animations hold)",
            size,
        );
        learn(ui, &r, &tempo_address(TempoCmd::TogglePause));
        if paused != self.clock.paused() {
            self.clock.set_paused(paused);
        }
    }

    /// LINK: Ableton Link on / off, with the number of other apps.
    pub(super) fn link_toggle(&mut self, ui: &mut egui::Ui, size: Vec2) {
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
        let r = widgets::toggle_box(ui, &mut link, &label, &hover, size);
        learn(ui, &r, &tempo_address(TempoCmd::ToggleLink));
        if link != self.prefs.ableton_link {
            self.prefs.ableton_link = link;
            self.prefs_dirty = Some(Instant::now());
        }
    }

    /// Toolbar beat lamp: 4 squares (2×2), the current beat lit, going round
    /// clockwise (1 top-left, 2 top-right, 3 bottom-right, 4 bottom-left).
    pub(super) fn beat_lamp(&self, ui: &mut egui::Ui, side: f32) {
        let (rect, lamp) = ui.allocate_exact_size(vec2(side, side), egui::Sense::hover());
        let lit = self.lit_beat();
        let inner = rect.shrink(0.5);
        let half = inner.size() / 2.0;
        for (i, (col, row)) in [(0, 0), (1, 0), (1, 1), (0, 1)].into_iter().enumerate() {
            let min = inner.min + vec2(col as f32 * half.x, row as f32 * half.y);
            let cell = egui::Rect::from_min_size(min, half).shrink(1.0);
            let c = self.beat_colour(lit == Some(i as i64 + 1));
            ui.painter().rect_filled(cell, 1.5, c);
        }
        let (bar, beat) = self.clock.bar_beat();
        lamp.on_hover_text(format!("Bar {bar} . beat {beat} (4/4)"));
    }

    /// Clock panel: four numbered beat cells across the width and, under
    /// them, how far the bar has gone.
    fn beat_strip(&self, ui: &mut egui::Ui, w: f32) {
        let pal = theme::pal(ui);
        let (rect, r) = ui.allocate_exact_size(vec2(w, 34.0), egui::Sense::hover());
        let cells = egui::Rect::from_min_max(rect.min, egui::pos2(rect.right(), rect.bottom() - 7.0));
        let gap = 3.0;
        let cw = (cells.width() - gap * (BAR as f32 - 1.0)) / BAR as f32;
        let lit = self.lit_beat();
        for i in 0..BAR {
            let min = cells.min + vec2(i as f32 * (cw + gap), 0.0);
            let cell = egui::Rect::from_min_size(min, vec2(cw, cells.height()));
            let on = lit == Some(i + 1);
            ui.painter().rect_filled(cell, 2.0, self.beat_colour(on));
            let text = if on { pal.on_accent } else { pal.text_weak };
            ui.painter().text(
                cell.center(),
                egui::Align2::CENTER_CENTER,
                (i + 1).to_string(),
                FontId::proportional(13.0),
                text,
            );
        }
        let line = egui::Rect::from_min_max(egui::pos2(rect.left(), rect.bottom() - 3.0), rect.max);
        ui.painter().rect_filled(line, 1.0, pal.field);
        let mut done = line;
        done.set_width(line.width() * bar_phase(self.clock.beats()) as f32);
        ui.painter().rect_filled(done, 1.0, pal.accent);
        let (bar, beat) = self.clock.bar_beat();
        r.on_hover_text(format!("Bar {bar} . beat {beat} (4/4); the line is the bar going by"));
    }

    /// The Clock panel: the toolbar's tempo controls, big, plus where the
    /// beat comes from and the clock's settings.
    pub(super) fn clock_panel(&mut self, ui: &mut egui::Ui) {
        // A fixed width from the panel, so nothing here widens it.
        let w = ui.available_width().max(120.0);
        let pal = theme::pal(ui);
        ui.add_space(4.0);

        // The tempo, as big as the width allows.
        let big = (w / 6.0).clamp(20.0, 44.0);
        ui.vertical_centered(|ui| {
            self.bpm_field(ui, vec2(w.min(big * 4.6), big * 1.3), Some(FontId::monospace(big)));
            ui.label(RichText::new("BPM").small().strong().color(pal.text_weak));
        });
        ui.add_space(2.0);
        let bw = share(ui, w, 4);
        ui.horizontal(|ui| {
            for (text, hover, c) in [
                ("−", "Tempo −1 BPM", TempoCmd::Minus),
                ("+", "Tempo +1 BPM", TempoCmd::Plus),
                ("/2", "Half tempo", TempoCmd::Halve),
                ("×2", "Double tempo", TempoCmd::Double),
            ] {
                self.tempo_button(ui, text, hover, c, vec2(bw, ROW));
            }
        });
        ui.add_space(8.0);

        // Where we are in the bar.
        self.beat_strip(ui, w);
        let (bar, beat) = self.clock.bar_beat();
        let source = self.beat_source();
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("Bar {bar} · Beat {beat}")).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let s = source.label();
                ui.add(egui::Label::new(RichText::new(&s).small().color(pal.text_weak)).truncate())
                    .on_hover_text(format!("The beat comes from: {s}"));
            });
        });
        ui.add_space(6.0);

        self.tap_button(ui, vec2(w, TAP_H), Some(FontId::proportional((big * 0.6).max(16.0))));
        let bw = share(ui, w, 3);
        ui.horizontal(|ui| {
            self.nudge_button(ui, -1.0, vec2(bw, ROW));
            self.resync_button(ui, vec2(bw, ROW));
            self.nudge_button(ui, 1.0, vec2(bw, ROW));
        });
        ui.horizontal(|ui| {
            self.pause_toggle(ui, vec2(bw, ROW));
            self.auto_toggle(ui, vec2(bw, ROW));
            self.link_toggle(ui, vec2(bw, ROW));
        });
        ui.add_space(6.0);
        widgets::section(ui, "Sync", |ui| self.clock_sync_rows(ui, &source));
    }

    /// Clock panel › Sync: what the beat follows and sends, and the nudge range.
    fn clock_sync_rows(&mut self, ui: &mut egui::Ui, source: &BeatSource) {
        let text_row = |ui: &mut egui::Ui, label: &str, text: &str, hover: &str| {
            widgets::label_row(ui, label, |ui| {
                ui.add(egui::Label::new(text).truncate())
                    .on_hover_text(format!("{text}\n\n{hover}"));
            });
        };
        let s = source.label();
        text_row(
            ui,
            "Beat from",
            &s,
            "Ableton Link goes first, then a MIDI clock coming in, then AUTO (the audio tempo)",
        );
        let audio = self.detected_text();
        text_row(
            ui,
            "Audio tempo",
            &audio,
            "Tempo detection on the External FFT input; AUTO follows it",
        );
        let midi = &self.prefs.midi_devices;
        let clock_in = match (&midi.clock_in, self.midi_clock_lamp()) {
            (Some(_), Some((_, hover))) => hover,
            _ => "none".into(),
        };
        text_row(
            ui,
            "Clock in",
            &clock_in,
            "MIDI clock to follow (Preferences › MIDI › MIDI Clock)",
        );
        let to = self.midi_clock.sending_to();
        let clock_out = if to.is_empty() { "none".into() } else { to.join(", ") };
        text_row(
            ui,
            "Clock out",
            &clock_out,
            "Our beat goes out as MIDI clock to these outputs (Preferences › MIDI › MIDI Clock)",
        );
        let d = &mut self.prefs.defaults;
        widgets::label_row(ui, "Nudge range", |ui| {
            let r = ui
                .add(
                    egui::Slider::new(&mut d.tempo_nudge, 0.01..=0.5)
                        .custom_formatter(|v, _| format!("{:.0} %", v * 100.0))
                        .custom_parser(prefs::parse_percent),
                )
                .on_hover_text("How much slower / faster the tempo runs while < or > is held");
            if r.changed() {
                self.prefs_dirty = Some(Instant::now());
            }
        });
        ui.add_space(4.0);
        if ui
            .button("MIDI Clock Settings…")
            .on_hover_text("Preferences › MIDI: the clock input to follow and the outputs to send to")
            .clicked()
        {
            self.prefs_win.open = true;
            self.prefs_win.page = prefs::Page::Midi;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beat_source_follows_the_apps_order() {
        assert_eq!(beat_source(true, Some(2), Some("x"), true), BeatSource::Paused);
        assert_eq!(beat_source(false, Some(2), Some("x"), true), BeatSource::Link(2));
        assert_eq!(
            beat_source(false, None, Some("x"), true),
            BeatSource::MidiClock("x".into())
        );
        assert_eq!(beat_source(false, None, None, true), BeatSource::Audio);
        assert_eq!(beat_source(false, None, None, false), BeatSource::Internal);
    }

    #[test]
    fn bar_phase_runs_over_four_beats() {
        assert_eq!(bar_phase(0.0), 0.0);
        assert_eq!(bar_phase(2.0), 0.5);
        assert_eq!(bar_phase(5.0), 0.25);
        assert_eq!(bar_phase(-1.0), 0.75, "before bar 1 still inside a bar");
    }

    #[test]
    fn every_tempo_command_has_its_own_address() {
        let all = [
            TempoCmd::Minus,
            TempoCmd::Plus,
            TempoCmd::Halve,
            TempoCmd::Double,
            TempoCmd::Pull(true),
            TempoCmd::Push(true),
            TempoCmd::ToggleAuto,
            TempoCmd::TogglePause,
            TempoCmd::ToggleLink,
        ];
        let mut a: Vec<_> = all.into_iter().map(tempo_address).collect();
        a.sort();
        a.dedup();
        assert_eq!(a.len(), all.len());
    }
}

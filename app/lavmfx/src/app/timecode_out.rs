//! Timecode out (View › SMPTE, lower half): a position from the generator,
//! the show timeline, the time of day or an SMPTE input, sent as MIDI
//! Timecode (by `lavmfx_io::midisync`) and as LTC on an audio output.

use std::time::Instant;

use eframe::egui::{self, RichText, vec2};
use lavmfx_audio::ltc::LtcOutput;
use lavmfx_core::control::TimecodeCmd;
use lavmfx_core::timecode::{Fps, Timecode};
use lavmfx_core::timecode_out::TcState;
use lavmfx_core::timeline::TimeSource;
use serde::{Deserialize, Serialize};

use super::LavmfxApp;
use super::shortcuts::LearnTarget;
use super::{signals_ui, theme, widgets};

/// Seconds in a day: timecode wraps there.
const DAY: f64 = 86_400.0;

/// Where the timecode we send comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TcSource {
    /// Our own generator (Start / Stop / Reset).
    #[default]
    Generator,
    /// The show timeline's playhead.
    Timeline,
    TimeOfDay,
    /// SMPTE 1 / 2 passed on (another format, another frame rate).
    Input(u8),
}

impl TcSource {
    const ALL: [TcSource; 5] = [
        TcSource::Generator,
        TcSource::Timeline,
        TcSource::TimeOfDay,
        TcSource::Input(0),
        TcSource::Input(1),
    ];

    fn label(self) -> String {
        match self {
            TcSource::Generator => "Generator".into(),
            TcSource::Timeline => "Show timeline".into(),
            TcSource::TimeOfDay => "Time of day".into(),
            TcSource::Input(k) => format!("SMPTE {}", k + 1),
        }
    }
}

/// Settings (in the preferences: they name this machine's devices).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TimecodeOut {
    pub source: TcSource,
    pub fps: Fps,
    /// The generator starts here; the show timeline's 0 is here (seconds).
    pub start: f64,
    /// Added to what is sent, in frames.
    pub offset: f64,
    /// MIDI outputs that get MIDI Timecode.
    pub mtc: Vec<String>,
    /// Audio device LTC goes to, None = off.
    pub ltc_device: Option<String>,
    /// Channel on it (0-based).
    pub ltc_channel: u32,
    /// Peak level in dB.
    pub ltc_level: f64,
}

impl Default for TimecodeOut {
    fn default() -> Self {
        Self {
            source: TcSource::default(),
            fps: Fps::default(),
            start: 0.0,
            offset: 0.0,
            mtc: Vec::new(),
            ltc_device: None,
            ltc_channel: 0,
            ltc_level: -12.0,
        }
    }
}

/// Our generator: seconds since its start.
#[derive(Debug, Clone, Copy, Default)]
struct Generator {
    /// Position when it last started or stopped.
    base: f64,
    since: Option<Instant>,
}

impl Generator {
    fn secs(&self, now: Instant) -> f64 {
        self.base
            + self
                .since
                .map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f64())
    }

    fn command(&mut self, c: TimecodeCmd, now: Instant) {
        let run = match c {
            TimecodeCmd::Start => true,
            TimecodeCmd::Stop => false,
            TimecodeCmd::Toggle => self.since.is_none(),
            TimecodeCmd::Restart => {
                *self = Self {
                    base: 0.0,
                    since: self.since.map(|_| now),
                };
                return;
            }
        };
        if run != self.since.is_some() {
            *self = Self {
                base: self.secs(now),
                since: run.then_some(now),
            };
        }
    }
}

#[derive(Default)]
pub struct TimecodeOutState {
    generator: Generator,
    /// This frame's timecode to send (None: the source has none).
    pub now: Option<TcState>,
    ltc: Option<LtcOutput>,
    /// Device, channel and buffer it was opened with (or failed with).
    opened: Option<(String, u32, u32)>,
    /// When to try a failed / lost device again.
    retry_at: Option<Instant>,
    error: Option<String>,
}

impl LavmfxApp {
    pub(super) fn timecode_cmd(&mut self, c: TimecodeCmd) {
        self.tc_out.generator.command(c, Instant::now());
    }

    /// Once a frame, after the inputs and the show timeline moved.
    pub(super) fn tick_timecode_out(&mut self) {
        let p = &self.prefs.timecode_out;
        let at = Instant::now();
        // (seconds, seconds per second, running)
        let pos = match p.source {
            TcSource::Generator => {
                let g = &self.tc_out.generator;
                Some((p.start + g.secs(at), 1.0, g.since.is_some()))
            }
            TcSource::Timeline => {
                let rate = match self.comp.timeline.source {
                    TimeSource::Internal => self.comp.speed.value,
                    _ => 1.0,
                };
                let t = &self.tl_run.transport;
                Some((p.start + t.time, rate, t.playing && rate > 0.0))
            }
            TcSource::TimeOfDay => Some((lavmfx_core::schedule::seconds_of_day(), 1.0, true)),
            TcSource::Input(k) => self
                .smpte
                .now
                .get(k as usize)
                .copied()
                .flatten()
                .map(|n| (n.secs, 1.0, n.running)),
        };
        // A show render moves the timeline faster or slower than real time.
        let pos = pos.filter(|_| self.show_render.is_none());
        let now = pos.map(|(secs, rate, running)| TcState {
            secs: (secs + p.offset / p.fps.rate()).rem_euclid(DAY),
            rate,
            running,
            fps: p.fps,
            at,
        });
        self.tc_out.now = now;
        self.sync_ltc(at);
    }

    /// Keep the LTC stream in line with the settings.
    fn sync_ltc(&mut self, now: Instant) {
        let p = &self.prefs.timecode_out;
        let st = &mut self.tc_out;
        let want = p
            .ltc_device
            .clone()
            .map(|d| (d, p.ltc_channel, self.prefs.audio.buffer_size));
        if st.ltc.as_ref().is_some_and(LtcOutput::lost) {
            st.ltc = None;
            st.error = Some("the audio device went away".into());
            st.retry_at = Some(now + std::time::Duration::from_secs(5));
        }
        let retry = st.retry_at.is_some_and(|t| now >= t);
        if want != st.opened || retry {
            st.ltc = None;
            st.error = None;
            st.retry_at = None;
            if let Some((dev, ch, buffer)) = &want {
                match LtcOutput::open(dev, *ch, *buffer) {
                    Ok(o) => st.ltc = Some(o),
                    Err(e) => {
                        if st.opened != want {
                            log::warn!("LTC output: {e}");
                        }
                        st.error = Some(e);
                        st.retry_at = Some(now + std::time::Duration::from_secs(5));
                    }
                }
            }
            st.opened = want;
        }
        if let Some(o) = &st.ltc {
            o.set(st.now, 10f64.powf(p.ltc_level.min(0.0) / 20.0) as f32);
        }
    }

    /// A value sent to Timecode out's `source` or `fps` list
    /// (`/composition/timecode/source`, like its Start / Reset buttons):
    /// whether one was picked. `None` for other lists.
    pub(super) fn timecode_choice(&mut self, key: &str, v: &lavmfx_core::control::Value) -> Option<bool> {
        use lavmfx_core::control::{Value, norm, pick_option};
        /// The option `v` picks from `names`, from `cur`; a name before a
        /// number ("30" fps is not the 30th option).
        fn pick(names: &[String], cur: usize, v: &Value) -> Option<usize> {
            let by_name = |t: &str| names.iter().position(|n| norm(n) == norm(t));
            match v {
                Value::Str(t) if by_name(t).is_some() => by_name(t),
                _ => pick_option(names.len(), cur, v, by_name),
            }
        }
        let p = &mut self.prefs.timecode_out;
        let picked = match key {
            "source" => {
                let names: Vec<String> = TcSource::ALL.iter().map(|s| s.label()).collect();
                let cur = TcSource::ALL.iter().position(|s| *s == p.source).unwrap_or(0);
                pick(&names, cur, v).map(|i| p.source = TcSource::ALL[i])
            }
            "fps" => {
                let names: Vec<String> = Fps::ALL.iter().map(|f| f.label().to_owned()).collect();
                let cur = Fps::ALL.iter().position(|f| *f == p.fps).unwrap_or(0);
                pick(&names, cur, v).map(|i| p.fps = Fps::ALL[i])
            }
            _ => return None,
        };
        if picked.is_some() {
            self.prefs_dirty = Some(Instant::now());
        }
        Some(picked.is_some())
    }

    /// The lower half of the SMPTE panel.
    pub(super) fn timecode_out_section(&mut self, ui: &mut egui::Ui, devs: &lavmfx_audio::Devices) {
        let pal = theme::cur();
        let before = self.prefs.timecode_out.clone();
        let now = self.tc_out.now;
        let p = &mut self.prefs.timecode_out;
        let mut cmd = None;
        ui.horizontal(|ui| {
            ui.label(RichText::new("OUT").strong());
            let (text, color) = match &now {
                Some(n) => (
                    Timecode::from_seconds(n.secs_at(Instant::now()), n.fps).display(n.fps),
                    if n.running { pal.accent } else { pal.text },
                ),
                None => ("--:--:--:--".to_owned(), pal.text_weak),
            };
            ui.label(RichText::new(text).monospace().size(20.0).color(color))
                .on_hover_text("The timecode we send");
            let sent = !p.mtc.is_empty() || p.ltc_device.is_some();
            let state = match &now {
                _ if !sent => "not sent: pick MTC or LTC below",
                None => "no timecode",
                Some(n) if n.running => "sending",
                Some(_) => "stopped",
            };
            ui.add(egui::Label::new(RichText::new(state).small().weak()).truncate());
        });
        if p.source == TcSource::Generator {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                let mut on = self.tc_out.generator.since.is_some();
                let r = widgets::toggle_box(ui, &mut on, "RUN", "Run / stop the generator", vec2(48.0, 22.0));
                if r.clicked() {
                    cmd = Some(TimecodeCmd::Toggle);
                }
                signals_ui::button_target(ui, &r, LearnTarget::Address("/composition/timecode/toggle".into()));
                let r = ui
                    .add(egui::Button::new("Reset").min_size(vec2(48.0, 22.0)))
                    .on_hover_text("Back to the start timecode");
                if r.clicked() {
                    cmd = Some(TimecodeCmd::Restart);
                }
                signals_ui::button_target(ui, &r, LearnTarget::Address("/composition/timecode/restart".into()));
            });
        }
        egui::Grid::new("tc-out")
            .num_columns(2)
            .min_col_width(52.0)
            .spacing([8.0, 4.0])
            .show(ui, |ui| {
                let weak = |ui: &mut egui::Ui, t: &str| {
                    ui.label(RichText::new(t).weak());
                };
                weak(ui, "Source");
                ui.horizontal(|ui| {
                    let r = egui::ComboBox::from_id_salt("tc-out-source")
                        .selected_text(p.source.label())
                        .show_ui(ui, |ui| {
                            for s in TcSource::ALL {
                                ui.selectable_value(&mut p.source, s, s.label());
                            }
                        });
                    let r = r.response.on_hover_text("Where the timecode we send comes from");
                    signals_ui::button_target(ui, &r, LearnTarget::Address("/composition/timecode/source".into()));
                    let r = egui::ComboBox::from_id_salt("tc-out-fps")
                        .selected_text(p.fps.label())
                        .width(80.0)
                        .show_ui(ui, |ui| {
                            for f in Fps::ALL {
                                ui.selectable_value(&mut p.fps, f, f.label());
                            }
                        })
                        .response
                        .on_hover_text("Frame rate of the timecode we send");
                    signals_ui::button_target(ui, &r, LearnTarget::Address("/composition/timecode/fps".into()));
                });
                ui.end_row();
                if matches!(p.source, TcSource::Generator | TcSource::Timeline) {
                    weak(ui, "Start");
                    let fps = p.fps;
                    ui.add(
                        egui::DragValue::new(&mut p.start)
                            .range(0.0..=DAY - 1.0)
                            .speed(1.0 / fps.rate())
                            .custom_formatter(move |s, _| Timecode::from_seconds(s, fps).display(fps))
                            .custom_parser(move |t| {
                                Timecode::parse(t)
                                    .filter(|tc| tc.is_valid(fps))
                                    .map(|tc| tc.seconds(fps))
                            }),
                    )
                    .on_hover_text(match p.source {
                        TcSource::Timeline => "Timecode at the start of the show timeline (type HH:MM:SS:FF or drag)",
                        _ => "Timecode the generator starts from (type HH:MM:SS:FF or drag)",
                    });
                    ui.end_row();
                }
                weak(ui, "Offset");
                ui.add(
                    egui::DragValue::new(&mut p.offset)
                        .range(-100.0..=100.0)
                        .speed(0.1)
                        .fixed_decimals(1)
                        .suffix(" fr"),
                )
                .on_hover_text("Added to the timecode we send, to make up for a delay in the receiver");
                ui.end_row();

                weak(ui, "MTC to");
                let text = match p.mtc.as_slice() {
                    [] => "Off".to_owned(),
                    [one] => one.clone(),
                    many => format!("{} devices", many.len()),
                };
                egui::ComboBox::from_id_salt("tc-out-mtc")
                    .selected_text(text)
                    .width(ui.available_width().min(260.0))
                    .truncate()
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                    .show_ui(ui, |ui| {
                        let ports = &self.midi.ports.1;
                        let gone: Vec<String> = p.mtc.iter().filter(|n| !ports.contains(n)).cloned().collect();
                        if ports.is_empty() && gone.is_empty() {
                            ui.label(RichText::new("No MIDI outputs found").weak());
                        }
                        for n in ports.iter().chain(&gone) {
                            let mut on = p.mtc.contains(n);
                            if ui.checkbox(&mut on, n).changed() {
                                p.mtc.retain(|x| x != n);
                                if on {
                                    p.mtc.push(n.clone());
                                }
                            }
                        }
                    })
                    .response
                    .on_hover_text("MIDI Timecode: tick the MIDI outputs that get it");
                ui.end_row();

                weak(ui, "LTC to");
                let dev = devs.outputs.iter().find(|d| Some(&d.id) == p.ltc_device.as_ref());
                let text = match (&p.ltc_device, dev) {
                    (None, _) => "Off",
                    (_, Some(d)) => &d.name,
                    (Some(id), None) => id,
                };
                egui::ComboBox::from_id_salt("tc-out-ltc")
                .selected_text(text)
                .width(ui.available_width().min(260.0))
                .truncate()
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut p.ltc_device, None, "Off");
                    for d in &devs.outputs {
                        ui.selectable_value(&mut p.ltc_device, Some(d.id.clone()), &d.name);
                    }
                })
                .response
                .on_hover_text(
                    "LTC is an audio signal, a loud chirp on speakers: pick an output that is wired to the receiver",
                );
                ui.end_row();
                if p.ltc_device.is_some() {
                    weak(ui, "");
                    ui.horizontal(|ui| {
                        let channels = dev.map_or(2, |d| d.channels as u32).max(1);
                        egui::ComboBox::from_id_salt("tc-out-ch")
                            .selected_text(format!("Channel {}", p.ltc_channel + 1))
                            .width(90.0)
                            .show_ui(ui, |ui| {
                                for c in 0..channels {
                                    ui.selectable_value(&mut p.ltc_channel, c, format!("Channel {}", c + 1));
                                }
                            });
                        ui.add(
                            egui::DragValue::new(&mut p.ltc_level)
                                .range(-40.0..=0.0)
                                .speed(0.2)
                                .fixed_decimals(1)
                                .suffix(" dB"),
                        )
                        .on_hover_text("Level of the signal (−12 dB suits most line inputs)");
                    });
                    ui.end_row();
                }
            });
        if let Some(e) = &self.tc_out.error {
            ui.label(RichText::new(format!("LTC: {e}")).small().color(pal.danger));
        }
        if self.prefs.timecode_out != before {
            self.prefs_dirty = Some(Instant::now());
        }
        if let Some(c) = cmd {
            self.timecode_cmd(c);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn generator_runs_stops_and_restarts() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut g = Generator::default();
        assert_eq!(g.secs(at(5)), 0.0);
        g.command(TimecodeCmd::Start, at(5));
        g.command(TimecodeCmd::Start, at(6));
        assert_eq!(g.secs(at(8)), 3.0, "a second Start changes nothing");
        g.command(TimecodeCmd::Toggle, at(8));
        assert_eq!(g.secs(at(20)), 3.0);
        g.command(TimecodeCmd::Toggle, at(20));
        assert_eq!(g.secs(at(21)), 4.0, "carries on");
        g.command(TimecodeCmd::Restart, at(21));
        assert_eq!(g.secs(at(23)), 2.0, "still running");
        g.command(TimecodeCmd::Stop, at(23));
        g.command(TimecodeCmd::Restart, at(24));
        assert_eq!(g.secs(at(30)), 0.0);
    }
}

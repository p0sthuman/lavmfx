//! MIDI clock in and out (Preferences › MIDI). In: one chosen input sets the
//! tempo and the beat, its Start is our bar 1. Out: our beat to the ticked
//! outputs, sent by a thread of its own (`lavmfx_io::midisync`), which also
//! sends the MIDI Timecode of `timecode_out`.

use std::time::Instant;

use lavmfx_core::midiclock::{BeatState, ClockNow};
use lavmfx_io::midisync::{MidiSync, SyncState};

use super::LavmfxApp;

/// The tempo shown follows the measured one in steps of 0.1; it moves once
/// the measurement is further away than this (no flicker between two steps).
const TEMPO_STEP: f64 = 0.07;

#[derive(Default)]
pub struct MidiClockState {
    /// The clock coming in on the chosen input.
    pub now: Option<ClockNow>,
    /// Added to its beats: 0 after a Start; without one (we can't know the
    /// bar line) our beat carries on, and RESYNC sets it.
    offset: f64,
    epoch: Option<u64>,
    stopped: bool,
    thread: Option<MidiSync>,
    to: Vec<String>,
    /// What the Control Monitor last said the clock out does: devices,
    /// running, tempo (×10).
    shown: Option<(Vec<String>, bool, i64)>,
}

impl MidiClockState {
    /// Outputs that get the clock now.
    pub fn sending_to(&self) -> &[String] {
        &self.to
    }
}

/// Tempo to show for a measured one, None = keep `shown`.
fn shown_tempo(shown: f64, measured: f64) -> Option<f64> {
    ((measured - shown).abs() > TEMPO_STEP).then(|| (measured * 10.0).round() / 10.0)
}

impl LavmfxApp {
    /// Once a frame, after Link: follow the clock coming in, send ours.
    pub(super) fn tick_midi_clock(&mut self) {
        let d = &self.prefs.midi_devices;
        // The device whose clock we follow never gets ours back.
        let mut to = d.clock_out.clone();
        to.retain(|n| d.clock_in.as_ref() != Some(n));
        self.midi_clock.now = d.clock_in.as_ref().and_then(|n| self.midi.inputs.as_ref()?.clock(n));
        if !self.show_rendering() {
            self.follow_midi_clock();
        }

        let st = &mut self.midi_clock;
        st.to = to;
        let tc_to = &self.prefs.timecode_out.mtc;
        if st.to.is_empty() && tc_to.is_empty() {
            st.thread = None;
            return;
        }
        if st.thread.is_none() {
            st.thread = MidiSync::start()
                .map_err(|e| log::warn!("MIDI clock / timecode: {e}"))
                .ok();
        }
        // The Control Monitor: the clock out's state when it changes (not its
        // 24 ticks a beat).
        let now = (
            st.to.clone(),
            self.show_render.is_none() && !self.clock.paused(),
            (self.clock.bpm * 10.0).round() as i64,
        );
        if st.to.is_empty() {
            st.shown = None;
        } else if st.shown.as_ref() != Some(&now) {
            let text = format!(
                "clock → {}: {} at {:.1} BPM",
                now.0.join(", "),
                if now.1 { "running" } else { "stopped" },
                now.2 as f64 / 10.0
            );
            st.shown = Some(now);
            self.ctl_mon.note_out("MIDI", text);
        }
        let st = &mut self.midi_clock;
        if let Some(t) = &st.thread {
            t.set(SyncState {
                ports: self.midi.outputs.as_ref().map(|o| o.ports()).unwrap_or_default(),
                // A show render runs on its own time: silent meanwhile.
                clock: self.show_render.is_none().then(|| BeatState {
                    beats: self.clock.beats(),
                    bpm: self.clock.effective_bpm(),
                    at: Instant::now(),
                }),
                clock_to: st.to.clone(),
                transport: !self.prefs.midi_devices.clock_out_ticks_only,
                tc: self.tc_out.now,
                tc_to: tc_to.clone(),
            });
        }
    }

    /// Whether the MIDI clock coming in runs our beat now (Link goes first).
    pub(super) fn follows_midi_clock(&self) -> bool {
        self.midi_clock.now.is_some() && !self.prefs.ableton_link
    }

    fn follow_midi_clock(&mut self) {
        let Some(c) = self.midi_clock.now.filter(|_| !self.prefs.ableton_link) else {
            self.midi_clock.epoch = None;
            return;
        };
        let st = &mut self.midi_clock;
        if self.prefs.midi_devices.clock_in_stop && c.stopped != st.stopped {
            self.clock.set_paused(c.stopped);
        }
        st.stopped = c.stopped;
        let jumped = st.epoch != Some(c.epoch);
        if jumped {
            st.epoch = Some(c.epoch);
            st.offset = if c.from_start {
                // A Start: in step with the sender again.
                self.clock.unfollow();
                0.0
            } else {
                self.clock.beats() - c.beats
            };
        }
        if self.clock.paused() {
            return;
        }
        let tempo = &mut self.comp.tempo_controller.tempo;
        if let Some(t) = shown_tempo(tempo.value, c.bpm) {
            tempo.set(t);
        }
        self.clock.follow_smoothly(tempo.value, c.beats + st.offset);
        // A Start restarts the LFOs and sequencers too, like RESYNC.
        if jumped && c.from_start && c.beats.abs() < 1.0 {
            self.resync_signals = true;
        }
    }

    /// RESYNC while following: this moment is bar 1.
    pub(super) fn resync_midi_clock(&mut self) {
        if self.follows_midi_clock()
            && let Some(c) = &self.midi_clock.now
        {
            self.midi_clock.offset = -c.beats;
        }
    }

    /// Toolbar: whether the clock comes in (nothing without a chosen input).
    pub(super) fn midi_clock_lamp(&self) -> Option<(bool, String)> {
        let dev = self.prefs.midi_devices.clock_in.as_ref()?;
        Some(match self.midi_clock.now {
            Some(_) if self.prefs.ableton_link => (
                false,
                format!("MIDI clock from {dev} comes in, but Ableton Link sets the beat: turn LINK off to follow it"),
            ),
            Some(c) => (
                true,
                format!(
                    "Following the MIDI clock of {dev}: {:.1} BPM{}{}",
                    c.bpm,
                    if c.stopped { ", stopped" } else { "" },
                    if c.from_start {
                        ""
                    } else {
                        ". No Start heard yet: press RESYNC on beat 1, or restart the sender"
                    }
                ),
            ),
            None => (false, format!("Waiting for MIDI clock from {dev} (Preferences › MIDI)")),
        })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn tempo_shown_is_steady() {
        assert_eq!(super::shown_tempo(120.0, 128.04), Some(128.0));
        assert_eq!(super::shown_tempo(128.0, 128.06), None, "no flicker to 128.1");
        assert_eq!(super::shown_tempo(128.0, 128.09), Some(128.1));
    }
}

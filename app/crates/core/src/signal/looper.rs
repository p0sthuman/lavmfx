//! Gesture looper node: records a signal, a parameter or its own Input
//! fader on the clock's grid, then plays the take back in a loop.
//!
//! A take is saved in the composition as one sample per 1/[`RES`] beat. Its
//! length is whole bars (or beats; free with quantise Off): either the Bars
//! setting, or wherever Record / Play / Stop is pressed again, rounded up to
//! the next line. Starts wait for the next line too; a press just after a
//! line (within [`LATE`] beats) counts as on it, so a slightly late press
//! still lands on the beat.
//!
//! While playing, Overdub writes only where the input moves (touch: held for
//! [`TOUCH_HOLD`] seconds after the last move), Replace writes everything.
//! Both work on a copy and put it into the take when they end, so each pass
//! of writing is one undo step and the history doesn't see every frame.
//!
//! When stopped the output is the input (the looper is transparent). A
//! parameter that follows its own looper therefore keeps its value; while
//! the loop plays it follows the take, and moving it by hand during Overdub
//! records the move.

use serde::{Deserialize, Serialize};

use super::SignalCtx;
use crate::control::skip_runtime;
use crate::id::{Id, IdGen};
use crate::param::{EventParam, RangeParam};

/// Samples per beat.
pub const RES: f64 = 32.0;
/// Beats in a bar.
pub const BAR: f64 = 4.0;
/// Longest take, in bars.
pub const MAX_BARS: u32 = 64;
/// A press this many beats after a line counts as on the line.
pub const LATE: f64 = 0.125;
/// Seconds Overdub keeps writing after the input last moved.
pub const TOUCH_HOLD: f64 = 0.3;

/// What is recorded.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub enum Source {
    /// The looper's own Input fader (learn MIDI / OSC onto it).
    #[default]
    Input,
    /// Another signal.
    Signal(Id),
    /// A parameter, 0..1 across its range; `label` is how it's shown
    /// (its address when it was picked).
    Param { id: Id, label: String },
}

/// Where starts and ends land.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Quantise {
    /// At once; free lengths.
    Off,
    Beat,
    #[default]
    Bar,
}

impl Quantise {
    pub const ALL: [(Quantise, &'static str); 3] =
        [(Quantise::Off, "Off"), (Quantise::Beat, "Beat"), (Quantise::Bar, "Bar")];

    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|(q, _)| *q == self).map_or("?", |(_, n)| n)
    }

    /// The grid in beats (0 = none).
    pub fn unit(self) -> f64 {
        match self {
            Quantise::Off => 0.0,
            Quantise::Beat => 1.0,
            Quantise::Bar => BAR,
        }
    }
}

/// What the looper does now (runtime).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum State {
    #[default]
    Stopped,
    Recording,
    Playing,
    /// Playing, writing where the input moves.
    Overdub,
    /// Playing, writing everything.
    Replace,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            State::Stopped => "Stopped",
            State::Recording => "Recording",
            State::Playing => "Playing",
            State::Overdub => "Overdub",
            State::Replace => "Replace",
        }
    }

    /// Writes into the take.
    pub fn writes(self) -> bool {
        matches!(self, State::Recording | State::Overdub | State::Replace)
    }
}

/// A press (event parameter, panel button or REST).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    Record,
    Play,
    /// Play the take once, then stop.
    Once,
    Overdub,
    Replace,
    Stop,
}

impl Action {
    pub const ALL: [(Action, &'static str); 6] = [
        (Action::Record, "Record"),
        (Action::Play, "Play"),
        (Action::Once, "Once"),
        (Action::Overdub, "Overdub"),
        (Action::Replace, "Replace"),
        (Action::Stop, "Stop"),
    ];

    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|(a, _)| *a == self).map_or("?", |(_, n)| n)
    }
}

/// A gesture looper's settings and take (saved) and its play state
/// (runtime, kept through address round trips).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Looper {
    #[serde(default)]
    pub source: Source,
    /// The own fader, 0..1 (recorded with source Input).
    pub input: RangeParam,
    /// Take length in bars; 0 = until the next press.
    #[serde(default)]
    pub bars: u32,
    #[serde(default)]
    pub quantise: Quantise,
    /// The take, one sample per 1/RES beat (empty: nothing recorded).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub data: Vec<f32>,
    pub record: EventParam,
    pub play: EventParam,
    pub play_once: EventParam,
    pub overdub: EventParam,
    pub replace: EventParam,
    pub stop: EventParam,
    #[serde(default, rename = "rt_state", skip_serializing_if = "skip_runtime")]
    pub state: State,
    /// Playing through once (Once), then stopping.
    #[serde(default, rename = "rt_once", skip_serializing_if = "skip_runtime")]
    pub once: bool,
    /// A press waiting for its line: (what, at which beat).
    #[serde(default, rename = "rt_pending", skip_serializing_if = "skip_runtime")]
    pub pending: Option<(Action, f64)>,
    /// Beat where the take's start lies.
    #[serde(default, rename = "rt_origin", skip_serializing_if = "skip_runtime")]
    origin: f64,
    /// Recording: where it ends (beats from the origin) and what comes after.
    #[serde(default, rename = "rt_end", skip_serializing_if = "skip_runtime")]
    end: Option<(f64, State)>,
    /// The take being written (Recording, Overdub, Replace).
    #[serde(default, rename = "rt_take", skip_serializing_if = "skip_runtime")]
    take: Option<Vec<f32>>,
    /// Last written position (beats from the origin; in the loop for overdub).
    #[serde(default, rename = "rt_pos", skip_serializing_if = "skip_runtime")]
    pos: Option<f64>,
    /// Last frame's input and output.
    #[serde(default, rename = "rt_in", skip_serializing_if = "skip_runtime")]
    last_in: Option<f64>,
    #[serde(default, rename = "rt_lout", skip_serializing_if = "skip_runtime")]
    last_out: f64,
    /// Seconds of touch left (Overdub).
    #[serde(default, rename = "rt_touch", skip_serializing_if = "skip_runtime")]
    touch: f64,
}

/// Linear blend.
fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

impl Looper {
    /// Records its own fader, ends on the next press, on bars.
    pub fn new(ids: &mut IdGen) -> Self {
        let mut input = RangeParam::new(ids.alloc(), 0.0, 1.0, 0.0);
        input.default = Some(0.0);
        Self {
            source: Source::Input,
            input,
            bars: 0,
            quantise: Quantise::Bar,
            data: Vec::new(),
            record: EventParam::new(ids.alloc()),
            play: EventParam::new(ids.alloc()),
            play_once: EventParam::new(ids.alloc()),
            overdub: EventParam::new(ids.alloc()),
            replace: EventParam::new(ids.alloc()),
            stop: EventParam::new(ids.alloc()),
            state: State::Stopped,
            once: false,
            pending: None,
            origin: 0.0,
            end: None,
            take: None,
            pos: None,
            last_in: None,
            last_out: 0.0,
            touch: 0.0,
        }
    }

    /// The event parameter of each press.
    pub fn events(&self) -> [(Action, &EventParam); 6] {
        [
            (Action::Record, &self.record),
            (Action::Play, &self.play),
            (Action::Once, &self.play_once),
            (Action::Overdub, &self.overdub),
            (Action::Replace, &self.replace),
            (Action::Stop, &self.stop),
        ]
    }

    /// The take as it plays now (the copy being written, if any).
    pub fn samples(&self) -> &[f32] {
        match (&self.take, self.state) {
            (Some(t), State::Overdub | State::Replace) => t,
            _ => &self.data,
        }
    }

    /// Length of the take in beats (0 = none).
    pub fn len_beats(&self) -> f64 {
        self.data.len() as f64 / RES
    }

    /// Beats recorded so far (Recording), or the take's length.
    pub fn recorded_beats(&self) -> f64 {
        match (&self.take, self.state) {
            (Some(t), State::Recording) => t.len() as f64 / RES,
            _ => self.len_beats(),
        }
    }

    /// Where recording ends (beats), when known.
    pub fn record_end(&self) -> Option<f64> {
        self.end.map(|(e, _)| e)
    }

    /// Play head 0..1 through the take at clock position `beats`.
    pub fn position(&self, beats: f64) -> f64 {
        let len = self.len_beats();
        if len <= 0.0 || !matches!(self.state, State::Playing | State::Overdub | State::Replace) {
            return 0.0;
        }
        (beats - self.origin).rem_euclid(len) / len
    }

    /// Has an input value (outputs something meaningful). A looper whose
    /// parameter hasn't been read yet stays off the frame, so parameters
    /// following it keep their value meanwhile.
    pub fn ready(&self) -> bool {
        self.last_in.is_some()
    }

    /// Throw the take away and stop (an edit).
    pub fn clear(&mut self) {
        self.data.clear();
        self.take = None;
        self.state = State::Stopped;
        self.pending = None;
        self.end = None;
        self.once = false;
    }

    /// The line a press at `beats` lands on: just passed (within LATE) or
    /// the next one; `beats` itself with quantise Off.
    fn line(&self, beats: f64) -> f64 {
        let q = self.quantise.unit();
        if q <= 0.0 {
            return beats;
        }
        let f = (beats / q).floor() * q;
        if beats - f <= LATE.min(q * 0.5) { f } else { f + q }
    }

    /// Recording length when it ends at `pos` beats: rounded up to the grid
    /// (down when within LATE of a line), at least one unit.
    fn round_len(&self, pos: f64) -> f64 {
        let q = self.quantise.unit();
        if q <= 0.0 {
            return pos.max(1.0 / RES);
        }
        let n = ((pos - LATE.min(q * 0.5)) / q).ceil().max(1.0);
        n * q
    }

    /// Put the copy being written into the take.
    fn commit(&mut self) {
        if let Some(t) = self.take.take()
            && self.state != State::Recording
            && t != self.data
        {
            self.data = t;
        }
    }

    /// End a recording at `beats`: now, or at the next line; then `then`.
    fn end_recording(&mut self, beats: f64, then: State) {
        let pos = (beats - self.origin).max(0.0);
        let end = self.round_len(pos).min(f64::from(MAX_BARS) * BAR);
        self.end = Some((end, then));
        if pos >= end {
            self.finish_recording();
        }
    }

    /// The recording becomes the take.
    fn finish_recording(&mut self) {
        let Some((end, then)) = self.end.take() else {
            return;
        };
        let mut t = self.take.take().unwrap_or_default();
        let n = ((end * RES).round() as usize).max(1);
        let last = t.last().copied().unwrap_or(self.last_in.unwrap_or(0.0) as f32);
        t.resize(n, last);
        self.data = t;
        self.pos = None;
        self.state = then;
        self.once = false;
    }

    /// Handle a press at clock position `beats`.
    pub fn press(&mut self, a: Action, beats: f64) {
        match (a, self.state) {
            (Action::Stop, State::Recording) => self.end_recording(beats, State::Stopped),
            (Action::Stop, _) => {
                self.commit();
                self.state = State::Stopped;
                self.pending = None;
            }
            // A second press ends the recording and plays it.
            (Action::Record | Action::Play | Action::Once, State::Recording) => {
                self.end_recording(beats, State::Playing);
            }
            (Action::Overdub | Action::Replace, State::Recording) => {}
            (Action::Record, _) => {
                self.commit();
                self.pending = Some((Action::Record, self.line(beats)));
            }
            (Action::Play | Action::Once, State::Overdub | State::Replace) => {
                self.commit();
                self.state = State::Playing;
                self.once = a == Action::Once;
            }
            (Action::Play | Action::Once, State::Playing) => self.once = a == Action::Once,
            (Action::Play | Action::Once, State::Stopped) => {
                if !self.data.is_empty() {
                    self.pending = Some((a, self.line(beats)));
                }
            }
            (Action::Overdub | Action::Replace, _) if self.data.is_empty() => {
                // Nothing to write over yet: record.
                self.pending = Some((Action::Record, self.line(beats)));
            }
            (Action::Overdub | Action::Replace, State::Playing) => self.start_writing(a),
            (Action::Overdub, State::Overdub) | (Action::Replace, State::Replace) => {
                self.commit();
                self.state = State::Playing;
            }
            (Action::Overdub, State::Replace) => self.state = State::Overdub,
            (Action::Replace, State::Overdub) => self.state = State::Replace,
            (Action::Overdub | Action::Replace, State::Stopped) => {
                self.pending = Some((a, self.line(beats)));
            }
        }
    }

    /// Overdub / Replace from Playing: write into a copy.
    fn start_writing(&mut self, a: Action) {
        self.take = Some(self.data.clone());
        self.pos = None;
        self.state = if a == Action::Overdub {
            State::Overdub
        } else {
            State::Replace
        };
    }

    /// A press whose line came (`at`).
    fn start(&mut self, a: Action, at: f64) {
        match a {
            Action::Record => {
                self.origin = at;
                self.take = Some(Vec::new());
                self.pos = Some(0.0);
                self.state = State::Recording;
                self.once = false;
                self.end = (self.bars > 0).then(|| (f64::from(self.bars.min(MAX_BARS)) * BAR, State::Playing));
            }
            Action::Play | Action::Once => {
                self.origin = at;
                self.state = State::Playing;
                self.once = a == Action::Once;
            }
            Action::Overdub | Action::Replace => {
                self.origin = at;
                self.once = false;
                self.start_writing(a);
            }
            Action::Stop => {}
        }
    }

    /// The take at `pos` beats from the origin.
    fn read(&self, pos: f64) -> f64 {
        let s = self.samples();
        let n = s.len();
        if n == 0 {
            return 0.0;
        }
        let f = (pos * RES).rem_euclid(n as f64);
        let i = (f.floor() as usize).min(n - 1);
        let j = if self.once { (i + 1).min(n - 1) } else { (i + 1) % n };
        lerp(f64::from(s[i]), f64::from(s[j]), f - i as f64)
    }

    /// Write `a` → `b` over the sample times in [from, to) into `buf`
    /// (`grow`: recording appends).
    fn fill(buf: &mut Vec<f32>, from: f64, to: f64, a: f64, b: f64, grow: bool) {
        if to <= from {
            return;
        }
        let k0 = (from * RES).ceil().max(0.0) as usize;
        let k1 = (to * RES).ceil().max(0.0) as usize;
        if grow && buf.len() < k1 {
            let pad = buf.last().copied().unwrap_or(a as f32);
            buf.resize(k1, pad);
        }
        let span = to - from;
        for k in k0..k1.min(buf.len()) {
            let t = (k as f64 / RES - from) / span;
            buf[k] = lerp(a, b, t).clamp(0.0, 1.0) as f32;
        }
    }

    /// Write `a` → `b` from the last loop position to `p` (beats in a loop
    /// of `len`), across the wrap; a jump (clock moved) writes nothing.
    fn write_loop(&mut self, p: f64, len: f64, a: f64, b: f64) {
        let Some(buf) = self.take.as_mut() else {
            return;
        };
        if let Some(p0) = self.pos {
            if p >= p0 && p - p0 < len * 0.5 {
                Self::fill(buf, p0, p, a, b, false);
            } else if p < p0 && p0 - p > len * 0.5 {
                // Wrapped: the end of the loop, then its start.
                let span = len - p0 + p;
                let mid = if span > 0.0 { lerp(a, b, (len - p0) / span) } else { b };
                Self::fill(buf, p0, len, a, mid, false);
                Self::fill(buf, 0.0, p, mid, b, false);
            }
        }
        self.pos = Some(p);
    }

    /// Advance one frame and return the output. `input` is the source's
    /// value (None for a source not read yet / gone: the last one is held;
    /// ignored for source Input, which reads the own fader).
    pub fn step(&mut self, ctx: &SignalCtx, input: Option<f64>) -> f64 {
        let input = match self.source {
            Source::Input => Some(self.input.value),
            _ => input,
        }
        .map(|v| v.clamp(0.0, 1.0));
        let Some(x) = input.or(self.last_in) else {
            return self.last_out;
        };
        let prev = self.last_in.unwrap_or(x);
        let pressed: Vec<Action> = self
            .events()
            .iter()
            .filter(|(_, e)| ctx.fired.contains(&e.id))
            .map(|(a, _)| *a)
            .collect();
        for a in pressed {
            self.press(a, ctx.beats);
        }
        if let Some((a, at)) = self.pending
            && ctx.beats >= at - 1e-9
        {
            self.pending = None;
            self.start(a, at);
        }
        // Moved by someone other than this looper's own output.
        let eps = 1e-6;
        if (x - prev).abs() > eps && (x - self.last_out).abs() > eps {
            self.touch = TOUCH_HOLD;
        } else {
            self.touch = (self.touch - ctx.dt.max(0.0)).max(0.0);
        }
        let len = self.len_beats();
        let out = match self.state {
            State::Stopped => x,
            State::Recording => {
                let pos = ctx.beats - self.origin;
                let from = self.pos.unwrap_or(0.0);
                let cap = self.end.map_or(f64::from(MAX_BARS) * BAR, |(e, _)| e);
                if let Some(t) = self.take.as_mut()
                    && pos > from
                {
                    // From the take's start the first frame (a late press).
                    let a = if t.is_empty() { x } else { prev };
                    Self::fill(t, from, pos.min(cap), a, x, true);
                    self.pos = Some(pos);
                }
                if pos >= cap {
                    if self.end.is_none() {
                        self.end = Some((cap, State::Playing));
                    }
                    self.finish_recording();
                }
                x
            }
            State::Playing | State::Overdub | State::Replace if len > 0.0 => {
                let abs = ctx.beats - self.origin;
                if self.once && self.state == State::Playing && abs >= len {
                    self.state = State::Stopped;
                    self.once = false;
                    x
                } else {
                    let p = abs.rem_euclid(len);
                    match self.state {
                        State::Replace => {
                            self.write_loop(p, len, prev, x);
                            x
                        }
                        State::Overdub if self.touch > 0.0 => {
                            self.write_loop(p, len, prev, x);
                            x
                        }
                        State::Overdub => {
                            // Not touched: move the write head along only.
                            self.pos = Some(p);
                            self.read(p)
                        }
                        _ => self.read(p),
                    }
                }
            }
            // A take that's gone (undo, clear) stops the loop.
            State::Playing | State::Overdub | State::Replace => {
                self.take = None;
                self.state = State::Stopped;
                x
            }
        };
        self.last_in = Some(x);
        self.last_out = out;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs the looper at 60 frames per beat (120 BPM: 120 fps).
    struct Run {
        l: Looper,
        beats: f64,
    }

    const FPB: f64 = 60.0;

    impl Run {
        fn new() -> Self {
            Self {
                l: Looper::new(&mut IdGen::new()),
                beats: 0.0,
            }
        }

        /// One frame with the fader at `v` and these presses.
        fn frame(&mut self, v: f64, fired: &[Id]) -> f64 {
            self.beats += 1.0 / FPB;
            self.l.input.set(v);
            let ctx = SignalCtx {
                beats: self.beats,
                dt: 0.5 / FPB,
                fired,
                ..Default::default()
            };
            self.l.step(&ctx, None)
        }

        /// Frames until `beats`, the fader following `f(beats)`.
        fn until(&mut self, beats: f64, f: impl Fn(f64) -> f64) -> f64 {
            let mut out = 0.0;
            while self.beats + 1.0 / FPB <= beats + 1e-9 {
                let b = self.beats + 1.0 / FPB;
                out = self.frame(f(b), &[]);
            }
            out
        }

        fn press(&mut self, a: Action, v: f64) -> f64 {
            let id = self.l.events().iter().find(|(x, _)| *x == a).unwrap().1.id;
            self.frame(v, &[id])
        }
    }

    #[test]
    fn records_from_the_next_bar_then_loops() {
        let mut r = Run::new();
        r.until(1.5, |_| 0.2);
        assert_eq!(r.press(Action::Record, 0.2), 0.2, "stopped: the input passes");
        assert_eq!(r.l.pending.map(|p| p.1), Some(4.0), "waits for bar 2");
        r.until(3.9, |_| 0.2);
        assert_eq!(r.l.state, State::Stopped);
        // A ramp over the bar after the line.
        r.until(8.0, |b| (b - 4.0) / 4.0);
        assert_eq!(r.l.state, State::Recording);
        r.press(Action::Play, 1.0);
        r.until(8.1, |_| 1.0);
        // Pressed just after bar 3's line: one bar long.
        assert_eq!(r.l.state, State::Playing);
        assert_eq!(r.l.len_beats(), 4.0);
        assert_eq!(r.l.data.len(), 128);
        // Plays the ramp back, whatever the fader does.
        for b in [9.0, 10.0, 11.0, 13.0, 14.0] {
            let out = r.until(b, |_| 0.9);
            let want = (b - 8.0).rem_euclid(4.0) / 4.0;
            assert!((out - want).abs() < 0.02, "at beat {b}: {out} vs {want}");
        }
        assert!((r.l.position(14.0) - 0.5).abs() < 1e-9);
    }

    #[test]
    fn fixed_bars_end_by_themselves() {
        let mut r = Run::new();
        r.l.bars = 2;
        r.l.quantise = Quantise::Off;
        r.press(Action::Record, 0.0);
        assert_eq!(r.l.state, State::Recording, "quantise off: at once");
        r.until(8.1, |b| if b < 4.0 { 0.0 } else { 1.0 });
        assert_eq!(r.l.state, State::Playing);
        assert_eq!(r.l.len_beats(), 8.0);
        let out = r.until(10.5, |_| 0.5);
        assert!(out < 0.05, "first bar again: {out}");
        let out = r.until(14.5, |_| 0.5);
        assert!(out > 0.95, "second bar: {out}");
    }

    #[test]
    fn late_presses_land_on_the_line() {
        let mut r = Run::new();
        r.until(4.05, |_| 0.3);
        r.press(Action::Record, 0.3);
        assert_eq!(
            r.l.state,
            State::Recording,
            "late by less than LATE: now, from the line"
        );
        r.until(5.0, |_| 0.3);
        // The take starts at the line, filled from the first frame.
        assert_eq!(r.l.take.as_ref().unwrap()[0], 0.3);
        assert!(r.l.take.as_ref().unwrap().len() >= 30);
    }

    #[test]
    fn stop_ends_on_the_bar_and_play_waits() {
        let mut r = Run::new();
        r.press(Action::Record, 0.4);
        r.until(4.0, |_| 0.4);
        assert_eq!(r.l.state, State::Recording);
        r.until(5.5, |_| 0.6);
        r.press(Action::Stop, 0.6);
        assert_eq!(r.l.state, State::Recording, "until the bar ends");
        assert_eq!(r.l.record_end(), Some(8.0));
        r.until(8.2, |_| 0.6);
        assert_eq!(r.l.state, State::Stopped);
        assert_eq!(r.l.len_beats(), 8.0, "two bars");
        assert_eq!(r.frame(0.1, &[]), 0.1, "stopped: input passes");
        r.until(9.0, |_| 0.1);
        r.press(Action::Play, 0.1);
        assert_eq!(r.l.state, State::Stopped, "waits for the bar");
        r.until(12.05, |_| 0.1);
        assert_eq!(r.l.state, State::Playing);
        assert!((r.l.position(12.05) - 0.05 / 8.0).abs() < 1e-9, "from the start");
    }

    #[test]
    fn once_plays_through_then_stops() {
        let mut r = Run::new();
        r.l.bars = 1;
        r.press(Action::Record, 0.0);
        r.until(4.1, |b| (b / 4.0).min(1.0));
        assert_eq!(r.l.state, State::Playing);
        r.press(Action::Stop, 0.0);
        r.press(Action::Once, 0.0);
        r.until(7.9, |_| 0.0);
        assert_eq!(r.l.state, State::Stopped, "waits for the next bar");
        r.until(10.0, |_| 0.0);
        assert_eq!(r.l.state, State::Playing);
        assert!(r.l.once);
        let out = r.until(11.9, |_| 0.0);
        assert!(out > 0.9, "near the end: {out}");
        r.until(12.1, |_| 0.25);
        assert_eq!(r.l.state, State::Stopped);
        assert_eq!(r.frame(0.25, &[]), 0.25);
    }

    #[test]
    fn overdub_writes_only_where_moved() {
        let mut r = Run::new();
        r.l.bars = 1;
        r.l.quantise = Quantise::Off;
        r.press(Action::Record, 0.5);
        r.until(4.2, |_| 0.5);
        assert_eq!(r.l.state, State::Playing);
        let before = r.l.data.clone();
        r.press(Action::Overdub, 0.5);
        assert_eq!(r.l.state, State::Overdub);
        // The fader stays put through the next pass: nothing written.
        r.until(8.2, |_| 0.5);
        assert_eq!(r.l.take.as_ref(), Some(&before));
        // Move it during beat 2 of the loop (beats 9..10).
        r.until(9.0, |_| 0.5);
        r.until(10.0, |b| 0.5 + (b - 9.0) * 0.4);
        // Let go: the touch ends after TOUCH_HOLD.
        r.until(12.2, |_| 0.9);
        r.press(Action::Overdub, 0.9);
        assert_eq!(r.l.state, State::Playing, "pressed again: back to playing");
        assert!(r.l.take.is_none());
        let d = &r.l.data;
        assert_eq!(d[0], 0.5, "beat 1 untouched");
        assert!(d[48] > 0.6, "written while moving: {}", d[48]);
        assert_eq!(d[127], 0.5, "the end of the bar is untouched");
    }

    #[test]
    fn replace_writes_everything_and_undo_safe() {
        let mut r = Run::new();
        r.l.bars = 1;
        r.l.quantise = Quantise::Off;
        r.press(Action::Record, 0.0);
        r.until(4.1, |_| 0.0);
        r.press(Action::Replace, 1.0);
        let out = r.until(6.0, |_| 1.0);
        assert_eq!(out, 1.0, "the input is heard while replacing");
        assert!(r.l.data.iter().all(|&v| v == 0.0), "the take changes only at the end");
        r.until(8.5, |_| 1.0);
        r.press(Action::Stop, 1.0);
        assert_eq!(r.l.state, State::Stopped);
        assert!(r.l.data.iter().all(|&v| v == 1.0), "a full pass written");
        // The take going away (an undo to before the recording) stops it.
        r.press(Action::Play, 1.0);
        r.until(12.1, |_| 0.3);
        assert_eq!(r.l.state, State::Playing);
        r.l.data.clear();
        assert_eq!(r.frame(0.3, &[]), 0.3);
        assert_eq!(r.l.state, State::Stopped);
    }

    #[test]
    fn overdub_on_nothing_records() {
        let mut r = Run::new();
        r.l.quantise = Quantise::Off;
        r.press(Action::Overdub, 0.5);
        assert_eq!(r.l.state, State::Recording);
        r.press(Action::Play, 0.5);
        assert_eq!(r.l.pending, None);
        r.until(r.beats + 0.1, |_| 0.5);
        assert_eq!(r.l.state, State::Playing);
        assert!(r.l.len_beats() > 0.0);
    }

    #[test]
    fn a_source_not_read_yet_isnt_ready() {
        let mut l = Looper::new(&mut IdGen::new());
        l.source = Source::Signal(7);
        let ctx = SignalCtx::default();
        assert!(!l.ready());
        l.step(&ctx, None);
        assert!(!l.ready());
        assert_eq!(l.step(&ctx, Some(0.4)), 0.4);
        assert!(l.ready());
        assert_eq!(l.step(&ctx, None), 0.4, "a lost source holds");
    }

    /// A parameter that follows its own looper: its value comes back as
    /// the input one frame later, which isn't a touch.
    #[test]
    fn following_its_own_output_isnt_a_touch() {
        let mut l = Looper::new(&mut IdGen::new());
        l.source = Source::Param {
            id: 9,
            label: "p".into(),
        };
        l.quantise = Quantise::Off;
        l.data = (0..128).map(|k| k as f32 / 128.0).collect();
        let mut param = 0.0;
        let mut beats = 0.0;
        let frame = |l: &mut Looper, beats: f64, param: f64, fired: &[Id]| {
            l.step(
                &SignalCtx {
                    beats,
                    dt: 1.0 / 120.0,
                    fired,
                    ..Default::default()
                },
                Some(param),
            )
        };
        let od = l.overdub.id;
        let play = l.play.id;
        frame(&mut l, beats, param, &[play]);
        frame(&mut l, beats, param, &[od]);
        assert_eq!(l.state, State::Overdub);
        for _ in 0..240 {
            beats += 1.0 / 60.0;
            param = frame(&mut l, beats, param, &[]);
        }
        assert_eq!(l.take.as_deref(), Some(&l.data[..]), "nothing written");
    }

    #[test]
    fn saves_the_take_not_the_state() {
        let mut r = Run::new();
        r.l.bars = 1;
        r.l.quantise = Quantise::Off;
        r.press(Action::Record, 0.25);
        r.until(4.5, |_| 0.25);
        let j = serde_json::to_string(&r.l).unwrap();
        assert!(j.contains("\"data\"") && !j.contains("rt_"), "{j}");
        let back: Looper = serde_json::from_str(&j).unwrap();
        assert_eq!(back.data, r.l.data);
        assert_eq!(back.state, State::Stopped);
        let empty = serde_json::to_string(&Looper::new(&mut IdGen::new())).unwrap();
        assert!(!empty.contains("\"data\""));
    }
}

//! Step sequencer node: tracks of values, one per step, played by beat,
//! by time, by a position, or by hand.
//!
//! Every track is its own signal (its own id and name on the bus, see
//! [`super::Signals`]): a number track gives its step's number, a bool track
//! 1 while the step is lit (for the gate part of the step), an index track
//! its choice as `index / (count − 1)`, so a parameter with the range
//! 0..count−1 gets the index itself, and a colour track its colour's hue,
//! with the whole colour on the frame's colour channel for colour
//! parameters ([`super::SignalFrame::colour`]).
//!
//! The play head: a step count `c` (whole steps since the start) picks the
//! step through the direction ([`crate::chase::pick`], as Slice Chase
//! does), over the steps that aren't skipped. Number and colour tracks can
//! glide from their step to the next one ([`Curve`]); the next step is
//! picked ahead of time, so random order glides too.

use serde::{Deserialize, Serialize};

use super::SignalCtx;
use crate::chase::{Direction, pick};
use crate::control::skip_runtime;
use crate::drive::Curve;
use crate::effects::{format_color, parse_color};
use crate::id::{Id, IdGen};
use crate::param::{EventParam, RangeParam};

/// Most steps a sequencer has.
pub const MAX_STEPS: u32 = 64;
/// Most choices of an index track.
pub const MAX_COUNT: u32 = 64;

/// What moves the play head.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Advance {
    /// One step per Length beats, on the clock's beat grid.
    #[default]
    Beats,
    /// One step per Length seconds.
    Seconds,
    /// Position 0..1 across the steps (follow a signal or a drive with it).
    Position,
    /// Next / Previous presses.
    Manual,
}

impl Advance {
    pub const ALL: [(Advance, &'static str); 4] = [
        (Advance::Beats, "Beats"),
        (Advance::Seconds, "Seconds"),
        (Advance::Position, "Position"),
        (Advance::Manual, "Manual"),
    ];

    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|(a, _)| *a == self).map_or("?", |(_, n)| n)
    }

    /// Uses the Length parameter.
    pub fn timed(self) -> bool {
        matches!(self, Advance::Beats | Advance::Seconds)
    }
}

/// What a track holds per step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TrackKind {
    /// 0..1.
    #[default]
    Number,
    /// On or off.
    Bool,
    /// One of `count` choices.
    Index,
    /// A colour (#rrggbbaa).
    Colour,
}

impl TrackKind {
    pub const ALL: [(TrackKind, &'static str); 4] = [
        (TrackKind::Number, "Number"),
        (TrackKind::Bool, "Bool"),
        (TrackKind::Index, "Index"),
        (TrackKind::Colour, "Colour"),
    ];

    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|(k, _)| *k == self).map_or("?", |(_, n)| n)
    }

    /// Can glide between steps.
    pub fn glides(self) -> bool {
        matches!(self, TrackKind::Number | TrackKind::Colour)
    }
}

fn default_count() -> u32 {
    4
}

fn one() -> f64 {
    1.0
}

/// Quick ways to fill a track ([`Track::fill`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fill {
    /// Numbers, bools and indices 0; colours white.
    Clear,
    /// Up across the steps (indices count up and wrap; colours: a rainbow).
    Ramp,
    /// Random values (bools: on half the time).
    Random,
}

/// HSV (all 0..1) to RGBA.
fn hsv(h: f64, s: f64, v: f64) -> [f32; 4] {
    let h6 = h.rem_euclid(1.0) * 6.0;
    let k = |n: f64| {
        let k = (n + h6) % 6.0;
        v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)
    };
    [k(5.0) as f32, k(3.0) as f32, k(1.0) as f32, 1.0]
}

/// A colour step that was never set.
pub const WHITE: &str = "#ffffffff";

/// One track: a value per step, published as its own signal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    /// Its signal id (what parameters bind to).
    pub id: Id,
    /// Its signal name (unique on the bus, like a node's).
    pub name: String,
    #[serde(default)]
    pub kind: TrackKind,
    /// From a step towards the next (number and colour tracks; Hold: none).
    #[serde(default = "hold")]
    pub glide: Curve,
    /// Index tracks: how many choices (2..=64).
    #[serde(default = "default_count")]
    pub count: u32,
    /// Bool tracks: the part of a lit step that outputs 1 (0..1).
    #[serde(default = "one")]
    pub gate: f64,
    /// Per step: number 0..1, bool 0 / 1, index 0..count−1. Colour tracks
    /// use `colours`.
    #[serde(default)]
    pub values: Vec<f64>,
    /// Colour tracks: per step.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub colours: Vec<String>,
    /// Output this frame (runtime).
    #[serde(default, rename = "rt_out", skip_serializing_if = "skip_runtime")]
    pub out: f64,
    /// Colour this frame (runtime, colour tracks).
    #[serde(default, rename = "rt_rgba", skip_serializing_if = "skip_runtime")]
    pub rgba: [f32; 4],
}

fn hold() -> Curve {
    Curve::Hold
}

/// 0..1 hue of an RGB colour (0 for greys).
pub fn hue(c: [f32; 4]) -> f64 {
    let [r, g, b] = [c[0], c[1], c[2]].map(f64::from);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    if d <= 1e-9 {
        return 0.0;
    }
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h / 6.0
}

impl Track {
    /// An empty track of `kind` with `steps` steps.
    pub fn new(id: Id, name: String, kind: TrackKind, steps: u32) -> Self {
        let mut t = Self {
            id,
            name,
            kind,
            glide: Curve::Hold,
            count: default_count(),
            gate: 1.0,
            values: Vec::new(),
            colours: Vec::new(),
            out: 0.0,
            rgba: [0.0; 4],
        };
        t.fit(steps);
        t
    }

    /// Room for `steps` steps (never shortens: values past the step count
    /// stay, so making a sequence shorter and longer again keeps them).
    pub fn fit(&mut self, steps: u32) {
        let n = steps as usize;
        if self.values.len() < n {
            self.values.resize(n, 0.0);
        }
        if self.kind == TrackKind::Colour && self.colours.len() < n {
            self.colours.resize(n, WHITE.into());
        }
    }

    /// Switch to `kind`, keeping what can be kept (bools from numbers ≥ ½,
    /// indices clamped).
    pub fn set_kind(&mut self, kind: TrackKind, steps: u32) {
        self.kind = kind;
        let values = std::mem::take(&mut self.values);
        self.values = values.into_iter().map(|v| self.fix(v)).collect();
        self.fit(steps);
    }

    /// `v` as this track can hold it.
    pub fn fix(&self, v: f64) -> f64 {
        let v = if v.is_finite() { v } else { 0.0 };
        match self.kind {
            TrackKind::Number | TrackKind::Colour => v.clamp(0.0, 1.0),
            TrackKind::Bool => f64::from(u8::from(v >= 0.5)),
            TrackKind::Index => v.round().clamp(0.0, (self.count.max(2) - 1) as f64),
        }
    }

    /// Set step `i` (fixed to the kind); false past the end.
    pub fn set(&mut self, i: usize, v: f64) -> bool {
        let v = self.fix(v);
        match self.values.get_mut(i) {
            Some(slot) => {
                *slot = v;
                true
            }
            None => false,
        }
    }

    /// Value of step `i` (0 past the end).
    pub fn value(&self, i: usize) -> f64 {
        self.values.get(i).copied().unwrap_or(0.0)
    }

    /// Colour of step `i`.
    pub fn colour(&self, i: usize) -> [f32; 4] {
        parse_color(self.colours.get(i).map_or(WHITE, String::as_str))
    }

    /// Set colour step `i`; false past the end.
    pub fn set_colour(&mut self, i: usize, c: [f32; 4]) -> bool {
        match self.colours.get_mut(i) {
            Some(slot) => {
                *slot = format_color(c);
                true
            }
            None => false,
        }
    }

    /// Fill the first `steps` steps (`seed` for Random).
    pub fn fill(&mut self, how: Fill, steps: u32, seed: u64) {
        self.fit(steps);
        let n = steps as usize;
        let rnd = |i: usize| super::lfo::hash01(seed, i as i64);
        for i in 0..n {
            let x = if n > 1 { i as f64 / (n - 1) as f64 } else { 0.0 };
            if self.kind == TrackKind::Colour {
                let c = match how {
                    Fill::Clear => [1.0; 4],
                    Fill::Ramp => hsv(i as f64 / n as f64, 1.0, 1.0),
                    Fill::Random => hsv(rnd(i), 1.0, 1.0),
                };
                self.set_colour(i, c);
                continue;
            }
            let v = match (how, self.kind) {
                (Fill::Clear, _) => 0.0,
                (Fill::Ramp, TrackKind::Index) => (i as u32 % self.choices()) as f64,
                (Fill::Ramp, TrackKind::Bool) => f64::from(u8::from(i % 2 == 0)),
                (Fill::Ramp, _) => x,
                (Fill::Random, TrackKind::Index) => (rnd(i) * f64::from(self.choices())).floor(),
                (Fill::Random, _) => rnd(i),
            };
            self.set(i, v);
        }
    }

    /// Choices of an index track, at least 2.
    pub fn choices(&self) -> u32 {
        self.count.clamp(2, MAX_COUNT)
    }

    /// The output on step `cur`, `p` (0..1) of the way to step `ahead`.
    fn eval(&mut self, cur: usize, ahead: usize, p: f64) {
        let k = if self.glide == Curve::Hold || !self.kind.glides() {
            0.0
        } else {
            self.glide.shape(p.clamp(0.0, 1.0))
        };
        match self.kind {
            TrackKind::Number => {
                let (a, b) = (self.value(cur), self.value(ahead));
                self.out = a + (b - a) * k;
            }
            TrackKind::Bool => {
                let lit = self.value(cur) >= 0.5 && (self.gate >= 1.0 || p < self.gate);
                self.out = f64::from(u8::from(lit));
            }
            TrackKind::Index => {
                let top = (self.choices() - 1) as f64;
                self.out = self.value(cur).round().clamp(0.0, top) / top;
            }
            TrackKind::Colour => {
                let (a, b) = (self.colour(cur), self.colour(ahead));
                let k = k as f32;
                self.rgba = std::array::from_fn(|j| a[j] + (b[j] - a[j]) * k);
                self.out = hue(self.rgba);
            }
        }
    }
}

/// A step sequencer's settings and tracks (saved) and its play head
/// (runtime).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sequencer {
    #[serde(default)]
    pub advance: Advance,
    #[serde(default)]
    pub direction: Direction,
    /// Number of steps (1..=64).
    pub steps: u32,
    /// One step, in beats or seconds.
    pub length: RangeParam,
    /// Advance Position: where across the (not skipped) steps, 0..1.
    pub position: RangeParam,
    /// Back to the first step.
    pub restart: EventParam,
    /// Advance Manual: one step on / back.
    pub next: EventParam,
    pub prev: EventParam,
    /// Steps the play head passes over (per step; missing = played).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skip: Vec<bool>,
    #[serde(default)]
    pub tracks: Vec<Track>,
    /// Play head in steps since the start (runtime).
    #[serde(default, rename = "rt_t", skip_serializing_if = "skip_runtime")]
    pub t: f64,
    /// Beats at the last restart (runtime).
    #[serde(default, rename = "rt_origin", skip_serializing_if = "skip_runtime")]
    origin: f64,
    /// Step playing now, and the one after it (runtime).
    #[serde(default, rename = "rt_cur", skip_serializing_if = "skip_runtime")]
    pub cur: usize,
    #[serde(default, rename = "rt_ahead", skip_serializing_if = "skip_runtime")]
    pub ahead: usize,
    /// Part of the current step gone, 0..1 (runtime).
    #[serde(default, rename = "rt_phase", skip_serializing_if = "skip_runtime")]
    pub phase: f64,
    /// Step count `cur` was picked for (runtime; None: pick again).
    #[serde(default, rename = "rt_c", skip_serializing_if = "skip_runtime")]
    count: Option<i64>,
    /// Added to the step count when picking, so a change of the skipped
    /// steps carries on from the step playing instead of jumping (runtime).
    #[serde(default, rename = "rt_shift", skip_serializing_if = "skip_runtime")]
    shift: i64,
    /// The skipped steps changed: line the count up with the play head
    /// again (runtime).
    #[serde(default, rename = "rt_reskip", skip_serializing_if = "skip_runtime")]
    reskip: bool,
}

impl Sequencer {
    /// 16 steps of a quarter beat (one bar of sixteenths), no tracks.
    pub fn new(ids: &mut IdGen) -> Self {
        let mut length = RangeParam::new(ids.alloc(), 0.01, 16.0, 0.25);
        length.default = Some(0.25);
        Self {
            advance: Advance::Beats,
            direction: Direction::Forward,
            steps: 16,
            length,
            position: RangeParam::new(ids.alloc(), 0.0, 1.0, 0.0),
            restart: EventParam::new(ids.alloc()),
            next: EventParam::new(ids.alloc()),
            prev: EventParam::new(ids.alloc()),
            skip: Vec::new(),
            tracks: Vec::new(),
            t: 0.0,
            origin: 0.0,
            cur: 0,
            ahead: 0,
            phase: 0.0,
            count: None,
            shift: 0,
            reskip: false,
        }
    }

    /// The step count, 1..=64.
    pub fn len(&self) -> usize {
        self.steps.clamp(1, MAX_STEPS) as usize
    }

    /// Never empty (at least one step); for clippy.
    pub fn is_empty(&self) -> bool {
        false
    }

    /// Set the step count (1..=64); tracks keep their values.
    pub fn set_steps(&mut self, n: u32) {
        self.steps = n.clamp(1, MAX_STEPS);
        for t in &mut self.tracks {
            t.fit(self.steps);
        }
        self.count = None;
    }

    pub fn skipped(&self, i: usize) -> bool {
        self.skip.get(i).copied().unwrap_or(false)
    }

    /// Skip step `i` or play it again.
    pub fn set_skip(&mut self, i: usize, on: bool) {
        if i >= self.len() {
            return;
        }
        if self.skip.len() <= i {
            self.skip.resize(i + 1, false);
        }
        self.skip[i] = on;
        // Drop trailing "played" marks, so a sequence without skips saves none.
        while self.skip.last() == Some(&false) {
            self.skip.pop();
        }
        self.reskip = true;
    }

    /// Back to the first step, at clock position `beats`.
    pub fn restart_at(&mut self, beats: f64) {
        self.t = 0.0;
        self.origin = beats;
        self.shift = 0;
        self.count = None;
    }

    /// Speed up by `factor` (2: twice as fast) by dividing the step length.
    pub fn scale_speed(&mut self, factor: f64) {
        if factor > 0.0 && factor.is_finite() {
            let len = self.length.value / factor;
            self.length.set(len.clamp(self.length.min, self.length.max));
        }
    }

    /// The track with signal id `id`.
    pub fn track(&self, id: Id) -> Option<&Track> {
        self.tracks.iter().find(|t| t.id == id)
    }

    pub fn track_mut(&mut self, id: Id) -> Option<&mut Track> {
        self.tracks.iter_mut().find(|t| t.id == id)
    }

    /// After the skipped steps changed, at step count `tc`: the shift that
    /// makes the count land on the step playing now (or, when that one is
    /// skipped now, the next step played in the direction it was going), so
    /// the sequence carries on from there instead of jumping.
    fn carry_on(&self, active: &[usize], tc: i64) -> i64 {
        let m = active.len();
        let n = self.len();
        let d = self.direction;
        if d == Direction::Random || m == 0 {
            return self.shift;
        }
        // Going up the steps (Forward; Ping-Pong while the step after is higher).
        let up = match d {
            Direction::Backward => false,
            Direction::PingPong => self.ahead >= n || self.ahead > self.cur || self.cur == 0,
            _ => true,
        };
        let target = if active.contains(&self.cur) {
            self.cur
        } else {
            let next = |k: usize| if up { (self.cur + k) % n } else { (self.cur + n - k) % n };
            (1..=n).map(next).find(|s| active.contains(s)).unwrap_or(active[0])
        };
        let k = active.iter().position(|&a| a == target).unwrap_or(0);
        let period = match d {
            Direction::PingPong if m >= 2 => 2 * m as i64 - 2,
            _ => m as i64,
        };
        let fits = |s: i64| {
            let c = tc + s;
            pick(d, c, m, k, 0) == k
                && (d != Direction::PingPong || m < 2 || (pick(d, c + 1, m, k, 0) > k) == up || k == 0 || k == m - 1)
        };
        (0..period).find(|&s| fits(s)).unwrap_or(self.shift)
    }

    /// Advance one frame and set every track's output.
    pub fn step(&mut self, ctx: &SignalCtx, seed: u64) {
        if ctx.fired.contains(&self.restart.id) {
            self.restart_at(ctx.beats);
        }
        let n = self.len();
        for t in &mut self.tracks {
            t.fit(n as u32);
        }
        let active: Vec<usize> = (0..n).filter(|&i| !self.skipped(i)).collect();
        if active.is_empty() {
            // Everything skipped: hold.
            return;
        }
        let len = self.length.value.max(1e-3);
        match self.advance {
            Advance::Beats => self.t = (ctx.beats - self.origin) / len,
            Advance::Seconds => self.t += ctx.dt.max(0.0) / len,
            Advance::Manual => {
                let mut c = self.t.floor();
                if ctx.fired.contains(&self.next.id) {
                    c += 1.0;
                }
                if ctx.fired.contains(&self.prev.id) {
                    c -= 1.0;
                }
                self.t = c;
            }
            Advance::Position => {}
        }
        if self.advance == Advance::Position {
            // Straight across the played steps in order; the direction
            // doesn't apply.
            let x = self.position.value.clamp(0.0, 1.0) * active.len() as f64;
            let k = (x.floor() as usize).min(active.len() - 1);
            self.cur = active[k];
            self.ahead = active[(k + 1).min(active.len() - 1)];
            self.phase = (x - k as f64).clamp(0.0, 1.0);
            self.count = None;
        } else {
            let tc = self.t.floor() as i64;
            self.phase = self.t - tc as f64;
            if std::mem::take(&mut self.reskip) && self.count.is_some() {
                self.shift = self.carry_on(&active, tc);
                // The step after this one is picked again over the new steps.
                self.ahead = usize::MAX;
                self.count = Some(tc + self.shift);
            }
            let c = tc + self.shift;
            let at = |s: usize| active.iter().position(|&a| a == s).unwrap_or(0);
            let valid = active.contains(&self.cur) && active.contains(&self.ahead);
            if self.count != Some(c) || !valid {
                let d = self.direction;
                let m = active.len();
                self.cur = if self.count == Some(c) && active.contains(&self.cur) {
                    // Same step count, only the step after it went: keep playing this one.
                    self.cur
                } else if self.count == Some(c - 1) && valid {
                    // One step on: the step picked ahead (random stays as shown).
                    self.ahead
                } else {
                    active[pick(d, c, m, at(self.cur), seed)]
                };
                self.ahead = active[pick(d, c + 1, m, at(self.cur), seed)];
                self.count = Some(c);
            }
        }
        let (cur, ahead, p) = (self.cur, self.ahead, self.phase);
        for t in &mut self.tracks {
            t.eval(cur, ahead, p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seq(ids: &mut IdGen, kind: TrackKind, values: &[f64]) -> Sequencer {
        let mut s = Sequencer::new(ids);
        s.set_steps(values.len() as u32);
        let mut t = Track::new(ids.alloc(), "T".into(), kind, s.steps);
        for (i, v) in values.iter().enumerate() {
            t.set(i, *v);
        }
        s.tracks.push(t);
        s
    }

    fn at(beats: f64) -> SignalCtx<'static> {
        SignalCtx {
            beats,
            ..Default::default()
        }
    }

    fn out_at(s: &mut Sequencer, beats: f64) -> f64 {
        s.step(&at(beats), 1);
        s.tracks[0].out
    }

    #[test]
    fn beats_step_on_the_grid() {
        let mut ids = IdGen::new();
        let mut s = seq(&mut ids, TrackKind::Number, &[0.1, 0.2, 0.3, 0.4]);
        assert_eq!(out_at(&mut s, 0.0), 0.1);
        assert_eq!(out_at(&mut s, 0.3), 0.2, "quarter-beat steps");
        assert_eq!(out_at(&mut s, 0.74), 0.3);
        assert_eq!(out_at(&mut s, 1.0), 0.1, "wraps after 4 steps");
        assert!((s.phase - 0.0).abs() < 1e-9);
        // A restart counts from the press.
        let ctx = SignalCtx {
            beats: 1.6,
            fired: &[s.restart.id],
            ..Default::default()
        };
        s.step(&ctx, 1);
        assert_eq!(s.tracks[0].out, 0.1);
        assert_eq!(out_at(&mut s, 1.85), 0.2);
    }

    #[test]
    fn seconds_and_directions() {
        let mut ids = IdGen::new();
        let mut s = seq(&mut ids, TrackKind::Number, &[0.0, 0.5, 1.0]);
        s.advance = Advance::Seconds;
        s.length.set(0.5);
        s.direction = Direction::Backward;
        let dt = |dt| SignalCtx {
            dt,
            ..Default::default()
        };
        let mut seen = Vec::new();
        for _ in 0..4 {
            s.step(&dt(0.5), 1);
            seen.push(s.cur);
        }
        assert_eq!(seen, [1, 0, 2, 1], "backwards, one step per half second");
        s.direction = Direction::PingPong;
        s.restart_at(0.0);
        let mut seen = vec![];
        for _ in 0..6 {
            s.step(&dt(0.0), 1);
            seen.push(s.cur);
            s.step(&dt(0.5), 1);
        }
        assert_eq!(seen, [0, 1, 2, 1, 0, 1]);
    }

    #[test]
    fn skipped_steps_are_passed_over() {
        let mut ids = IdGen::new();
        let mut s = seq(&mut ids, TrackKind::Number, &[0.0, 0.25, 0.5, 0.75]);
        s.set_skip(1, true);
        s.set_skip(2, true);
        let played: Vec<usize> = (0..4)
            .map(|k| {
                s.step(&at(k as f64 * 0.25), 1);
                s.cur
            })
            .collect();
        assert_eq!(played, [0, 3, 0, 3]);
        s.set_skip(2, false);
        assert_eq!(s.skip, [false, true], "trailing played steps aren't stored");
        s.set_skip(1, false);
        assert!(s.skip.is_empty());
        // All skipped: the outputs hold.
        for i in 0..4 {
            s.set_skip(i, true);
        }
        let before = s.tracks[0].out;
        s.step(&at(9.3), 1);
        assert_eq!(s.tracks[0].out, before);
    }

    /// Skipping or playing a step again while it runs carries on from the
    /// step playing: no jump, then the new order.
    #[test]
    fn changing_skips_carries_on_from_the_step_playing() {
        for d in [Direction::Forward, Direction::Backward, Direction::PingPong] {
            let mut ids = IdGen::new();
            let mut s = seq(&mut ids, TrackKind::Number, &[0.0; 8]);
            s.direction = d;
            // Quarter-beat steps: run to beat 2.6 (step count 10).
            for k in 0..=10 {
                s.step(&at(k as f64 * 0.25 + 0.1), 1);
            }
            let playing = s.cur;
            let other = (0..8).find(|&i| i != playing && i != s.ahead).unwrap();
            s.set_skip(other, true);
            s.step(&at(2.6), 1);
            assert_eq!(s.cur, playing, "{d:?}: no jump");
            // From here on, every step is the neighbour of the last among the played ones.
            let active: Vec<usize> = (0..8).filter(|&i| i != other).collect();
            let mut last = active.iter().position(|&a| a == playing).unwrap() as i64;
            for k in 11..30 {
                s.step(&at(k as f64 * 0.25 + 0.1), 1);
                let now = active.iter().position(|&a| a == s.cur).unwrap() as i64;
                let gap = (now - last).rem_euclid(7);
                assert!(gap == 1 || gap == 6, "{d:?}: step {k}: {last} → {now}");
                last = now;
            }
        }
    }

    /// Skipping the step that plays now moves on to the next played one.
    #[test]
    fn a_skip_on_the_step_playing_moves_on() {
        let mut ids = IdGen::new();
        let mut s = seq(&mut ids, TrackKind::Number, &[0.0; 8]);
        s.step(&at(0.8), 1);
        assert_eq!(s.cur, 3);
        s.set_skip(3, true);
        s.step(&at(0.8), 1);
        assert_eq!(s.cur, 4, "on to the next step");
        s.step(&at(1.05), 1);
        assert_eq!(s.cur, 5);
        // Played again: the sequence keeps going from where it is.
        s.set_skip(3, false);
        s.step(&at(1.05), 1);
        assert_eq!(s.cur, 5);
        s.step(&at(1.3), 1);
        assert_eq!(s.cur, 6);
    }

    #[test]
    fn glides_towards_the_next_step() {
        let mut ids = IdGen::new();
        let mut s = seq(&mut ids, TrackKind::Number, &[0.0, 1.0]);
        assert_eq!(out_at(&mut s, 0.125), 0.0, "Hold by default");
        s.tracks[0].glide = Curve::Linear;
        assert!((out_at(&mut s, 0.125) - 0.5).abs() < 1e-9, "half-way to step 2");
        assert!((out_at(&mut s, 0.375) - 0.5).abs() < 1e-9, "… and back to step 1");
        // Random order glides to the step it will play next.
        s.set_steps(8);
        for i in 0..8 {
            s.tracks[0].set(i, i as f64 / 7.0);
        }
        s.direction = Direction::Random;
        for k in 0..40 {
            let b = k as f64 * 0.25;
            s.step(&at(b + 0.2), 1);
            let ahead = s.ahead;
            s.step(&at(b + 0.25), 1);
            assert_eq!(s.cur, ahead, "plays what it glided to");
        }
    }

    #[test]
    fn position_and_manual() {
        let mut ids = IdGen::new();
        let mut s = seq(&mut ids, TrackKind::Number, &[0.0, 0.25, 0.5, 0.75]);
        s.advance = Advance::Position;
        for (pos, cur) in [(0.0, 0), (0.3, 1), (0.99, 3), (1.0, 3)] {
            s.position.set(pos);
            s.step(&at(0.0), 1);
            assert_eq!(s.cur, cur, "position {pos}");
        }
        s.set_skip(0, true);
        s.position.set(0.0);
        s.step(&at(0.0), 1);
        assert_eq!(s.cur, 1, "across the played steps");
        s.set_skip(0, false);
        s.advance = Advance::Manual;
        s.restart_at(0.0);
        let press = |s: &mut Sequencer, id: Id| {
            let ids = [id];
            s.step(
                &SignalCtx {
                    beats: 50.0,
                    fired: &ids,
                    ..Default::default()
                },
                1,
            );
            s.cur
        };
        let (next, prev) = (s.next.id, s.prev.id);
        assert_eq!(out_at(&mut s, 10.0), 0.0, "time doesn't move it");
        assert_eq!(press(&mut s, next), 1);
        assert_eq!(press(&mut s, next), 2);
        assert_eq!(press(&mut s, prev), 1);
        assert_eq!(press(&mut s, prev), 0);
        assert_eq!(press(&mut s, prev), 3, "wraps");
    }

    #[test]
    fn bool_index_and_colour_tracks() {
        let mut ids = IdGen::new();
        let mut s = seq(&mut ids, TrackKind::Bool, &[1.0, 0.0, 0.7]);
        assert_eq!(s.tracks[0].values, [1.0, 0.0, 1.0], "bools from ≥ ½");
        assert_eq!(out_at(&mut s, 0.1), 1.0);
        s.tracks[0].gate = 0.5;
        assert_eq!(out_at(&mut s, 0.1), 1.0, "first half of the step");
        assert_eq!(out_at(&mut s, 0.2), 0.0, "gate closed");
        assert_eq!(out_at(&mut s, 0.3), 0.0, "off step");
        // Index: index / (count − 1).
        let mut s = seq(&mut ids, TrackKind::Index, &[0.0, 2.0, 9.0]);
        assert_eq!(s.tracks[0].values, [0.0, 2.0, 3.0], "clamped to 4 choices");
        assert_eq!(out_at(&mut s, 0.3), 2.0 / 3.0);
        s.tracks[0].count = 3;
        assert_eq!(out_at(&mut s, 0.6), 1.0, "fewer choices: clamped on output");
        // Colour: the colour, glided, and its hue as the number.
        let mut s = seq(&mut ids, TrackKind::Colour, &[0.0, 0.0]);
        assert_eq!(s.tracks[0].colours.len(), 2);
        s.tracks[0].set_colour(0, [1.0, 0.0, 0.0, 1.0]);
        s.tracks[0].set_colour(1, [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(out_at(&mut s, 0.0), 0.0, "red");
        assert_eq!(s.tracks[0].rgba, [1.0, 0.0, 0.0, 1.0]);
        assert!((out_at(&mut s, 0.3) - 2.0 / 3.0).abs() < 1e-6, "blue");
        s.tracks[0].glide = Curve::Linear;
        s.step(&at(0.125), 1);
        assert_eq!(s.tracks[0].rgba, [0.5, 0.0, 0.5, 1.0]);
        assert!((hue([0.0, 1.0, 0.0, 1.0]) - 1.0 / 3.0).abs() < 1e-9);
        assert_eq!(hue([0.5, 0.5, 0.5, 1.0]), 0.0);
    }

    #[test]
    fn step_count_keeps_values_and_kinds_convert() {
        let mut ids = IdGen::new();
        let mut s = seq(&mut ids, TrackKind::Number, &[0.2, 0.8, 0.6, 0.1]);
        s.set_steps(2);
        assert_eq!(s.len(), 2);
        s.set_steps(4);
        assert_eq!(s.tracks[0].values, [0.2, 0.8, 0.6, 0.1], "shorter and back: kept");
        s.set_steps(500);
        assert_eq!(s.len(), 64);
        assert_eq!(s.tracks[0].values.len(), 64);
        s.set_steps(0);
        assert_eq!(s.len(), 1);
        let t = &mut s.tracks[0];
        t.set_kind(TrackKind::Bool, 4);
        assert_eq!(&t.values[..4], [0.0, 1.0, 1.0, 0.0]);
        t.set_kind(TrackKind::Colour, 4);
        assert_eq!(t.colours.len(), 4);
        assert!(!t.set(99, 1.0), "past the end");
    }

    #[test]
    fn fills() {
        let mut ids = IdGen::new();
        let mut t = Track::new(ids.alloc(), "T".into(), TrackKind::Number, 5);
        t.fill(Fill::Ramp, 5, 0);
        assert_eq!(&t.values[..5], [0.0, 0.25, 0.5, 0.75, 1.0]);
        t.fill(Fill::Random, 5, 9);
        assert!(t.values.iter().all(|v| (0.0..1.0).contains(v)));
        let again = t.values.clone();
        t.fill(Fill::Random, 5, 9);
        assert_eq!(t.values, again, "same seed, same values");
        t.fill(Fill::Clear, 5, 0);
        assert!(t.values.iter().all(|&v| v == 0.0));
        t.set_kind(TrackKind::Index, 5);
        t.count = 3;
        t.fill(Fill::Ramp, 5, 0);
        assert_eq!(&t.values[..5], [0.0, 1.0, 2.0, 0.0, 1.0]);
        t.fill(Fill::Random, 5, 3);
        assert!(t.values.iter().all(|&v| v == v.round() && v <= 2.0));
        t.set_kind(TrackKind::Colour, 5);
        t.fill(Fill::Ramp, 5, 0);
        assert_eq!(t.colour(0), [1.0, 0.0, 0.0, 1.0], "a rainbow from red");
        assert!((hue(t.colour(2)) - 0.4).abs() < 0.01);
        assert_eq!(hsv(1.0 / 3.0, 1.0, 1.0), [0.0, 1.0, 0.0, 1.0]);
    }

    #[test]
    fn saves_settings_not_the_play_head() {
        let mut ids = IdGen::new();
        let mut s = seq(&mut ids, TrackKind::Colour, &[0.0; 3]);
        s.step(&at(0.3), 1);
        let json = serde_json::to_string(&s).unwrap();
        for k in ["rt_t", "rt_cur", "rt_out", "rt_rgba", "skip"] {
            assert!(!json.contains(k), "{k} in {json}");
        }
        let back: Sequencer = serde_json::from_str(&json).unwrap();
        assert_eq!(back.tracks[0].colours, s.tracks[0].colours);
        assert_eq!(back.cur, 0);
        // A track saved by hand with only a name and an id loads.
        let t: Track = serde_json::from_str(r#"{"id": 5, "name": "Kick"}"#).unwrap();
        assert_eq!(
            (t.kind, t.glide, t.count, t.gate),
            (TrackKind::Number, Curve::Hold, 4, 1.0)
        );
    }
}

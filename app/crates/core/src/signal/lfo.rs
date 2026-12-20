//! LFO node: a repeating wave (sine, triangle, saw, square, random, or a
//! drawn curve) over a length in seconds or beats.
//!
//! The node's time is `t`, counted in cycles. In beats it follows the
//! composition clock (`t = (beats − origin) / length`), so every LFO in beats
//! stays on the beat grid; in seconds it adds up `dt`. The play mode turns
//! `t` into a phase 0..1 (Loop wraps, Bounce goes there and back, Once stops
//! at the end); the wave turns the phase into the output 0..1.
//!
//! Restart (an event parameter, so OSC / MIDI / keys can fire it) puts `t`
//! back to 0; in beats the grid then counts from that moment.
//!
//! Recording: [`Lfo::record`] samples another signal over one cycle of this
//! LFO, by phase, and makes the result the drawn curve.

use serde::{Deserialize, Serialize};

use super::SignalCtx;
use crate::control::skip_runtime;
use crate::drive::{EnvPoint, Envelope};
use crate::id::{Id, IdGen};
use crate::param::{EventParam, RangeParam};

/// Wave shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Wave {
    /// Starts at 0, peaks at half the cycle.
    #[default]
    Sine,
    /// Up then down; Width sets where the peak is.
    Triangle,
    SawUp,
    SawDown,
    /// 1 for the first Width of the cycle, then 0.
    Square,
    /// A new random value each cycle, held.
    Random,
    /// Random values each cycle, glided between.
    SmoothRandom,
    /// The drawn curve.
    Curve,
}

impl Wave {
    pub const ALL: [(Wave, &'static str); 8] = [
        (Wave::Sine, "Sine"),
        (Wave::Triangle, "Triangle"),
        (Wave::SawUp, "Saw Up"),
        (Wave::SawDown, "Saw Down"),
        (Wave::Square, "Square"),
        (Wave::Random, "Random"),
        (Wave::SmoothRandom, "Smooth Random"),
        (Wave::Curve, "Curve"),
    ];

    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|(w, _)| *w == self).map_or("?", |(_, n)| n)
    }

    /// Uses the Width parameter.
    pub fn has_width(self) -> bool {
        matches!(self, Wave::Triangle | Wave::Square)
    }
}

/// What the length counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Unit {
    #[default]
    Beats,
    Seconds,
}

impl Unit {
    pub const ALL: [(Unit, &'static str); 2] = [(Unit::Beats, "Beats"), (Unit::Seconds, "Seconds")];

    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|(u, _)| *u == self).map_or("?", |(_, n)| n)
    }
}

/// How time becomes phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum LoopMode {
    #[default]
    Loop,
    /// 0 → 1 in one length, back to 0 in the next.
    Bounce,
    /// 0 → 1 once after a restart, then holds.
    Once,
}

impl LoopMode {
    pub const ALL: [(LoopMode, &'static str); 3] = [
        (LoopMode::Loop, "Loop"),
        (LoopMode::Bounce, "Bounce"),
        (LoopMode::Once, "Once"),
    ];

    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|(m, _)| *m == self).map_or("?", |(_, n)| n)
    }
}

/// Bins a recording is sampled into (points of the curve it makes).
pub const REC_BINS: usize = 32;

/// A recording in progress (runtime).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Recording {
    /// The signal being recorded.
    pub source: Id,
    /// Cycles covered so far; done at 1.
    pub done: f64,
    sums: Vec<f64>,
    counts: Vec<u32>,
}

impl Recording {
    fn new(source: Id) -> Self {
        Self {
            source,
            done: 0.0,
            sums: vec![0.0; REC_BINS],
            counts: vec![0; REC_BINS],
        }
    }

    fn add(&mut self, phase: f64, v: f64) {
        let i = ((phase.clamp(0.0, 1.0) * REC_BINS as f64) as usize).min(REC_BINS - 1);
        self.sums[i] += v.clamp(0.0, 1.0);
        self.counts[i] += 1;
    }

    /// The curve the samples make: one point per filled bin, the ends at
    /// the first and last of them. None when nothing was sampled.
    fn curve(&self) -> Option<Envelope> {
        let pts: Vec<(f64, f64)> = (0..REC_BINS)
            .filter(|&i| self.counts[i] > 0)
            .map(|i| ((i as f64 + 0.5) / REC_BINS as f64, self.sums[i] / self.counts[i] as f64))
            .collect();
        let (first, last) = (pts.first()?.1, pts.last()?.1);
        let p = |x, y| EnvPoint {
            x,
            y,
            curve: Default::default(),
        };
        let mut points = vec![p(0.0, first)];
        points.extend(pts.iter().map(|&(x, y)| p(x, y)));
        points.push(p(1.0, last));
        Some(Envelope { points })
    }
}

/// An LFO's settings (saved) and its time (runtime).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lfo {
    #[serde(default)]
    pub wave: Wave,
    #[serde(default)]
    pub unit: Unit,
    #[serde(default)]
    pub mode: LoopMode,
    /// One cycle, in beats or seconds.
    pub length: RangeParam,
    /// Phase offset 0..1 (where in the cycle the beat grid / time 0 falls).
    pub phase: RangeParam,
    /// Peak (Triangle) or on time (Square), 0..1 of the cycle.
    pub width: RangeParam,
    /// The drawn curve (wave Curve).
    #[serde(default)]
    pub curve: Envelope,
    /// Back to the start.
    pub restart: EventParam,
    /// Time in cycles since the start (runtime).
    #[serde(default, rename = "rt_t", skip_serializing_if = "skip_runtime")]
    pub t: f64,
    /// Beats at the last restart (runtime).
    #[serde(default, rename = "rt_origin", skip_serializing_if = "skip_runtime")]
    origin: f64,
    /// Recording in progress (runtime).
    #[serde(default, rename = "rt_rec", skip_serializing_if = "skip_runtime")]
    pub rec: Option<Recording>,
}

/// The random sequence of node `id` (Random waves differ per node).
pub fn seed(id: Id) -> u64 {
    (id as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1
}

/// 0..1 from a seed and a cycle number (splitmix64).
pub fn hash01(seed: u64, n: i64) -> f64 {
    let mut z = seed ^ (n as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    (z >> 11) as f64 / (1u64 << 53) as f64
}

impl Lfo {
    /// A sine over 4 beats.
    pub fn new(ids: &mut IdGen) -> Self {
        let mut length = RangeParam::new(ids.alloc(), 0.01, 64.0, 4.0);
        length.default = Some(4.0);
        let mut width = RangeParam::new(ids.alloc(), 0.0, 1.0, 0.5);
        width.default = Some(0.5);
        Self {
            wave: Wave::Sine,
            unit: Unit::Beats,
            mode: LoopMode::Loop,
            length,
            phase: RangeParam::new(ids.alloc(), 0.0, 1.0, 0.0),
            width,
            curve: Envelope::default(),
            restart: EventParam::new(ids.alloc()),
            t: 0.0,
            origin: 0.0,
            rec: None,
        }
    }

    /// Back to the start of the cycle, at clock position `beats`.
    pub fn restart_at(&mut self, beats: f64) {
        self.t = 0.0;
        self.origin = beats;
    }

    /// Speed up by `factor` (2: twice as fast, 0.5: half speed) by
    /// dividing the length, kept within its range.
    pub fn scale_speed(&mut self, factor: f64) {
        if factor > 0.0 && factor.is_finite() {
            let len = self.length.value / factor;
            self.length.set(len.clamp(self.length.min, self.length.max));
        }
    }

    /// Start sampling `source` over the next cycle.
    pub fn record(&mut self, source: Id) {
        self.rec = Some(Recording::new(source));
    }

    /// Phase 0..1 at time `t` (cycles) in the play mode.
    pub fn phase_at(&self, t: f64) -> f64 {
        let u = t + self.phase.value;
        match self.mode {
            LoopMode::Loop => u.rem_euclid(1.0),
            LoopMode::Bounce => 1.0 - ((u * 0.5).rem_euclid(1.0) * 2.0 - 1.0).abs(),
            LoopMode::Once => u.clamp(0.0, 1.0),
        }
    }

    /// The phase now.
    pub fn phase_now(&self) -> f64 {
        self.phase_at(self.t)
    }

    /// Cycle number now (what Random waves change with).
    pub fn cycle(&self) -> i64 {
        (self.t + self.phase.value).floor() as i64
    }

    /// The wave at phase `p` in cycle number `cycle` (random waves only).
    pub fn wave_at(&self, p: f64, cycle: i64, seed: u64) -> f64 {
        let w = self.width.value.clamp(0.0, 1.0);
        let v = match self.wave {
            Wave::Sine => 0.5 - 0.5 * (std::f64::consts::TAU * p).cos(),
            Wave::Triangle => {
                if p < w {
                    p / w
                } else if w >= 1.0 {
                    1.0
                } else {
                    (1.0 - p) / (1.0 - w)
                }
            }
            Wave::SawUp => p,
            Wave::SawDown => 1.0 - p,
            Wave::Square => f64::from(u8::from(p < w)),
            Wave::Random => hash01(seed, cycle),
            Wave::SmoothRandom => {
                let (a, b) = (hash01(seed, cycle), hash01(seed, cycle + 1));
                a + (b - a) * p * p * (3.0 - 2.0 * p)
            }
            Wave::Curve => self.curve.eval(p),
        };
        v.clamp(0.0, 1.0)
    }

    /// Advance one frame and return the output. `source` is the recorded
    /// signal's latest output (None if it's gone: the recording stops).
    /// A finished recording replaces the curve and switches to it.
    pub fn step(&mut self, ctx: &SignalCtx, seed: u64, source: Option<f64>) -> f64 {
        if ctx.fired.contains(&self.restart.id) {
            self.restart_at(ctx.beats);
        }
        let len = self.length.value.max(1e-3);
        let before = self.t;
        self.t = match self.unit {
            Unit::Beats => (ctx.beats - self.origin) / len,
            Unit::Seconds => self.t + ctx.dt.max(0.0) / len,
        };
        if self.mode == LoopMode::Once {
            // Stop counting at the end, so a later restart isn't needed to
            // reach it again after a tempo change.
            self.t = self.t.min(1.0 - self.phase.value);
        }
        // A jump (clock moved back, resync) isn't recorded as progress.
        let advance = (self.t - before).clamp(0.0, 1.0);
        let p = self.phase_now();
        if let Some(rec) = &mut self.rec {
            match source {
                Some(v) => {
                    rec.add(p, v);
                    rec.done += advance;
                }
                None => self.rec = None,
            }
        }
        if self.rec.as_ref().is_some_and(|r| r.done >= 1.0)
            && let Some(rec) = self.rec.take()
            && let Some(curve) = rec.curve()
        {
            self.curve = curve;
            self.wave = Wave::Curve;
        }
        self.wave_at(p, self.cycle(), seed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lfo() -> Lfo {
        Lfo::new(&mut IdGen::new())
    }

    fn at(beats: f64) -> SignalCtx<'static> {
        SignalCtx {
            beats,
            ..Default::default()
        }
    }

    #[test]
    fn waves_at_known_phases() {
        let mut l = lfo();
        let check = |l: &Lfo, cases: &[(f64, f64)]| {
            for &(p, v) in cases {
                assert!((l.wave_at(p, 0, 1) - v).abs() < 1e-9, "{:?} at {p}", l.wave);
            }
        };
        check(&l, &[(0.0, 0.0), (0.25, 0.5), (0.5, 1.0), (0.75, 0.5)]);
        l.wave = Wave::Triangle;
        check(&l, &[(0.0, 0.0), (0.25, 0.5), (0.5, 1.0), (0.75, 0.5)]);
        l.width.set(0.25);
        check(&l, &[(0.125, 0.5), (0.25, 1.0), (0.625, 0.5)]);
        l.width.set(1.0);
        check(&l, &[(0.5, 0.5), (1.0, 1.0)]);
        l.width.set(0.0);
        check(&l, &[(0.0, 1.0), (0.5, 0.5)]);
        l.wave = Wave::SawUp;
        check(&l, &[(0.0, 0.0), (0.3, 0.3)]);
        l.wave = Wave::SawDown;
        check(&l, &[(0.0, 1.0), (0.3, 0.7)]);
        l.wave = Wave::Square;
        l.width.set(0.25);
        check(&l, &[(0.0, 1.0), (0.2, 1.0), (0.25, 0.0), (0.9, 0.0)]);
        l.wave = Wave::Curve;
        l.curve.move_point(1, 1.0, 0.0);
        l.curve.insert(0.5, 1.0);
        check(&l, &[(0.0, 0.0), (0.25, 0.5), (0.5, 1.0)]);
    }

    #[test]
    fn random_waves_hold_per_cycle() {
        let mut l = lfo();
        l.wave = Wave::Random;
        let a = l.wave_at(0.1, 3, 7);
        assert_eq!(l.wave_at(0.9, 3, 7), a, "held through the cycle");
        assert_ne!(l.wave_at(0.1, 4, 7), a, "new value next cycle");
        assert_ne!(l.wave_at(0.1, 3, 8), a, "another node, another sequence");
        l.wave = Wave::SmoothRandom;
        assert_eq!(l.wave_at(0.0, 3, 7), a, "glides from the cycle's value");
        let next = hash01(7, 4);
        assert!((l.wave_at(1.0, 3, 7) - next).abs() < 1e-12, "… to the next one");
        for k in 0..100 {
            let v = hash01(k, -(k as i64));
            assert!((0.0..1.0).contains(&v));
        }
    }

    #[test]
    fn beats_lock_to_the_grid() {
        let mut l = lfo();
        l.wave = Wave::SawUp;
        assert_eq!(l.step(&at(1.0), 1, None), 0.25);
        assert_eq!(l.step(&at(6.0), 1, None), 0.5, "4-beat cycle, wraps");
        l.phase.set(0.25);
        assert_eq!(l.step(&at(6.0), 1, None), 0.75, "offset");
        l.phase.set(0.0);
        // Restart: the grid counts from the press.
        let ctx = SignalCtx {
            beats: 7.0,
            fired: &[l.restart.id],
            ..Default::default()
        };
        assert_eq!(l.step(&ctx, 1, None), 0.0);
        assert_eq!(l.step(&at(8.0), 1, None), 0.25);
    }

    #[test]
    fn seconds_bounce_and_once() {
        let mut l = lfo();
        l.wave = Wave::SawUp;
        l.unit = Unit::Seconds;
        l.length.set(2.0);
        let dt = |dt| SignalCtx {
            dt,
            ..Default::default()
        };
        assert_eq!(l.step(&dt(0.5), 1, None), 0.25);
        assert_eq!(l.step(&dt(2.0), 1, None), 0.25, "wrapped");
        l.mode = LoopMode::Bounce;
        assert_eq!(l.step(&dt(1.0), 1, None), 0.25, "t 1.75: on the way back");
        assert_eq!(l.step(&dt(2.5), 1, None), 1.0, "t 3: at the top again");
        l.mode = LoopMode::Once;
        l.restart_at(0.0);
        assert_eq!(l.step(&dt(1.0), 1, None), 0.5);
        assert_eq!(l.step(&dt(9.0), 1, None), 1.0, "holds at the end");
        assert_eq!(l.t, 1.0);
        l.restart_at(0.0);
        assert_eq!(l.step(&dt(0.5), 1, None), 0.25, "plays again after a restart");
    }

    #[test]
    fn speed_doubles_and_halves_within_range() {
        let mut l = lfo();
        l.scale_speed(2.0);
        assert_eq!(l.length.value, 2.0, "×2: half the length");
        l.scale_speed(0.5);
        l.scale_speed(0.5);
        assert_eq!(l.length.value, 8.0, "/2 twice");
        for _ in 0..10 {
            l.scale_speed(0.5);
        }
        assert_eq!(l.length.value, 64.0, "stops at the longest");
        for _ in 0..20 {
            l.scale_speed(2.0);
        }
        assert_eq!(l.length.value, 0.01, "stops at the shortest");
        l.scale_speed(0.0);
        assert_eq!(l.length.value, 0.01, "nonsense factors change nothing");
    }

    #[test]
    fn records_one_cycle_into_the_curve() {
        let mut l = lfo();
        l.wave = Wave::Sine;
        l.record(42);
        // A ramp 0 → 1 sampled over 4 beats at 60 frames per beat.
        let mut beats = 0.0f64;
        while l.rec.is_some() {
            beats += 1.0 / 60.0;
            let src = (beats / 4.0).fract();
            l.step(&at(beats), 1, Some(src));
            assert!(beats < 5.0, "the recording stops after a cycle");
        }
        assert_eq!(l.wave, Wave::Curve);
        assert_eq!(l.curve.points.len(), REC_BINS + 2);
        assert_eq!(l.curve.points[0].x, 0.0);
        assert_eq!(l.curve.points.last().unwrap().x, 1.0);
        for x in [0.2, 0.5, 0.8] {
            assert!((l.curve.eval(x) - x).abs() < 0.05, "ramp at {x}: {}", l.curve.eval(x));
        }
        // A source that goes away stops the recording, the curve stays.
        let before = l.curve.clone();
        l.record(42);
        l.step(&at(beats + 0.1), 1, Some(1.0));
        l.step(&at(beats + 0.2), 1, None);
        assert!(l.rec.is_none());
        assert_eq!(l.curve, before);
    }
}

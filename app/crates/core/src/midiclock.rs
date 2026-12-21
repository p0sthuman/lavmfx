//! MIDI clock: 24 ticks per beat (`F8`) with Start / Continue / Stop and the
//! song position.
//!
//! - [`ClockFollower`]: incoming messages → tempo and beat position. Ticks
//!   arrive with a millisecond or so of jitter, so the tempo is the slope of a
//!   line fitted through the last beats, not the gap between two ticks.
//! - [`ClockGen`]: our beat position → the messages due now. The tick count
//!   always catches up with the position, so a small shift (tap, nudge) makes
//!   the ticks come faster or later and the receiver stays on our beat; after
//!   a jump it gets a new Start on the next bar line.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Ticks per beat.
pub const PPQN: f64 = 24.0;

pub const TICK: u8 = 0xF8;
pub const START: u8 = 0xFA;
pub const CONTINUE: u8 = 0xFB;
pub const STOP: u8 = 0xFC;
pub const SONG_POSITION: u8 = 0xF2;

/// Ticks the tempo is measured over (4 beats).
const WINDOW: usize = 96;
/// Fewest ticks for a first tempo.
const MIN_TICKS: usize = 12;
/// Newest ticks checked for a tempo change.
const RECENT: usize = 12;
/// The recent ticks may be this far (seconds) from the fitted line; further
/// off, the tempo changed and only they count.
const OFF_LINE: f64 = 0.012;
/// No tick for this long: the clock is gone (20 BPM = one every 125 ms).
const LOST: Duration = Duration::from_millis(500);

/// What the incoming clock says now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClockNow {
    pub bpm: f64,
    /// Beats since the sender's Start (or since its first tick).
    pub beats: f64,
    /// The sender said Stop (many keep ticking: the tempo still counts).
    pub stopped: bool,
    /// Counts up with every Start / Continue / song position / fresh signal:
    /// `beats` jumped.
    pub epoch: u64,
    /// `beats` count from a Start (else the bar line is unknown).
    pub from_start: bool,
}

/// Follows one device's MIDI clock.
#[derive(Debug, Clone, Default)]
pub struct ClockFollower {
    /// Recent ticks: number and arrival.
    ticks: VecDeque<(i64, Instant)>,
    /// Number of the next tick.
    next: i64,
    stopped: bool,
    from_start: bool,
    epoch: u64,
}

impl ClockFollower {
    /// Any MIDI message; true when it belonged to the clock.
    pub fn message(&mut self, b: &[u8], at: Instant) -> bool {
        match b {
            [TICK, ..] => self.tick(at),
            [START, ..] => {
                self.stopped = false;
                self.locate(0);
            }
            [CONTINUE, ..] => self.stopped = false,
            [STOP, ..] => self.stopped = true,
            // In sixteenths: 6 ticks each.
            [SONG_POSITION, lo, hi, ..] => {
                self.locate((((*hi & 0x7F) as i64) << 7 | (*lo & 0x7F) as i64) * 6);
            }
            _ => return false,
        }
        true
    }

    /// The next tick is number `n`. The tempo measured so far stays.
    fn locate(&mut self, n: i64) {
        let shift = n - self.next;
        for t in &mut self.ticks {
            t.0 += shift;
        }
        self.next = n;
        self.from_start = true;
        self.epoch += 1;
    }

    fn tick(&mut self, at: Instant) {
        if self
            .ticks
            .back()
            .is_none_or(|t| at.saturating_duration_since(t.1) > LOST)
        {
            if !self.ticks.is_empty() {
                // Back after a gap without a Start: the count is worthless.
                self.from_start &= self.stopped;
            }
            self.ticks.clear();
            self.epoch += 1;
        }
        self.ticks.push_back((self.next, at));
        self.next += 1;
        if self.ticks.len() > WINDOW {
            self.ticks.pop_front();
        }
        // Tempo changed: the newest ticks leave the line through the older ones.
        if self.ticks.len() >= MIN_TICKS + RECENT {
            let old = self.ticks.len() - RECENT;
            if let Some(l) = self.fit(0, old) {
                let off: f64 = self
                    .ticks
                    .iter()
                    .skip(old)
                    .map(|&(n, t)| self.secs(t) - l.time(n as f64))
                    .sum::<f64>()
                    / RECENT as f64;
                if off.abs() > OFF_LINE {
                    self.ticks.drain(..old);
                }
            }
        }
    }

    /// Seconds after the oldest tick held.
    fn secs(&self, t: Instant) -> f64 {
        self.ticks
            .front()
            .map_or(0.0, |f| t.saturating_duration_since(f.1).as_secs_f64())
    }

    /// Least-squares line (tick number → time) through ticks `from..to`.
    fn fit(&self, from: usize, to: usize) -> Option<Line> {
        let n = to.saturating_sub(from);
        if n < 2 {
            return None;
        }
        let pts = || {
            self.ticks
                .iter()
                .skip(from)
                .take(n)
                .map(|&(k, t)| (k as f64, self.secs(t)))
        };
        let (mx, my) = pts().fold((0.0, 0.0), |a, p| (a.0 + p.0, a.1 + p.1));
        let (mx, my) = (mx / n as f64, my / n as f64);
        let (sxy, sxx) = pts().fold((0.0, 0.0), |a, (x, y)| {
            (a.0 + (x - mx) * (y - my), a.1 + (x - mx) * (x - mx))
        });
        let slope = sxy / sxx;
        (slope > 1e-6).then_some(Line { mx, my, slope })
    }

    /// Tempo and position at `now`; None without a (steady enough) clock.
    pub fn now(&self, now: Instant) -> Option<ClockNow> {
        let last = self.ticks.back()?.1;
        if self.ticks.len() < MIN_TICKS || now.saturating_duration_since(last) > LOST {
            return None;
        }
        let l = self.fit(0, self.ticks.len())?;
        let bpm = 60.0 / (l.slope * PPQN);
        let tick = l.mx + (self.secs(now) - l.my) / l.slope;
        (10.0..=600.0).contains(&bpm).then_some(ClockNow {
            bpm,
            beats: tick / PPQN,
            stopped: self.stopped,
            epoch: self.epoch,
            from_start: self.from_start,
        })
    }
}

struct Line {
    mx: f64,
    my: f64,
    slope: f64,
}

impl Line {
    fn time(&self, n: f64) -> f64 {
        self.my + (n - self.mx) * self.slope
    }
}

/// Our beat, as handed to the sending thread once a frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BeatState {
    pub beats: f64,
    /// 0 = paused.
    pub bpm: f64,
    pub at: Instant,
}

impl BeatState {
    pub fn beats_at(&self, now: Instant) -> f64 {
        self.beats + now.saturating_duration_since(self.at).as_secs_f64() * self.bpm / 60.0
    }
}

/// A position this many ticks away from the count is a jump, not a shift.
const JUMP: i64 = PPQN as i64;
/// Catching up after a shift: ticks at most this much faster than the tempo.
const HURRY: f64 = 2.0;

/// Makes the clock messages for a beat position.
#[derive(Debug, Clone, Default)]
pub struct ClockGen {
    /// Number of the next tick (None = nothing sent yet).
    next: Option<i64>,
    last: Option<Instant>,
    /// A Start goes out with this tick (a bar line).
    start_at: Option<i64>,
    running: bool,
    paused: bool,
}

impl ClockGen {
    /// Messages due at `now`, oldest first. `transport` = Start / Stop /
    /// Continue go out too, not only the ticks.
    pub fn due(&mut self, s: &BeatState, now: Instant, transport: bool, out: &mut Vec<u8>) {
        if s.bpm <= 0.0 {
            if !self.paused && self.running && transport {
                out.push(STOP);
            }
            self.paused = true;
            return;
        }
        let pos = s.beats_at(now) * PPQN;
        let here = (pos + 1e-6).floor() as i64;
        let far = |n: i64| (here - n).abs() > JUMP;
        if self.next.is_none_or(far) {
            // A bar line reached just now counts as this one (RESYNC, Start).
            let bar = 4 * PPQN as i64;
            let late = here.rem_euclid(bar);
            let next = if late <= 2 { here - late } else { here + 1 };
            self.next = Some(next);
            self.start_at = Some(next + (-next).rem_euclid(bar));
            self.last = None;
        } else if self.paused && self.running && transport {
            out.push(CONTINUE);
        }
        self.paused = false;
        let gap = Duration::from_secs_f64(60.0 / (s.bpm * PPQN * HURRY));
        let Some(next) = &mut self.next else { return };
        if *next > here || self.last.is_some_and(|l| now.saturating_duration_since(l) < gap) {
            return;
        }
        if self.start_at.is_some_and(|b| *next >= b) {
            self.start_at = None;
            if transport {
                out.push(START);
                self.running = true;
            }
        }
        out.push(TICK);
        *next += 1;
        self.last = Some(now);
    }

    /// Time until the next tick (for the thread's sleep).
    pub fn wait(&self, s: &BeatState, now: Instant) -> Duration {
        let far = Duration::from_millis(20);
        let Some(next) = self.next.filter(|_| s.bpm > 0.0) else {
            return far;
        };
        let secs = (next as f64 / PPQN - s.beats_at(now)) * 60.0 / s.bpm;
        let due = Duration::from_secs_f64(secs.clamp(0.0, 1.0));
        // Behind: as soon as the shortest gap allows.
        let gap = Duration::from_secs_f64(60.0 / (s.bpm * PPQN * HURRY));
        let after_last = self
            .last
            .map_or(Duration::ZERO, |l| (l + gap).saturating_duration_since(now));
        due.max(after_last).min(far)
    }

    /// Clock switched off: Stop, if a Start went out.
    pub fn stop(&mut self, out: &mut Vec<u8>) {
        if self.running && !self.paused {
            out.push(STOP);
        }
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(t0: Instant, secs: f64) -> Instant {
        t0 + Duration::from_secs_f64(secs)
    }

    /// ±1 ms of made-up jitter.
    fn jitter(i: i64) -> f64 {
        ((i * 7919) % 200) as f64 / 100_000.0
    }

    /// `n` ticks at `bpm` from `from` seconds on; returns when the next is due.
    fn ticks(f: &mut ClockFollower, t0: Instant, from: f64, bpm: f64, n: i64) -> f64 {
        let step = 60.0 / bpm / PPQN;
        for i in 0..n {
            f.message(&[TICK], at(t0, from + i as f64 * step + jitter(i)));
        }
        from + n as f64 * step
    }

    #[test]
    fn follows_tempo_and_position_through_jitter() {
        let t0 = Instant::now();
        let mut f = ClockFollower::default();
        assert!(f.now(t0).is_none());
        f.message(&[START], t0);
        let end = ticks(&mut f, t0, 0.0, 128.0, 24 * 8);
        let n = f.now(at(t0, end)).unwrap();
        assert!((n.bpm - 128.0).abs() < 0.2, "{}", n.bpm);
        assert!((n.beats - 8.0).abs() < 0.01, "{}", n.beats);
        assert!(n.from_start && !n.stopped);
        assert!(f.now(at(t0, end + 1.0)).is_none(), "gone when the ticks stop");
    }

    #[test]
    fn a_new_tempo_takes_over_quickly() {
        let t0 = Instant::now();
        let mut f = ClockFollower::default();
        let t = ticks(&mut f, t0, 0.0, 120.0, 24 * 8);
        let t = ticks(&mut f, t0, t, 140.0, 24 * 2);
        let n = f.now(at(t0, t)).unwrap();
        assert!((n.bpm - 140.0).abs() < 1.0, "{}", n.bpm);
        assert!((n.beats - 10.0).abs() < 0.03, "{}", n.beats);
    }

    #[test]
    fn start_stop_and_song_position() {
        let t0 = Instant::now();
        let mut f = ClockFollower::default();
        let t = ticks(&mut f, t0, 0.0, 120.0, 40);
        let n = f.now(at(t0, t)).unwrap();
        assert!(!n.from_start, "no Start seen yet");
        f.message(&[STOP], at(t0, t));
        assert!(f.now(at(t0, t)).unwrap().stopped);
        // Song position 16 sixteenths = beat 4, then Continue.
        f.message(&[SONG_POSITION, 16, 0], at(t0, t));
        f.message(&[CONTINUE], at(t0, t));
        let m = f.now(at(t0, t)).unwrap();
        assert!((m.beats - 4.0).abs() < 0.02 && !m.stopped, "{m:?}");
        assert!(m.epoch > n.epoch && (m.bpm - n.bpm).abs() < 1e-6, "tempo kept");
        f.message(&[START], at(t0, t));
        assert!(f.now(at(t0, t)).unwrap().beats.abs() < 0.02);
        assert!(!f.message(&[0x90, 60, 100], t0), "notes aren't clock");
    }

    /// Run the generator like the thread does; (message, seconds).
    fn run(g: &mut ClockGen, s: &BeatState, t0: Instant, from: f64, to: f64) -> Vec<(u8, f64)> {
        let (mut all, mut out, mut t) = (Vec::new(), Vec::new(), from);
        while t < to {
            g.due(s, at(t0, t), true, &mut out);
            all.extend(out.drain(..).map(|b| (b, t)));
            t += g.wait(s, at(t0, t)).as_secs_f64().max(1e-4);
        }
        all
    }
    fn count(v: &[(u8, f64)], b: u8) -> usize {
        v.iter().filter(|x| x.0 == b).count()
    }

    #[test]
    fn sends_24_ticks_a_beat_and_starts_on_the_bar() {
        let t0 = Instant::now();
        let s = BeatState {
            beats: 2.0,
            bpm: 120.0,
            at: t0,
        };
        let mut g = ClockGen::default();
        let v = run(&mut g, &s, t0, 0.0, 4.0); // 8 beats
        assert!((count(&v, TICK) as i64 - 192).abs() <= 1, "{}", count(&v, TICK));
        let starts: Vec<f64> = v.iter().filter(|x| x.0 == START).map(|x| x.1).collect();
        assert_eq!(starts.len(), 1);
        assert!((starts[0] - 1.0).abs() < 0.002, "bar line, not at once: {starts:?}");
    }

    #[test]
    fn resync_starts_again_pause_stops() {
        let t0 = Instant::now();
        let st = |beats, bpm, t| BeatState {
            beats,
            bpm,
            at: at(t0, t),
        };
        let mut g = ClockGen::default();
        run(&mut g, &st(0.0, 120.0, 0.0), t0, 0.0, 3.0);
        let v = run(&mut g, &st(0.0, 120.0, 3.0), t0, 3.0, 3.1);
        assert_eq!((v[0].0, v[1].0), (START, TICK), "RESYNC = Start at once");
        let v = run(&mut g, &st(0.2, 0.0, 3.1), t0, 3.1, 3.5);
        assert_eq!(v.iter().map(|x| x.0).collect::<Vec<_>>(), [STOP]);
        let v = run(&mut g, &st(0.2, 120.0, 3.5), t0, 3.5, 3.6);
        assert_eq!(v[0].0, CONTINUE);
        let mut out = Vec::new();
        g.stop(&mut out);
        assert_eq!(out, [STOP]);
    }

    #[test]
    fn a_small_shift_keeps_the_count() {
        let t0 = Instant::now();
        let mut g = ClockGen::default();
        run(
            &mut g,
            &BeatState {
                beats: 0.0,
                bpm: 120.0,
                at: t0,
            },
            t0,
            0.0,
            1.0,
        );
        // A tap moves the beat on by a third.
        let s = BeatState {
            beats: 2.0 + 1.0 / 3.0,
            bpm: 120.0,
            at: at(t0, 1.0),
        };
        let v = run(&mut g, &s, t0, 1.0, 2.0);
        assert_eq!(count(&v, START), 0);
        assert!((count(&v, TICK) as i64 - 56).abs() <= 1, "8 extra: {}", count(&v, TICK));
    }

    #[test]
    fn follower_hears_the_generator() {
        let t0 = Instant::now();
        let s = BeatState {
            beats: 0.0,
            bpm: 97.3,
            at: t0,
        };
        let mut g = ClockGen::default();
        let mut f = ClockFollower::default();
        for (b, t) in run(&mut g, &s, t0, 0.0, 6.0) {
            f.message(&[b], at(t0, t));
        }
        let n = f.now(at(t0, 6.0)).unwrap();
        assert!((n.bpm - 97.3).abs() < 0.1, "{}", n.bpm);
        assert!((n.beats - s.beats_at(at(t0, 6.0))).abs() < 0.02);
    }
}

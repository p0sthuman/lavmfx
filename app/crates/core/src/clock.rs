//! Global clock: wall time + beat position, tap tempo. Link comes in M7.

use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct Clock {
    start: Instant,
    /// Beats per minute.
    pub bpm: f64,
    beat_offset: f64,
    beat_anchor: Duration,
    /// Recent tap times (tap tempo).
    taps: Vec<Duration>,
    /// Beat clock stopped (toolbar PAUSE).
    paused: bool,
    /// Temporary tempo change while a nudge button is held (−0.5…0.5).
    nudge: f64,
    /// Following another clock (Link, MIDI clock): how far nudges have moved
    /// our beat from it, in beats. Only ours moves; the other apps don't.
    ahead: f64,
    /// When the nudge last went into `ahead` (while following).
    followed_at: Option<Duration>,
    /// Virtual time (offline rendering): the clock reads this instead of
    /// the wall clock, so beats advance by rendered frames.
    held: Option<Duration>,
}

impl Default for Clock {
    fn default() -> Self {
        Self::new(120.0)
    }
}

impl Clock {
    pub fn new(bpm: f64) -> Self {
        Self {
            start: Instant::now(),
            bpm,
            beat_offset: 0.0,
            beat_anchor: Duration::ZERO,
            taps: Vec::new(),
            paused: false,
            nudge: 0.0,
            ahead: 0.0,
            followed_at: None,
            held: None,
        }
    }

    fn now(&self) -> Duration {
        self.held.unwrap_or_else(|| self.start.elapsed())
    }

    /// Run on virtual time from now on (offline rendering); [`Self::advance`]
    /// moves it.
    pub fn hold(&mut self) {
        if self.held.is_none() {
            self.held = Some(self.start.elapsed());
        }
    }

    /// Move virtual time on by `secs` (only while held).
    pub fn advance(&mut self, secs: f64) {
        if let Some(h) = &mut self.held {
            *h += Duration::from_secs_f64(secs.max(0.0));
        }
    }

    /// Back to the wall clock, carrying on from the beat reached.
    pub fn release(&mut self) {
        let Some(h) = self.held.take() else { return };
        self.beat_offset = self.beats_at(h);
        self.beat_anchor = self.start.elapsed();
    }

    /// Seconds since the clock started.
    pub fn seconds(&self) -> f64 {
        self.now().as_secs_f64()
    }

    /// Continuous beat position.
    pub fn beats(&self) -> f64 {
        self.beats_at(self.now())
    }

    fn beats_at(&self, t: Duration) -> f64 {
        self.beat_offset + (t.as_secs_f64() - self.beat_anchor.as_secs_f64()) * self.effective_bpm() / 60.0
    }

    /// Tempo the beat actually runs at (0 when paused, nudged while held).
    pub fn effective_bpm(&self) -> f64 {
        if self.paused {
            0.0
        } else {
            self.bpm * (1.0 + self.nudge)
        }
    }

    /// Re-anchor, then change how the beat runs (no jump in position).
    fn rebase(&mut self, f: impl FnOnce(&mut Self)) {
        let now = self.now();
        self.beat_offset = self.beats_at(now);
        self.beat_anchor = now;
        f(self);
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    /// Stop / restart the beat clock (BPM-synced clips and animations hold).
    pub fn set_paused(&mut self, p: bool) {
        self.take_nudge(self.now());
        self.rebase(|c| c.paused = p);
    }

    /// Nudge the tempo by a fraction while held (0 = release). Following
    /// another clock, it moves our beat against that clock instead.
    pub fn set_nudge(&mut self, n: f64) {
        if n != self.nudge {
            self.take_nudge(self.now());
            self.rebase(|c| c.nudge = n.clamp(-0.5, 0.5));
        }
    }

    /// While following: what the nudge held since the last call moved our
    /// beat by goes into `ahead`.
    fn take_nudge(&mut self, now: Duration) {
        if let Some(t) = self.followed_at {
            let secs = now.saturating_sub(t).as_secs_f64();
            if !self.paused {
                self.ahead += self.nudge * self.bpm / 60.0 * secs;
            }
            self.followed_at = Some(now);
        }
    }

    /// How far nudges have moved our beat from the clock it follows (beats).
    pub fn nudged_ahead(&self) -> f64 {
        self.ahead
    }

    /// Stop following (or start over): our beat is the other clock's again
    /// next time.
    pub fn unfollow(&mut self) {
        self.ahead = 0.0;
        self.followed_at = None;
    }

    /// Change tempo without jumping the beat position.
    pub fn set_bpm(&mut self, bpm: f64) {
        self.set_bpm_at(bpm, self.now());
    }

    fn set_bpm_at(&mut self, bpm: f64, now: Duration) {
        self.beat_offset = self.beats_at(now);
        self.beat_anchor = now;
        self.bpm = bpm.clamp(20.0, 500.0);
    }

    /// Tap tempo: returns the new BPM once there are two taps. A pause of
    /// more than 2 s starts over; the last 8 intervals are averaged. Each tap
    /// also puts the beat on the nearest whole beat.
    pub fn tap(&mut self) -> Option<f64> {
        self.tap_at(self.now())
    }

    fn tap_at(&mut self, now: Duration) -> Option<f64> {
        if self
            .taps
            .last()
            .is_some_and(|&t| now.saturating_sub(t) > Duration::from_secs(2))
        {
            self.taps.clear();
        }
        self.taps.push(now);
        if self.taps.len() > 9 {
            self.taps.remove(0);
        }
        let n = self.taps.len();
        let bpm = (n >= 2).then(|| {
            let span = (self.taps[n - 1] - self.taps[0]).as_secs_f64();
            60.0 * (n - 1) as f64 / span.max(1e-3)
        });
        if let Some(b) = bpm {
            self.set_bpm_at(b, now);
        }
        // Tap lands on a beat.
        let beats = self.beats_at(now).round();
        self.beat_offset = beats;
        self.beat_anchor = now;
        bpm.map(|_| self.bpm)
    }

    /// Follow an external clock (Ableton Link): tempo and beat position now
    /// (plus what nudges moved ours by).
    pub fn follow(&mut self, bpm: f64, beats: f64) {
        self.follow_at(bpm, beats, self.now());
    }

    fn follow_at(&mut self, bpm: f64, beats: f64, now: Duration) {
        self.take_nudge(now);
        self.followed_at = Some(now);
        self.bpm = bpm.clamp(20.0, 500.0);
        self.beat_offset = beats + self.ahead;
        self.beat_anchor = now;
    }

    /// Follow a clock that is measured, not known (MIDI clock): small
    /// differences are eased out and the beat never runs backward; more than
    /// half a beat is a jump.
    pub fn follow_smoothly(&mut self, bpm: f64, beats: f64) {
        self.follow_smoothly_at(bpm, beats, self.now());
    }

    fn follow_smoothly_at(&mut self, bpm: f64, beats: f64, now: Duration) {
        self.take_nudge(now);
        self.followed_at = Some(now);
        let beats = beats + self.ahead;
        let here = self.beats_at(now);
        let off = beats - here;
        self.beat_offset = if off.abs() > 0.5 {
            beats
        } else {
            (here + off * 0.15).max(self.beat_offset)
        };
        self.beat_anchor = now;
        self.bpm = bpm.clamp(20.0, 500.0);
    }

    /// Bar (1-based) and beat in the bar (1–4).
    pub fn bar_beat(&self) -> (i64, i64) {
        let b = self.beats().floor() as i64;
        (b.div_euclid(4) + 1, b.rem_euclid(4) + 1)
    }

    /// Snap the beat position to bar 1 ("resync").
    pub fn resync(&mut self) {
        self.beat_anchor = self.now();
        self.beat_offset = 0.0;
        self.ahead = 0.0;
    }
}

/// Which way the tempo nudge is held: −1 slower, 1 faster, 0 none. A
/// button on screen counts while the pointer is down on it, drawn each
/// frame; a key, MIDI note or OSC / REST message from its press to its
/// release. The button wins while both are held.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct NudgeHold {
    held: f64,
    on_screen: f64,
}

impl NudgeHold {
    /// A press (`on`) or release of `dir` by a key, MIDI or a message. The
    /// release of the other direction doesn't let go of this one.
    pub fn command(&mut self, dir: f64, on: bool) {
        if on {
            self.held = dir;
        } else if self.held == dir {
            self.held = 0.0;
        }
    }

    /// The pointer is down on the `dir` button this frame.
    pub fn on_screen(&mut self, dir: f64) {
        self.on_screen = dir;
    }

    /// The direction held now (the button's until the frame ends).
    pub fn dir(&self) -> f64 {
        if self.on_screen != 0.0 {
            self.on_screen
        } else {
            self.held
        }
    }

    /// End of the frame: the direction for it; the button has to say it
    /// is still held next frame.
    pub fn end_frame(&mut self) -> f64 {
        let d = self.dir();
        self.on_screen = 0.0;
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_clock_runs_on_virtual_time() {
        let mut c = Clock::new(120.0);
        c.hold();
        let b = c.beats();
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(c.beats(), b, "wall time doesn't move it");
        c.advance(1.0);
        assert!((c.beats() - b - 2.0).abs() < 1e-9, "1 s at 120 BPM = 2 beats");
        c.release();
        assert!((c.beats() - b - 2.0).abs() < 0.01, "no jump on release");
    }

    #[test]
    fn pause_and_nudge_keep_the_position() {
        let mut c = Clock::new(120.0);
        c.set_paused(true);
        let b = c.beats();
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(c.beats(), b, "paused");
        assert_eq!(c.effective_bpm(), 0.0);
        c.set_paused(false);
        assert!((c.beats() - b).abs() < 0.01, "no jump on resume");
        c.set_nudge(0.1);
        assert!((c.effective_bpm() - 132.0).abs() < 1e-9);
        c.set_nudge(0.0);
        assert_eq!(c.effective_bpm(), 120.0);
    }

    /// Following Link: a nudge moves our beat against the session's, and the
    /// shift stays after the release (nothing else moves).
    #[test]
    fn a_nudge_moves_the_beat_against_a_followed_clock() {
        let s = Duration::from_secs_f64;
        let mut c = Clock::new(120.0);
        c.hold();
        // The session: 120 BPM, beat = 2 × seconds. 10 frames a second.
        let session = |t: f64| 2.0 * t;
        let mut t = 0.0;
        let mut step = |c: &mut Clock, secs: f64| {
            for _ in 0..(secs * 10.0).round() as usize {
                t += 0.1;
                c.advance(0.1);
                c.follow_at(120.0, session(t), s(10.0) + s(t));
            }
            t
        };
        // `hold` started the virtual time at the wall clock; follow at the same times.
        c.held = Some(s(10.0));
        step(&mut c, 1.0);
        assert!((c.beats() - session(1.0)).abs() < 1e-9, "follows");
        c.set_nudge(0.1);
        step(&mut c, 1.0);
        // 1 s at 120 BPM + 10 % = 0.2 beat ahead.
        assert!((c.nudged_ahead() - 0.2).abs() < 1e-9, "{}", c.nudged_ahead());
        assert!((c.beats() - session(2.0) - 0.2).abs() < 1e-9);
        c.set_nudge(0.0);
        let t = step(&mut c, 1.0);
        assert!((c.beats() - session(t) - 0.2).abs() < 1e-9, "the shift stays");
        c.set_nudge(-0.1);
        let t = step(&mut c, 2.0);
        c.set_nudge(0.0);
        assert!((c.beats() - session(t) + 0.2).abs() < 1e-9, "pulled back past it");
        c.unfollow();
        let t = step(&mut c, 0.5);
        assert!((c.beats() - session(t)).abs() < 1e-9, "unfollowing forgets it");
        c.set_nudge(0.1);
        step(&mut c, 1.0);
        c.resync();
        assert_eq!(c.nudged_ahead(), 0.0, "resync starts over");
    }

    /// MIDI clock: the nudge moves the target the follower eases to.
    #[test]
    fn a_nudge_moves_the_beat_against_a_measured_clock() {
        let mut c = Clock::new(120.0);
        c.hold();
        c.held = Some(Duration::ZERO);
        // 60 frames a second; the MIDI clock's beat = 2 × seconds.
        let mut t = 0.0;
        let mut follow = |c: &mut Clock, frames: usize| {
            for _ in 0..frames {
                t += 1.0 / 60.0;
                c.advance(1.0 / 60.0);
                c.follow_smoothly(120.0, 2.0 * t);
            }
            t
        };
        follow(&mut c, 60);
        c.set_nudge(0.1);
        follow(&mut c, 60);
        c.set_nudge(0.0);
        let t = follow(&mut c, 240);
        assert!(
            (c.nudged_ahead() - 0.2).abs() < 1e-6,
            "1 s nudged: {}",
            c.nudged_ahead()
        );
        assert!(
            (c.beats() - (2.0 * t + 0.2)).abs() < 0.01,
            "eased in: {}",
            c.beats() - 2.0 * t
        );
    }

    #[test]
    fn nudge_holds() {
        let mut h = NudgeHold::default();
        assert_eq!(h.end_frame(), 0.0);
        // A key: from press to release.
        h.command(1.0, true);
        assert_eq!(h.end_frame(), 1.0);
        assert_eq!(h.end_frame(), 1.0, "still held");
        h.command(-1.0, false);
        assert_eq!(h.end_frame(), 1.0, "the other key's release doesn't let go");
        h.command(1.0, false);
        assert_eq!(h.end_frame(), 0.0);
        // A button: only the frames it says so.
        h.on_screen(-1.0);
        assert_eq!(h.dir(), -1.0);
        assert_eq!(h.end_frame(), -1.0);
        assert_eq!(h.end_frame(), 0.0, "pointer up");
        // Both: the button wins.
        h.command(1.0, true);
        h.on_screen(-1.0);
        assert_eq!(h.end_frame(), -1.0);
        assert_eq!(h.end_frame(), 1.0);
    }

    #[test]
    fn a_measured_clock_is_eased_in_and_jumps_when_far() {
        let ms = Duration::from_millis;
        let mut c = Clock::new(120.0);
        let mut last = 0.0;
        for i in 1..200u64 {
            // The other clock runs 0.1 beat ahead, with some noise.
            let there = i as f64 * 0.032 + 0.1 + (i % 3) as f64 * 0.004;
            c.follow_smoothly_at(120.0, there, ms(i * 16));
            let b = c.beats_at(ms(i * 16));
            assert!(b >= last, "never backward");
            last = b;
        }
        assert!((last - (199.0 * 0.032 + 0.104)).abs() < 0.01, "{last}");
        c.follow_smoothly_at(120.0, 0.0, ms(3200));
        assert!(c.beats_at(ms(3200)).abs() < 1e-9, "Start: at once");
    }

    #[test]
    fn beats_follow_bpm() {
        let c = Clock::new(120.0);
        assert!((c.beats_at(Duration::from_secs(3)) - 6.0).abs() < 1e-9);
    }

    #[test]
    fn tap_tempo() {
        let mut c = Clock::new(120.0);
        let ms = Duration::from_millis;
        assert_eq!(c.tap_at(ms(1000)), None);
        let bpm = c.tap_at(ms(1500)).unwrap(); // 0.5 s → 120
        assert!((bpm - 120.0).abs() < 1e-6);
        c.tap_at(ms(1950));
        let bpm = c.tap_at(ms(2400)).unwrap(); // 3 intervals over 1.4 s
        assert!((bpm - 60.0 * 3.0 / 1.4).abs() < 1e-6, "{bpm}");
        // Long pause: starts over.
        assert_eq!(c.tap_at(ms(9000)), None);
        // The tap is on a whole beat.
        assert!((c.beats_at(ms(9000)).fract()).abs() < 1e-9);
    }
}

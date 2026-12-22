//! Timecode going out: a position in seconds (moving at some rate) → MIDI
//! Timecode messages ([`MtcGen`]) and LTC audio ([`LtcStream`]).
//!
//! Both count their own frames and compare them with the position they are
//! given, which comes from another clock (the app's frames against the audio
//! device's samples): small differences are eased out, a jump starts over at
//! the new place.

use std::time::{Duration, Instant};

use crate::timecode::{Fps, LtcEncoder, Timecode, mtc_quarter_frames};

/// The timecode to send, as handed over once a frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TcState {
    /// Seconds since 00:00:00:00 at `at`.
    pub secs: f64,
    /// Seconds per second while running (1 = real time).
    pub rate: f64,
    pub running: bool,
    pub fps: Fps,
    pub at: Instant,
}

impl TcState {
    pub fn secs_at(&self, t: Instant) -> f64 {
        if !self.running {
            return self.secs;
        }
        self.secs + t.saturating_duration_since(self.at).as_secs_f64() * self.rate
    }
}

/// Full-frame message (a locate).
pub fn mtc_full_frame(tc: Timecode, fps: Fps) -> [u8; 10] {
    [
        0xF0,
        0x7F,
        0x7F,
        0x01,
        0x01,
        fps.mtc_code() << 5 | tc.h & 0x1F,
        tc.m,
        tc.s,
        tc.f,
        0xF7,
    ]
}

/// Quarter frames in one full set of 8 messages (= 2 frames).
const SET: i64 = 8;
/// Standing still: at most one full frame this often while it's moved about.
const LOCATE_EVERY: Duration = Duration::from_millis(100);

/// Makes the MTC messages for a position.
#[derive(Debug, Clone, Default)]
pub struct MtcGen {
    /// Number of the next quarter frame since 00:00:00:00 (None = not running).
    next: Option<i64>,
    /// Last full frame sent (while standing still), and when.
    located: Option<(i64, Instant)>,
}

impl MtcGen {
    /// Messages due at `now`, oldest first.
    pub fn due(&mut self, s: &TcState, now: Instant, out: &mut Vec<Vec<u8>>) {
        let frame_at = s.secs_at(now) * s.fps.rate();
        let frame = (frame_at + 1e-6).floor() as i64;
        let full = |out: &mut Vec<Vec<u8>>| {
            out.push(mtc_full_frame(Timecode::from_frame_number(frame, s.fps), s.fps).to_vec());
        };
        if !s.running {
            self.next = None;
            let moved = self.located.is_none_or(|(f, _)| f != frame);
            if moved
                && self
                    .located
                    .is_none_or(|(_, t)| now.saturating_duration_since(t) >= LOCATE_EVERY)
            {
                full(out);
                self.located = Some((frame, now));
            }
            return;
        }
        self.located = None;
        let here = (frame_at * 4.0 + 1e-6).floor() as i64;
        let mut next = match self.next {
            Some(n) if (here - n).abs() <= SET => n,
            // Started or jumped: say where, then count from the next set.
            _ => {
                full(out);
                (here + SET - 1).div_euclid(SET) * SET
            }
        };
        while next <= here {
            let set = next.div_euclid(SET);
            let tc = Timecode::from_frame_number(set * 2, s.fps);
            out.push(mtc_quarter_frames(tc, s.fps)[next.rem_euclid(SET) as usize].to_vec());
            next += 1;
        }
        self.next = Some(next);
    }

    /// Time until the next message (for the thread's sleep).
    pub fn wait(&self, s: &TcState, now: Instant) -> Duration {
        let far = Duration::from_millis(20);
        let Some(next) = self.next.filter(|_| s.running && s.rate > 0.0) else {
            return far;
        };
        let secs = (next as f64 / (4.0 * s.fps.rate()) - s.secs_at(now)) / s.rate;
        Duration::from_secs_f64(secs.clamp(0.0, 1.0)).min(far)
    }
}

/// This many frames away from the position is a jump.
const LTC_JUMP: f64 = 2.0;
/// Share of the difference corrected per frame, and the most the speed may
/// change for it (slow enough for any reader to follow).
const LTC_PULL: f64 = 0.02;
const LTC_MAX_PULL: f64 = 0.005;

/// LTC as an endless mono signal.
pub struct LtcStream {
    enc: LtcEncoder,
    sample_rate: u32,
    /// Samples of the current frame (or silence up to a start), and how many are used.
    buf: Vec<f32>,
    read: usize,
    /// Number of the next frame (None = silent).
    next: Option<i64>,
}

impl LtcStream {
    pub fn new(sample_rate: u32) -> Self {
        let sample_rate = sample_rate.max(1);
        Self {
            enc: LtcEncoder::new(Fps::default(), sample_rate, 1.0),
            sample_rate,
            buf: Vec::with_capacity(sample_rate as usize / 10),
            read: 0,
            next: None,
        }
    }

    /// Fill `out`; its first sample is heard at `heard`. Silent while the
    /// timecode stands still.
    pub fn fill(&mut self, out: &mut [f32], s: Option<&TcState>, level: f32, heard: Instant) {
        let Some(s) = s.filter(|s| s.running && s.rate > 0.0) else {
            self.next = None;
            self.buf.clear();
            self.read = 0;
            out.fill(0.0);
            return;
        };
        if self.enc.fps != s.fps {
            self.enc = LtcEncoder::new(s.fps, self.sample_rate, 1.0);
            self.next = None;
            self.buf.clear();
            self.read = 0;
        }
        let (rate, start) = (s.rate.clamp(0.25, 4.0), s.secs_at(heard));
        for (i, o) in out.iter_mut().enumerate() {
            while self.read >= self.buf.len() {
                self.frame((start + i as f64 / self.sample_rate as f64 * rate) * s.fps.rate(), rate);
            }
            *o = self.buf[self.read] * level;
            self.read += 1;
        }
    }

    /// Make the next frame, at position `here` (in frames).
    fn frame(&mut self, here: f64, rate: f64) {
        self.buf.clear();
        self.read = 0;
        let next = match self.next {
            Some(n) if (here - n as f64).abs() <= LTC_JUMP => n,
            // Started or jumped: silence up to where a frame begins.
            _ => {
                let n = (here - 1e-3).ceil();
                self.next = Some(n as i64);
                let gap = (n - here) / (rate * self.enc.fps.rate()) * self.sample_rate as f64;
                self.buf.resize(gap.max(0.0) as usize, 0.0);
                if !self.buf.is_empty() {
                    return;
                }
                n as i64
            }
        };
        let off = here - next as f64;
        self.enc.speed = rate * (1.0 + (off * LTC_PULL).clamp(-LTC_MAX_PULL, LTC_MAX_PULL));
        self.enc
            .frame(Timecode::from_frame_number(next, self.enc.fps), &mut self.buf);
        self.next = Some(next + 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timecode::{LtcDecoder, MtcDecoder};

    fn at(t0: Instant, secs: f64) -> Instant {
        t0 + Duration::from_secs_f64(secs)
    }

    fn state(secs: f64, fps: Fps, at: Instant) -> TcState {
        TcState {
            secs,
            rate: 1.0,
            running: true,
            fps,
            at,
        }
    }

    /// Run MTC like the thread does; every decoded position with its time.
    fn mtc(g: &mut MtcGen, d: &mut MtcDecoder, s: &TcState, t0: Instant, from: f64, to: f64) -> Vec<(f64, f64, bool)> {
        let (mut got, mut out, mut t) = (Vec::new(), Vec::new(), from);
        while t < to {
            g.due(s, at(t0, t), &mut out);
            for m in out.drain(..) {
                got.extend(d.message(&m).map(|p| (t, p.secs, p.full)));
            }
            t += g.wait(s, at(t0, t)).as_secs_f64().max(1e-4);
        }
        got
    }

    #[test]
    fn mtc_reads_back_at_every_rate() {
        for fps in Fps::ALL {
            let t0 = Instant::now();
            // Across a minute, where drop frame skips numbers.
            let s = state(59.013, fps, t0);
            let got = mtc(&mut MtcGen::default(), &mut MtcDecoder::default(), &s, t0, 0.0, 3.0);
            assert!(got[0].2, "a full frame first");
            let quarters: Vec<_> = got.iter().filter(|g| !g.2).collect();
            assert!(quarters.len() as f64 >= 3.0 * fps.rate() / 2.0 - 2.0, "{fps:?}");
            for (t, secs, _) in quarters {
                assert!((secs - (59.013 + t)).abs() < 0.002, "{fps:?} at {t}: {secs}");
            }
        }
    }

    #[test]
    fn mtc_locates_on_jumps_and_while_stopped() {
        let t0 = Instant::now();
        let (mut g, mut d) = (MtcGen::default(), MtcDecoder::default());
        mtc(&mut g, &mut d, &state(10.0, Fps::F25, t0), t0, 0.0, 1.0);
        let got = mtc(&mut g, &mut d, &state(500.0, Fps::F25, at(t0, 1.0)), t0, 1.0, 1.5);
        assert!(got[0].2 && (got[0].1 - 500.0).abs() < 0.04, "{:?}", got[0]);
        let stop = TcState {
            running: false,
            ..state(501.0, Fps::F25, at(t0, 1.5))
        };
        let got = mtc(&mut g, &mut d, &stop, t0, 1.5, 3.0);
        assert_eq!(got.len(), 1, "one locate, then silence");
        assert_eq!((got[0].1, got[0].2), (501.0, true));
    }

    /// `blocks` audio callbacks of 480 samples on a device whose clock runs
    /// `drift` off, each with the late / early wake-ups real ones have.
    /// Returns (sample time, decoded seconds at the frame's end).
    fn ltc(l: &mut LtcStream, s: &TcState, t0: Instant, blocks: std::ops::Range<usize>, drift: f64) -> Vec<(f64, f64)> {
        let sr = 48_000.0 * (1.0 + drift);
        let mut dec = LtcDecoder::new(48_000);
        let mut got = Vec::new();
        for b in blocks {
            let mut out = [0.0; 480];
            let t = b as f64 * 480.0 / sr;
            let wobble = ((b * 7919) % 100) as f64 * 2e-5;
            l.fill(&mut out, Some(s), 0.5, at(t0, t + wobble));
            for (i, x) in out.iter().enumerate() {
                if let Some(f) = dec.push(*x) {
                    got.push((t + i as f64 / sr, (f.tc.frame_number(s.fps) + 1) as f64 / s.fps.rate()));
                }
            }
        }
        got
    }

    #[test]
    fn ltc_reads_back_at_every_rate() {
        for fps in Fps::ALL {
            let t0 = Instant::now();
            let s = state(3599.51, fps, t0);
            let got = ltc(&mut LtcStream::new(48_000), &s, t0, 0..300, 0.0);
            assert!(got.len() as f64 > 3.0 * fps.rate() - 5.0, "{fps:?}: {}", got.len());
            for (t, secs) in got {
                assert!((secs - (3599.51 + t)).abs() < 0.004, "{fps:?} at {t}: {secs}");
            }
        }
    }

    #[test]
    fn ltc_keeps_up_with_another_clock() {
        // A sound card 0.03 % fast would be 18 ms off after a minute.
        let t0 = Instant::now();
        let s = state(0.0, Fps::F25, t0);
        let got = ltc(&mut LtcStream::new(48_000), &s, t0, 0..6000, 3e-4);
        let (t, secs) = got[got.len() - 1];
        assert!((secs - t).abs() < 0.004, "{t} {secs}");
        for w in got.windows(2) {
            assert!((w[1].1 - w[0].1 - 0.04).abs() < 1e-9, "no frame lost or doubled");
        }
    }

    #[test]
    fn ltc_jumps_and_goes_silent() {
        let t0 = Instant::now();
        let mut l = LtcStream::new(48_000);
        ltc(&mut l, &state(5.0, Fps::F30, t0), t0, 0..50, 0.0);
        let got = ltc(&mut l, &state(100.0, Fps::F30, at(t0, 0.5)), t0, 50..150, 0.0);
        let (t, secs) = got[got.len() - 1];
        assert!((secs - (99.5 + t)).abs() < 0.004, "{t} {secs}");
        let mut out = [1.0; 64];
        l.fill(&mut out, None, 1.0, t0);
        assert_eq!(out, [0.0; 64]);
    }
}

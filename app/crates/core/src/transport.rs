//! Clip transport: where the playhead goes as time passes.
//!
//! Pure maths, no decoding: [`Playhead::advance`] moves the position by the
//! elapsed clip time according to the clip's play mode and direction, and
//! tells the caller whether the decoder can keep reading forward or has to
//! seek.

use crate::defaults::{PLAY_DIRECTIONS, PLAY_MODES};
use crate::model::Transport;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayMode {
    Loop,
    Bounce,
    Random,
    OnceClear,
    OnceHold,
    /// Loop that hides the cut: the last `crossfade` seconds fade into the
    /// clip's start, so a lap after the first runs `crossfade .. duration`.
    LoopCrossfade,
}

/// Overlap of a new "Loop Crossfade" clip, seconds.
pub const DEFAULT_CROSSFADE: f64 = 1.0;
/// Longest overlap the param allows, seconds (the maths also caps it at
/// half the file, see [`crossfade_len`]).
pub const MAX_CROSSFADE: f64 = 60.0;

/// Longest Interval of play mode Random: Timeline clips (seconds) and BPM
/// Sync clips (beats).
pub const MAX_RANDOM_SECONDS: f64 = 5.0;
pub const MAX_RANDOM_BEATS: f64 = 8.0;
/// Random jumps closer together than this have no sound, only clicks.
const MIN_AUDIBLE_INTERVAL: f64 = 0.1;

/// How play mode Random jumps (see [`crate::model::RandomControls`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RandomJumps {
    /// Seconds of composition time from jump to jump; 0 = every frame.
    pub interval: f64,
    pub distance: f64,
    pub randomness: f64,
}

impl Default for RandomJumps {
    fn default() -> Self {
        Self {
            interval: 0.0,
            distance: 1.0,
            randomness: 1.0,
        }
    }
}

impl RandomJumps {
    /// `beat` = seconds per unit of the interval (1 for Timeline clips).
    fn of(r: &crate::model::RandomControls, beat: f64) -> Self {
        let v = |p: &Option<crate::RangeParam>, or: f64| p.as_ref().map_or(or, |p| p.value);
        let d = Self::default();
        Self {
            interval: v(&r.interval, 0.0).max(0.0) * beat,
            distance: v(&r.distance, d.distance).clamp(0.0, 1.0),
            randomness: v(&r.randomness, d.randomness).clamp(0.0, 1.0),
        }
    }

    /// Longest jump in a clip of `dur` seconds.
    pub fn reach(&self, dur: f64) -> f64 {
        self.distance * dur * 0.5
    }

    /// Where a jump goes, relative to the playhead; `u` is random in 0..1.
    fn offset(&self, dur: f64, u: f64) -> f64 {
        self.reach(dur) * (1.0 - self.randomness * 2.0 * u)
    }
}

/// The overlap actually used for a file of `dur` seconds: at most half of
/// it, so the fade never reaches into the part it fades from.
pub fn crossfade_len(xf: f64, dur: f64) -> f64 {
    if xf.is_finite() {
        xf.clamp(0.0, (dur * 0.5).max(0.0))
    } else {
        0.0
    }
}

/// (lap, position) of Loop Crossfade at clip time `t`: the first lap plays
/// `0 .. dur`, every later one `xf .. dur` (its start was in the overlap).
fn crossfade_follow(t: f64, dur: f64, xf: f64) -> (i64, f64) {
    let lap_len = (dur - xf).max(1e-9);
    let lap = ((t - xf).max(0.0) / lap_len).floor();
    (lap as i64, (t - lap * lap_len).clamp(0.0, dur))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Backward,
    Pause,
    Forward,
}

impl PlayMode {
    /// From the option text of a `playmode` choice (see [`PLAY_MODES`]).
    pub fn from_option(s: &str) -> Self {
        match PLAY_MODES.iter().position(|m| *m == s) {
            Some(1) => Self::Bounce,
            Some(2) => Self::Random,
            Some(3) => Self::OnceClear,
            Some(4) => Self::OnceHold,
            Some(5) => Self::LoopCrossfade,
            _ => Self::Loop,
        }
    }
}

impl Direction {
    /// From the option text of a `playdirection` choice (see [`PLAY_DIRECTIONS`]).
    pub fn from_option(s: &str) -> Self {
        match PLAY_DIRECTIONS.iter().position(|m| *m == s) {
            Some(0) => Self::Backward,
            Some(1) => Self::Pause,
            _ => Self::Forward,
        }
    }
}

/// A clip's in / out points, seconds within the file.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Trim {
    #[serde(rename = "in")]
    pub start: f64,
    #[serde(rename = "out")]
    pub end: f64,
}

/// Shortest part of a file a trim keeps, seconds.
pub const MIN_TRIM: f64 = 0.05;

impl Trim {
    /// The played part of a file `dur` seconds long: (start, length), kept
    /// inside the file and at least [`MIN_TRIM`] long (the whole file if
    /// it's shorter). None when that is the whole file.
    pub fn span(&self, dur: f64) -> Option<(f64, f64)> {
        if dur.is_nan() || dur <= 0.0 || !self.start.is_finite() || !self.end.is_finite() {
            return None;
        }
        let min = MIN_TRIM.min(dur);
        let start = self.start.clamp(0.0, dur - min);
        let end = self.end.clamp(start + min, dur);
        let whole = start <= 1e-6 && end >= dur - 1e-6;
        (!whole).then_some((start, end - start))
    }

    /// `trim` with its in point at `t`; an out point that would come before
    /// it goes to the file's end. None when the whole file plays.
    pub fn with_in(trim: Option<Self>, dur: f64, t: f64) -> Option<Self> {
        let (start, len) = trim.and_then(|c| c.span(dur)).unwrap_or((0.0, dur));
        let end = if t + MIN_TRIM > start + len { dur } else { start + len };
        let new = Self { start: t, end };
        new.span(dur).map(|(start, len)| Self {
            start,
            end: start + len,
        })
    }

    /// `trim` with its out point at `t`; an in point that would come after it
    /// goes to the file's start. None when the whole file plays.
    pub fn with_out(trim: Option<Self>, dur: f64, t: f64) -> Option<Self> {
        let (start, _) = trim.and_then(|c| c.span(dur)).unwrap_or((0.0, dur));
        let start = if start + MIN_TRIM > t { 0.0 } else { start };
        let new = Self { start, end: t };
        new.span(dur).map(|(start, len)| Self {
            start,
            end: start + len,
        })
    }
}

/// Transport settings of one clip, read from its params.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransportSettings {
    pub mode: PlayMode,
    pub direction: Direction,
    /// Clip speed multiplier (1 = normal).
    pub speed: f64,
    /// Return to the clip continues where it was (`false` = restart).
    pub continue_away: bool,
    /// Transport "SMPTE 1" / "SMPTE 2": the position follows timecode.
    pub smpte: Option<SmpteFollow>,
    /// Overlap of [`PlayMode::LoopCrossfade`], seconds of file time.
    pub crossfade: f64,
    /// How [`PlayMode::Random`] jumps.
    pub random: RandomJumps,
    /// In / out points ([`Trim`]); None = the whole file.
    pub trim: Option<Trim>,
}

/// A clip following an SMPTE input: clip time = timecode − offset.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SmpteFollow {
    /// 0 = SMPTE 1, 1 = SMPTE 2.
    pub input: usize,
    /// Timecode (seconds) at which the clip is at its start.
    pub offset: f64,
}

impl Default for TransportSettings {
    fn default() -> Self {
        Self {
            mode: PlayMode::Loop,
            direction: Direction::Forward,
            speed: 1.0,
            continue_away: true,
            smpte: None,
            crossfade: DEFAULT_CROSSFADE,
            random: RandomJumps::default(),
            trim: None,
        }
    }
}

impl TransportSettings {
    pub fn of(t: Option<&Transport>) -> Self {
        let Some(t) = t else { return Self::default() };
        let (dir, mode, away, speed, xf) = match t {
            Transport::Timeline(t) => {
                let c = &t.controls;
                (
                    &c.playdirection,
                    &c.playmode,
                    &c.playmodeaway,
                    c.speed.value,
                    &c.crossfade,
                )
            }
            Transport::BpmSync(t) => {
                let c = &t.controls;
                (
                    &c.playdirection,
                    &c.playmode,
                    &c.playmodeaway,
                    c.speed.value,
                    &c.crossfade,
                )
            }
        };
        Self {
            mode: PlayMode::from_option(&mode.value),
            direction: Direction::from_option(&dir.value),
            speed,
            continue_away: away.value != "Restart",
            // Used only when the transport type is SMPTE 1 / 2 (see `for_clip`);
            // a type set over OSC / REST may come without the offset param.
            smpte: match t {
                Transport::Timeline(t) => Some(SmpteFollow {
                    input: 0,
                    offset: t.controls.smpteoffset.as_ref().map_or(0.0, |o| o.value),
                }),
                Transport::BpmSync(_) => None,
            },
            crossfade: xf.as_ref().map_or(DEFAULT_CROSSFADE, |x| x.value),
            // Beats at 120 BPM; `for_clip` knows the tempo.
            random: RandomJumps::of(t.random(), if matches!(t, Transport::BpmSync(_)) { 0.5 } else { 1.0 }),
            trim: None,
        }
    }
}

impl TransportSettings {
    /// Jumps too often for its sound to be more than clicks.
    pub fn muted_by_jumps(&self) -> bool {
        self.mode == PlayMode::Random && self.random.interval < MIN_AUDIBLE_INTERVAL
    }

    /// Settings of `clip` at composition tempo `bpm`: BPM Sync clips get the
    /// speed that makes the file last their loop length (sync mode "Beats":
    /// `file ÷ (beats × 60 / bpm)`; "BPM": `bpm ÷ clip bpm`), times their speed.
    pub fn for_clip(clip: &crate::model::Clip, bpm: f64) -> Self {
        let mut s = Self::of(clip.transport.as_ref());
        // The offset param stays when switching back to Timeline: the type decides.
        s.smpte = match clip.transporttype.index {
            i @ (2 | 3) => s.smpte.map(|f| SmpteFollow {
                input: i as usize - 2,
                ..f
            }),
            _ => None,
        };
        s.trim = clip.trim;
        // BPM Sync fits the trimmed part, not the whole file, into its beats.
        let file_s = clip.file_seconds();
        let played_s = clip.trim.and_then(|t| t.span(file_s)).map_or(file_s, |(_, len)| len);
        match &clip.transport {
            Some(Transport::BpmSync(t)) => {
                s.speed *= bpm_rate(&t.controls, played_s, bpm);
                s.random = RandomJumps::of(&t.controls.random, 60.0 / bpm.max(1e-3));
            }
            Some(Transport::Timeline(t)) => s.speed *= timeline_rate(&t.controls, clip.file_seconds()),
            None => {}
        }
        s
    }
}

/// Playback-rate factor of a Timeline clip: its Duration (seconds at speed 1,
/// ÷2 / ×2) against the file's length. 1 when either is unknown; a new
/// clip's Duration is its file length.
pub fn timeline_rate(c: &crate::model::TimelineControls, file_s: f64) -> f64 {
    let d = c.duration.value;
    if file_s > 0.0 && d > 0.0 && (file_s - d).abs() > 1e-9 {
        let r = file_s / d;
        if r.is_finite() { r } else { 1.0 }
    } else {
        1.0
    }
}

/// Playback-rate factor of a BPM Sync clip (1 when unknown).
pub fn bpm_rate(c: &crate::model::BpmSyncControls, file_s: f64, bpm: f64) -> f64 {
    let rate = if c.syncmode.value == "BPM" {
        bpm / c.bpm.as_ref().map_or(120.0, |b| b.value).max(1e-3)
    } else {
        let loop_s = c.duration.value * 60.0 / bpm.max(1e-3);
        if file_s > 0.0 && loop_s > 0.0 {
            file_s / loop_s
        } else {
            1.0
        }
    };
    if rate.is_finite() { rate } else { 1.0 }
}

/// What the decoder should do after [`Playhead::advance`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motion {
    /// Moved forward continuously (possibly into the next loop lap): keep
    /// decoding ahead, no seek.
    Forward,
    /// Jumped or moving backward onto a new frame: seek to [`Playhead::unwrapped`].
    Seek,
    /// Still on the same frame (paused, holding, or backward within a frame).
    Hold,
    /// Play-once-and-clear reached the end: stop the clip.
    Ended,
}

/// Playhead of a playing clip.
#[derive(Debug, Clone, PartialEq)]
pub struct Playhead {
    /// Position within the file, `0..=duration` seconds.
    pub pos: f64,
    /// Loop count for forward playback; the decoder position is
    /// `lap × duration + pos` so wrapping needs no seek.
    pub lap: i64,
    /// Bounce mode is on its way back.
    pub reversed: bool,
    last_seek_frame: i64,
    random_acc: f64,
    rng: u64,
}

impl Default for Playhead {
    fn default() -> Self {
        Self::at(0.0)
    }
}

impl Playhead {
    pub fn at(pos: f64) -> Self {
        Self {
            pos: pos.max(0.0),
            lap: 0,
            reversed: false,
            last_seek_frame: i64::MIN,
            random_acc: 0.0,
            rng: 0x9E37_79B9_7F4A_7C15,
        }
    }

    /// Decoder position: `lap × duration + pos`.
    pub fn unwrapped(&self, dur: f64) -> f64 {
        self.lap as f64 * dur + self.pos
    }

    /// Jump to `pos` (clamped to the file); the caller seeks the decoder.
    pub fn jump(&mut self, pos: f64, dur: f64) {
        self.pos = pos.clamp(0.0, dur.max(0.0));
        self.last_seek_frame = i64::MIN;
    }

    /// Advance by `dt` seconds of clip time (already scaled by composition
    /// and clip speed). `frame` is the file's frame duration.
    pub fn advance(&mut self, dt: f64, dur: f64, s: &TransportSettings, frame: f64) -> Motion {
        if dur <= 0.0 {
            return Motion::Hold;
        }
        let frame = frame.max(1e-4);
        if s.mode != PlayMode::Bounce {
            self.reversed = false; // don't resume a stale bounce-back later
        }
        let sign = match s.direction {
            Direction::Pause => return Motion::Hold,
            Direction::Forward => 1.0,
            Direction::Backward => -1.0,
        };
        let d = dt * s.speed.max(0.0);
        if d <= 0.0 {
            return Motion::Hold;
        }
        // Last frame start: once-modes hold here.
        let last = (dur - frame * 0.5).max(0.0);
        // Loop Crossfade with an overlap under a frame is a plain loop.
        let xf = crossfade_len(s.crossfade, dur);
        let mode = match s.mode {
            PlayMode::LoopCrossfade if xf < frame => PlayMode::Loop,
            m => m,
        };
        match mode {
            PlayMode::Loop if sign > 0.0 => {
                self.pos += d;
                while self.pos >= dur {
                    self.pos -= dur;
                    self.lap += 1;
                }
                Motion::Forward
            }
            PlayMode::Loop => {
                self.pos -= d;
                while self.pos < 0.0 {
                    self.pos += dur;
                }
                self.seek_if_new_frame(frame)
            }
            // A lap is `dur − xf` long; the wrap lands `xf` in, because the
            // overlap already showed the start. The decoder can't read on
            // across that, so the wrap seeks (the second decoder of the
            // overlap takes over there, see `crossfade_head`).
            PlayMode::LoopCrossfade if sign > 0.0 => {
                let lap_len = dur - xf;
                self.pos += d;
                let mut wrapped = false;
                while self.pos >= dur {
                    self.pos -= lap_len;
                    self.lap += 1;
                    wrapped = true;
                }
                if wrapped {
                    self.last_seek_frame = i64::MIN;
                    self.seek_if_new_frame(frame)
                } else {
                    Motion::Forward
                }
            }
            // Backward mirrors it: the overlap is the first `xf` seconds,
            // fading into the end; the wrap lands at `dur − xf`.
            PlayMode::LoopCrossfade => {
                let lap_len = dur - xf;
                self.pos -= d;
                while self.pos < 0.0 {
                    self.pos += lap_len;
                }
                self.seek_if_new_frame(frame)
            }
            PlayMode::Bounce => {
                let mut fwd = (sign > 0.0) != self.reversed;
                let mut p = self.pos + if fwd { d } else { -d };
                let mut turned = false;
                // Reflect at both ends (loop covers d > duration).
                while !(0.0..=last).contains(&p) {
                    turned = true;
                    if p > last {
                        p = 2.0 * last - p;
                    } else {
                        p = -p;
                    }
                    fwd = !fwd;
                    self.reversed = !self.reversed;
                }
                self.pos = p;
                if fwd && !turned {
                    Motion::Forward
                } else {
                    self.seek_if_new_frame(frame)
                }
            }
            // Plays on between the jumps. The interval runs in composition
            // time, so the clip's own speed doesn't change the rhythm.
            PlayMode::Random if s.random.interval > 0.0 => {
                self.random_acc += dt;
                if self.random_acc >= s.random.interval {
                    self.random_acc %= s.random.interval;
                    self.random_jump(sign, dur, last, &s.random);
                    self.last_seek_frame = i64::MIN; // it played on since the last seek
                    return self.seek_if_new_frame(frame);
                }
                self.pos += sign * d;
                while self.pos >= dur {
                    self.pos -= dur;
                    self.lap += 1;
                }
                while self.pos < 0.0 {
                    self.pos += dur;
                }
                if sign > 0.0 {
                    Motion::Forward
                } else {
                    self.seek_if_new_frame(frame)
                }
            }
            PlayMode::Random => {
                self.random_acc += d;
                if self.random_acc < frame {
                    return Motion::Hold;
                }
                self.random_acc %= frame;
                self.random_jump(sign, dur, last, &s.random);
                self.seek_if_new_frame(frame)
            }
            PlayMode::OnceClear | PlayMode::OnceHold => {
                let p = self.pos + sign * d;
                let done = if sign > 0.0 { p > last } else { p < 0.0 };
                if done {
                    if s.mode == PlayMode::OnceClear {
                        return Motion::Ended;
                    }
                    self.pos = if sign > 0.0 { last } else { 0.0 };
                    return if sign > 0.0 {
                        Motion::Hold
                    } else {
                        self.seek_if_new_frame(frame)
                    };
                }
                self.pos = p;
                if sign > 0.0 {
                    Motion::Forward
                } else {
                    self.seek_if_new_frame(frame)
                }
            }
        }
    }

    fn random_jump(&mut self, sign: f64, dur: f64, last: f64, r: &RandomJumps) {
        let off = sign * r.offset(dur, self.next_random());
        self.pos = (self.pos + off).rem_euclid(dur).min(last);
    }

    /// `dt` passed while the playhead waited for a Random jump's frame: only
    /// the time to the next jump runs, so slow seeks don't drag the rhythm.
    pub fn wait_for_jump(&mut self, dt: f64, s: &TransportSettings) {
        if s.random.interval > 0.0 && s.direction != Direction::Pause && s.speed > 0.0 {
            self.random_acc += dt;
        }
    }

    /// SMPTE transport: put the playhead at clip time `t` (timecode − offset;
    /// before 0 the first frame shows). Loop / Random wrap, Loop Crossfade
    /// wraps into its overlap, Bounce goes back and forth, the once-modes
    /// stop or hold at the end. Small steps forward keep the decoder reading
    /// ahead; tiny steps back (timecode jitter) hold.
    pub fn follow(&mut self, t: f64, dur: f64, s: &TransportSettings, frame: f64) -> Motion {
        if dur <= 0.0 {
            return Motion::Hold;
        }
        let frame = frame.max(1e-4);
        let last = (dur - frame * 0.5).max(0.0);
        let t = t.max(0.0);
        let xf = crossfade_len(s.crossfade, dur);
        let mode = match s.mode {
            PlayMode::LoopCrossfade if xf < frame => PlayMode::Loop,
            m => m,
        };
        // Clip time from one lap to the next: a crossfade lap is shorter.
        let lap_len = if mode == PlayMode::LoopCrossfade { dur - xf } else { dur };
        let (lap, pos) = match mode {
            PlayMode::Loop | PlayMode::Random => {
                let lap = (t / dur).floor();
                (lap as i64, (t - lap * dur).clamp(0.0, dur))
            }
            PlayMode::LoopCrossfade => crossfade_follow(t, dur, xf),
            PlayMode::Bounce => {
                let span = last.max(frame);
                let k = t.rem_euclid(2.0 * span);
                (self.lap, if k <= span { k } else { 2.0 * span - k })
            }
            PlayMode::OnceClear if t > last => return Motion::Ended,
            PlayMode::OnceClear | PlayMode::OnceHold => (self.lap, t.min(last)),
        };
        self.reversed = false;
        // A crossfade wrap jumps the file position back: the decoder seeks.
        let wraps = mode == PlayMode::LoopCrossfade && lap != self.lap;
        let d = (lap - self.lap) as f64 * lap_len + pos - self.pos;
        if (0.0..1.0).contains(&d) && !wraps {
            self.lap = lap;
            self.pos = pos;
            return if d > 0.0 { Motion::Forward } else { Motion::Hold };
        }
        if d < 0.0 && d > -1.5 * frame {
            return Motion::Hold;
        }
        self.lap = lap;
        self.pos = pos;
        if wraps {
            self.last_seek_frame = i64::MIN;
        }
        self.seek_if_new_frame(frame)
    }

    /// Loop Crossfade overlap: while the playhead is in it, the file
    /// position a second decoder shows and how much of it to mix in (0..1,
    /// rising to 1 at the wrap). Forward (and under SMPTE) the overlap is
    /// the last `xf` seconds, mixing in the start; backward it is the first
    /// `xf` seconds, mixing in the end. None outside it or in other modes.
    pub fn crossfade_head(&self, dur: f64, s: &TransportSettings, frame: f64) -> Option<(f64, f64)> {
        let xf = crossfade_len(s.crossfade, dur);
        if s.mode != PlayMode::LoopCrossfade || dur <= 0.0 || xf < frame.max(1e-4) {
            return None;
        }
        let backward = s.smpte.is_none() && s.direction == Direction::Backward;
        if backward {
            (self.pos < xf).then(|| (self.pos + dur - xf, (xf - self.pos) / xf))
        } else {
            let into = self.pos - (dur - xf);
            (into >= 0.0).then(|| (into, (into / xf).min(1.0)))
        }
    }

    fn seek_if_new_frame(&mut self, frame: f64) -> Motion {
        let f = (self.pos / frame).floor() as i64;
        if f == self.last_seek_frame {
            Motion::Hold
        } else {
            self.last_seek_frame = f;
            Motion::Seek
        }
    }

    /// xorshift64*, 0..1.
    fn next_random(&mut self) -> f64 {
        let mut x = self.rng;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng = x;
        (x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn in_and_out_points_set_at_the_playhead() {
        let t = |start, end| Some(Trim { start, end });
        assert_eq!(Trim::with_in(None, 8.0, 2.0), t(2.0, 8.0));
        assert_eq!(Trim::with_out(t(2.0, 8.0), 8.0, 5.0), t(2.0, 5.0));
        // Past the other end: that end goes back to the file's.
        assert_eq!(Trim::with_in(t(2.0, 5.0), 8.0, 6.0), t(6.0, 8.0));
        assert_eq!(Trim::with_out(t(6.0, 8.0), 8.0, 3.0), t(0.0, 3.0));
        // Both at the file's ends: no trim. No length: none either.
        assert_eq!(Trim::with_in(t(2.0, 8.0), 8.0, 0.0), None);
        assert_eq!(Trim::with_out(None, 0.0, 1.0), None);
    }

    #[test]
    fn trim_span_stays_in_the_file() {
        let t = |start, end| Trim { start, end };
        assert_eq!(t(2.0, 4.0).span(10.0), Some((2.0, 2.0)));
        assert_eq!(t(0.0, 10.0).span(10.0), None);
        assert_eq!(t(-1.0, 20.0).span(10.0), None);
        let near = |a: Option<(f64, f64)>, b: (f64, f64)| {
            a.is_some_and(|a| (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9)
        };
        assert!(near(t(4.0, 4.0).span(10.0), (4.0, MIN_TRIM)));
        assert!(near(t(10.0, 12.0).span(10.0), (10.0 - MIN_TRIM, MIN_TRIM)));
        assert_eq!(t(2.0, 4.0).span(0.0), None);
        assert_eq!(t(f64::NAN, 4.0).span(10.0), None);
    }

    use super::*;

    const F: f64 = 0.1; // 10 fps
    fn s(mode: PlayMode, direction: Direction) -> TransportSettings {
        TransportSettings {
            mode,
            direction,
            ..Default::default()
        }
    }

    #[test]
    fn smpte_follow_reads_ahead_wraps_and_seeks() {
        let mut p = Playhead::at(0.0);
        // Running timecode: small forward steps, no seeks, laps like Loop.
        assert_eq!(
            p.follow(0.04, 1.0, &s(PlayMode::Loop, Direction::Forward), F),
            Motion::Forward
        );
        assert_eq!(
            p.follow(0.98, 1.0, &s(PlayMode::Loop, Direction::Forward), F),
            Motion::Forward
        );
        assert_eq!(
            p.follow(1.02, 1.0, &s(PlayMode::Loop, Direction::Forward), F),
            Motion::Forward
        );
        assert_eq!((p.lap, (p.pos * 100.0).round()), (1, 2.0));
        // Jitter backwards: hold. Same spot: hold.
        assert_eq!(
            p.follow(1.0, 1.0, &s(PlayMode::Loop, Direction::Forward), F),
            Motion::Hold
        );
        assert_eq!(
            p.follow(1.02, 1.0, &s(PlayMode::Loop, Direction::Forward), F),
            Motion::Hold
        );
        // Locate far away: seek there.
        assert_eq!(
            p.follow(7.5, 1.0, &s(PlayMode::Loop, Direction::Forward), F),
            Motion::Seek
        );
        assert_eq!(p.lap, 7);
        assert!((p.unwrapped(1.0) - 7.5).abs() < 1e-9);
        // Before the offset: first frame.
        assert_eq!(
            p.follow(-3.0, 1.0, &s(PlayMode::Loop, Direction::Forward), F),
            Motion::Seek
        );
        assert_eq!((p.lap, p.pos), (0, 0.0));
        // Once & hold: stays on the last frame; once & clear: ends.
        let mut p = Playhead::at(0.0);
        p.follow(5.0, 1.0, &s(PlayMode::OnceHold, Direction::Forward), F);
        assert!((p.pos - 0.95).abs() < 1e-9);
        assert_eq!(
            p.follow(5.0, 1.0, &s(PlayMode::OnceClear, Direction::Forward), F),
            Motion::Ended
        );
        // Bounce: 1.2 s into a 1 s clip (last frame start 0.95) is on the way back.
        let mut p = Playhead::at(0.0);
        p.follow(1.2, 1.0, &s(PlayMode::Bounce, Direction::Forward), F);
        assert!((p.pos - 0.7).abs() < 1e-9);
    }

    #[test]
    fn smpte_type_follows_the_transport_choice() {
        let mut ids = crate::IdGen::new();
        let mut c = crate::Clip::empty(&mut ids);
        c.transport = Some(Transport::Timeline(crate::TransportTimeline::new(&mut ids, 4.0)));
        // Type set directly (OSC / REST): follows with offset 0.
        c.transporttype.select(2);
        assert_eq!(
            TransportSettings::for_clip(&c, 120.0).smpte,
            Some(SmpteFollow { input: 0, offset: 0.0 })
        );
        c.transporttype.select(0);
        assert!(c.set_transport_type(&mut ids, 3, 120.0));
        if let Some(Transport::Timeline(t)) = &mut c.transport {
            t.controls.smpteoffset.as_mut().unwrap().set(60.0);
        }
        let s = TransportSettings::for_clip(&c, 120.0);
        assert_eq!(s.smpte, Some(SmpteFollow { input: 1, offset: 60.0 }));
        assert!(c.set_transport_type(&mut ids, 2, 120.0));
        assert_eq!(TransportSettings::for_clip(&c, 120.0).smpte.map(|f| f.input), Some(0));
        // Back to Timeline: offset kept for later, not followed.
        assert!(c.set_transport_type(&mut ids, 0, 120.0));
        assert_eq!(TransportSettings::for_clip(&c, 120.0).smpte, None);
        assert!(
            matches!(&c.transport, Some(Transport::Timeline(t)) if t.controls.smpteoffset.as_ref().unwrap().value == 60.0)
        );
        // BPM Sync → SMPTE makes a Timeline transport.
        assert!(c.set_transport_type(&mut ids, 1, 120.0));
        assert!(c.set_transport_type(&mut ids, 2, 120.0));
        assert!(matches!(&c.transport, Some(Transport::Timeline(_))));
        assert_eq!(c.transporttype.value, "SMPTE 1");
        // Denon / Pioneer aren't supported.
        assert!(!c.set_transport_type(&mut ids, 4, 120.0));
    }

    fn xf(direction: Direction) -> TransportSettings {
        TransportSettings {
            crossfade: 1.0,
            ..s(PlayMode::LoopCrossfade, direction)
        }
    }

    #[test]
    fn crossfade_length_is_capped() {
        assert_eq!(crossfade_len(1.0, 4.0), 1.0);
        assert_eq!(crossfade_len(3.0, 4.0), 2.0); // half the file
        assert_eq!(crossfade_len(-1.0, 4.0), 0.0);
        assert_eq!(crossfade_len(f64::NAN, 4.0), 0.0);
        assert_eq!(crossfade_len(1.0, 0.0), 0.0);
    }

    #[test]
    fn loop_crossfade_forward_overlaps_and_wraps_into_it() {
        let st = xf(Direction::Forward);
        let mut p = Playhead::at(0.0);
        // First lap from 0; the start isn't an overlap.
        assert_eq!(p.crossfade_head(4.0, &st, F), None);
        assert_eq!(p.advance(2.5, 4.0, &st, F), Motion::Forward);
        assert_eq!(p.crossfade_head(4.0, &st, F), None);
        // Last second: the start mixes in, rising.
        assert_eq!(p.advance(0.5, 4.0, &st, F), Motion::Forward);
        assert_eq!(p.crossfade_head(4.0, &st, F), Some((0.0, 0.0)));
        p.advance(0.5, 4.0, &st, F);
        let (head, mix) = p.crossfade_head(4.0, &st, F).unwrap();
        assert!((head - 0.5).abs() < 1e-9 && (mix - 0.5).abs() < 1e-9);
        // Past the end: lands where the head was, 1.1 s in, and seeks there.
        assert_eq!(p.advance(0.6, 4.0, &st, F), Motion::Seek);
        assert_eq!(p.lap, 1);
        assert!((p.pos - 1.1).abs() < 1e-9, "{}", p.pos);
        assert_eq!(p.crossfade_head(4.0, &st, F), None);
        // A lap is now 3 s: the overlap comes back 1.9 s later.
        assert_eq!(p.advance(2.0, 4.0, &st, F), Motion::Forward);
        assert!(p.crossfade_head(4.0, &st, F).is_some());
        // Several laps in one step still land inside 1..4.
        p.advance(10.0, 4.0, &st, F);
        assert!((1.0..4.0).contains(&p.pos), "{}", p.pos);
        assert_eq!(p.lap, 5);
    }

    #[test]
    fn loop_crossfade_backward_mirrors() {
        let st = xf(Direction::Backward);
        let mut p = Playhead::at(0.5);
        // First second backward: the end mixes in.
        let (head, mix) = p.crossfade_head(4.0, &st, F).unwrap();
        assert!((head - 3.5).abs() < 1e-9 && (mix - 0.5).abs() < 1e-9);
        assert_eq!(p.advance(0.6, 4.0, &st, F), Motion::Seek);
        assert!((p.pos - 2.9).abs() < 1e-9, "{}", p.pos);
        assert_eq!(p.crossfade_head(4.0, &st, F), None);
    }

    #[test]
    fn loop_crossfade_under_a_frame_is_a_loop() {
        let st = TransportSettings {
            crossfade: 0.01,
            ..xf(Direction::Forward)
        };
        let mut p = Playhead::at(0.9);
        assert_eq!(p.advance(0.25, 1.0, &st, F), Motion::Forward);
        assert_eq!(p.lap, 1);
        assert!((p.pos - 0.15).abs() < 1e-9);
        assert_eq!(p.crossfade_head(1.0, &st, F), None);
        // Other modes never overlap.
        let mut p = Playhead::at(0.95);
        assert_eq!(p.crossfade_head(1.0, &s(PlayMode::Loop, Direction::Forward), F), None);
        p.pos = 3.5;
        assert_eq!(p.crossfade_head(4.0, &s(PlayMode::Bounce, Direction::Forward), F), None);
    }

    #[test]
    fn loop_crossfade_follows_smpte() {
        let st = TransportSettings {
            smpte: Some(SmpteFollow { input: 0, offset: 0.0 }),
            ..xf(Direction::Backward) // direction doesn't apply under SMPTE
        };
        let mut p = Playhead::at(0.0);
        assert_eq!(p.follow(0.5, 4.0, &st, F), Motion::Forward);
        assert_eq!(p.follow(3.5, 4.0, &st, F), Motion::Seek);
        assert_eq!(p.follow(3.9, 4.0, &st, F), Motion::Forward);
        let (head, _) = p.crossfade_head(4.0, &st, F).unwrap();
        assert!((head - 0.9).abs() < 1e-9);
        // Over the end: the next lap, 1.2 s in; the decoder seeks.
        assert_eq!(p.follow(4.2, 4.0, &st, F), Motion::Seek);
        assert_eq!(p.lap, 1);
        assert!((p.pos - 1.2).abs() < 1e-9);
        assert_eq!(p.follow(4.3, 4.0, &st, F), Motion::Forward);
        // Jitter back across the wrap holds.
        assert_eq!(p.follow(4.28, 4.0, &st, F), Motion::Hold);
        // Locate: laps of 3 s after the first 4.
        assert_eq!(p.follow(7.2, 4.0, &st, F), Motion::Seek);
        assert_eq!(p.lap, 2);
        assert!((p.pos - 1.2).abs() < 1e-9);
        // Before the overlap of lap 1 ends, t < 4 is still lap 0.
        assert_eq!(crossfade_follow(0.5, 4.0, 1.0), (0, 0.5));
        assert_eq!(crossfade_follow(4.0, 4.0, 1.0), (1, 1.0));
    }

    #[test]
    fn loop_crossfade_param_comes_with_the_mode() {
        let mut ids = crate::IdGen::new();
        let mut t = Transport::Timeline(crate::TransportTimeline::new(&mut ids, 4.0));
        // Other modes: no param, nothing saved.
        t.ensure_crossfade(&mut ids);
        let Transport::Timeline(tl) = &mut t else { panic!() };
        assert!(tl.controls.crossfade.is_none());
        assert!(!serde_json::to_string(&tl.controls).unwrap().contains("crossfade"));
        tl.controls.playmode.select_value("Loop Crossfade");
        assert_eq!(tl.controls.playmode.index, 5);
        t.ensure_crossfade(&mut ids);
        let st = TransportSettings::of(Some(&t));
        assert_eq!((st.mode, st.crossfade), (PlayMode::LoopCrossfade, DEFAULT_CROSSFADE));
        let Transport::Timeline(tl) = &mut t else { panic!() };
        tl.controls.crossfade.as_mut().unwrap().set(2.5);
        assert_eq!(TransportSettings::of(Some(&t)).crossfade, 2.5);
        // Saved and loaded back.
        let json = serde_json::to_string(&t).unwrap();
        let back: Transport = serde_json::from_str(&json).unwrap();
        assert_eq!(TransportSettings::of(Some(&back)).crossfade, 2.5);
        // BPM Sync clips get it too.
        let mut b = Transport::BpmSync(crate::TransportBpmSync::new(&mut ids, 4.0, 8.0));
        if let Transport::BpmSync(bs) = &mut b {
            bs.controls.playmode.select(5);
        }
        b.ensure_crossfade(&mut ids);
        assert!(matches!(&b, Transport::BpmSync(bs) if bs.controls.crossfade.is_some()));
    }

    #[test]
    fn old_play_mode_lists_gain_loop_crossfade() {
        let mut ids = crate::IdGen::new();
        let mut c = crate::Composition::new("t", 1, 1);
        let clip = &mut c.layers[0].clips[0];
        clip.transport = Some(Transport::Timeline(crate::TransportTimeline::new(&mut ids, 4.0)));
        // A file saved before the mode existed: five options, Bounce chosen.
        if let Some(Transport::Timeline(t)) = &mut clip.transport {
            t.controls.playmode.options.pop();
            t.controls.playmode.select(1);
        }
        c.align_options();
        let Some(Transport::Timeline(t)) = &c.layers[0].clips[0].transport else {
            panic!()
        };
        assert_eq!(t.controls.playmode.options.len(), 6);
        assert_eq!(t.controls.playmode.value, "Bounce");
    }

    #[test]
    fn loop_forward_wraps_without_seek() {
        let mut p = Playhead::at(0.9);
        assert_eq!(
            p.advance(0.25, 1.0, &s(PlayMode::Loop, Direction::Forward), F),
            Motion::Forward
        );
        assert!((p.pos - 0.15).abs() < 1e-9);
        assert_eq!(p.lap, 1);
        assert!((p.unwrapped(1.0) - 1.15).abs() < 1e-9);
    }

    #[test]
    fn loop_backward_seeks_once_per_frame() {
        let st = s(PlayMode::Loop, Direction::Backward);
        let mut p = Playhead::at(0.05);
        assert_eq!(p.advance(0.1, 1.0, &st, F), Motion::Seek);
        assert!((p.pos - 0.95).abs() < 1e-9);
        assert_eq!(p.advance(0.01, 1.0, &st, F), Motion::Hold); // same frame 9
        assert_eq!(p.advance(0.1, 1.0, &st, F), Motion::Seek);
    }

    #[test]
    fn bounce_reflects() {
        let st = s(PlayMode::Bounce, Direction::Forward);
        let mut p = Playhead::at(0.8);
        assert_eq!(p.advance(0.05, 1.0, &st, F), Motion::Forward);
        // last = 0.95; 0.85 + 0.2 = 1.05 → 0.85 on the way back
        assert_eq!(p.advance(0.2, 1.0, &st, F), Motion::Seek);
        assert!(p.reversed);
        assert!((p.pos - 0.85).abs() < 1e-9);
        p.advance(0.9, 1.0, &st, F); // 0.85 - 0.9 = -0.05 → 0.05, forward again
        assert!(!p.reversed);
        assert!((p.pos - 0.05).abs() < 1e-9);
        assert_eq!(p.advance(0.1, 1.0, &st, F), Motion::Forward);
    }

    #[test]
    fn once_modes() {
        let mut p = Playhead::at(0.9);
        assert_eq!(
            p.advance(0.2, 1.0, &s(PlayMode::OnceClear, Direction::Forward), F),
            Motion::Ended
        );
        let mut p = Playhead::at(0.9);
        assert_eq!(
            p.advance(0.2, 1.0, &s(PlayMode::OnceHold, Direction::Forward), F),
            Motion::Hold
        );
        assert!((p.pos - 0.95).abs() < 1e-9);
        assert_eq!(
            p.advance(0.2, 1.0, &s(PlayMode::OnceHold, Direction::Forward), F),
            Motion::Hold
        );
        let mut p = Playhead::at(0.05);
        assert_eq!(
            p.advance(0.2, 1.0, &s(PlayMode::OnceClear, Direction::Backward), F),
            Motion::Ended
        );
    }

    #[test]
    fn pause_and_random() {
        let mut p = Playhead::at(0.5);
        assert_eq!(
            p.advance(1.0, 1.0, &s(PlayMode::Loop, Direction::Pause), F),
            Motion::Hold
        );
        assert_eq!(p.pos, 0.5);
        let st = s(PlayMode::Random, Direction::Forward);
        assert_eq!(p.advance(0.05, 1.0, &st, F), Motion::Hold); // less than a frame
        let mut seen = std::collections::HashSet::new();
        for _ in 0..50 {
            p.advance(0.1, 1.0, &st, F);
            assert!((0.0..=0.95).contains(&p.pos));
            seen.insert((p.pos * 10.0) as i64);
        }
        assert!(seen.len() > 5, "random spreads: {seen:?}");
    }

    fn random(interval: f64, distance: f64, randomness: f64, direction: Direction) -> TransportSettings {
        TransportSettings {
            random: RandomJumps {
                interval,
                distance,
                randomness,
            },
            ..s(PlayMode::Random, direction)
        }
    }

    #[test]
    fn random_interval_plays_on_between_jumps() {
        let st = random(1.0, 0.2, 0.0, Direction::Forward);
        let mut p = Playhead::at(0.0);
        let mut jumps = Vec::new();
        for i in 1..=40 {
            let before = p.pos;
            match p.advance(0.125, 100.0, &st, F) {
                Motion::Forward => assert!((p.pos - before - 0.125).abs() < 1e-9),
                Motion::Seek => {
                    // Randomness 0: always the full distance, 20 % of half of 100 s.
                    assert!((p.pos - before - 10.0).abs() < 1e-9);
                    jumps.push(i);
                }
                m => panic!("{m:?}"),
            }
        }
        assert_eq!(jumps.len(), 5, "one a second: {jumps:?}");
        // The clip's speed changes how far it plays, not how often it jumps.
        let fast = TransportSettings { speed: 4.0, ..st };
        let mut p = Playhead::at(0.0);
        let n = (0..40)
            .filter(|_| p.advance(0.125, 100.0, &fast, F) == Motion::Seek)
            .count();
        assert_eq!(n, 5);
        // Backward steps back, round the start.
        let mut p = Playhead::at(2.0);
        p.advance(1.0, 100.0, &random(1.0, 0.2, 0.0, Direction::Backward), F);
        assert!((p.pos - 92.0).abs() < 1e-9, "{}", p.pos);
        // Waiting for a slow seek keeps the rhythm.
        let mut p = Playhead::at(0.0);
        p.wait_for_jump(0.95, &st);
        assert_eq!(p.pos, 0.0);
        assert_eq!(p.advance(0.1, 100.0, &st, F), Motion::Seek);
    }

    #[test]
    fn random_distance_and_randomness_bound_the_jumps() {
        let reach = |distance: f64, randomness: f64| {
            let st = random(0.1, distance, randomness, Direction::Forward);
            let mut p = Playhead::at(50.0);
            let (mut lo, mut hi) = (f64::MAX, f64::MIN);
            for _ in 0..500 {
                p.pos = 50.0;
                p.advance(0.1, 100.0, &st, F);
                lo = lo.min(p.pos - 50.0);
                hi = hi.max(p.pos - 50.0);
            }
            (lo, hi)
        };
        let (lo, hi) = reach(0.2, 1.0);
        assert!((-10.0..-9.0).contains(&lo) && (9.0..=10.0).contains(&hi), "{lo} {hi}");
        let (lo, hi) = reach(0.2, 0.5);
        assert!((0.0..1.0).contains(&lo) && (9.0..=10.0).contains(&hi), "{lo} {hi}");
        let (lo, hi) = reach(1.0, 1.0);
        assert!(lo < -48.0 && hi > 48.0, "the whole clip: {lo} {hi}");
        assert_eq!(reach(0.0, 1.0), (0.0, 0.0));
    }

    #[test]
    fn random_params_come_with_the_mode() {
        let mut ids = crate::IdGen::new();
        let mut c = crate::Clip::empty(&mut ids);
        c.transport = Some(Transport::Timeline(crate::TransportTimeline::new(&mut ids, 4.0)));
        let t = c.transport.as_mut().unwrap();
        t.ensure_random(&mut ids);
        assert_eq!(*t.random(), crate::model::RandomControls::default());
        assert!(!serde_json::to_string(&t).unwrap().contains("randomness"));
        let Transport::Timeline(tl) = &mut *t else { panic!() };
        tl.controls.playmode.select_value("Random");
        // Adding them changes nothing: every frame, anywhere.
        assert_eq!(TransportSettings::of(Some(&*t)).random, RandomJumps::default());
        t.ensure_random(&mut ids);
        assert_eq!(TransportSettings::of(Some(&*t)).random, RandomJumps::default());
        assert!(TransportSettings::of(Some(&*t)).muted_by_jumps());
        let r = t.random_mut();
        r.interval.as_mut().unwrap().set(1.0);
        r.distance.as_mut().unwrap().set(0.25);
        let json = serde_json::to_string(&t).unwrap();
        let back: Transport = serde_json::from_str(&json).unwrap();
        assert_eq!(&back, t);
        // BPM Sync counts the interval in beats, at the tempo.
        assert!(c.set_transport_type(&mut ids, 1, 120.0));
        let r = c.transport.as_ref().unwrap().random();
        assert_eq!(r.interval.as_ref().unwrap().value, 2.0);
        assert_eq!(r.distance.as_ref().unwrap().value, 0.25);
        assert_eq!(TransportSettings::for_clip(&c, 60.0).random.interval, 2.0);
        assert!(!TransportSettings::for_clip(&c, 60.0).muted_by_jumps());
        assert!(c.set_transport_type(&mut ids, 0, 120.0));
        assert_eq!(TransportSettings::for_clip(&c, 60.0).random.interval, 1.0);
    }

    #[test]
    fn bpm_sync_speed_follows_tempo() {
        let mut ids = crate::IdGen::new();
        let mut c = crate::Composition::new("t", 1, 1);
        let clip = &mut c.layers[0].clips[0];
        clip.load_video(
            &mut ids,
            "c",
            crate::VideoFileInfo {
                path: "x.mov".into(),
                exists: true,
                duration: String::new(),
                duration_ms: 3000.0,
                framerate: crate::FrameRate { num: 30, denom: 1 },
                width: 4,
                height: 4,
            },
        );
        // 3 s at 120 BPM = 6 beats → nearest power of two: 8 beats (4 s).
        assert!(clip.set_transport_type(&mut ids, 1, 120.0));
        let Some(Transport::BpmSync(t)) = &clip.transport else {
            panic!()
        };
        assert_eq!(t.controls.duration.value, 8.0);
        let s = TransportSettings::for_clip(clip, 120.0);
        assert!((s.speed - 0.75).abs() < 1e-9, "{}", s.speed);
        // Double tempo: double speed.
        assert!((TransportSettings::for_clip(clip, 240.0).speed - 1.5).abs() < 1e-9);
        // Back to Timeline: normal speed, modes kept.
        assert!(clip.set_transport_type(&mut ids, 0, 120.0));
        assert_eq!(TransportSettings::for_clip(clip, 240.0).speed, 1.0);
        assert_eq!(clip.transporttype.value, "Timeline");
        // JSON round trip keeps BPM Sync (untagged enum).
        clip.set_transport_type(&mut ids, 1, 120.0);
        let json = serde_json::to_string(&*clip).unwrap();
        let back: crate::Clip = serde_json::from_str(&json).unwrap();
        assert!(matches!(back.transport, Some(Transport::BpmSync(_))));
    }

    #[test]
    fn timeline_duration_scales_speed() {
        let mut ids = crate::IdGen::new();
        let mut clip = crate::Clip::empty(&mut ids);
        clip.load_video(
            &mut ids,
            "c",
            crate::VideoFileInfo {
                path: "x.mov".into(),
                exists: true,
                duration: String::new(),
                duration_ms: 4000.0,
                framerate: crate::FrameRate { num: 30, denom: 1 },
                width: 4,
                height: 4,
            },
        );
        // New clip: Duration = file length, normal speed.
        assert_eq!(TransportSettings::for_clip(&clip, 120.0).speed, 1.0);
        // Duration 1 s (÷2 ÷2) at speed 0.5: 4 s file in 1 s, halved = ×2.
        if let Some(Transport::Timeline(t)) = &mut clip.transport {
            t.controls.duration.set(1.0);
            t.controls.speed.set(0.5);
        }
        assert!((TransportSettings::for_clip(&clip, 120.0).speed - 2.0).abs() < 1e-9);
    }

    #[test]
    fn settings_from_params() {
        let mut ids = crate::IdGen::new();
        let mut t = crate::TransportTimeline::new(&mut ids, 2.0);
        t.controls.playmode.select(1);
        t.controls.playdirection.select(0);
        t.controls.playmodeaway.select_value("Restart");
        t.controls.speed.set(2.0);
        let st = TransportSettings::of(Some(&Transport::Timeline(t)));
        assert_eq!(
            TransportSettings { smpte: None, ..st },
            TransportSettings {
                mode: PlayMode::Bounce,
                direction: Direction::Backward,
                speed: 2.0,
                continue_away: false,
                smpte: None,
                crossfade: DEFAULT_CROSSFADE,
                random: RandomJumps::default(),
                trim: None,
            }
        );
    }
}

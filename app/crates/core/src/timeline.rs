//! Show timeline: media laid out on tracks against show time (seconds), as
//! an alternative to triggering clips by hand. Each track drives one layer
//! of the composition; while the timeline plays, the layer shows whatever
//! the track has at the current show time. See `docs/timeline.md`.
//!
//! A track holds any clips: video, images, generators and audio-only files
//! (a soundtrack is a track of audio files on a layer of its own). Layers
//! without a track keep playing their grid clips next to the show. Cue
//! marks recall parameter cues ([`crate::showcues`]) at set times.
//!
//! This module is the model and its time math only (no playback): which
//! clip a track has at a time, the file time it shows, the fade gain, edits
//! that keep a track sorted (move, trim, split), snapping (to beats and to
//! clips' cue points), the loop region, which cue marks the playhead passes.

use serde::{Deserialize, Serialize};

use crate::id::Id;

/// Shortest clip (seconds): trims and splits stop here.
pub const MIN_CLIP_SECS: f64 = 0.04;
/// Slowest / fastest clip speed (negative speeds aren't supported).
pub const MIN_SPEED: f64 = 0.01;
pub const MAX_SPEED: f64 = 100.0;
/// At most this many clips of one track are visible at a time: one, or two
/// while they overlap (a crossfade).
pub const MAX_ACTIVE: usize = 2;

/// What a timeline clip plays.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum TlSource {
    /// A media file (path as the grid stores them).
    File(String),
    /// A clip of the grid by its id: played with its own effects and
    /// settings (its transport is driven by the timeline).
    Grid(Id),
    /// A generator by source name (e.g. "Gradient").
    Generator(String),
}

impl Default for TlSource {
    fn default() -> Self {
        TlSource::File(String::new())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TlClip {
    pub id: u64,
    /// Shown on the clip; empty = the source's name.
    pub name: String,
    pub source: TlSource,
    /// Show time where the clip starts (seconds).
    pub start: f64,
    /// Show time it lasts (seconds).
    pub length: f64,
    /// File time shown at `start` (seconds).
    pub in_point: f64,
    /// File seconds per show second.
    pub speed: f64,
    /// Seconds to fade from transparent at the start / to transparent at
    /// the end (0 = cut).
    pub fade_in: f64,
    pub fade_out: f64,
}

impl Default for TlClip {
    fn default() -> Self {
        Self {
            id: 0,
            name: String::new(),
            source: TlSource::default(),
            start: 0.0,
            length: 10.0,
            in_point: 0.0,
            speed: 1.0,
            fade_in: 0.0,
            fade_out: 0.0,
        }
    }
}

impl TlClip {
    pub fn end(&self) -> f64 {
        self.start + self.length
    }

    /// Whether show time `t` is inside the clip (start included, end not).
    pub fn contains(&self, t: f64) -> bool {
        t >= self.start && t < self.end()
    }

    /// File time shown at show time `t`.
    pub fn source_time(&self, t: f64) -> f64 {
        self.in_point + (t - self.start) * self.speed
    }

    /// Show time at which file time `file_t` is shown (the inverse of
    /// [`source_time`](Self::source_time); may lie outside the clip).
    pub fn show_time(&self, file_t: f64) -> f64 {
        self.start + (file_t - self.in_point) / self.speed.max(MIN_SPEED)
    }

    /// Show times of the file's cue points (file seconds, see
    /// [`crate::cues`]) that fall inside the clip: snap targets.
    pub fn cue_times(&self, cue_points: &[f64]) -> Vec<f64> {
        cue_points
            .iter()
            .map(|&c| self.show_time(c))
            .filter(|&t| self.contains(t))
            .collect()
    }

    /// Opacity 0..1 at show time `t` from the fades (0 outside the clip).
    /// Fades longer than the clip are scaled down to share it.
    pub fn gain(&self, t: f64) -> f64 {
        if !self.contains(t) {
            return 0.0;
        }
        let (fi, fo) = self.fades();
        let into = t - self.start;
        let left = self.end() - t;
        let a = if fi > 0.0 { (into / fi).min(1.0) } else { 1.0 };
        let b = if fo > 0.0 { (left / fo).min(1.0) } else { 1.0 };
        a.min(b).clamp(0.0, 1.0)
    }

    /// Fade lengths as used: each at least 0, both together at most the clip.
    pub fn fades(&self) -> (f64, f64) {
        let fi = self.fade_in.max(0.0);
        let fo = self.fade_out.max(0.0);
        let sum = fi + fo;
        if sum > self.length && sum > 0.0 {
            let k = self.length.max(0.0) / sum;
            (fi * k, fo * k)
        } else {
            (fi, fo)
        }
    }

    /// Bring loaded / edited values into range.
    fn sanitize(&mut self) {
        let fix = |v: f64, d: f64| if v.is_finite() { v } else { d };
        self.start = fix(self.start, 0.0).max(0.0);
        self.length = fix(self.length, 10.0).max(MIN_CLIP_SECS);
        self.in_point = fix(self.in_point, 0.0).max(0.0);
        self.speed = fix(self.speed, 1.0).clamp(MIN_SPEED, MAX_SPEED);
        self.fade_in = fix(self.fade_in, 0.0).max(0.0);
        self.fade_out = fix(self.fade_out, 0.0).max(0.0);
    }
}

/// A clip a track shows at some time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Active {
    /// Index in [`Track::clips`].
    pub clip: usize,
    /// File time to show.
    pub source_time: f64,
    /// Opacity from the fades.
    pub gain: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Track {
    pub id: u64,
    pub name: String,
    /// The composition layer this track plays on (its id); `None` = not
    /// assigned, the track plays nothing.
    pub layer: Option<Id>,
    pub mute: bool,
    /// Sorted by start; clips may overlap (crossfade).
    pub clips: Vec<TlClip>,
}

impl Default for Track {
    fn default() -> Self {
        Self {
            id: 0,
            name: "Track".into(),
            layer: None,
            mute: false,
            clips: Vec::new(),
        }
    }
}

impl Track {
    /// The clips visible at show time `t`, earliest first: none, one, or the
    /// [`MAX_ACTIVE`] latest-starting ones while clips overlap.
    pub fn at(&self, t: f64) -> Vec<Active> {
        let mut out: Vec<Active> = self
            .clips
            .iter()
            .enumerate()
            .take_while(|(_, c)| c.start <= t)
            .filter(|(_, c)| c.contains(t))
            .map(|(i, c)| Active {
                clip: i,
                source_time: c.source_time(t),
                gain: c.gain(t),
            })
            .collect();
        if out.len() > MAX_ACTIVE {
            out.drain(..out.len() - MAX_ACTIVE);
        }
        out
    }

    /// End of the last clip.
    pub fn end(&self) -> f64 {
        self.clips.iter().map(TlClip::end).fold(0.0, f64::max)
    }

    pub fn index_of(&self, id: u64) -> Option<usize> {
        self.clips.iter().position(|c| c.id == id)
    }

    /// Re-sort after an edit (stable, so equal starts keep their order).
    fn sort(&mut self) {
        self.clips.sort_by(|a, b| a.start.total_cmp(&b.start));
    }

    /// Insert a clip in start order; its index.
    fn insert(&mut self, mut clip: TlClip) -> usize {
        clip.sanitize();
        let i = self.clips.partition_point(|c| c.start <= clip.start);
        self.clips.insert(i, clip);
        i
    }

    /// Move clip `i` to start at `start`; its new index.
    pub fn move_clip(&mut self, i: usize, start: f64) -> Option<usize> {
        let id = self.clips.get(i)?.id;
        self.clips[i].start = start.max(0.0);
        self.sort();
        self.index_of(id)
    }

    /// Move clip `i`'s start edge to `t`, keeping its end and what plays
    /// there: the in point follows. It can't go before file time 0 or past
    /// [`MIN_CLIP_SECS`] before the end. Its new index.
    pub fn trim_start(&mut self, i: usize, t: f64) -> Option<usize> {
        let c = self.clips.get_mut(i)?;
        let id = c.id;
        let end = c.end();
        // Earliest start the file allows (in point 0).
        let earliest = (c.start - c.in_point / c.speed).max(0.0);
        let t = t.clamp(earliest, end - MIN_CLIP_SECS);
        c.in_point = (c.in_point + (t - c.start) * c.speed).max(0.0);
        c.start = t;
        c.length = end - t;
        self.sort();
        self.index_of(id)
    }

    /// Move clip `i`'s end edge to `t` (at least [`MIN_CLIP_SECS`] long).
    /// Clips may run past their file's end; playback holds or loops there.
    pub fn trim_end(&mut self, i: usize, t: f64) -> bool {
        let Some(c) = self.clips.get_mut(i) else {
            return false;
        };
        c.length = (t - c.start).max(MIN_CLIP_SECS);
        true
    }

    /// Cut clip `i` at show time `t` into two; the right half gets `new_id`.
    /// The left half keeps the fade in, the right one the fade out. The
    /// right half's index, or `None` when `t` is too close to an edge.
    pub fn split(&mut self, i: usize, t: f64, new_id: u64) -> Option<usize> {
        let c = self.clips.get(i)?;
        if t < c.start + MIN_CLIP_SECS || t > c.end() - MIN_CLIP_SECS {
            return None;
        }
        let mut right = c.clone();
        right.id = new_id;
        right.start = t;
        right.length = c.end() - t;
        right.in_point = c.source_time(t);
        right.fade_in = 0.0;
        let left = &mut self.clips[i];
        left.length = t - left.start;
        left.fade_out = 0.0;
        Some(self.insert(right))
    }
}

/// A marker that recalls a parameter cue (with the cue's own fade) when the
/// playhead passes it.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CueMark {
    pub id: u64,
    /// Show time (seconds).
    pub time: f64,
    /// The parameter cue's id ([`crate::showcues::ShowCue::id`]); a mark
    /// whose cue was deleted does nothing.
    pub cue: u64,
}

/// Where show time comes from while the timeline plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TimeSource {
    /// The timeline's own clock (play / stop in the panel).
    #[default]
    Internal,
    /// Incoming SMPTE timecode (show time = timecode − `offset`).
    Smpte,
    /// The tempo clock's beats (Ableton Link when it's on): show time =
    /// beats × 60 / tempo, so the show stays in phase with the session.
    Beats,
}

impl TimeSource {
    pub const ALL: [(TimeSource, &str); 3] = [
        (TimeSource::Internal, "Internal"),
        (TimeSource::Smpte, "SMPTE"),
        (TimeSource::Beats, "Beats / Link"),
    ];

    pub fn name(self) -> &'static str {
        TimeSource::ALL.iter().find(|(s, _)| *s == self).map_or("", |(_, n)| n)
    }
}

/// A span of show time.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Region {
    pub start: f64,
    pub end: f64,
}

impl Region {
    pub fn length(&self) -> f64 {
        self.end - self.start
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Timeline {
    pub tracks: Vec<Track>,
    pub source: TimeSource,
    /// Seconds subtracted from the external time (SMPTE / beats) to get
    /// show time, so a show can start at e.g. 01:00:00:00.
    pub offset: f64,
    /// Loop region; used while `looping` is on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<Region>,
    pub looping: bool,
    /// Parameter cue marks, sorted by time (one lane above the tracks).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<CueMark>,
    /// Id source for tracks, clips and marks.
    pub next_id: u64,
}

impl Timeline {
    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty() && self.marks.is_empty()
    }

    fn alloc(&mut self) -> u64 {
        self.next_id = self.next_id.max(1);
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// Add a track playing on `layer`; its index. Names count up ("Track 2").
    pub fn add_track(&mut self, layer: Option<Id>) -> usize {
        let id = self.alloc();
        let n = (1..)
            .find(|n| !self.tracks.iter().any(|t| t.name == format!("Track {n}")))
            .unwrap_or(1);
        self.tracks.push(Track {
            id,
            name: format!("Track {n}"),
            layer,
            ..Track::default()
        });
        self.tracks.len() - 1
    }

    /// Put `clip` on track `track` with a fresh id; (its index, id).
    pub fn add_clip(&mut self, track: usize, mut clip: TlClip) -> Option<(usize, u64)> {
        if track >= self.tracks.len() {
            return None;
        }
        clip.id = self.alloc();
        let id = clip.id;
        Some((self.tracks[track].insert(clip), id))
    }

    /// Split a clip (see [`Track::split`]) giving the right half a fresh id.
    pub fn split(&mut self, track: usize, clip: usize, t: f64) -> Option<usize> {
        let ok = {
            let c = self.tracks.get(track)?.clips.get(clip)?;
            t >= c.start + MIN_CLIP_SECS && t <= c.end() - MIN_CLIP_SECS
        };
        if !ok {
            return None;
        }
        let id = self.alloc();
        self.tracks[track].split(clip, t, id)
    }

    /// Add a mark recalling parameter cue `cue` at show time `time`; its id.
    pub fn add_mark(&mut self, time: f64, cue: u64) -> u64 {
        let id = self.alloc();
        let time = if time.is_finite() { time.max(0.0) } else { 0.0 };
        let i = self.marks.partition_point(|m| m.time <= time);
        self.marks.insert(i, CueMark { id, time, cue });
        id
    }

    /// Move mark `id` to `time` (the list stays sorted).
    pub fn move_mark(&mut self, id: u64, time: f64) -> bool {
        let Some(i) = self.marks.iter().position(|m| m.id == id) else {
            return false;
        };
        let m = self.marks.remove(i);
        let time = if time.is_finite() { time.max(0.0) } else { m.time };
        let j = self.marks.partition_point(|x| x.time <= time);
        self.marks.insert(j, CueMark { time, ..m });
        true
    }

    /// Marks the playhead passed going forward from `from` to `to` (after
    /// `from`, up to and with `to`), in order. Nothing when it went back
    /// (a seek or a loop wrap: see [`mark_in_force`](Self::mark_in_force)).
    pub fn marks_crossed(&self, from: f64, to: f64) -> &[CueMark] {
        if to <= from {
            return &[];
        }
        let a = self.marks.partition_point(|m| m.time <= from);
        let b = self.marks.partition_point(|m| m.time <= to);
        &self.marks[a..b]
    }

    /// The last mark at or before `t`: the look in force there, recalled
    /// after a jump so the show looks as it would have played.
    pub fn mark_in_force(&self, t: f64) -> Option<&CueMark> {
        let n = self.marks.partition_point(|m| m.time <= t);
        n.checked_sub(1).map(|i| &self.marks[i])
    }

    /// (track index, clip index) of a clip id.
    pub fn find_clip(&self, id: u64) -> Option<(usize, usize)> {
        self.tracks
            .iter()
            .enumerate()
            .find_map(|(t, tr)| tr.index_of(id).map(|c| (t, c)))
    }

    /// End of the last clip on any track (the show's length).
    pub fn end(&self) -> f64 {
        self.tracks.iter().map(Track::end).fold(0.0, f64::max)
    }

    /// Show time for an external time (SMPTE seconds or beat seconds).
    pub fn from_external(&self, external: f64) -> f64 {
        external - self.offset
    }

    /// Where the playhead goes after moving to `t`: with looping on and a
    /// region of at least [`MIN_CLIP_SECS`], times past its end wrap back
    /// into it (times before it play through until they enter it).
    pub fn wrap(&self, t: f64) -> f64 {
        match self.region {
            Some(r) if self.looping && r.length() >= MIN_CLIP_SECS && t >= r.end => {
                r.start + (t - r.start).rem_euclid(r.length())
            }
            _ => t,
        }
    }

    /// Fix values out of range after loading (and clips out of order).
    pub fn sanitize(&mut self) {
        let mut top = 0;
        for tr in &mut self.tracks {
            top = top.max(tr.id);
            for c in &mut tr.clips {
                c.sanitize();
                top = top.max(c.id);
            }
            tr.sort();
        }
        for m in &mut self.marks {
            if !m.time.is_finite() {
                m.time = 0.0;
            }
            m.time = m.time.max(0.0);
            top = top.max(m.id);
        }
        self.marks.sort_by(|a, b| a.time.total_cmp(&b.time));
        if !self.offset.is_finite() {
            self.offset = 0.0;
        }
        if let Some(r) = self.region
            && (!(r.start.is_finite() && r.end.is_finite()) || r.end < r.start)
        {
            self.region = None;
        }
        if top > 0 {
            self.next_id = self.next_id.max(top + 1);
        }
    }
}

/// Snap show time `t` to the nearest beat (`division` = beats per step,
/// e.g. 1 = beats, 4 = bars, 0.5 = eighths) at `bpm`, when it lies within
/// `tolerance` seconds of it; otherwise `t` unchanged. Beat 0 is show time 0.
pub fn snap(t: f64, bpm: f64, division: f64, tolerance: f64) -> f64 {
    if !(bpm > 0.0 && division > 0.0 && bpm.is_finite() && division.is_finite()) {
        return t;
    }
    let step = 60.0 / bpm * division;
    let s = (t / step).round() * step;
    if (s - t).abs() <= tolerance { s.max(0.0) } else { t }
}

/// `t` moved to the nearest of `points` within `tolerance` seconds, else
/// unchanged (cue points, clip edges, marks, the playhead).
pub fn snap_to_points(t: f64, points: &[f64], tolerance: f64) -> f64 {
    points
        .iter()
        .copied()
        .filter(|p| p.is_finite() && (p - t).abs() <= tolerance)
        .min_by(|a, b| (a - t).abs().total_cmp(&(b - t).abs()))
        .unwrap_or(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(start: f64, length: f64) -> TlClip {
        TlClip {
            start,
            length,
            source: TlSource::File("a.mov".into()),
            ..TlClip::default()
        }
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn source_time_and_speed() {
        let c = TlClip {
            in_point: 5.0,
            speed: 2.0,
            ..clip(10.0, 4.0)
        };
        assert!(close(c.source_time(10.0), 5.0));
        assert!(close(c.source_time(12.5), 10.0));
        assert!(c.contains(10.0) && c.contains(13.99) && !c.contains(14.0) && !c.contains(9.99));
    }

    #[test]
    fn fades() {
        let c = TlClip {
            fade_in: 1.0,
            fade_out: 2.0,
            ..clip(0.0, 10.0)
        };
        assert!(close(c.gain(0.0), 0.0));
        assert!(close(c.gain(0.5), 0.5));
        assert!(close(c.gain(5.0), 1.0));
        assert!(close(c.gain(9.0), 0.5));
        assert!(close(c.gain(10.0), 0.0), "outside");
        // Fades longer than the clip share it in proportion.
        let short = TlClip {
            fade_in: 3.0,
            fade_out: 1.0,
            ..clip(0.0, 2.0)
        };
        let (fi, fo) = short.fades();
        assert!(close(fi, 1.5) && close(fo, 0.5));
        assert!(close(short.gain(1.5), 1.0), "the peak where the fades meet");
        let cut = clip(0.0, 2.0);
        assert!(close(cut.gain(0.0), 1.0) && close(cut.gain(1.99), 1.0));
    }

    #[test]
    fn what_a_track_shows() {
        let mut tl = Timeline::default();
        let t = tl.add_track(Some(7));
        tl.add_clip(t, clip(10.0, 5.0)).unwrap();
        tl.add_clip(t, clip(0.0, 6.0)).unwrap();
        tl.add_clip(t, clip(4.0, 4.0)).unwrap();
        let tr = &tl.tracks[t];
        let starts: Vec<f64> = tr.clips.iter().map(|c| c.start).collect();
        assert_eq!(starts, [0.0, 4.0, 10.0], "kept sorted");
        assert!(tr.at(-1.0).is_empty());
        assert_eq!(tr.at(2.0).len(), 1);
        let both = tr.at(5.0);
        assert_eq!(both.iter().map(|a| a.clip).collect::<Vec<_>>(), [0, 1], "overlap");
        assert!(close(both[1].source_time, 1.0));
        assert!(tr.at(9.0).is_empty(), "gap");
        assert_eq!(tr.at(12.0)[0].clip, 2);
        assert!(close(tl.end(), 15.0));
        // Three stacked: only the two latest-starting show.
        let mut tr = Track::default();
        for s in [0.0, 1.0, 2.0] {
            tr.insert(clip(s, 10.0));
        }
        assert_eq!(tr.at(3.0).iter().map(|a| a.clip).collect::<Vec<_>>(), [1, 2]);
    }

    #[test]
    fn move_trim_split() {
        let mut tl = Timeline::default();
        let t = tl.add_track(None);
        let (_, a) = tl.add_clip(t, clip(0.0, 4.0)).unwrap();
        let (_, b) = tl.add_clip(t, clip(5.0, 4.0)).unwrap();
        let tr = &mut tl.tracks[t];
        assert_eq!(tr.move_clip(0, 20.0), Some(1), "moved after b");
        assert_eq!(tr.clips[0].id, b);
        let i = tr.move_clip(1, -3.0).unwrap();
        assert!(close(tr.clips[i].start, 0.0) && tr.clips[i].id == a, "not before 0");

        // Trim the start: the end stays, the in point follows (speed 2).
        let i = tr.index_of(b).unwrap();
        tr.clips[i].speed = 2.0;
        tr.clips[i].in_point = 1.0;
        let i = tr.trim_start(i, 6.0).unwrap();
        let c = &tr.clips[i];
        assert!(close(c.start, 6.0) && close(c.end(), 9.0) && close(c.in_point, 3.0));
        // Back out past the file start: stops where the in point is 0.
        let i = tr.trim_start(i, 0.0).unwrap();
        let c = &tr.clips[i];
        assert!(close(c.in_point, 0.0) && close(c.start, 4.5) && close(c.end(), 9.0));
        // Not past the end.
        let i = tr.trim_start(i, 50.0).unwrap();
        assert!(close(tr.clips[i].length, MIN_CLIP_SECS));
        assert!(tr.trim_end(i, 12.0));
        assert!(close(tr.clips[i].end(), 12.0));
        assert!(tr.trim_end(i, -5.0));
        assert!(close(tr.clips[i].length, MIN_CLIP_SECS));

        // Split keeps the picture continuous.
        let i = tl.tracks[t].index_of(a).unwrap();
        tl.tracks[t].clips[i].fade_in = 0.5;
        tl.tracks[t].clips[i].fade_out = 0.5;
        tl.tracks[t].clips[i].in_point = 2.0;
        assert_eq!(tl.split(t, i, 0.01), None, "too close to the edge");
        let r = tl.split(t, i, 1.0).unwrap();
        let tr = &tl.tracks[t];
        let (l, r) = (&tr.clips[tr.index_of(a).unwrap()], &tr.clips[r]);
        assert!(close(l.end(), 1.0) && close(r.start, 1.0) && close(r.end(), 4.0));
        assert!(close(r.in_point, 3.0));
        assert!(close(l.fade_out, 0.0) && close(r.fade_in, 0.0) && close(r.fade_out, 0.5));
        assert_ne!(r.id, l.id);
        assert_eq!(tl.find_clip(r.id).map(|(tt, _)| tt), Some(t));
    }

    #[test]
    fn loop_region_and_offset() {
        let mut tl = Timeline {
            region: Some(Region { start: 10.0, end: 14.0 }),
            ..Timeline::default()
        };
        assert!(close(tl.wrap(15.0), 15.0), "not looping");
        tl.looping = true;
        assert!(close(tl.wrap(5.0), 5.0), "before the region plays through");
        assert!(close(tl.wrap(12.0), 12.0));
        assert!(close(tl.wrap(14.0), 10.0));
        assert!(close(tl.wrap(19.5), 11.5));
        tl.region = Some(Region { start: 3.0, end: 3.0 });
        assert!(close(tl.wrap(9.0), 9.0), "empty region ignored");
        tl.offset = 3600.0;
        assert!(close(tl.from_external(3605.0), 5.0));
    }

    #[test]
    fn cue_marks() {
        let mut tl = Timeline::default();
        let a = tl.add_mark(4.0, 10);
        let b = tl.add_mark(1.0, 11);
        let c = tl.add_mark(4.0, 12);
        let order: Vec<u64> = tl.marks.iter().map(|m| m.id).collect();
        assert_eq!(order, [b, a, c], "sorted; equal times keep insertion order");
        assert!(!tl.is_empty(), "marks alone are saved");
        let ids = |ms: &[CueMark]| ms.iter().map(|m| m.cue).collect::<Vec<_>>();
        assert_eq!(ids(tl.marks_crossed(0.0, 1.0)), [11], "the end is included");
        assert!(tl.marks_crossed(1.0, 3.0).is_empty(), "the start is not");
        assert_eq!(ids(tl.marks_crossed(0.5, 9.0)), [11, 10, 12]);
        assert!(tl.marks_crossed(9.0, 2.0).is_empty(), "going back fires nothing");
        assert_eq!(tl.mark_in_force(0.5), None);
        assert_eq!(tl.mark_in_force(3.0).map(|m| m.cue), Some(11));
        assert_eq!(
            tl.mark_in_force(4.0).map(|m| m.cue),
            Some(12),
            "the later one at the same time"
        );
        assert!(tl.move_mark(b, 6.0));
        assert_eq!(tl.marks.last().map(|m| m.id), Some(b));
        assert!(!tl.move_mark(999, 1.0));
    }

    #[test]
    fn cue_point_snapping() {
        // A clip at 10 s showing file 2 s onward at double speed.
        let c = TlClip {
            in_point: 2.0,
            speed: 2.0,
            ..clip(10.0, 5.0)
        };
        assert!(close(c.show_time(c.source_time(12.3)), 12.3));
        // File cue points at 1 (before the in point), 4, 8 and 20 (past the end).
        let ts = c.cue_times(&[1.0, 4.0, 8.0, 20.0]);
        assert_eq!(ts.len(), 2);
        assert!(close(ts[0], 11.0) && close(ts[1], 13.0));
        assert!(close(snap_to_points(12.9, &ts, 0.2), 13.0));
        assert!(close(snap_to_points(12.0, &ts, 0.2), 12.0), "too far");
        assert!(close(snap_to_points(12.1, &[11.0, 12.0, 13.0], 5.0), 12.0), "nearest");
    }

    #[test]
    fn snapping() {
        // 120 BPM: a beat every 0.5 s, a bar every 2 s.
        assert!(close(snap(1.04, 120.0, 1.0, 0.1), 1.0));
        assert!(close(snap(1.2, 120.0, 1.0, 0.1), 1.2), "too far");
        assert!(close(snap(2.9, 120.0, 4.0, 1.0), 2.0));
        assert!(close(snap(3.1, 120.0, 4.0, 1.0), 4.0));
        assert!(close(snap(0.26, 120.0, 0.5, 0.05), 0.25));
        assert!(close(snap(1.3, 0.0, 1.0, 1.0), 1.3), "no tempo");
    }

    #[test]
    fn ids_names_and_saving() {
        let mut tl = Timeline::default();
        tl.add_track(Some(3));
        tl.add_track(None);
        assert_eq!(tl.tracks[1].name, "Track 2");
        tl.tracks.remove(0);
        let t = tl.add_track(None);
        assert_eq!(tl.tracks[t].name, "Track 1", "a freed name is reused");
        assert_eq!(tl.tracks[t].id, 3);
        tl.add_clip(
            0,
            TlClip {
                source: TlSource::Grid(42),
                fade_in: 1.0,
                ..clip(2.0, 3.0)
            },
        );
        tl.add_clip(
            1,
            TlClip {
                source: TlSource::Generator("Gradient".into()),
                ..clip(0.0, 1.0)
            },
        );
        tl.region = Some(Region { start: 1.0, end: 2.0 });
        tl.source = TimeSource::Smpte;
        tl.add_mark(2.5, 1);
        let json = serde_json::to_string(&tl).unwrap();
        let back: Timeline = serde_json::from_str(&json).unwrap();
        assert_eq!(back, tl);
        // Missing fields take their defaults.
        let old: Timeline =
            serde_json::from_str(r#"{"tracks":[{"clips":[{"source":{"File":"x.mp4"},"start":1}]}]}"#).unwrap();
        let c = &old.tracks[0].clips[0];
        assert!(close(c.length, 10.0) && close(c.speed, 1.0) && c.name.is_empty());
        assert_eq!(old.source, TimeSource::Internal);
    }

    #[test]
    fn sanitize_fixes_loaded_values() {
        let mut tl: Timeline = serde_json::from_str(
            r#"{"tracks":[{"id":4,"clips":[
                {"id":9,"start":5,"length":-1,"speed":0},
                {"id":2,"start":-3,"in_point":-1,"fade_in":-2}
            ]}],"marks":[{"id":12,"time":3},{"id":11,"time":-1}],
            "region":{"start":5,"end":1},"next_id":1}"#,
        )
        .unwrap();
        tl.sanitize();
        let cs = &tl.tracks[0].clips;
        assert_eq!(cs.iter().map(|c| c.id).collect::<Vec<_>>(), [2, 9], "re-sorted");
        assert!(close(cs[0].start, 0.0) && close(cs[0].in_point, 0.0) && close(cs[0].fade_in, 0.0));
        assert!(close(cs[1].length, MIN_CLIP_SECS) && close(cs[1].speed, MIN_SPEED));
        assert_eq!(tl.region, None);
        assert_eq!(tl.marks.iter().map(|m| m.id).collect::<Vec<_>>(), [11, 12]);
        assert!(close(tl.marks[0].time, 0.0));
        assert_eq!(tl.next_id, 13, "ids stay unique");
    }
}

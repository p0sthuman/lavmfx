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
use crate::model::{Clip, Composition};
use crate::showcues::{CueValue, Curve};

/// Shortest clip (seconds): trims and splits stop here.
pub const MIN_CLIP_SECS: f64 = 0.04;
/// Slowest / fastest clip speed (negative speeds aren't supported).
pub const MIN_SPEED: f64 = 0.01;
pub const MAX_SPEED: f64 = 100.0;
/// At most this many clips of one track are visible at a time: one, or two
/// while they overlap (a crossfade).
pub const MAX_ACTIVE: usize = 2;
/// The deck index of staged clips in a playback slot: [`Composition::clip`]
/// finds them in [`Timeline::staged`]. No real deck gets this index.
pub const STAGE_DECK: usize = usize::MAX;
/// An external time (SMPTE / beats) that moves further than this from where
/// the playhead was expected counts as a jump.
pub const JUMP_SECS: f64 = 0.5;

/// External time going back or landing off by up to this much is jitter,
/// not a jump.
const EXTERNAL_JITTER_SECS: f64 = 0.05;

/// The id of the staged clip for timeline clip `id`. Grid clip ids are
/// positive, so these never meet them.
pub fn staged_id(id: u64) -> Id {
    -(id.min(i64::MAX as u64) as i64)
}

/// What a timeline clip plays.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum TlSource {
    /// A media file (path as the grid stores them).
    File(String),
    /// A clip of the grid or of a Media Bin by its id: played with its own effects and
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

/// Two keys closer than this (seconds) are the same key.
pub const SAME_KEY_SECS: f64 = 0.001;

/// A keyframe of an animation lane.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Key {
    /// Show time (seconds).
    pub time: f64,
    /// Range parameters: their 0..1 position (as parameter cues store it).
    pub value: CueValue,
    /// How the value travels from the key before to this one.
    #[serde(default)]
    pub curve: Curve,
}

/// Parameter animation: keyframes for one control address
/// (`/composition/layers/1/video/opacity`). Range parameters glide between
/// keys along the curve of the key they travel to; switches, choices and
/// text change when a key is reached.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Lane {
    pub id: u64,
    pub address: String,
    pub mute: bool,
    /// Sorted by time.
    pub keys: Vec<Key>,
}

impl Lane {
    /// Add a key (or replace the value and curve of the one at that time);
    /// its index.
    pub fn add_key(&mut self, time: f64, value: CueValue, curve: Curve) -> usize {
        let time = if time.is_finite() { time.max(0.0) } else { 0.0 };
        if let Some(i) = self.keys.iter().position(|k| (k.time - time).abs() < SAME_KEY_SECS) {
            self.keys[i].value = value;
            self.keys[i].curve = curve;
            return i;
        }
        let i = self.keys.partition_point(|k| k.time < time);
        self.keys.insert(i, Key { time, value, curve });
        i
    }

    /// Move key `i` to `time`; its new index.
    pub fn move_key(&mut self, i: usize, time: f64) -> Option<usize> {
        if i >= self.keys.len() {
            return None;
        }
        let mut k = self.keys.remove(i);
        k.time = if time.is_finite() { time.max(0.0) } else { k.time };
        let j = self.keys.partition_point(|x| x.time < k.time);
        self.keys.insert(j, k);
        Some(j)
    }

    /// The value at show time `t`: the first key's before it, the last
    /// key's after it; between two range values a glide along the later
    /// key's curve, otherwise the earlier key's value.
    pub fn value_at(&self, t: f64) -> Option<CueValue> {
        let first = self.keys.first()?;
        if t <= first.time {
            return Some(first.value.clone());
        }
        let n = self.keys.partition_point(|k| k.time <= t);
        let a = &self.keys[n - 1];
        let Some(b) = self.keys.get(n) else {
            return Some(a.value.clone());
        };
        Some(match (&a.value, &b.value) {
            (CueValue::Float(x), CueValue::Float(y)) => {
                let span = b.time - a.time;
                let p = if span > 0.0 { (t - a.time) / span } else { 1.0 };
                CueValue::Float(x + (y - x) * b.curve.eval(p))
            }
            _ => a.value.clone(),
        })
    }
}

/// A timeline clip on screen (see [`Timeline::plan`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shown {
    /// The timeline clip's id.
    pub clip: u64,
    pub source_time: f64,
    pub gain: f64,
}

/// What one layer shows while the timeline plays.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LayerPlan {
    /// Layer index.
    pub layer: usize,
    /// The clip on top (the one that started last).
    pub shown: Option<Shown>,
    /// While two clips overlap: the earlier one, under `shown`.
    pub under: Option<Shown>,
    /// The next clip to start within [`PREOPEN_SECS`] (when nothing else
    /// starts sooner), to open ahead; `source_time` = its in point.
    pub next: Option<Shown>,
}

/// How far ahead a clip's file is opened, so its first frame is there when
/// it starts.
pub const PREOPEN_SECS: f64 = 0.75;

/// An overlap drawn as the top clip over the one under it, each at its fade
/// gain: (share of the top clip in the mix 0..1, opacity of the mix 0..1).
/// The top clip covers `top` of the picture and the under clip what's left
/// of `under`, so with no fades the top clip covers the other one, and a
/// fade-in on the top clip as long as the overlap is a clean dissolve.
pub fn overlap_mix(under: f64, top: f64) -> (f64, f64) {
    let (u, t) = (under.clamp(0.0, 1.0), top.clamp(0.0, 1.0));
    let total = t + u * (1.0 - t);
    if total <= 1e-9 {
        return (1.0, 0.0);
    }
    (t / total, total)
}

/// The timeline's transport: playing or not, and the playhead.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Transport {
    pub playing: bool,
    /// Show time of the playhead.
    pub time: f64,
    /// A seek happened since the last tick.
    jumped: bool,
    /// The external time (SMPTE / beat seconds, before the loop wraps it)
    /// at the last tick that had one: how far it moved tells steady play
    /// from a relocate.
    last_external: Option<f64>,
}

/// How the playhead moved in one tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Step {
    pub from: f64,
    pub to: f64,
    /// It jumped (seek, loop wrap, timecode relocate) instead of playing
    /// through: cue marks between `from` and `to` don't fire; the mark in
    /// force at `to` applies instead.
    pub jumped: bool,
}

impl Transport {
    pub fn play(&mut self) {
        if !self.playing {
            self.playing = true;
            self.jumped = true;
        }
    }

    pub fn stop(&mut self) {
        self.playing = false;
    }

    pub fn seek(&mut self, t: f64) {
        self.time = if t.is_finite() { t.max(0.0) } else { 0.0 };
        self.jumped = true;
    }

    /// Put the playhead at `t` regardless of the time source and loop
    /// (offline rendering steps the show this way). `None` when not playing.
    pub fn step_to(&mut self, t: f64) -> Option<Step> {
        if !self.playing {
            return None;
        }
        let from = self.time;
        self.time = t.max(0.0);
        let jumped = std::mem::take(&mut self.jumped) || self.time < from;
        Some(Step {
            from,
            to: self.time,
            jumped,
        })
    }

    /// Advance by `dt` show seconds (Internal source) or follow `external`
    /// (SMPTE / beat seconds; `None` = no timecode: hold). Wraps into the
    /// loop region. `None` when not playing.
    pub fn tick(&mut self, tl: &Timeline, dt: f64, external: Option<f64>) -> Option<Step> {
        if !self.playing {
            return None;
        }
        let from = self.time;
        let mut jumped = std::mem::take(&mut self.jumped);
        let to = match tl.source {
            TimeSource::Internal => {
                let raw = from + dt.max(0.0);
                let w = tl.wrap(raw);
                jumped |= w != raw;
                w
            }
            TimeSource::Smpte | TimeSource::Beats => match external {
                Some(e) => {
                    let raw = tl.from_external(e).max(0.0);
                    let w = tl.wrap(raw);
                    // Steady play: the external time moved a frame's worth
                    // and the playhead moved with it. The external time
                    // keeps counting past the loop region, so compare the
                    // wrapped playhead with the step, not with `raw`:
                    // otherwise every tick after the first pass is a jump.
                    let moved = self.last_external.map_or(dt, |l| e - l);
                    self.last_external = Some(e);
                    jumped |= !(-EXTERNAL_JITTER_SECS..=JUMP_SECS).contains(&moved)
                        || (w - (from + moved)).abs() > EXTERNAL_JITTER_SECS;
                    w
                }
                None => from,
            },
        };
        self.time = to;
        Some(Step { from, to, jumped })
    }
}

/// The marks a step fires: on a jump the mark in force at its end (recalled
/// without a fade, `true`), else every mark passed (with their fades).
pub fn marks_for(tl: &Timeline, step: Step) -> Vec<(CueMark, bool)> {
    if step.jumped {
        tl.mark_in_force(step.to)
            .map(|m| (m.clone(), true))
            .into_iter()
            .collect()
    } else {
        tl.marks_crossed(step.from, step.to)
            .iter()
            .map(|m| (m.clone(), false))
            .collect()
    }
}

/// Make (or find) the staged clip for timeline clip `id`; its index in
/// [`Timeline::staged`]. A grid source is copied from the grid (any deck);
/// a generator gets its source loaded; a file clip starts empty and gets its
/// file info once the file is open ([`Clip::load_video`]). `None` when the
/// clip or its grid clip is gone or the generator is unknown.
pub fn stage(comp: &mut Composition, id: u64) -> Option<usize> {
    let sid = staged_id(id);
    if let Some(i) = comp.timeline.staged_index(sid) {
        return Some(i);
    }
    let tc = comp.timeline.clip(id)?.clone();
    let mut clip = match &tc.source {
        TlSource::Grid(gid) => {
            let mut c = find_grid_clip(comp, *gid)?.clone();
            c.selected = None;
            c.connected = None;
            c
        }
        TlSource::Generator(name) => {
            let mut c = Clip::empty(&mut comp.ids);
            if !c.load_source(&mut comp.ids, name) {
                return None;
            }
            c
        }
        TlSource::File(_) => Clip::empty(&mut comp.ids),
    };
    clip.id = sid;
    if !tc.name.is_empty() {
        clip.name.value = tc.name.clone();
    }
    comp.timeline.staged.push(clip);
    Some(comp.timeline.staged.len() - 1)
}

/// Whether staged clip id `sid` belongs to the timeline (negative), not to
/// a Media Bin (positive: the bin clip's own id, see [`crate::bin::stage`]).
pub fn is_timeline_staged(sid: Id) -> bool {
    sid < 0
}

/// Stage the clip a staged id stands for again (after an undo or a
/// [`unstage_except`] dropped it): a timeline clip or a bin clip.
pub fn restage(comp: &mut Composition, sid: Id) -> Option<usize> {
    if is_timeline_staged(sid) {
        stage(comp, sid.unsigned_abs())
    } else {
        crate::bin::stage(comp, sid)
    }
}

/// Pass control writes aimed at grid clips (animation lanes on
/// `/composition/layers/L/clips/C/…`) on to the staged copies of those clips,
/// which are what plays while the timeline shows them; how many parameters
/// changed.
pub fn mirror_to_staged(
    comp: &mut Composition,
    sel: &crate::control::Selection,
    entries: &[(String, crate::control::Value)],
) -> usize {
    if comp.timeline.staged.is_empty() {
        return 0;
    }
    // Grid clip id → writes (path inside the clip, value).
    type Writes = Vec<(Vec<String>, crate::control::Value)>;
    let mut by_grid: Vec<(Id, Writes)> = Vec::new();
    for (address, v) in entries {
        let Some((l, c, rest)) = crate::control::split_clip_address(address, sel) else {
            continue;
        };
        let Some(gid) = comp.layers.get(l).and_then(|x| x.clips.get(c)).map(|x| x.id) else {
            continue;
        };
        match by_grid.iter_mut().find(|(g, _)| *g == gid) {
            Some((_, w)) => w.push((rest, v.clone())),
            None => by_grid.push((gid, vec![(rest, v.clone())])),
        }
    }
    let mut n = 0;
    for i in 0..comp.timeline.staged.len() {
        if !is_timeline_staged(comp.timeline.staged[i].id) {
            continue;
        }
        let tl_id = comp.timeline.staged[i].id.unsigned_abs();
        let Some(TlSource::Grid(gid)) = comp.timeline.clip(tl_id).map(|c| c.source.clone()) else {
            continue;
        };
        if let Some((_, writes)) = by_grid.iter().find(|(g, _)| *g == gid) {
            n += crate::control::write_clip_params(&mut comp.timeline.staged[i], writes);
        }
    }
    n
}

/// Drop staged clips not in `keep` (staged ids).
pub fn unstage_except(comp: &mut Composition, keep: &[Id]) {
    comp.timeline.staged.retain(|c| keep.contains(&c.id));
}

/// A grid clip (in any deck) or a Media Bin clip by id: what
/// [`TlSource::Grid`] names.
pub fn find_grid_clip(comp: &Composition, id: Id) -> Option<&Clip> {
    let active = comp.layers.iter().flat_map(|l| l.clips.iter());
    let stashed = comp
        .decks
        .iter()
        .filter_map(|d| d.stash.as_ref())
        .flat_map(|s| s.clips.iter().flatten());
    let bins = comp.bins.iter().flat_map(|b| &b.pages).flat_map(|p| &p.clips);
    active.chain(stashed).chain(bins).find(|c| c.id == id)
}

/// Where the parameters of a timeline clip live, for picking what to animate:
/// a grid clip of the active deck has its own (`/composition/layers/2/clips/3/`);
/// a file or generator clip, or a grid clip of another deck, only its track's
/// layer (`/composition/layers/1/`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParamScope {
    /// Address prefix of the grid clip's parameters.
    Clip(String),
    /// Address prefix of the track's layer.
    Layer(String),
    /// Nothing to narrow to (no such clip, or a track without a layer).
    None,
}

/// [`ParamScope`] of timeline clip `id`.
pub fn param_scope(comp: &Composition, id: u64) -> ParamScope {
    let Some((ti, ci)) = comp.timeline.find_clip(id) else {
        return ParamScope::None;
    };
    let track = &comp.timeline.tracks[ti];
    if let TlSource::Grid(gid) = &track.clips[ci].source {
        let slot = comp
            .layers
            .iter()
            .enumerate()
            .find_map(|(li, l)| l.clips.iter().position(|c| c.id == *gid).map(|c| (li, c)));
        if let Some((li, c)) = slot {
            return ParamScope::Clip(format!("/composition/layers/{}/clips/{}/", li + 1, c + 1));
        }
    }
    match track.layer.and_then(|lid| comp.layers.iter().position(|l| l.id == lid)) {
        Some(li) => ParamScope::Layer(format!("/composition/layers/{}/", li + 1)),
        None => ParamScope::None,
    }
}

/// Whether parameter `address` belongs to `scope`. A layer scope leaves out
/// the layer's grid clips (they have scopes of their own).
pub fn in_scope(address: &str, scope: &ParamScope) -> bool {
    match scope {
        ParamScope::Clip(p) => address.starts_with(p.as_str()),
        ParamScope::Layer(p) => address
            .strip_prefix(p.as_str())
            .is_some_and(|rest| !rest.starts_with("clips/")),
        ParamScope::None => true,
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
    /// Parameter animation lanes (below the tracks).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub lanes: Vec<Lane>,
    /// Id source for tracks, clips and marks.
    pub next_id: u64,
    /// Runtime clips the playing timeline shows (not saved): one per
    /// timeline clip on screen, id [`staged_id`]. Playback reaches them
    /// through [`STAGE_DECK`].
    #[serde(skip)]
    pub staged: Vec<Clip>,
}

impl Timeline {
    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty() && self.marks.is_empty() && self.lanes.is_empty()
    }

    /// Add an animation lane for `address`; its index.
    pub fn add_lane(&mut self, address: &str) -> usize {
        let id = self.alloc();
        self.lanes.push(Lane {
            id,
            address: address.to_owned(),
            ..Lane::default()
        });
        self.lanes.len() - 1
    }

    /// What the animation lanes set at show time `t` (lanes not muted and
    /// with keys), as control writes.
    pub fn lane_values(&self, t: f64) -> Vec<(String, crate::control::Value)> {
        self.lanes
            .iter()
            .filter(|l| !l.mute && !l.address.is_empty())
            .filter_map(|l| Some((l.address.clone(), l.value_at(t)?.to_value())))
            .collect()
    }

    /// Timeline clip by id.
    pub fn clip(&self, id: u64) -> Option<&TlClip> {
        let (t, c) = self.find_clip(id)?;
        Some(&self.tracks[t].clips[c])
    }

    /// Index in [`staged`](Self::staged) of a staged clip id.
    pub fn staged_index(&self, id: Id) -> Option<usize> {
        self.staged.iter().position(|c| c.id == id)
    }

    /// What each layer shows at show time `t`: per layer index (from
    /// `layer_index`, which maps a layer id to its index), the timeline clip
    /// on screen, or `None` for a track with nothing there. Muted tracks and
    /// tracks without a (still existing) layer leave their layer alone. When
    /// two tracks play on one layer, the first one with something wins.
    /// While clips on a track overlap, the one that started last shows.
    pub fn plan(&self, t: f64, layer_index: impl Fn(Id) -> Option<usize>) -> Vec<LayerPlan> {
        let mut out: Vec<LayerPlan> = Vec::new();
        for tr in self.tracks.iter().filter(|tr| !tr.mute) {
            let Some(layer) = tr.layer.and_then(&layer_index) else {
                continue;
            };
            let act = tr.at(t);
            let as_shown = |a: &Active| Shown {
                clip: tr.clips[a.clip].id,
                source_time: a.source_time,
                gain: a.gain,
            };
            let mine = LayerPlan {
                layer,
                shown: act.last().map(as_shown),
                under: (act.len() >= 2).then(|| as_shown(&act[act.len() - 2])),
                next: tr
                    .clips
                    .iter()
                    .find(|c| c.start > t && c.start <= t + PREOPEN_SECS)
                    .map(|c| Shown {
                        clip: c.id,
                        source_time: c.in_point,
                        gain: 0.0,
                    }),
            };
            match out.iter_mut().find(|p| p.layer == layer) {
                Some(p) if p.shown.is_none() => {
                    let next = p.next.or(mine.next);
                    *p = LayerPlan { next, ..mine };
                }
                Some(p) => p.next = p.next.or(mine.next),
                None => out.push(mine),
            }
        }
        out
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

    /// Move clip `id` to track `to`, starting at `start`; its new (track,
    /// clip) index.
    pub fn move_to_track(&mut self, id: u64, to: usize, start: f64) -> Option<(usize, usize)> {
        let (t, c) = self.find_clip(id)?;
        if to >= self.tracks.len() {
            return None;
        }
        if t == to {
            return self.tracks[t].move_clip(c, start).map(|c| (t, c));
        }
        let mut clip = self.tracks[t].clips.remove(c);
        clip.start = start;
        Some((to, self.tracks[to].insert(clip)))
    }

    /// Remove clip `id`.
    pub fn remove_clip(&mut self, id: u64) -> Option<TlClip> {
        let (t, c) = self.find_clip(id)?;
        Some(self.tracks[t].clips.remove(c))
    }

    /// Remove mark `id`.
    pub fn remove_mark(&mut self, id: u64) -> bool {
        let n = self.marks.len();
        self.marks.retain(|m| m.id != id);
        self.marks.len() != n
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

    /// What a render of the show covers (show seconds): the loop region
    /// while looping, else from 0 to the last clip end, mark or key.
    pub fn render_range(&self) -> (f64, f64) {
        if let Some(r) = self.region
            && self.looping
            && r.length() >= MIN_CLIP_SECS
        {
            return (r.start, r.end);
        }
        let marks = self.marks.iter().map(|m| m.time);
        let keys = self.lanes.iter().flat_map(|l| l.keys.iter().map(|k| k.time));
        (0.0, marks.chain(keys).fold(self.end(), f64::max))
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
        for l in &mut self.lanes {
            top = top.max(l.id);
            for k in &mut l.keys {
                if !k.time.is_finite() {
                    k.time = 0.0;
                }
                k.time = k.time.max(0.0);
            }
            l.keys.sort_by(|a, b| a.time.total_cmp(&b.time));
        }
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
    fn lane_curves() {
        let mut l = Lane::default();
        assert_eq!(l.value_at(1.0), None, "no keys");
        l.add_key(2.0, CueValue::Float(0.0), Curve::Linear);
        l.add_key(4.0, CueValue::Float(1.0), Curve::Linear);
        let f = |l: &Lane, t: f64| match l.value_at(t) {
            Some(CueValue::Float(v)) => v,
            v => panic!("{v:?}"),
        };
        assert!(close(f(&l, 0.0), 0.0), "before the first key");
        assert!(close(f(&l, 3.0), 0.5));
        assert!(close(f(&l, 9.0), 1.0), "after the last key");
        // The curve of the key travelled to.
        l.add_key(4.0, CueValue::Float(1.0), Curve::EaseIn);
        assert_eq!(l.keys.len(), 2, "same time: replaced");
        assert!(close(f(&l, 3.0), 0.25));
        l.keys[1].curve = Curve::Smooth;
        assert!(close(f(&l, 2.5), 0.15625));
        l.keys[1].curve = Curve::EaseOut;
        assert!(close(f(&l, 3.0), 0.75));
        // Exactly on a key.
        assert!(close(f(&l, 4.0), 1.0) && close(f(&l, 2.0), 0.0));
        // Moving keys keeps them sorted.
        assert_eq!(l.move_key(0, 6.0), Some(1));
        assert!(close(l.keys[0].time, 4.0));
    }

    #[test]
    fn lane_steps_and_values() {
        let mut l = Lane {
            address: "/composition/layers/1/bypassed".into(),
            ..Lane::default()
        };
        l.add_key(1.0, CueValue::Bool(false), Curve::Linear);
        l.add_key(3.0, CueValue::Bool(true), Curve::Linear);
        l.add_key(5.0, CueValue::Int(2), Curve::Linear);
        assert_eq!(l.value_at(2.9), Some(CueValue::Bool(false)), "switches don't glide");
        assert_eq!(l.value_at(3.0), Some(CueValue::Bool(true)));
        assert_eq!(l.value_at(4.0), Some(CueValue::Bool(true)), "mixed kinds: the earlier");
        assert_eq!(l.value_at(5.5), Some(CueValue::Int(2)));
        let mut tl = Timeline::default();
        let i = tl.add_lane("/composition/master");
        tl.lanes[i].add_key(0.0, CueValue::Float(0.2), Curve::Linear);
        let j = tl.add_lane("/composition/layers/1/video/opacity");
        tl.lanes[j].mute = true;
        tl.lanes[j].add_key(0.0, CueValue::Float(0.9), Curve::Linear);
        tl.add_lane("/composition/speed"); // no keys
        assert!(!tl.is_empty(), "lanes alone are saved");
        assert_eq!(
            tl.lane_values(1.0),
            vec![("/composition/master".to_owned(), crate::control::Value::Float(0.2))]
        );
        let back: Timeline = serde_json::from_str(&serde_json::to_string(&tl).unwrap()).unwrap();
        assert_eq!(back.lanes, tl.lanes);
    }

    #[test]
    fn lanes_drive_parameters() {
        // Written through the control layer, like parameter cues.
        let mut comp = Composition::new("T", 1, 1);
        let i = comp.timeline.add_lane("/composition/master");
        comp.timeline.lanes[i].add_key(0.0, CueValue::Float(0.0), Curve::Linear);
        comp.timeline.lanes[i].add_key(2.0, CueValue::Float(1.0), Curve::Linear);
        let writes = comp.timeline.lane_values(0.5);
        let sel = crate::control::Selection::default();
        assert_eq!(crate::control::apply_many(&mut comp, &sel, &writes), 1);
        let min = comp.master.min;
        let max = comp.master.max;
        assert!(
            close(comp.master.value, min + (max - min) * 0.25),
            "{}",
            comp.master.value
        );
    }

    #[test]
    fn clips_between_tracks() {
        let mut tl = Timeline::default();
        let a = tl.add_track(None);
        let b = tl.add_track(None);
        let (_, x) = tl.add_clip(a, clip(0.0, 2.0)).unwrap();
        tl.add_clip(b, clip(1.0, 2.0)).unwrap();
        assert_eq!(tl.move_to_track(x, b, 5.0), Some((b, 1)));
        assert!(tl.tracks[a].clips.is_empty());
        assert!(close(tl.tracks[b].clips[1].start, 5.0));
        assert_eq!(tl.move_to_track(x, b, 0.0), Some((b, 0)), "same track: re-sorted");
        assert_eq!(tl.move_to_track(x, 9, 0.0), None);
        assert_eq!(tl.remove_clip(x).map(|c| c.id), Some(x));
        assert_eq!(tl.find_clip(x), None);
        let m = tl.add_mark(1.0, 3);
        assert!(tl.remove_mark(m) && !tl.remove_mark(m));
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
    fn plan_per_layer() {
        let mut tl = Timeline::default();
        let a = tl.add_track(Some(100));
        let b = tl.add_track(Some(200));
        let c = tl.add_track(Some(100)); // a second track on layer 100
        let m = tl.add_track(Some(300));
        let _ = tl.add_track(None);
        let gone = tl.add_track(Some(999));
        tl.tracks[m].mute = true;
        let (_, a1) = tl.add_clip(a, clip(0.0, 5.0)).unwrap();
        let (_, a2) = tl
            .add_clip(
                a,
                TlClip {
                    fade_in: 2.0,
                    ..clip(4.0, 5.0)
                },
            )
            .unwrap();
        tl.add_clip(b, clip(10.0, 5.0)).unwrap();
        let (_, c1) = tl.add_clip(c, clip(6.0, 10.0)).unwrap();
        tl.add_clip(m, clip(0.0, 50.0)).unwrap();
        tl.add_clip(gone, clip(0.0, 50.0)).unwrap();
        let index = |id: Id| [100, 200, 300].iter().position(|&x| x == id);
        let p = tl.plan(2.0, index);
        assert_eq!(p.len(), 2, "muted and layerless tracks leave layers alone: {p:?}");
        assert_eq!(p[0].layer, 0);
        assert_eq!(p[0].shown.map(|s| s.clip), Some(a1));
        assert_eq!((p[1].layer, p[1].shown), (1, None), "nothing there: cleared");
        let p = tl.plan(5.0, index);
        let s = p[0].shown.unwrap();
        assert_eq!(s.clip, a2, "the later clip of an overlap");
        assert!(close(s.source_time, 1.0) && close(s.gain, 0.5));
        assert_eq!(p[0].under, None, "a1 ended at 5");
        let p = tl.plan(4.5, index);
        assert_eq!(p[0].shown.map(|s| s.clip), Some(a2));
        assert_eq!(p[0].under.map(|u| u.clip), Some(a1), "the earlier one under it");
        assert_eq!(tl.plan(2.0, index)[0].under, None);
        // Opening ahead: a2 starts at 4.
        assert_eq!(tl.plan(3.5, index)[0].next.map(|n| n.clip), Some(a2));
        assert_eq!(tl.plan(3.0, index)[0].next, None, "too early");
        // Layer 2's clip starts at 10: its empty layer still learns about it.
        assert!(tl.plan(9.5, index)[1].next.is_some());
        let p = tl.plan(12.0, index);
        assert_eq!(p[0].shown.map(|s| s.clip), Some(c1), "the second track fills the gap");
        assert!(p[1].shown.is_some());
    }

    #[test]
    fn overlap_mixing() {
        let close2 = |(a, b): (f64, f64), (c, d): (f64, f64)| close(a, c) && close(b, d);
        assert!(close2(overlap_mix(1.0, 1.0), (1.0, 1.0)), "no fades: the top covers");
        assert!(close2(overlap_mix(1.0, 0.25), (0.25, 1.0)), "dissolve: full opacity");
        assert!(
            close2(overlap_mix(0.0, 0.5), (1.0, 0.5)),
            "over nothing: fades from black"
        );
        assert!(close2(overlap_mix(0.5, 0.0), (0.0, 0.5)));
        assert!(close2(overlap_mix(0.0, 0.0), (1.0, 0.0)));
        let (k, o) = overlap_mix(0.5, 0.5);
        assert!(close(o, 0.75) && close(k, 0.5 / 0.75));
    }

    #[test]
    fn transport_internal_and_loop() {
        let mut tl = Timeline::default();
        let mut tr = Transport::default();
        assert_eq!(tr.tick(&tl, 0.1, None), None, "stopped");
        tr.play();
        let s = tr.tick(&tl, 0.5, None).unwrap();
        assert!(s.jumped && close(s.to, 0.5), "pressing play counts as a jump");
        let s = tr.tick(&tl, 0.5, None).unwrap();
        assert!(!s.jumped && close(s.from, 0.5) && close(s.to, 1.0));
        tl.region = Some(Region { start: 0.5, end: 1.2 });
        tl.looping = true;
        let s = tr.tick(&tl, 0.5, None).unwrap();
        assert!(s.jumped && close(s.to, 0.8), "wrapped: {s:?}");
        tr.seek(7.0);
        let s = tr.tick(&tl, 0.0, None).unwrap();
        assert!(s.jumped);
        tr.stop();
        assert!(tr.tick(&tl, 1.0, None).is_none());
    }

    #[test]
    fn render_range_and_step_to() {
        let mut tl = Timeline::default();
        let t = tl.add_track(None);
        tl.add_clip(
            t,
            TlClip {
                start: 1.0,
                length: 4.0,
                ..TlClip::default()
            },
        );
        assert_eq!(tl.render_range(), (0.0, 5.0));
        tl.add_mark(7.0, 1);
        assert_eq!(tl.render_range(), (0.0, 7.0), "a mark past the clips counts");
        tl.region = Some(Region { start: 2.0, end: 4.0 });
        assert_eq!(tl.render_range(), (0.0, 7.0), "region only while looping");
        tl.looping = true;
        assert_eq!(tl.render_range(), (2.0, 4.0));

        let mut tr = Transport::default();
        assert_eq!(tr.step_to(1.0), None, "not playing");
        tr.play();
        let s = tr.step_to(2.0).unwrap();
        assert!(s.jumped, "the first step after play applies the mark in force");
        let s = tr.step_to(2.5).unwrap();
        assert_eq!((s.from, s.to, s.jumped), (2.0, 2.5, false));
        assert!(
            tr.step_to(9.0).is_some_and(|s| !s.jumped),
            "no wrap: looping is ignored"
        );
    }

    #[test]
    fn transport_external() {
        let tl = Timeline {
            source: TimeSource::Smpte,
            offset: 3600.0,
            ..Timeline::default()
        };
        let mut tr = Transport::default();
        tr.play();
        let _ = tr.tick(&tl, 0.0, Some(3610.0));
        let s = tr.tick(&tl, 0.04, Some(3610.04)).unwrap();
        assert!(!s.jumped && close(s.to, 10.04));
        let s = tr.tick(&tl, 0.04, None).unwrap();
        assert!(close(s.to, 10.04), "no timecode: hold");
        let s = tr.tick(&tl, 0.04, Some(3700.0)).unwrap();
        assert!(s.jumped && close(s.to, 100.0), "relocate");
        let s = tr.tick(&tl, 0.04, Some(10.0)).unwrap();
        assert!(close(s.to, 0.0), "before the offset: 0");
    }

    #[test]
    fn transport_external_loop() {
        // Beat seconds keep counting past the region: inside it the
        // playhead plays steadily, and only the wrap itself is a jump.
        let tl = Timeline {
            source: TimeSource::Beats,
            region: Some(Region { start: 2.0, end: 6.0 }),
            looping: true,
            ..Timeline::default()
        };
        let mut tr = Transport::default();
        tr.play();
        let _ = tr.tick(&tl, 0.0, Some(100.0));
        let mut wraps = 0;
        let mut e = 100.0;
        for _ in 0..200 {
            e += 0.04;
            let s = tr.tick(&tl, 0.04, Some(e)).unwrap();
            assert!((2.0..6.0).contains(&s.to));
            if s.jumped {
                wraps += 1;
                assert!(s.to < s.from, "a jump here is the wrap back to the start");
            } else {
                assert!(close(s.to - s.from, 0.04));
            }
        }
        assert_eq!(wraps, 2, "8 s of play over a 4 s loop");
        let s = tr.tick(&tl, 0.04, Some(e + 0.8)).unwrap();
        assert!(s.jumped, "relocate inside the loop");
    }

    #[test]
    fn marks_fire() {
        let mut tl = Timeline::default();
        tl.add_mark(1.0, 7);
        tl.add_mark(2.0, 8);
        let step = |from, to, jumped| Step { from, to, jumped };
        let cues = |v: Vec<(CueMark, bool)>| v.into_iter().map(|(m, cut)| (m.cue, cut)).collect::<Vec<_>>();
        assert_eq!(cues(marks_for(&tl, step(0.5, 2.5, false))), [(7, false), (8, false)]);
        assert_eq!(cues(marks_for(&tl, step(9.0, 1.5, true))), [(7, true)]);
        assert!(marks_for(&tl, step(9.0, 0.5, true)).is_empty());
    }

    #[test]
    fn staging() {
        let mut comp = Composition::new("T", 2, 2);
        let grid_id = comp.layers[1].clips[1].id;
        comp.layers[1].clips[1].name.value = "Grid look".into();
        let t = comp.timeline.add_track(Some(comp.layers[0].id));
        let (_, g) = comp
            .timeline
            .add_clip(
                t,
                TlClip {
                    source: TlSource::Grid(grid_id),
                    ..TlClip::default()
                },
            )
            .unwrap();
        let (_, f) = comp
            .timeline
            .add_clip(
                t,
                TlClip {
                    name: "Intro".into(),
                    ..clip(20.0, 5.0)
                },
            )
            .unwrap();
        let (_, bad) = comp
            .timeline
            .add_clip(
                t,
                TlClip {
                    source: TlSource::Grid(987_654),
                    ..clip(30.0, 5.0)
                },
            )
            .unwrap();
        let i = stage(&mut comp, g).unwrap();
        assert_eq!(stage(&mut comp, g), Some(i), "found again, not copied twice");
        let c = comp.clip(STAGE_DECK, 0, i).unwrap();
        assert_eq!((c.id, c.name.value.as_str()), (staged_id(g), "Grid look"));
        let j = stage(&mut comp, f).unwrap();
        assert_eq!(comp.timeline.staged[j].name.value, "Intro");
        assert!(comp.timeline.staged[j].video.is_none(), "file info comes when it opens");
        assert_eq!(stage(&mut comp, bad), None);
        assert!(staged_id(g) < 0);
        unstage_except(&mut comp, &[staged_id(f)]);
        assert_eq!(comp.timeline.staged.len(), 1);
        let json = serde_json::to_string(&comp.timeline).unwrap();
        assert!(!json.contains("staged"), "not saved");
    }

    /// A Media Bin clip on a track plays a copy, like a grid clip.
    #[test]
    fn staging_a_bin_clip() {
        let mut comp = Composition::new("T", 1, 1);
        let b = comp.add_bin("B");
        let mut look = Clip::empty(&mut comp.ids);
        assert!(look.load_source(&mut comp.ids, "Solid Color"));
        look.name.value = "Bin look".into();
        let id = look.id;
        comp.bin_mut(b).unwrap().insert(0, 0, look);
        let t = comp.timeline.add_track(Some(comp.layers[0].id));
        let c = TlClip {
            source: TlSource::Grid(id),
            ..clip(0.0, 5.0)
        };
        let (_, n) = comp.timeline.add_clip(t, c).unwrap();
        let i = stage(&mut comp, n).unwrap();
        let staged = &comp.timeline.staged[i];
        assert_eq!((staged.id, staged.name.value.as_str()), (staged_id(n), "Bin look"));
        assert!(staged.source().is_some());
        // Only the layer's parameters to animate: a bin clip has no slot address.
        assert_eq!(
            param_scope(&comp, n),
            ParamScope::Layer("/composition/layers/1/".into())
        );
        // Moved to another page it's still found; removed, it's gone.
        comp.bins[0].pages[0].clips.clear();
        comp.timeline.staged.clear();
        assert_eq!(stage(&mut comp, n), None);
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

    #[test]
    fn param_scopes() {
        let mut comp = Composition::new("T", 2, 3);
        let grid_id = comp.layers[1].clips[2].id;
        let t = comp.timeline.add_track(Some(comp.layers[1].id));
        let bare = comp.timeline.add_track(None);
        let grid = TlClip {
            source: TlSource::Grid(grid_id),
            ..TlClip::default()
        };
        let (_, g) = comp.timeline.add_clip(t, grid).unwrap();
        let (_, f) = comp.timeline.add_clip(t, clip(20.0, 5.0)).unwrap();
        let (_, n) = comp.timeline.add_clip(bare, clip(0.0, 5.0)).unwrap();
        let s = param_scope(&comp, g);
        assert_eq!(s, ParamScope::Clip("/composition/layers/2/clips/3/".into()));
        assert!(in_scope("/composition/layers/2/clips/3/video/opacity", &s));
        assert!(!in_scope("/composition/layers/2/clips/31/video/opacity", &s));
        assert!(!in_scope("/composition/layers/2/video/opacity", &s));
        let s = param_scope(&comp, f);
        assert_eq!(s, ParamScope::Layer("/composition/layers/2/".into()));
        assert!(in_scope("/composition/layers/2/video/opacity", &s));
        assert!(!in_scope("/composition/layers/2/clips/1/video/opacity", &s));
        assert!(!in_scope("/composition/layers/1/video/opacity", &s));
        assert_eq!(param_scope(&comp, n), ParamScope::None);
        assert_eq!(param_scope(&comp, 999), ParamScope::None);
        assert!(in_scope("/composition/video/opacity", &ParamScope::None));
    }

    #[test]
    fn lanes_reach_staged_grid_clips() {
        use crate::control::{Selection, Value};
        let mut comp = Composition::new("T", 2, 3);
        let grid_id = comp.layers[1].clips[2].id;
        comp.layers[1].clips[2].load_source(&mut comp.ids, "Solid Color");
        let t = comp.timeline.add_track(Some(comp.layers[1].id));
        let grid = TlClip {
            source: TlSource::Grid(grid_id),
            ..TlClip::default()
        };
        let (_, g) = comp.timeline.add_clip(t, grid).unwrap();
        let i = stage(&mut comp, g).unwrap();
        let opacity = |c: &Clip| c.video.as_ref().map(|v| v.track.opacity.value);
        assert_eq!(opacity(&comp.timeline.staged[i]), Some(1.0));
        let sel = Selection::default();
        let writes = vec![
            (
                "/composition/layers/2/clips/3/video/opacity".to_owned(),
                Value::Float(0.25),
            ),
            ("/composition/layers/1/video/opacity".to_owned(), Value::Float(0.5)),
        ];
        crate::control::apply_many(&mut comp, &sel, &writes);
        assert_eq!(mirror_to_staged(&mut comp, &sel, &writes), 1);
        assert_eq!(
            opacity(&comp.timeline.staged[i]),
            Some(0.25),
            "the playing copy follows"
        );
        assert_eq!(opacity(&comp.layers[1].clips[2]), Some(0.25), "and the grid clip");
        // Another clip's address leaves the copy alone.
        let other = vec![(
            "/composition/layers/2/clips/1/video/opacity".to_owned(),
            Value::Float(0.9),
        )];
        assert_eq!(mirror_to_staged(&mut comp, &sel, &other), 0);
    }
}

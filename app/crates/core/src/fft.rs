//! Audio spectrum as the drive sees it: `BANDS` log-spaced bands from
//! `F_MIN` to `F_MAX`, each 0..1 (−60 dB … 0 dB). The analyser lives in
//! `lavmfx-audio`; this is the shared shape plus band math for FFT drives.

use serde::{Deserialize, Serialize};

pub const BANDS: usize = 32;
pub const F_MIN: f64 = 20.0;
pub const F_MAX: f64 = 20_000.0;
/// Level floor in dB (maps to 0).
pub const DB_FLOOR: f64 = -60.0;

pub type Spectrum = [f32; BANDS];

/// Most input channels that get their own spectrum.
pub const MAX_CHANNELS: usize = 8;

/// Spectrum per input channel (missing channels are silent).
pub type ChannelSpectra = [Spectrum; MAX_CHANNELS];

/// The global FFT threshold (Preferences › Audio, the toolbar / External FFT
/// Thresh knob): every band below `t` (0..1 of the meter) is silence, the
/// rest stretched back to 0..1. Applied to all FFT sources before each
/// drive's own threshold.
pub fn gate_spectrum(s: &Spectrum, t: f64) -> Spectrum {
    let t = t.clamp(0.0, 0.99) as f32;
    if t <= 0.0 {
        return *s;
    }
    s.map(|v| ((v - t) / (1.0 - t)).max(0.0))
}
pub const SILENT: Spectrum = [0.0; BANDS];

/// Frequency at position `x` (0..1) on the log axis.
pub fn freq_at(x: f64) -> f64 {
    F_MIN * (F_MAX / F_MIN).powf(x.clamp(0.0, 1.0))
}

/// Position (0..1) of frequency `f` on the log axis.
pub fn pos_of(f: f64) -> f64 {
    ((f.max(1e-9) / F_MIN).ln() / (F_MAX / F_MIN).ln()).clamp(0.0, 1.0)
}

/// Lower and upper frequency of band `i`.
pub fn band_edges(i: usize) -> (f64, f64) {
    let n = BANDS as f64;
    (freq_at(i as f64 / n), freq_at((i + 1) as f64 / n))
}

/// Linear amplitude (1 = full scale) → 0..1.
pub fn level_of_amplitude(a: f64) -> f32 {
    if a <= 0.0 {
        return 0.0;
    }
    ((20.0 * a.log10() - DB_FLOOR) / -DB_FLOOR).clamp(0.0, 1.0) as f32
}

/// A track on the spectrum: Low, Mid, High, or one the user added.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrackId {
    Low,
    Mid,
    High,
    /// [`CustomTrack::id`].
    Custom(i64),
}

impl TrackId {
    /// The ones every composition has.
    pub const BUILT_IN: [TrackId; 3] = [TrackId::Low, TrackId::Mid, TrackId::High];

    /// The band an older version reads for this track (it had fixed ones).
    fn old_range(self) -> Option<(f64, f64)> {
        match self {
            TrackId::Low => Some((0.0, 0.36)),
            TrackId::Mid => Some((0.36, 0.76)),
            TrackId::High => Some((0.76, 1.0)),
            TrackId::Custom(_) => None,
        }
    }
}

/// One track: a hump over the log frequency axis. Full strength over the
/// middle half of its width, fading to nothing at its ends.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Track {
    /// Middle, 0..1 on the axis.
    pub centre: f64,
    /// Whole width on the axis (it may reach past the axis' ends).
    pub width: f64,
    /// Multiplier on what it hears (0..[`GAIN_MAX`]), before the gain of
    /// each parameter that follows it.
    #[serde(default = "default_gain")]
    pub gain: f64,
    /// Evens out its level, on the scale of [`smooth_time`]; the Smooth of
    /// each parameter that follows it comes on top.
    #[serde(default)]
    pub smooth: f64,
    /// Slows its way down only, on the scale of [`fall_time`]; after Smooth,
    /// and before the Fall of each parameter that follows it.
    #[serde(default)]
    pub fall: f64,
}

/// A track the user added.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CustomTrack {
    /// Unique in the composition, also among removed ones.
    pub id: i64,
    /// Also the name of its signal.
    pub name: String,
    #[serde(flatten)]
    pub track: Track,
}

impl Track {
    pub const WIDTH_MIN: f64 = 0.06;
    pub const WIDTH_MAX: f64 = 1.2;

    /// Strength 0..1 at position `x`.
    pub fn weight(&self, x: f64) -> f64 {
        let d = (x - self.centre).abs() / (self.width / 2.0).max(1e-6);
        match d {
            d if d <= 0.5 => 1.0,
            d if d >= 1.0 => 0.0,
            d => 0.5 * (1.0 + ((d - 0.5) * 2.0 * std::f64::consts::PI).cos()),
        }
    }

    /// Its ends on the axis.
    pub fn range(&self) -> (f64, f64) {
        let at = |x: f64| x.clamp(0.0, 1.0);
        (at(self.centre - self.width / 2.0), at(self.centre + self.width / 2.0))
    }

    /// Moved by `dx` along the axis and widened by `dw`.
    pub fn moved(self, dx: f64, dw: f64) -> Self {
        Self {
            centre: (self.centre + dx).clamp(0.0, 1.0),
            width: (self.width + dw).clamp(Self::WIDTH_MIN, Self::WIDTH_MAX),
            ..self
        }
    }
}

/// The tracks every FFT drive can follow (External FFT panel), saved with
/// the composition ([`crate::Composition::fft_tracks`]): moving one retunes
/// everything that follows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tracks {
    pub low: Track,
    pub mid: Track,
    pub high: Track,
    /// The user's own, in the order they were added.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub custom: Vec<CustomTrack>,
}

impl Default for Tracks {
    fn default() -> Self {
        let t = |centre, width| Track {
            centre,
            width,
            gain: 1.0,
            smooth: 0.0,
            fall: 0.0,
        };
        Self {
            low: t(0.12, 0.48),
            mid: t(0.56, 0.48),
            high: t(0.9, 0.48),
            custom: Vec::new(),
        }
    }
}

impl Tracks {
    /// Most tracks a user can add.
    pub const MAX_CUSTOM: usize = 13;
    /// Width of a new one.
    pub const NEW_WIDTH: f64 = 0.16;

    /// Every track with its name: Low, Mid, High, then the user's own.
    pub fn list(&self) -> Vec<(TrackId, &str, &Track)> {
        let mut v = vec![
            (TrackId::Low, "Low", &self.low),
            (TrackId::Mid, "Mid", &self.mid),
            (TrackId::High, "High", &self.high),
        ];
        v.extend(
            self.custom
                .iter()
                .map(|c| (TrackId::Custom(c.id), c.name.as_str(), &c.track)),
        );
        v
    }

    /// `None`: a track that was removed.
    pub fn get(&self, p: TrackId) -> Option<&Track> {
        match p {
            TrackId::Low => Some(&self.low),
            TrackId::Mid => Some(&self.mid),
            TrackId::High => Some(&self.high),
            TrackId::Custom(id) => self.custom.iter().find(|c| c.id == id).map(|c| &c.track),
        }
    }

    pub fn get_mut(&mut self, p: TrackId) -> Option<&mut Track> {
        match p {
            TrackId::Low => Some(&mut self.low),
            TrackId::Mid => Some(&mut self.mid),
            TrackId::High => Some(&mut self.high),
            TrackId::Custom(id) => self.custom.iter_mut().find(|c| c.id == id).map(|c| &mut c.track),
        }
    }

    /// What track `p` hears in `s`, as a drive with plain settings reads it
    /// (before the track's Smooth and Fall).
    pub fn level(&self, p: TrackId, s: &Spectrum) -> f64 {
        let mut b = FftBand::default();
        b.set_track(p);
        b.level(s, self)
    }

    /// The middle of the widest stretch between two tracks' middles (or an
    /// end of the axis): where a new one goes.
    fn free_spot(&self) -> f64 {
        let mut at: Vec<f64> = self.list().iter().map(|(_, _, t)| t.centre).collect();
        at.extend([0.0, 1.0]);
        at.sort_by(f64::total_cmp);
        at.windows(2)
            .max_by(|a, b| (a[1] - a[0]).total_cmp(&(b[1] - b[0])))
            .map_or(0.5, |w| (w[0] + w[1]) / 2.0)
    }
}

impl crate::Composition {
    /// Add a track of the user's own ("Band 1", …); `None` when there are
    /// [`Tracks::MAX_CUSTOM`].
    pub fn add_fft_track(&mut self) -> Option<TrackId> {
        let name = self.signals.free_name("Band");
        let tracks = self.fft_tracks.get_or_insert_default();
        if tracks.custom.len() >= Tracks::MAX_CUSTOM {
            return None;
        }
        let id = self.ids.alloc();
        let track = Track {
            centre: tracks.free_spot(),
            width: Tracks::NEW_WIDTH,
            gain: 1.0,
            smooth: 0.0,
            fall: 0.0,
        };
        tracks.custom.push(CustomTrack { id, name, track });
        // On the bus at once, so its name is taken.
        self.signals.set_fft(tracks, &TrackLevels::default());
        Some(TrackId::Custom(id))
    }

    /// Remove track `id` of the user's own. The parameters in `followers`
    /// that follow it keep listening there with a band of their own;
    /// buttons linked to it are unlinked.
    pub fn remove_fft_track(&mut self, id: TrackId, followers: &[(TrackId, crate::Id)]) {
        let Some(t) = self.fft_tracks.as_ref().and_then(|t| t.get(id)).copied() else {
            return;
        };
        let TrackId::Custom(n) = id else { return };
        let (lo, hi) = t.range();
        let mine: Vec<crate::Id> = followers.iter().filter(|f| f.0 == id).map(|f| f.1).collect();
        if !mine.is_empty() {
            let mut all = crate::control::param_addresses(self);
            let sel = crate::control::Selection::default();
            for address in mine.iter().filter_map(|p| all.remove(p)) {
                crate::control::with_range(self, &sel, &address, |p| {
                    if let Some(d) = p.drive.as_mut().filter(|d| d.fft.track == Some(id)) {
                        d.fft.set_band(lo, hi);
                        d.fft.gain = (d.fft.gain * t.gain).min(GAIN_MAX);
                        // One after the other their times add up; the scale is quadratic.
                        d.fft.smooth = d.fft.smooth.hypot(t.smooth).min(SMOOTH_UI_MAX);
                        // Of two falls the slower one shows.
                        d.fft.fall = d.fft.fall.max(t.fall);
                    }
                    ((), true)
                });
            }
        }
        let signal = crate::signal::fft_id(id);
        self.signal_links.retain(|l| l.signal != signal);
        if let Some(t) = &mut self.fft_tracks {
            t.custom.retain(|c| c.id != n);
            self.signals.set_fft(t, &TrackLevels::default());
        }
    }
}

/// The parameters that follow each track, noted while they're driven.
#[derive(Debug, Default)]
pub struct Followers(std::cell::RefCell<Vec<(TrackId, crate::Id)>>);

impl Followers {
    pub fn note(&self, t: TrackId, param: crate::Id) {
        self.0.borrow_mut().push((t, param));
    }

    pub fn into_list(self) -> Vec<(TrackId, crate::Id)> {
        self.0.into_inner()
    }
}

/// Longest smoothing time constant (Smooth = 1).
pub const SMOOTH_MAX_S: f64 = 2.0;

/// Where the Smooth controls end: 0.5 s.
pub const SMOOTH_UI_MAX: f64 = 0.5;

/// Time constant of a Smooth setting 0..1 (quadratic, 0 = off).
pub fn smooth_time(smooth: f64) -> f64 {
    SMOOTH_MAX_S * smooth.clamp(0.0, 1.0).powi(2)
}

/// `prev` moved towards `target` over `dt` seconds: up and down alike, unlike
/// Fall ([`FftBand::follow`]), which rises at once.
pub fn smoothed(prev: f64, target: f64, smooth: f64, dt: f64) -> f64 {
    let t = smooth_time(smooth);
    if t <= 1e-6 {
        return target;
    }
    prev + (target - prev) * (1.0 - (-dt.max(0.0) / t).exp())
}

/// Seconds to fall over the full range at Fall setting `fall` 0..1
/// (quadratic, 0 = at once).
pub fn fall_time(fall: f64) -> f64 {
    FALL_MAX_S * fall.clamp(0.0, 1.0).powi(2)
}

/// `prev` after `dt` seconds of following `target`: up at once, down no
/// faster than the full range in `secs`.
pub fn fallen(prev: f64, target: f64, secs: f64, dt: f64) -> f64 {
    if target >= prev || secs <= 1e-6 {
        return target;
    }
    (prev - dt.max(0.0) / secs).max(target)
}

/// The tracks' levels over time, each through its own Smooth, then Fall:
/// what their signals give out.
#[derive(Debug, Default)]
pub struct TrackLevels(Vec<TrackLevel>);

#[derive(Debug, Clone, Copy)]
struct TrackLevel {
    id: TrackId,
    smoothed: f64,
    out: f64,
}

impl TrackLevels {
    /// `dt` seconds on, with the tracks hearing `s`.
    pub fn step(&mut self, tracks: &Tracks, s: &Spectrum, dt: f64) {
        let next = tracks.list().into_iter().map(|(id, _, t)| {
            let (was, out) = self.at(id).map_or((0.0, 0.0), |l| (l.smoothed, l.out));
            let smoothed = smoothed(was, tracks.level(id, s), t.smooth, dt);
            let out = fallen(out, smoothed, fall_time(t.fall), dt);
            TrackLevel { id, smoothed, out }
        });
        self.0 = next.collect();
    }

    fn at(&self, id: TrackId) -> Option<&TrackLevel> {
        self.0.iter().find(|l| l.id == id)
    }

    /// 0 for a track it hasn't seen yet.
    pub fn get(&self, id: TrackId) -> f64 {
        self.at(id).map_or(0.0, |l| l.out)
    }
}

fn default_hi() -> f64 {
    0.36
}
fn default_gain() -> f64 {
    1.0
}
fn default_fall() -> f64 {
    0.3
}

/// Settings of an FFT drive: a track or its own band range on the log axis,
/// gain, smooth, fall.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FftBand {
    /// The track it follows; `None`: its own band, `lo`..`hi` (also every
    /// drive saved before there were tracks).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<TrackId>,
    /// Band start, 0..1 on the log frequency axis.
    #[serde(default)]
    pub lo: f64,
    #[serde(default = "default_hi")]
    pub hi: f64,
    /// Multiplier on the band level (0..4).
    #[serde(default = "default_gain")]
    pub gain: f64,
    /// How slowly the output falls after a peak: 0 = at once, 1 = 12 s over
    /// the full range (quadratic, so the low half of the knob stays snappy).
    #[serde(default = "default_fall")]
    pub fall: f64,
    /// Evens out the level, up and down alike: 0 = off, 1 = a 2 s time
    /// constant (quadratic). Comes before the fall.
    #[serde(default)]
    pub smooth: f64,
    /// Levels below this (0..1 of the meter) count as silence (ambient noise);
    /// what's above is stretched back to 0..1.
    #[serde(default)]
    pub threshold: f64,
    /// External FFT only: which input channel to read, 0 = all mixed,
    /// n = channel n (1-based).
    #[serde(default, skip_serializing_if = "is_all")]
    pub channel: u8,
}

fn is_all(c: &u8) -> bool {
    *c == 0
}

impl Default for FftBand {
    fn default() -> Self {
        Self {
            track: Some(TrackId::Low),
            lo: 0.0,
            hi: default_hi(),
            gain: default_gain(),
            fall: default_fall(),
            smooth: 0.0,
            threshold: 0.0,
            channel: 0,
        }
    }
}

pub const GAIN_MAX: f64 = 4.0;
/// Fall time over the full range at Fall = 1.
pub const FALL_MAX_S: f64 = 12.0;

impl FftBand {
    pub fn set_track(&mut self, p: TrackId) {
        self.track = Some(p);
        if let Some(r) = p.old_range() {
            (self.lo, self.hi) = r;
        }
    }

    /// The track it follows, if that still exists; else it has its own band.
    pub fn followed<'a>(&self, tracks: &'a Tracks) -> Option<&'a Track> {
        tracks.get(self.track?)
    }

    /// Its own band instead of a track.
    pub fn set_band(&mut self, lo: f64, hi: f64) {
        self.track = None;
        (self.lo, self.hi) = (lo.clamp(0.0, 1.0), hi.clamp(0.0, 1.0));
    }

    /// Where it listens on the axis: its track's ends, or its own band.
    pub fn range(&self, tracks: &Tracks) -> (f64, f64) {
        match self.followed(tracks) {
            Some(t) => t.range(),
            None => (self.lo.min(self.hi), self.lo.max(self.hi)),
        }
    }

    /// How much band `i` counts, 0..1.
    pub fn weight(&self, i: usize, tracks: &Tracks) -> f64 {
        let Some(t) = self.followed(tracks) else {
            return f64::from(u8::from(self.bands().contains(&i)));
        };
        // A narrow track between two band middles still hears its own band.
        if i == ((t.centre * BANDS as f64) as usize).min(BANDS - 1) {
            return 1.0;
        }
        t.weight((i as f64 + 0.5) / BANDS as f64)
    }

    /// Bands covered by its own range (at least one).
    pub fn bands(&self) -> std::ops::Range<usize> {
        let (lo, hi) = (self.lo.min(self.hi), self.lo.max(self.hi));
        let a = ((lo * BANDS as f64).floor() as usize).min(BANDS - 1);
        let b = ((hi * BANDS as f64).ceil() as usize).clamp(a + 1, BANDS);
        a..b
    }

    /// A meter value after the threshold: 0 below it, the rest stretched to 0..1.
    pub fn gate(&self, v: f64) -> f64 {
        let t = self.threshold.clamp(0.0, 0.99);
        ((v - t) / (1.0 - t)).max(0.0)
    }

    /// Loudest band it hears, through the threshold, × its track's gain and
    /// its own, 0..1 (before smooth and fall).
    pub fn level(&self, s: &Spectrum, tracks: &Tracks) -> f64 {
        let peak = s
            .iter()
            .enumerate()
            .map(|(i, v)| self.gate(f64::from(*v)) * self.weight(i, tracks))
            .fold(0.0, f64::max);
        let track = self.followed(tracks).map_or(1.0, |t| t.gain);
        (peak * track * self.gain).clamp(0.0, 1.0)
    }

    /// The spectrum this band reads: the mixed input, or its channel.
    pub fn pick<'a>(&self, mixed: &'a Spectrum, channels: &'a ChannelSpectra) -> &'a Spectrum {
        match self.channel as usize {
            0 => mixed,
            n => channels.get(n - 1).unwrap_or(&SILENT),
        }
    }

    /// Seconds to fall over the full range (0 = instant).
    pub fn fall_time(&self) -> f64 {
        fall_time(self.fall)
    }

    /// Follow `target` from `prev`: rise at once, fall at the fall rate.
    pub fn follow(&self, prev: f64, target: f64, dt: f64) -> f64 {
        fallen(prev, target, self.fall_time(), dt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axis_and_presets() {
        assert!((freq_at(0.0) - 20.0).abs() < 1e-9);
        assert!((freq_at(1.0) - 20_000.0).abs() < 1e-6);
        assert!((pos_of(freq_at(0.4)) - 0.4).abs() < 1e-12);
        let mut b = FftBand::default();
        assert_eq!(b.track, Some(TrackId::Low));
        assert!(freq_at(b.hi) > 200.0 && freq_at(b.hi) < 260.0);
        b.set_track(TrackId::High);
        assert_eq!(b.bands().end, BANDS);
        b.lo = 0.5;
        b.hi = 0.5;
        assert_eq!(b.bands().len(), 1, "empty range still reads one band");
    }

    #[test]
    fn tracks_are_shared_humps() {
        let mut tr = Tracks::default();
        let mut b = FftBand::default();
        let mut s = SILENT;
        s[16] = 0.8; // about 620 Hz
        assert_eq!(b.level(&s, &tr), 0.0, "Low doesn't hear it");
        tr.low = tr.low.moved(0.4, 0.0);
        assert!((b.level(&s, &tr) - 0.8).abs() < 1e-6, "Low moved there");
        // Its own band ignores the tracks.
        b.set_band(0.0, 0.2);
        assert_eq!(b.level(&s, &tr), 0.0);
        // Full in the middle half, fading, nothing past the ends.
        let t = Track {
            centre: 0.5,
            width: 0.4,
            gain: 1.0,
            smooth: 0.0,
            fall: 0.0,
        };
        assert_eq!((t.weight(0.59), t.weight(0.71)), (1.0, 0.0));
        assert!((t.weight(0.65) - 0.5).abs() < 1e-9);
        // The narrowest one still hears a band.
        let m = tr.mid.moved(0.0, -9.0);
        assert_eq!(m.width, Track::WIDTH_MIN);
        tr.mid = m;
        b.set_track(TrackId::Mid);
        let mut s = SILENT;
        s[(m.centre * BANDS as f64) as usize] = 0.7;
        assert!((b.level(&s, &tr) - 0.7).abs() < 1e-6);
        // Saved before tracks: keeps its band, exactly.
        let old: FftBand = serde_json::from_str(r#"{"lo":0.0,"hi":0.36,"gain":1.0,"fall":0.3}"#).unwrap();
        assert_eq!((old.track, old.smooth), (None, 0.0));
        assert_eq!((old.weight(11, &tr), old.weight(12, &tr)), (1.0, 0.0));
        let back: FftBand = serde_json::from_str(&serde_json::to_string(&b).unwrap()).unwrap();
        assert_eq!(back, b);
    }

    #[test]
    fn own_tracks_and_gains() {
        let mut c = crate::Composition::new("T", 1, 1);
        let id = c.add_fft_track().unwrap();
        let b2 = c.add_fft_track().unwrap();
        let sig = crate::signal::fft_id(id);
        assert_eq!(crate::signal::fft_track(sig), Some(id));
        assert_eq!(c.signals.id_by_name("band_1"), Some(sig));
        let tr = c.fft_tracks.as_mut().unwrap();
        assert_ne!(tr.get(id).unwrap().centre, tr.get(b2).unwrap().centre, "each in a gap");
        (tr.get_mut(id).unwrap().centre, tr.get_mut(id).unwrap().gain) = (0.52, 2.0);
        let mut s = SILENT;
        s[16] = 0.3;
        assert!((tr.level(id, &s) - 0.6).abs() < 1e-6, "its gain");
        tr.mid.gain = 0.5;
        tr.get_mut(b2).unwrap().smooth = 0.25;
        assert!((tr.level(TrackId::Mid, &s) - 0.15).abs() < 1e-6, "each its own");
        // Saved; files with only the three tracks and no gains load too.
        let back: Tracks = serde_json::from_value(serde_json::to_value(&*tr).unwrap()).unwrap();
        assert_eq!(&back, tr);
        let old: Tracks = serde_json::from_str(r#"{"low":{"centre":0.1,"width":0.2}}"#).unwrap();
        assert_eq!((old.low.gain, old.low.smooth, old.low.fall), (1.0, 0.0, 0.0));
        assert_eq!(old.custom.len(), 0);

        // Removed: a follower keeps the band and the gain, a link goes.
        c.layers[0].master.follow_signal(sig);
        let pid = c.layers[0].master.id;
        crate::signal::links::link(
            &mut c.signal_links,
            sig,
            "/composition/columns/1/connect",
            crate::signal::links::LinkMode::Press,
        );
        let n = Followers::default();
        c.drive(&crate::drive::DriveFrame {
            external: s,
            fft_followers: Some(&n),
            ..Default::default()
        });
        assert!((c.layers[0].master.normalized() - 0.6).abs() < 1e-6);
        let n = n.into_list();
        assert_eq!(n, [(id, pid)]);
        c.layers[0].master.drive.as_mut().unwrap().fft.smooth = 0.3;
        c.fft_tracks.as_mut().unwrap().get_mut(id).unwrap().smooth = 0.4;
        c.fft_tracks.as_mut().unwrap().get_mut(id).unwrap().fall = 0.6;
        c.remove_fft_track(id, &n);
        let f = c.layers[0].master.drive.as_ref().unwrap().fft;
        assert_eq!((f.track, f.gain), (None, 2.0));
        assert!((f.smooth - 0.5).abs() < 1e-9, "both smooths");
        assert_eq!(f.fall, 0.6, "the slower fall");
        assert!((f.lo - 0.44).abs() < 1e-9 && (f.hi - 0.6).abs() < 1e-9);
        assert!(c.signal_links.is_empty());
        assert_eq!(c.signals.id_by_name("band_1"), None);
        c.remove_fft_track(TrackId::Low, &[]);
        assert!(c.fft_tracks.as_ref().unwrap().get(TrackId::Low).is_some(), "Low stays");
        let mut left = 1;
        while c.add_fft_track().is_some() {
            left += 1;
        }
        assert_eq!(left, Tracks::MAX_CUSTOM);
    }

    #[test]
    fn smooth_works_both_ways() {
        // Off: at once. On: the same way up and down.
        assert_eq!(smoothed(0.0, 1.0, 0.0, 0.01), 1.0);
        let up = smoothed(0.0, 1.0, 0.5, 0.1);
        let down = smoothed(1.0, 0.0, 0.5, 0.1);
        assert!(up > 0.1 && up < 0.3, "{up}");
        assert!((up + down - 1.0).abs() < 1e-9);
        // The frame rate doesn't change it.
        let two = smoothed(smoothed(0.0, 1.0, 0.5, 0.05), 1.0, 0.5, 0.05);
        assert!((two - up).abs() < 1e-9);
        // Every track its own.
        let mut tr = Tracks::default();
        tr.low.smooth = 0.5;
        let loud = [1.0; BANDS];
        let mut l = TrackLevels::default();
        l.step(&tr, &loud, 0.1);
        assert!((l.get(TrackId::Low) - up).abs() < 1e-6);
        assert_eq!((l.get(TrackId::Mid), l.get(TrackId::Custom(5))), (1.0, 0.0));
        l.step(&tr, &SILENT, 0.0);
        assert!((l.get(TrackId::Low) - up).abs() < 1e-6, "no time passed");
        assert_eq!(l.get(TrackId::Mid), 0.0);
        // Fall: up at once, down in its time (0.5 = 3 s), after Smooth.
        tr.mid.fall = 0.5;
        l.step(&tr, &loud, 0.1);
        assert_eq!(l.get(TrackId::Mid), 1.0);
        l.step(&tr, &SILENT, 0.3);
        assert!((l.get(TrackId::Mid) - 0.9).abs() < 1e-9);
        l.step(&tr, &SILENT, 3.0);
        assert_eq!(l.get(TrackId::Mid), 0.0);
    }

    #[test]
    fn channel_picks_its_spectrum() {
        let tr = Tracks::default();
        let mut mixed = SILENT;
        mixed[0] = 0.3;
        let mut ch = [SILENT; MAX_CHANNELS];
        ch[1][0] = 0.8;
        let mut b = FftBand::default();
        assert_eq!(b.level(b.pick(&mixed, &ch), &tr), mixed[0] as f64, "All reads the mix");
        b.channel = 2;
        assert_eq!(b.level(b.pick(&mixed, &ch), &tr), ch[1][0] as f64, "channel 2");
        b.channel = 1;
        assert_eq!(b.level(b.pick(&mixed, &ch), &tr), 0.0, "silent channel");
        b.channel = 200;
        assert_eq!(b.pick(&mixed, &ch), &SILENT, "out of range is silent");
        let json = serde_json::to_string(&FftBand::default()).unwrap();
        assert!(!json.contains("channel"), "All isn't written: {json}");
        let back: FftBand = serde_json::from_str(r#"{"channel":3}"#).unwrap();
        assert_eq!(back.channel, 3);
    }

    #[test]
    fn level_gain_and_fall() {
        let tr = Tracks::default();
        let mut s = SILENT;
        s[2] = 0.5;
        s[30] = 0.9;
        let mut b = FftBand::default();
        assert_eq!(b.level(&s, &tr), 0.5, "low band peak");
        b.gain = 4.0;
        assert_eq!(b.level(&s, &tr), 1.0, "clamped");
        b.fall = 0.0;
        assert_eq!(b.follow(1.0, 0.0, 0.01), 0.0, "instant fall");
        b.fall = 0.5; // 3 s over the full range
        assert!((b.follow(1.0, 0.0, 0.3) - 0.9).abs() < 1e-9);
        b.fall = 1.0;
        assert!((b.fall_time() - FALL_MAX_S).abs() < 1e-9);
        // Threshold: noise below it reads 0, a full peak still reaches 1.
        b.gain = 1.0;
        b.threshold = 0.5;
        assert_eq!(b.level(&s, &tr), 0.0, "0.5 at threshold 0.5");
        let g = gate_spectrum(&s, 0.5);
        assert_eq!((g[0], g[BANDS - 1]), (0.0, 0.0));
        assert_eq!(gate_spectrum(&s, 0.0), s);
        s[2] = 0.75;
        assert!((b.level(&s, &tr) - 0.5).abs() < 1e-6);
        s[2] = 1.0;
        assert_eq!(b.level(&s, &tr), 1.0);
        assert_eq!(b.follow(0.2, 0.7, 0.3), 0.7, "rises at once");
        assert_eq!(level_of_amplitude(1.0), 1.0);
        assert!((level_of_amplitude(0.001) - 0.0).abs() < 1e-6, "−60 dB");
    }
}

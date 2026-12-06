//! Beat detection on the FFT input: onsets from the spectral flux with an
//! adaptive threshold, and a tempo estimate from the autocorrelation of the
//! onset envelope. Fed one spectrum per analyser hop (`analyzer::HOP`
//! samples); no allocation after `new`, so it can run in the audio callback.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use lavmfx_core::fft::{BANDS, Spectrum};

/// Tempo search range.
pub const MIN_BPM: f64 = 70.0;
pub const MAX_BPM: f64 = 200.0;
/// Onset envelope kept for the tempo estimate.
const HISTORY_SECS: f64 = 8.0;
/// Least envelope before a tempo is reported.
const WARMUP_SECS: f64 = 4.0;
/// Past window the adaptive threshold looks at.
const THRESH_SECS: f64 = 0.5;
/// Threshold = mean + this × standard deviation of that window …
const THRESH_K: f32 = 2.0;
/// … and at least this × the mean (steady noise keeps flickering around its mean) …
const THRESH_RATIO: f32 = 2.5;
/// … and never below this flux (mean level rise per band), so noise doesn't trigger.
const THRESH_MIN: f32 = 0.02;
/// Least time between two onsets.
const MIN_GAP_SECS: f64 = 0.1;
/// How often the tempo is estimated again.
const TEMPO_EVERY_SECS: f64 = 0.5;
/// Periods summed per tempo candidate (a comb), which sharpens the estimate.
const COMB: usize = 4;
/// A faster tempo whose score is at least this share of the best one wins
/// (a straight 174 BPM beat scores as well at 87 BPM).
const OCTAVE_PREF: f32 = 0.8;
/// Tempo candidates step.
const BPM_STEP: f64 = 0.25;
/// Least autocorrelation share (of the envelope's energy) for a tempo.
const MIN_CONFIDENCE: f32 = 0.3;

pub struct BeatDetector {
    /// Spectra per second.
    fps: f64,
    prev: Option<Spectrum>,
    /// Onset strength (spectral flux) ring.
    env: Vec<f32>,
    at: usize,
    filled: usize,
    /// Flux of the last two frames (peak picking looks one frame back).
    last: [f32; 2],
    since_onset: usize,
    min_gap: usize,
    thresh_len: usize,
    /// Scratch: the envelope oldest first, mean removed; its autocorrelation.
    lin: Vec<f32>,
    ac: Vec<f32>,
    tempo_left: usize,
    tempo_every: usize,
    tempo: Option<f64>,
    confidence: f32,
    onsets: u64,
    onset: bool,
}

impl BeatDetector {
    /// `fps`: spectra per second (sample rate / hop).
    pub fn new(fps: f64) -> Self {
        let fps = fps.max(1.0);
        let len = (HISTORY_SECS * fps).ceil() as usize;
        let max_lag = (COMB as f64 * fps * 60.0 / MIN_BPM).ceil() as usize + 2;
        Self {
            fps,
            prev: None,
            env: vec![0.0; len],
            at: 0,
            filled: 0,
            last: [0.0; 2],
            since_onset: usize::MAX / 2,
            min_gap: (MIN_GAP_SECS * fps).round() as usize,
            thresh_len: ((THRESH_SECS * fps).round() as usize).max(2),
            lin: vec![0.0; len],
            ac: vec![0.0; max_lag.min(len)],
            tempo_left: 0,
            tempo_every: ((TEMPO_EVERY_SECS * fps).round() as usize).max(1),
            tempo: None,
            confidence: 0.0,
            onsets: 0,
            onset: false,
        }
    }

    /// Feed the next spectrum. Returns true when the previous frame was an
    /// onset (the peak needs one frame after it to be seen).
    pub fn push(&mut self, s: &Spectrum) -> bool {
        let flux = match &self.prev {
            Some(p) => s.iter().zip(p).map(|(a, b)| (a - b).max(0.0)).sum::<f32>() / BANDS as f32,
            None => 0.0,
        };
        self.prev = Some(*s);
        let thr = self.threshold();
        let [before, peak] = self.last;
        self.since_onset = self.since_onset.saturating_add(1);
        let onset = peak > before && peak >= flux && peak > thr && self.since_onset > self.min_gap;
        if onset {
            self.since_onset = 1;
            self.onsets += 1;
            self.onset = true;
        }
        self.last = [peak, flux];
        let n = self.env.len();
        self.env[self.at] = flux;
        self.at = (self.at + 1) % n;
        self.filled = (self.filled + 1).min(n);
        if self.tempo_left == 0 {
            self.tempo_left = self.tempo_every;
            self.estimate_tempo();
        }
        self.tempo_left -= 1;
        onset
    }

    /// Adaptive threshold for the frame one back (the peak candidate), from
    /// the `thresh_len` frames before it.
    fn threshold(&self) -> f32 {
        let n = self.env.len();
        // `at` is the next write; the candidate (last[1]) isn't in `env` yet.
        let count = self.thresh_len.min(self.filled.saturating_sub(1));
        if count < 2 {
            return f32::MAX;
        }
        let get = |k: usize| self.env[(self.at + n - 2 - k) % n];
        let mean = (0..count).map(get).sum::<f32>() / count as f32;
        let var = (0..count).map(|k| (get(k) - mean).powi(2)).sum::<f32>() / count as f32;
        (mean + THRESH_K * var.sqrt()).max(mean * THRESH_RATIO).max(THRESH_MIN)
    }

    fn estimate_tempo(&mut self) {
        let n = self.env.len();
        let have = self.filled;
        if (have as f64) < WARMUP_SECS * self.fps {
            return;
        }
        let start = (self.at + n - have) % n;
        let mean = (0..have).map(|i| self.env[(start + i) % n]).sum::<f32>() / have as f32;
        for i in 0..have {
            self.lin[i] = self.env[(start + i) % n] - mean;
        }
        let lin = &self.lin[..have];
        let lags = self.ac.len().min(have);
        for l in 0..lags {
            let s: f32 = lin[l..].iter().zip(lin).map(|(a, b)| a * b).sum();
            self.ac[l] = s / (have - l) as f32;
        }
        let energy = self.ac[0];
        if energy <= 1e-9 {
            self.tempo = None;
            self.confidence = 0.0;
            return;
        }
        let ac = &self.ac[..lags];
        let at = |lag: f64| -> f32 {
            let i = lag.floor() as usize;
            if i + 1 >= ac.len() {
                return 0.0;
            }
            let t = (lag - i as f64) as f32;
            ac[i] * (1.0 - t) + ac[i + 1] * t
        };
        let score = |bpm: f64| -> f32 {
            let lag = self.fps * 60.0 / bpm;
            (1..=COMB).map(|k| at(lag * k as f64)).sum::<f32>() / COMB as f32
        };
        let steps = ((MAX_BPM - MIN_BPM) / BPM_STEP).round() as usize;
        let bpm_of = |i: usize| MIN_BPM + i as f64 * BPM_STEP;
        let best = (0..=steps).map(|i| score(bpm_of(i))).fold(f32::MIN, f32::max);
        if best <= 0.0 {
            self.tempo = None;
            self.confidence = 0.0;
            return;
        }
        // Fastest local maximum close to the best.
        let pick = (1..steps).rev().find(|&i| {
            let s = score(bpm_of(i));
            s >= OCTAVE_PREF * best && s >= score(bpm_of(i - 1)) && s >= score(bpm_of(i + 1))
        });
        let Some(i) = pick else {
            return;
        };
        // Parabola through the three scores around it.
        let (a, b, c) = (score(bpm_of(i - 1)), score(bpm_of(i)), score(bpm_of(i + 1)));
        let den = a - 2.0 * b + c;
        let off = if den.abs() > 1e-12 {
            (0.5 * (a - c) / den).clamp(-0.5, 0.5)
        } else {
            0.0
        };
        self.confidence = b / energy;
        self.tempo = (self.confidence >= MIN_CONFIDENCE).then(|| bpm_of(i) + off as f64 * BPM_STEP);
    }

    /// Estimated tempo (BPM), once the envelope is long and regular enough.
    pub fn tempo(&self) -> Option<f64> {
        self.tempo
    }

    /// How regular the onsets are at that tempo, 0..1.
    pub fn confidence(&self) -> f32 {
        self.confidence
    }

    /// Onsets seen since `new` (a counter the UI can watch for changes).
    pub fn onsets(&self) -> u64 {
        self.onsets
    }

    /// True once after each onset.
    pub fn take_onset(&mut self) -> bool {
        std::mem::take(&mut self.onset)
    }

    /// Seconds per spectrum frame.
    pub fn frame_secs(&self) -> f64 {
        1.0 / self.fps
    }
}

/// The detector's state shared from the audio thread: onset counter, tempo
/// and confidence (lock-free).
#[derive(Debug, Default)]
pub struct SharedBeat {
    onsets: AtomicU64,
    /// f64 bits of the tempo; 0 = none yet.
    tempo: AtomicU64,
    confidence: AtomicU32,
}

impl SharedBeat {
    pub fn store(&self, d: &BeatDetector) {
        self.tempo.store(d.tempo().map_or(0, f64::to_bits), Ordering::Relaxed);
        self.confidence.store(d.confidence().to_bits(), Ordering::Relaxed);
        self.onsets.store(d.onsets(), Ordering::Release);
    }
    /// Onsets so far: a change since the last look means a beat.
    pub fn onsets(&self) -> u64 {
        self.onsets.load(Ordering::Acquire)
    }
    pub fn tempo(&self) -> Option<f64> {
        match self.tempo.load(Ordering::Relaxed) {
            0 => None,
            b => Some(f64::from_bits(b)),
        }
    }
    pub fn confidence(&self) -> f32 {
        f32::from_bits(self.confidence.load(Ordering::Relaxed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analyzer::{Analyzer, HOP};

    const SR: u32 = 44_100;

    /// Clicks (a 2 kHz burst with a fast decay over a little noise) at `bpm`.
    fn click_track(bpm: f64, secs: f64) -> (Vec<f32>, Vec<f64>) {
        let n = (secs * SR as f64) as usize;
        let mut out = vec![0.0f32; n];
        let mut seed = 0x1234_5678u32;
        for s in &mut out {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            *s = (seed as f32 / u32::MAX as f32 - 0.5) * 0.002;
        }
        let period = 60.0 / bpm;
        let mut clicks = Vec::new();
        let mut t = 0.1;
        while t < secs - 0.05 {
            clicks.push(t);
            let at = (t * SR as f64) as usize;
            for i in 0..(0.03 * SR as f64) as usize {
                if let Some(s) = out.get_mut(at + i) {
                    let x = i as f32 / SR as f32;
                    *s += 0.8 * (std::f32::consts::TAU * 2000.0 * x).sin() * (-x / 0.006).exp();
                }
            }
            t += period;
        }
        (out, clicks)
    }

    /// Run a track through the analyser and the detector; onset times (s).
    fn run(samples: &[f32]) -> (BeatDetector, Vec<f64>) {
        let mut a = Analyzer::new(SR);
        let mut d = BeatDetector::new(SR as f64 / HOP as f64);
        let mut onsets = Vec::new();
        for (k, chunk) in samples.chunks(HOP).enumerate() {
            a.push(chunk);
            if a.take_fresh() && d.push(a.spectrum()) {
                // The peak was the frame before this one.
                onsets.push(((k + 1) * HOP) as f64 / SR as f64 - d.frame_secs());
            }
        }
        (d, onsets)
    }

    #[test]
    fn click_tracks_give_their_tempo_and_onsets() {
        for bpm in [90.0, 128.0, 174.0] {
            let (track, clicks) = click_track(bpm, 12.0);
            let (d, onsets) = run(&track);
            let tempo = d.tempo().unwrap_or_else(|| panic!("{bpm}: no tempo"));
            assert!((tempo - bpm).abs() < 1.0, "{bpm} BPM read as {tempo:.2}");
            assert!(d.confidence() > 0.2, "{bpm}: confidence {}", d.confidence());
            // Every click is found once, a little after it starts (the window
            // has to fill), and nothing in between.
            assert_eq!(onsets.len(), clicks.len(), "{bpm}: onsets {onsets:?}");
            for (o, c) in onsets.iter().zip(&clicks) {
                assert!(*o >= c - 0.02 && *o <= c + 0.08, "{bpm}: onset {o:.3} for click {c:.3}");
            }
            assert_eq!(d.onsets(), clicks.len() as u64);
        }
    }

    #[test]
    fn noise_and_silence_have_no_beat() {
        let (mut track, _) = click_track(120.0, 8.0);
        let mut seed = 99u32;
        for s in &mut track {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            *s = (seed as f32 / u32::MAX as f32 - 0.5) * 0.3;
        }
        let (d, onsets) = run(&track);
        assert_eq!(d.tempo(), None, "no tempo in noise (confidence {})", d.confidence());
        assert!(onsets.len() < 4, "steady noise is not a beat: {} onsets", onsets.len());
        let (d, onsets) = run(&vec![0.0; SR as usize * 6]);
        assert!(onsets.is_empty());
        assert_eq!(d.tempo(), None);
    }

    #[test]
    fn analyser_runs_the_detector_on_every_hop() {
        let (track, clicks) = click_track(128.0, 10.0);
        let mut a = Analyzer::new(SR);
        a.enable_beat();
        let shared = SharedBeat::default();
        // Big blocks (several hops each), as an audio callback may deliver them.
        for chunk in track.chunks(4096) {
            a.push(chunk);
            if let Some(b) = a.beat() {
                shared.store(b);
            }
        }
        assert_eq!(shared.onsets(), clicks.len() as u64);
        let t = shared.tempo().expect("tempo");
        assert!((t - 128.0).abs() < 1.0, "{t}");
    }
}

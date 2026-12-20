//! Autopilot: a layer plays its clips on its own. When the playing
//! clip has run its **Loops** (clip setting, default 1 pass), the layer moves
//! to the next / previous / a random filled clip on the next bar. A clip's
//! **Action** can override the layer's direction (or jump to the first / last
//! clip, or stay).
//!
//! A pass is the clip's length: a video's file (BPM Sync clips last their
//! beats), a still image's [`STILL_BEATS`] beats. So Loops 1 holds a still
//! for 4 beats, Loops 2 for 8.

use crate::defaults::choice;
use crate::id::IdGen;
use crate::model::{AutoPilot, Clip, Layer};
use crate::param::{BoolParam, ChoiceParam, RangeParam};
use serde::{Deserialize, Serialize};

/// Layer autopilot options, in REST order.
pub const LAYER_MODES: &[&str] = &["Play Previous Clip", "Off", "Play Next Clip", "Play Random Clip"];
/// Clip autopilot actions ("Layer Determined" = follow the layer).
pub const CLIP_ACTIONS: &[&str] = &[
    "Layer Determined",
    "Play Next Clip",
    "Play Previous Clip",
    "Play Random Clip",
    "Play First Clip",
    "Play Last Clip",
    "Off",
];

/// Beats a still image lasts per pass (one bar).
pub const STILL_BEATS: f64 = 4.0;

/// Clip seconds (as counted by the playhead) after which autopilot moves on:
/// `loops` passes of `dur`. A still on a non-BPM-Sync transport (older saves,
/// imports) has a one-frame `dur`; it gets `loops` × [`STILL_BEATS`] at `bpm`
/// instead. `None` = no length (never moves on by itself).
pub fn due_secs(loops: f64, dur: f64, still_on_timeline: bool, bpm: f64) -> Option<f64> {
    if still_on_timeline {
        return Some(loops * STILL_BEATS * 60.0 / bpm.max(1.0));
    }
    (dur > 0.0).then_some(loops * dur)
}

/// [`due_secs`] for a Loop Crossfade clip: laps after the first are
/// `overlap` shorter (their start already played in the overlap).
pub fn due_with_overlap(due: f64, loops: f64, overlap: f64) -> f64 {
    (due - (loops - 1.0).max(0.0) * overlap.max(0.0)).max(0.0)
}

/// Where autopilot goes after a clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Next,
    Previous,
    Random,
    First,
    Last,
}

/// A clip's autopilot settings (not in the REST schema; `.avc`:
/// `AutoPilotLoopCount` "Loops", `AutoPilot` action).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipAutoPilot {
    pub action: ChoiceParam,
    /// Passes through the clip before autopilot moves on.
    pub loops: RangeParam,
}

impl ClipAutoPilot {
    pub fn new(ids: &mut IdGen) -> Self {
        Self {
            action: choice(ids, CLIP_ACTIONS, "Layer Determined"),
            loops: RangeParam::new(ids.alloc(), 0.1, 64.0, 1.0),
        }
    }
}

impl AutoPilot {
    pub fn new(ids: &mut IdGen) -> Self {
        Self {
            target: choice(ids, LAYER_MODES, "Off"),
            onbeat: None,
        }
    }
}

fn step_of(name: &str) -> Option<Step> {
    Some(match name {
        "Play Next Clip" => Step::Next,
        "Play Previous Clip" => Step::Previous,
        "Play Random Clip" => Step::Random,
        "Play First Clip" => Step::First,
        "Play Last Clip" => Step::Last,
        _ => return None,
    })
}

impl Layer {
    /// The autopilot param, created (Off) if missing.
    pub fn autopilot_mut(&mut self, ids: &mut IdGen) -> &mut AutoPilot {
        self.autopilot.get_or_insert_with(|| AutoPilot::new(ids))
    }

    /// The layer's autopilot direction; `None` = off.
    pub fn autopilot_step(&self) -> Option<Step> {
        step_of(&self.autopilot.as_ref()?.target.value)
    }

    /// Autopilot changes on the next detected beat instead of the next bar.
    pub fn autopilot_on_beat(&self) -> bool {
        self.autopilot
            .as_ref()
            .and_then(|a| a.onbeat.as_ref())
            .is_some_and(|b| b.value)
    }

    pub fn set_autopilot_on_beat(&mut self, ids: &mut IdGen, on: bool) {
        let a = self.autopilot_mut(ids);
        match &mut a.onbeat {
            Some(b) => b.value = on,
            None => a.onbeat = Some(BoolParam::new(ids.alloc(), on)),
        }
    }

    /// Set the layer's autopilot (`None` = off).
    pub fn set_autopilot(&mut self, ids: &mut IdGen, step: Option<Step>) {
        let v = match step {
            None => "Off",
            Some(Step::Next) => "Play Next Clip",
            Some(Step::Previous) => "Play Previous Clip",
            Some(_) => "Play Random Clip",
        };
        self.autopilot_mut(ids).target.select_value(v);
    }
}

impl Clip {
    /// The clip's autopilot settings, created if missing.
    pub fn autopilot_mut(&mut self, ids: &mut IdGen) -> &mut ClipAutoPilot {
        self.autopilot.get_or_insert_with(|| ClipAutoPilot::new(ids))
    }

    /// Passes before autopilot moves on (1 when unset).
    pub fn autopilot_loops(&self) -> f64 {
        self.autopilot.as_ref().map_or(1.0, |a| a.loops.value.max(0.01))
    }
}

/// What autopilot does after `clip` on `layer`: `None` = nothing (layer
/// autopilot off, or the clip's action is Off).
pub fn after(layer: &Layer, clip: &Clip) -> Option<Step> {
    after_from(layer.autopilot_step(), clip)
}

/// What autopilot does after `clip` when its layer (or Media Bin) says
/// `base`: the clip's Action when it has its own, else `base`. `None` =
/// nothing (`base` off, or the clip's action is Off).
pub fn after_from(base: Option<Step>, clip: &Clip) -> Option<Step> {
    let base = base?;
    match clip.autopilot.as_ref().map(|a| a.action.value.as_str()) {
        None | Some("Layer Determined") => Some(base),
        Some(a) => step_of(a),
    }
}

/// The column to play after `cur` among `filled` columns (sorted);
/// `rnd` = any random number (Random never repeats the current clip when
/// there is another one).
pub fn pick(filled: &[usize], cur: usize, step: Step, rnd: u64) -> Option<usize> {
    if filled.is_empty() {
        return None;
    }
    let pos = filled.iter().position(|&c| c == cur);
    Some(match step {
        Step::First => filled[0],
        Step::Last => *filled.last()?,
        Step::Next => match pos {
            Some(i) => filled[(i + 1) % filled.len()],
            None => *filled.iter().find(|&&c| c > cur).unwrap_or(&filled[0]),
        },
        Step::Previous => match pos {
            Some(i) => filled[(i + filled.len() - 1) % filled.len()],
            None => *filled.iter().rev().find(|&&c| c < cur).unwrap_or(filled.last()?),
        },
        Step::Random => {
            let others: Vec<usize> = filled.iter().copied().filter(|&c| c != cur).collect();
            if others.is_empty() {
                filled[0]
            } else {
                others[(rnd % others.len() as u64) as usize]
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn on_beat_is_off_until_set_and_saved() {
        let mut c = crate::model::Composition::new("t", 1, 1);
        let l = &mut c.layers[0];
        assert!(!l.autopilot_on_beat());
        let json = serde_json::to_string(&l.autopilot).unwrap();
        assert!(!json.contains("onbeat"), "absent while never set: {json}");
        l.set_autopilot_on_beat(&mut c.ids, true);
        assert!(c.layers[0].autopilot_on_beat());
        let back: crate::model::Composition = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert!(back.layers[0].autopilot_on_beat());
        c.layers[0].set_autopilot_on_beat(&mut c.ids, false);
        assert!(!c.layers[0].autopilot_on_beat());
    }

    #[test]
    fn crossfade_laps_are_shorter() {
        // 4 s clip, 1 s overlap: 3 loops = 4 + 3 + 3 s.
        assert_eq!(due_with_overlap(12.0, 3.0, 1.0), 10.0);
        // One loop (or less) is the whole file; no overlap changes nothing.
        assert_eq!(due_with_overlap(4.0, 1.0, 1.0), 4.0);
        assert_eq!(due_with_overlap(2.0, 0.5, 1.0), 2.0);
        assert_eq!(due_with_overlap(12.0, 3.0, 0.0), 12.0);
    }

    #[test]
    fn due_after_loops() {
        // Video: loops × its length.
        assert_eq!(due_secs(2.0, 3.0, false, 120.0), Some(6.0));
        assert_eq!(due_secs(1.0, 0.0, false, 120.0), None);
        // Still on Timeline: loops × 4 beats (120 BPM: 2 s a bar).
        assert_eq!(due_secs(1.0, 0.04, true, 120.0), Some(2.0));
        assert_eq!(due_secs(2.0, 0.04, true, 120.0), Some(4.0));
    }

    #[test]
    fn still_transport_lasts_a_bar() {
        let mut c = Composition::new("T", 1, 1);
        let ids = &mut c.ids;
        let mut clip = Clip::empty(ids);
        clip.load_video(
            ids,
            "still",
            crate::VideoFileInfo {
                path: "still.png".into(),
                exists: true,
                duration: "00:00.04".into(),
                duration_ms: 40.0,
                framerate: crate::FrameRate { num: 25, denom: 1 },
                width: 320,
                height: 240,
            },
        );
        clip.set_still_transport(ids, 120.0);
        let Some(crate::Transport::BpmSync(t)) = &clip.transport else {
            panic!("not BPM Sync");
        };
        assert_eq!(t.controls.duration.value, STILL_BEATS);
        // The 0.04 s file plays at the speed that stretches it over 4 beats (2 s at 120).
        let s = crate::transport::TransportSettings::for_clip(&clip, 120.0);
        assert!((0.04 / s.speed - 2.0).abs() < 1e-9, "{}", s.speed);
    }
    use crate::model::Composition;

    #[test]
    fn picks_wrap_and_skip_empty() {
        let f = [1, 4, 7];
        assert_eq!(pick(&f, 4, Step::Next, 0), Some(7));
        assert_eq!(pick(&f, 7, Step::Next, 0), Some(1));
        assert_eq!(pick(&f, 1, Step::Previous, 0), Some(7));
        assert_eq!(pick(&f, 5, Step::Next, 0), Some(7)); // current slot emptied
        assert_eq!(pick(&f, 5, Step::Previous, 0), Some(4));
        assert_eq!(
            (pick(&f, 4, Step::First, 0), pick(&f, 4, Step::Last, 0)),
            (Some(1), Some(7))
        );
        for r in 0..10 {
            assert_ne!(pick(&f, 4, Step::Random, r), Some(4));
        }
        assert_eq!(pick(&[3], 3, Step::Random, 5), Some(3));
        assert_eq!(pick(&[], 3, Step::Next, 0), None);
    }

    #[test]
    fn clip_action_overrides_layer() {
        let mut c = Composition::new("T", 1, 2);
        let ids = &mut c.ids;
        let l = &mut c.layers[0];
        assert_eq!(after(l, &l.clips[0]), None); // layer off
        l.set_autopilot(ids, Some(Step::Next));
        assert_eq!(l.autopilot_step(), Some(Step::Next));
        let mut clip = l.clips[0].clone();
        assert_eq!(after(l, &clip), Some(Step::Next));
        clip.autopilot_mut(ids).action.select_value("Play First Clip");
        assert_eq!(after(l, &clip), Some(Step::First));
        clip.autopilot_mut(ids).action.select_value("Off");
        assert_eq!(after(l, &clip), None);
        assert_eq!(clip.autopilot_loops(), 1.0);
    }
}

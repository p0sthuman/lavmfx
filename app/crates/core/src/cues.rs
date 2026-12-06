//! Cue points: named positions in a clip's file to jump to. Kept sorted by
//! time; times are seconds within the file (what the Clip panel's timeline
//! shows).

use serde::{Deserialize, Serialize};

use crate::model::Clip;

/// Two cues closer than this are the same cue.
pub const SAME_CUE_SECS: f64 = 0.01;
/// "Previous cue" right after a cue goes to the one before it (as in music players).
pub const PREV_GRACE_SECS: f64 = 0.5;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cue {
    /// Seconds within the file.
    pub time: f64,
    #[serde(default)]
    pub name: String,
}

/// Add a cue at `time` (or find the one already there); its index.
pub fn add(cues: &mut Vec<Cue>, time: f64) -> usize {
    let time = time.max(0.0);
    if let Some(i) = cues.iter().position(|c| (c.time - time).abs() < SAME_CUE_SECS) {
        return i;
    }
    let n = (1..).find(|n| !cues.iter().any(|c| c.name == format!("Cue {n}")));
    let name = format!("Cue {}", n.unwrap_or(1));
    let i = cues.partition_point(|c| c.time < time);
    cues.insert(i, Cue { time, name });
    i
}

/// Move cue `i` to `time`; its new index (the list stays sorted).
pub fn set(cues: &mut Vec<Cue>, i: usize, time: f64) -> Option<usize> {
    if i >= cues.len() {
        return None;
    }
    let mut c = cues.remove(i);
    c.time = time.max(0.0);
    let j = cues.partition_point(|x| x.time < c.time);
    cues.insert(j, c);
    Some(j)
}

/// First cue after `t`.
pub fn next(cues: &[Cue], t: f64) -> Option<&Cue> {
    cues.iter().find(|c| c.time > t + SAME_CUE_SECS)
}

/// Last cue before `t`, skipping one just passed ([`PREV_GRACE_SECS`]).
pub fn prev(cues: &[Cue], t: f64) -> Option<&Cue> {
    cues.iter().rev().find(|c| c.time < t - PREV_GRACE_SECS)
}

impl Clip {
    pub fn add_cue(&mut self, time: f64) -> usize {
        add(&mut self.cues, time)
    }

    pub fn set_cue(&mut self, i: usize, time: f64) -> Option<usize> {
        set(&mut self.cues, i, time)
    }

    pub fn remove_cue(&mut self, i: usize) -> Option<Cue> {
        (i < self.cues.len()).then(|| self.cues.remove(i))
    }

    pub fn next_cue(&self, t: f64) -> Option<&Cue> {
        next(&self.cues, t)
    }

    pub fn prev_cue(&self, t: f64) -> Option<&Cue> {
        prev(&self.cues, t)
    }
}

#[cfg(test)]
mod tests {
    use crate::model::Composition;

    #[test]
    fn cues_stay_sorted_and_named() {
        let mut c = Composition::new("t", 1, 1);
        let clip = &mut c.layers[0].clips[0];
        assert_eq!(clip.add_cue(4.0), 0);
        assert_eq!(clip.add_cue(1.0), 0);
        assert_eq!(clip.add_cue(2.5), 1);
        assert_eq!(clip.add_cue(2.505), 1, "same place: the cue already there");
        let names: Vec<_> = clip.cues.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["Cue 2", "Cue 3", "Cue 1"], "named in the order they were set");
        assert_eq!(clip.set_cue(0, 9.0), Some(2));
        let times: Vec<_> = clip.cues.iter().map(|c| c.time).collect();
        assert_eq!(times, [2.5, 4.0, 9.0]);
        assert_eq!(clip.remove_cue(1).map(|c| c.name), Some("Cue 1".into()));
        assert_eq!(clip.add_cue(-3.0), 0, "clamped to the start");
        assert_eq!(clip.cues[0].name, "Cue 1", "a freed name is reused");
        assert_eq!(clip.remove_cue(7), None);
        assert_eq!(clip.set_cue(7, 1.0), None);
    }

    #[test]
    fn next_and_previous() {
        let mut c = Composition::new("t", 1, 1);
        let clip = &mut c.layers[0].clips[0];
        for t in [1.0, 3.0, 5.0] {
            clip.add_cue(t);
        }
        assert_eq!(clip.next_cue(0.0).map(|c| c.time), Some(1.0));
        assert_eq!(clip.next_cue(1.0).map(|c| c.time), Some(3.0), "on a cue: the next one");
        assert_eq!(clip.next_cue(5.0), None);
        assert_eq!(clip.prev_cue(4.0).map(|c| c.time), Some(3.0));
        assert_eq!(
            clip.prev_cue(3.2).map(|c| c.time),
            Some(1.0),
            "just passed: the one before"
        );
        assert_eq!(clip.prev_cue(1.2), None);
    }

    #[test]
    fn cues_are_saved_only_when_set() {
        let mut c = Composition::new("t", 1, 1);
        let json = serde_json::to_string(&c.layers[0].clips[0]).unwrap();
        assert!(!json.contains("cues"), "{json}");
        c.layers[0].clips[0].add_cue(2.0);
        let back: Composition = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(back.layers[0].clips[0].cues, c.layers[0].clips[0].cues);
    }
}

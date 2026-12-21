//! Soft takeover: what a hardware fader or knob does when the parameter it
//! is mapped to isn't where the fader stands (another layer was selected, a
//! cue moved it, it was changed with the mouse). Without it the first touch
//! makes the parameter jump.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Takeover {
    /// The parameter jumps to the fader.
    #[default]
    Off,
    /// The parameter waits until the fader reaches its value.
    Pickup,
    /// The parameter moves with the fader, faster or slower, until they meet.
    Fade,
}

impl Takeover {
    pub const ALL: [Takeover; 3] = [Takeover::Off, Takeover::Pickup, Takeover::Fade];

    pub fn label(self) -> &'static str {
        match self {
            Takeover::Off => "Off (jump)",
            Takeover::Pickup => "Pickup",
            Takeover::Fade => "Fade",
        }
    }

    pub fn hover(self) -> &'static str {
        match self {
            Takeover::Off => "The parameter jumps to the fader's position at the first touch",
            Takeover::Pickup => "The parameter stays put until the fader reaches its value, then follows it",
            Takeover::Fade => {
                "The parameter moves along with the fader from where it is; the two meet at the latest at the end of the way"
            }
        }
    }
}

/// How close the fader has to come to pick the value up: a bit more than
/// one step of a 7 bit controller.
const NEAR: f64 = 1.5 / 127.0;
/// The same for Fade, where the two are close long before they meet: half a
/// step, so linking doesn't show as a jump.
const NEAR_FADE: f64 = 0.5 / 127.0;
/// The parameter still has the value that was sent.
const SAME: f64 = 1e-6;

#[derive(Debug, Clone, Copy)]
struct Track {
    /// Where the fader was at its last message.
    hand: f64,
    /// The value sent last.
    sent: Option<f64>,
    /// The fader and the parameter have met.
    linked: bool,
}

/// What every fader last did (runtime), by a key naming the fader and the
/// address it's mapped to.
#[derive(Debug, Default)]
pub struct TakeoverRun {
    tracks: HashMap<String, Track>,
}

impl TakeoverRun {
    /// The fader `key` moved to `v` while its parameter is at `cur` (both
    /// 0..1): the value to send, or `None` while it waits.
    pub fn step(&mut self, key: &str, mode: Takeover, cur: f64, v: f64) -> Option<f64> {
        let before = self.tracks.get(key).copied();
        let ours = before.is_some_and(|t| t.linked && t.sent.is_some_and(|s| (s - cur).abs() <= SAME));
        let hand = before.map(|t| t.hand);
        let near = if mode == Takeover::Fade { NEAR_FADE } else { NEAR };
        let met = match mode {
            Takeover::Off => true,
            _ if ours || (v - cur).abs() <= near => true,
            // Passed it between two messages (a fast move).
            Takeover::Pickup => hand.is_some_and(|h| (h - cur) * (v - cur) < 0.0),
            Takeover::Fade => false,
        };
        let out = if met {
            Some(v)
        } else if mode == Takeover::Fade {
            // The rest of the parameter's way over the rest of the fader's way.
            match hand {
                Some(h) if v > h => Some(cur + (v - h) * (1.0 - cur) / (1.0 - h)),
                Some(h) if v < h => Some(cur * v / h),
                _ => None,
            }
        } else {
            None
        };
        let linked = met || out.is_some_and(|o| (o - v).abs() <= SAME);
        self.tracks.insert(
            key.to_owned(),
            Track {
                hand: v,
                sent: out,
                linked,
            },
        );
        out
    }

    /// Whether the fader `key` drives its parameter directly.
    pub fn linked(&self, key: &str) -> bool {
        self.tracks.get(key).is_some_and(|t| t.linked)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_jumps() {
        let mut r = TakeoverRun::default();
        assert_eq!(r.step("a", Takeover::Off, 0.9, 0.1), Some(0.1));
    }

    #[test]
    fn pickup_waits_for_the_value_then_follows() {
        let mut r = TakeoverRun::default();
        let m = Takeover::Pickup;
        assert_eq!(r.step("a", m, 0.5, 0.1), None);
        assert_eq!(r.step("a", m, 0.5, 0.3), None);
        assert!(!r.linked("a"));
        // Jumps past 0.5 in one message.
        assert_eq!(r.step("a", m, 0.5, 0.7), Some(0.7));
        assert!(r.linked("a"));
        assert_eq!(r.step("a", m, 0.7, 0.1), Some(0.1), "linked: big moves are fine");
        // Something else moved the parameter: wait again.
        assert_eq!(r.step("a", m, 0.8, 0.12), None);
        assert_eq!(r.step("a", m, 0.8, 0.795), Some(0.795), "near enough");
    }

    #[test]
    fn a_first_touch_at_the_value_links() {
        let mut r = TakeoverRun::default();
        assert_eq!(r.step("a", Takeover::Pickup, 0.5, 64.0 / 127.0), Some(64.0 / 127.0));
    }

    #[test]
    fn faders_are_apart() {
        let mut r = TakeoverRun::default();
        r.step("a", Takeover::Pickup, 0.5, 0.2);
        assert_eq!(r.step("b", Takeover::Pickup, 0.5, 0.8), None, "a's position isn't b's");
    }

    #[test]
    fn fade_never_jumps_and_meets_at_the_end() {
        let mut r = TakeoverRun::default();
        let m = Takeover::Fade;
        let mut cur = 0.8;
        assert_eq!(
            r.step("a", m, cur, 0.0),
            None,
            "first touch only says where the fader is"
        );
        let mut last = cur;
        for i in 1..=127 {
            let v = f64::from(i) / 127.0;
            let out = r.step("a", m, cur, v).expect("moves");
            assert!(out >= last - NEAR_FADE && out - last < 0.02, "step {i}: {last} → {out}");
            assert!((0.0..=1.0).contains(&out));
            last = out;
            cur = out;
        }
        assert_eq!(cur, 1.0);
        assert!(r.linked("a"));
        assert_eq!(r.step("a", m, cur, 0.5), Some(0.5), "met: follows directly");
    }

    #[test]
    fn fade_down() {
        let mut r = TakeoverRun::default();
        let m = Takeover::Fade;
        r.step("a", m, 0.2, 1.0);
        let half = r.step("a", m, 0.2, 0.5).unwrap();
        assert!((half - 0.1).abs() < 1e-9);
        assert_eq!(r.step("a", m, half, 0.0), Some(0.0));
        assert!(r.linked("a"));
    }

    #[test]
    fn odd_ends_stay_finite() {
        let mut r = TakeoverRun::default();
        for m in [Takeover::Pickup, Takeover::Fade] {
            for v in [0.0, 1.0, 1.0, 0.0, 0.0] {
                if let Some(o) = r.step("a", m, 0.5, v) {
                    assert!(o.is_finite());
                }
            }
        }
    }
}

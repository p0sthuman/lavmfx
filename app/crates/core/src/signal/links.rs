//! Signal links: a signal bound to a control address that isn't a
//! parameter (a button, a switch, a list of options), e.g. a Media Bin's
//! `>` or its Auto-eject. [`LinkMode::Press`] presses the address each time
//! the signal rises through 0.5 (a gate, a bool track's step);
//! [`LinkMode::Follow`] sends the signal's value (0..1) whenever it changes,
//! so a switch is on from 0.5 and a list of options is swept.
//!
//! Links are saved in the composition ([`crate::Composition::signal_links`]);
//! the app sends what [`LinkRun::step`] returns through the same path as
//! OSC / MIDI.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::Id;
use crate::control::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum LinkMode {
    /// A press each time the signal rises through 0.5.
    Press,
    /// The signal's value, sent when it changes.
    #[default]
    Follow,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SignalLink {
    pub signal: Id,
    pub address: String,
    #[serde(default)]
    pub mode: LinkMode,
}

/// Bind `signal` to `address` (replacing that signal's link there); true if
/// something changed.
pub fn link(links: &mut Vec<SignalLink>, signal: Id, address: &str, mode: LinkMode) -> bool {
    match links.iter_mut().find(|l| l.signal == signal && l.address == address) {
        Some(l) if l.mode == mode => false,
        Some(l) => {
            l.mode = mode;
            true
        }
        None => {
            links.push(SignalLink {
                signal,
                address: address.to_owned(),
                mode,
            });
            true
        }
    }
}

/// Remove the links to `address` (of `signal` only, if given); how many.
pub fn unlink(links: &mut Vec<SignalLink>, address: &str, signal: Option<Id>) -> usize {
    let n = links.len();
    links.retain(|l| l.address != address || signal.is_some_and(|s| s != l.signal));
    n - links.len()
}

/// Rising edge of a press link: from below 0.5 to 0.5 or more.
const PRESS_AT: f64 = 0.5;

/// What each link last saw (runtime, kept by the app between frames).
#[derive(Debug, Default)]
pub struct LinkRun {
    last: HashMap<(Id, String), f64>,
}

impl LinkRun {
    /// This frame's sends for `links`, given each signal's output (`None`
    /// for a signal that's gone: nothing is sent). A follow link sends its
    /// first value too; a press link waits for a rise.
    pub fn step(&mut self, links: &[SignalLink], out: impl Fn(Id) -> Option<f64>) -> Vec<(String, Value)> {
        let mut sends = Vec::new();
        let mut seen = HashMap::with_capacity(links.len());
        for l in links {
            let Some(v) = out(l.signal).filter(|v| v.is_finite()) else {
                continue;
            };
            let key = (l.signal, l.address.clone());
            let last = self.last.get(&key).copied();
            match l.mode {
                LinkMode::Press => {
                    if last.is_some_and(|p| p < PRESS_AT) && v >= PRESS_AT {
                        sends.push((l.address.clone(), Value::Trigger));
                    }
                }
                LinkMode::Follow => {
                    if last.is_none_or(|p| (p - v).abs() > 1e-6) {
                        sends.push((l.address.clone(), Value::Float(v)));
                    }
                }
            }
            seen.insert(key, v);
        }
        self.last = seen;
        sends
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(addr: &str) -> SignalLink {
        SignalLink {
            signal: 1,
            address: addr.into(),
            mode: LinkMode::Press,
        }
    }

    #[test]
    fn press_on_each_rise() {
        let links = [press("/composition/bins/1/next")];
        let mut run = LinkRun::default();
        let mut sent = 0;
        for v in [1.0, 1.0, 0.0, 0.7, 0.9, 0.2, 0.5] {
            sent += run.step(&links, |_| Some(v)).len();
        }
        assert_eq!(sent, 2, "not on the first frame (already high), then at 0.7 and 0.5");
    }

    #[test]
    fn follow_sends_changes_only() {
        let links = [SignalLink {
            signal: 1,
            address: "/composition/bins/1/autoeject".into(),
            mode: LinkMode::Follow,
        }];
        let mut run = LinkRun::default();
        assert_eq!(
            run.step(&links, |_| Some(0.2)),
            [("/composition/bins/1/autoeject".to_string(), Value::Float(0.2))]
        );
        assert!(run.step(&links, |_| Some(0.2)).is_empty());
        assert_eq!(run.step(&links, |_| Some(0.8)).len(), 1);
        assert!(run.step(&links, |_| None).is_empty(), "a deleted signal sends nothing");
    }

    #[test]
    fn link_and_unlink() {
        let mut l = Vec::new();
        assert!(link(&mut l, 1, "/a", LinkMode::Press));
        assert!(!link(&mut l, 1, "/a", LinkMode::Press));
        assert!(link(&mut l, 1, "/a", LinkMode::Follow));
        assert!(link(&mut l, 2, "/a", LinkMode::Follow));
        assert!(link(&mut l, 2, "/b", LinkMode::Follow));
        assert_eq!(unlink(&mut l, "/a", Some(2)), 1);
        assert_eq!(unlink(&mut l, "/a", None), 1);
        assert_eq!(l.len(), 1);
    }
}

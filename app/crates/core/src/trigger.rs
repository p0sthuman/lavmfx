//! Event params (buttons without a value, e.g. Slice Chase's Next / Reset):
//! a press is queued by the param's id until the next frame reads it.
//!
//! Presses come from the effect panels and from control addresses (OSC,
//! MIDI, REST, keyboard) alike. They change nothing in the composition, so
//! they never make an undo step.
//!
//! A press that comes with a release (a finger, a pad's note on / off, OSC
//! 1 / 0) also holds the param until then ([`hold`]), for the buttons of
//! control panels.

use std::sync::Mutex;

use crate::Id;

static FIRED: Mutex<Vec<Id>> = Mutex::new(Vec::new());

/// Event params held down now.
static HELD: Mutex<Vec<Id>> = Mutex::new(Vec::new());

/// Presses kept when nothing reads them (no frame running).
const LIMIT: usize = 256;

/// Press the event param `id`.
pub fn fire(id: Id) {
    let mut q = FIRED.lock().unwrap_or_else(|e| e.into_inner());
    if q.len() < LIMIT {
        q.push(id);
    }
}

/// Presses since the last call (once per frame).
pub fn take() -> Vec<Id> {
    std::mem::take(&mut *FIRED.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Press (`on`) or release the event param `id`: it's held in between.
pub fn hold(id: Id, on: bool) {
    let mut h = HELD.lock().unwrap_or_else(|e| e.into_inner());
    let was = h.contains(&id);
    if on && !was && h.len() < LIMIT {
        h.push(id);
    } else if !on {
        h.retain(|x| *x != id);
    }
    drop(h);
    if on && !was {
        fire(id);
    }
}

/// Event params held down now.
pub fn held() -> Vec<Id> {
    HELD.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Let go of everything (another composition: its ids mean other things).
pub fn release_all() {
    HELD.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

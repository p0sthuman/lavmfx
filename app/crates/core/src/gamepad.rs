//! Game controllers as shortcut inputs: which button / axis maps to which
//! control address, and what a move sends. The device side (reading the
//! pads) is in `lavmfx-io`; this is the hardware-free part.
//!
//! - Buttons press commands, or flip / set a parameter.
//! - Trigger axes (L2 / R2, at rest = 0) move a parameter like a fader.
//! - Stick axes spring back to the middle, so they nudge a parameter while
//!   held (the further, the faster) instead of setting it.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::control::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Button {
    /// The bottom face button (A on Xbox pads, × on PlayStation).
    South,
    East,
    North,
    West,
    LeftBumper,
    RightBumper,
    /// Triggers that report only pressed / not pressed.
    LeftTrigger,
    RightTrigger,
    Select,
    Start,
    Mode,
    LeftStick,
    RightStick,
    DPadUp,
    DPadDown,
    DPadLeft,
    DPadRight,
    /// Anything else, by the driver's code.
    Other(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Axis {
    LeftX,
    LeftY,
    RightX,
    RightY,
    /// Analog triggers: 0 at rest, 1 fully pressed.
    LeftTrigger,
    RightTrigger,
    Other(u32),
}

impl Axis {
    /// Rests in the middle (−1..1) rather than at 0 (0..1).
    pub fn is_stick(self) -> bool {
        !matches!(self, Axis::LeftTrigger | Axis::RightTrigger)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Input {
    Button(Button),
    Axis(Axis),
}

impl Input {
    pub fn label(self) -> String {
        match self {
            Input::Button(Button::Other(c)) => format!("Button {c}"),
            Input::Axis(Axis::Other(c)) => format!("Axis {c}"),
            Input::Button(b) => format!("{b:?}"),
            Input::Axis(a) => format!("{a:?}"),
        }
    }
}

/// A change on a pad: buttons 0 / 1 (or 0..1 when pressure-sensitive),
/// sticks −1..1, triggers 0..1.
#[derive(Debug, Clone, PartialEq)]
pub struct PadEvent {
    pub device: String,
    pub input: Input,
    pub value: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Mode {
    /// Press fires (commands); a clip's `connect` also gets the release.
    Trigger,
    /// Press flips a parameter between its ends.
    Toggle,
    /// The input's position sets the parameter (triggers, buttons as 0 / 1).
    Absolute,
    /// Held off-centre: moves the parameter by `rate` × deflection per second.
    Nudge { rate: f32 },
}

/// Full-range nudge per second at full deflection.
pub const NUDGE_RATE: f32 = 0.5;
/// Stick movement smaller than this counts as centred (worn sticks drift).
pub const DEAD_ZONE: f32 = 0.15;
/// A button / axis past this is pressed.
pub const PRESS: f32 = 0.5;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PadShortcut {
    /// Pad name; `None` = any pad.
    #[serde(default)]
    pub device: Option<String>,
    pub input: Input,
    pub address: String,
    pub mode: Mode,
    /// Soft takeover of a trigger; `None` = the setting for all mappings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub takeover: Option<crate::takeover::Takeover>,
}

impl PadShortcut {
    pub fn matches(&self, e: &PadEvent) -> bool {
        self.input == e.input && self.device.as_ref().is_none_or(|d| *d == e.device)
    }

    pub fn label(&self) -> String {
        self.input.label()
    }
}

/// The mode a learnt input gets: `is_range` = the address is a parameter
/// with a range (else a command or switch).
pub fn learn_mode(input: Input, is_range: bool) -> Mode {
    match (input, is_range) {
        (Input::Axis(a), true) if a.is_stick() => Mode::Nudge { rate: NUDGE_RATE },
        (Input::Axis(_), true) => Mode::Absolute,
        (Input::Button(_), true) => Mode::Toggle,
        (_, false) => Mode::Trigger,
    }
}

/// Whether an event is a deliberate move worth learning (a press, a stick
/// pushed well off-centre), not a release or drift.
pub fn learnable(e: &PadEvent) -> bool {
    e.value.abs() >= PRESS
}

/// Last value per (pad, input), for edges and held sticks.
#[derive(Debug, Default)]
pub struct PadState {
    values: HashMap<(String, Input), f32>,
}

/// What a shortcut sends.
#[derive(Debug, Clone, PartialEq)]
pub enum Send {
    /// A control value as-is.
    Value(Value),
    /// Flip the parameter (the app knows its ends).
    Toggle,
}

impl PadState {
    /// Note `e`; the previous value of that input.
    pub fn update(&mut self, e: &PadEvent) -> f32 {
        self.values.insert((e.device.clone(), e.input), e.value).unwrap_or(0.0)
    }

    /// What shortcut `s` sends for `e` (`prev` = the input's value before).
    /// Nudge sends nothing here: see [`PadState::nudges`].
    pub fn on_event(s: &PadShortcut, e: &PadEvent, prev: f32) -> Option<Send> {
        let (was, is) = (prev.abs() >= PRESS, e.value.abs() >= PRESS);
        match s.mode {
            Mode::Trigger if is && !was => Some(Send::Value(Value::Bool(true))),
            // The release, for clips that play while held.
            Mode::Trigger if was && !is && s.address.ends_with("/connect") => Some(Send::Value(Value::Bool(false))),
            Mode::Trigger => None,
            Mode::Toggle => (is && !was).then_some(Send::Toggle),
            Mode::Absolute => {
                let v = match e.input {
                    Input::Axis(a) if a.is_stick() => (e.value + 1.0) / 2.0,
                    _ => e.value,
                };
                Some(Send::Value(Value::Float(f64::from(v.clamp(0.0, 1.0)))))
            }
            Mode::Nudge { .. } => None,
        }
    }

    /// How far the Nudge shortcuts held off-centre move their parameter
    /// over `dt` seconds (change of its 0..1 position).
    pub fn nudges(&self, shortcuts: &[PadShortcut], dt: f32) -> Vec<(String, f64)> {
        let mut out = Vec::new();
        for s in shortcuts {
            let Mode::Nudge { rate } = s.mode else { continue };
            let held = self
                .values
                .iter()
                .filter(|((dev, input), _)| *input == s.input && s.device.as_ref().is_none_or(|d| d == dev))
                .map(|(_, v)| *v)
                .max_by(|a, b| a.abs().total_cmp(&b.abs()));
            let Some(v) = held.filter(|v| v.abs() > DEAD_ZONE) else {
                continue;
            };
            // Past the dead zone the speed starts from 0 (no jump at the edge).
            let x = v.signum() * (v.abs() - DEAD_ZONE) / (1.0 - DEAD_ZONE);
            out.push((s.address.clone(), f64::from(x * rate * dt)));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(input: Input, value: f32) -> PadEvent {
        PadEvent {
            device: "Pad".into(),
            input,
            value,
        }
    }

    fn sc(input: Input, address: &str, mode: Mode) -> PadShortcut {
        PadShortcut {
            device: None,
            input,
            address: address.into(),
            mode,
            takeover: None,
        }
    }

    #[test]
    fn learnt_modes() {
        let stick = Input::Axis(Axis::LeftX);
        let trig = Input::Axis(Axis::RightTrigger);
        let a = Input::Button(Button::South);
        assert_eq!(learn_mode(stick, true), Mode::Nudge { rate: NUDGE_RATE });
        assert_eq!(learn_mode(trig, true), Mode::Absolute);
        assert_eq!(learn_mode(a, true), Mode::Toggle);
        assert_eq!(learn_mode(a, false), Mode::Trigger);
        assert_eq!(learn_mode(stick, false), Mode::Trigger);
        assert!(learnable(&ev(a, 1.0)));
        assert!(!learnable(&ev(a, 0.0)), "a release");
        assert!(!learnable(&ev(stick, -0.2)), "drift");
        assert!(learnable(&ev(stick, -0.9)));
    }

    #[test]
    fn buttons_fire_on_press_and_release_clips() {
        let a = Input::Button(Button::South);
        let col = sc(a, "/composition/columns/1/connect", Mode::Trigger);
        let clip = sc(a, "/composition/layers/1/clips/2/connect", Mode::Trigger);
        let tap = sc(a, "/composition/tempocontroller/tempotap", Mode::Trigger);
        let mut st = PadState::default();
        let press = ev(a, 1.0);
        let prev = st.update(&press);
        assert_eq!(
            PadState::on_event(&col, &press, prev),
            Some(Send::Value(Value::Bool(true)))
        );
        // Held (repeat event at the same value): nothing more.
        let prev = st.update(&press);
        assert_eq!(PadState::on_event(&col, &press, prev), None);
        let release = ev(a, 0.0);
        let prev = st.update(&release);
        assert_eq!(
            PadState::on_event(&clip, &release, prev),
            Some(Send::Value(Value::Bool(false))),
            "clips get the release"
        );
        assert_eq!(PadState::on_event(&tap, &release, prev), None);
        let t = sc(a, "/composition/layers/1/bypassed", Mode::Toggle);
        assert_eq!(PadState::on_event(&t, &press, 0.0), Some(Send::Toggle));
        assert_eq!(PadState::on_event(&t, &release, 1.0), None);
    }

    #[test]
    fn axes_set_or_nudge() {
        let trig = Input::Axis(Axis::LeftTrigger);
        let fader = sc(trig, "/composition/master", Mode::Absolute);
        assert_eq!(
            PadState::on_event(&fader, &ev(trig, 0.25), 0.0),
            Some(Send::Value(Value::Float(0.25)))
        );
        let stick = Input::Axis(Axis::RightX);
        let abs = sc(stick, "/composition/speed", Mode::Absolute);
        assert_eq!(
            PadState::on_event(&abs, &ev(stick, 0.0), 0.0),
            Some(Send::Value(Value::Float(0.5))),
            "a centred stick is the middle"
        );
        let nudge = sc(stick, "/composition/layers/1/video/opacity", Mode::Nudge { rate: 0.5 });
        let mut st = PadState::default();
        assert_eq!(PadState::on_event(&nudge, &ev(stick, 1.0), 0.0), None);
        st.update(&ev(stick, 0.1));
        assert!(
            st.nudges(std::slice::from_ref(&nudge), 0.1).is_empty(),
            "inside the dead zone"
        );
        st.update(&ev(stick, -1.0));
        let n = st.nudges(std::slice::from_ref(&nudge), 0.1);
        assert_eq!(n.len(), 1);
        let d = n[0].1;
        assert!((d + 0.05).abs() < 1e-6, "full left for 0.1 s at 0.5/s: −0.05, got {d}");
        // Another pad's stick doesn't count for a shortcut tied to "Pad".
        let mut only = nudge.clone();
        only.device = Some("Other".into());
        assert!(st.nudges(&[only], 0.1).is_empty());
    }

    #[test]
    fn shortcuts_load_and_save() {
        let s = vec![
            sc(
                Input::Button(Button::Other(300)),
                "/composition/disconnectall",
                Mode::Trigger,
            ),
            sc(
                Input::Axis(Axis::LeftY),
                "/composition/master",
                Mode::Nudge { rate: 0.25 },
            ),
        ];
        let back: Vec<PadShortcut> = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back, s);
        assert_eq!(s[0].label(), "Button 300");
        assert_eq!(s[1].label(), "LeftY");
        assert!(s[1].matches(&ev(Input::Axis(Axis::LeftY), 0.3)));
        assert!(!s[1].matches(&ev(Input::Axis(Axis::LeftX), 0.3)));
    }
}

//! Game controllers (gilrs): their buttons and axes as
//! [`lavmfx_core::gamepad::PadEvent`]s, polled once per frame.

use gilrs::{Axis as GAxis, Button as GButton, EventType, Gilrs};
use lavmfx_core::gamepad::{Axis, Button, Input, PadEvent};

pub struct Gamepads {
    gilrs: Option<Gilrs>,
    /// Why there are none (no driver support, no permission).
    pub error: Option<String>,
}

impl Gamepads {
    pub fn open() -> Self {
        match Gilrs::new() {
            Ok(g) => Self {
                gilrs: Some(g),
                error: None,
            },
            Err(e) => Self {
                gilrs: None,
                error: Some(format!("game controllers: {e}")),
            },
        }
    }

    /// Changes since the last poll.
    pub fn poll(&mut self) -> Vec<PadEvent> {
        let Some(g) = &mut self.gilrs else { return Vec::new() };
        let mut out = Vec::new();
        while let Some(ev) = g.next_event() {
            let device = g.gamepad(ev.id).name().to_owned();
            let (input, value) = match ev.event {
                // Analog triggers (L2 / R2) come as buttons with a value.
                EventType::ButtonChanged(GButton::LeftTrigger2, v, _) => (Input::Axis(Axis::LeftTrigger), v),
                EventType::ButtonChanged(GButton::RightTrigger2, v, _) => (Input::Axis(Axis::RightTrigger), v),
                EventType::ButtonChanged(b, v, code) => (Input::Button(button(b, code.into_u32())), v),
                EventType::AxisChanged(a, v, code) => (Input::Axis(axis(a, code.into_u32())), v),
                _ => continue,
            };
            out.push(PadEvent { device, input, value });
        }
        out
    }

    /// Names of the connected pads.
    pub fn connected(&self) -> Vec<String> {
        self.gilrs
            .as_ref()
            .map(|g| g.gamepads().map(|(_, p)| p.name().to_owned()).collect())
            .unwrap_or_default()
    }
}

fn button(b: GButton, code: u32) -> Button {
    match b {
        GButton::South => Button::South,
        GButton::East => Button::East,
        GButton::North => Button::North,
        GButton::West => Button::West,
        GButton::LeftTrigger => Button::LeftBumper,
        GButton::RightTrigger => Button::RightBumper,
        GButton::LeftTrigger2 => Button::LeftTrigger,
        GButton::RightTrigger2 => Button::RightTrigger,
        GButton::Select => Button::Select,
        GButton::Start => Button::Start,
        GButton::Mode => Button::Mode,
        GButton::LeftThumb => Button::LeftStick,
        GButton::RightThumb => Button::RightStick,
        GButton::DPadUp => Button::DPadUp,
        GButton::DPadDown => Button::DPadDown,
        GButton::DPadLeft => Button::DPadLeft,
        GButton::DPadRight => Button::DPadRight,
        _ => Button::Other(code),
    }
}

fn axis(a: GAxis, code: u32) -> Axis {
    match a {
        GAxis::LeftStickX => Axis::LeftX,
        GAxis::LeftStickY => Axis::LeftY,
        GAxis::RightStickX => Axis::RightX,
        GAxis::RightStickY => Axis::RightY,
        _ => Axis::Other(code),
    }
}

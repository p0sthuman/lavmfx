//! Soft takeover for MIDI, DMX and game controller faders
//! ([`lavmfx_core::takeover`]): decides what a mapped fader sends, and marks
//! where a fader that's still waiting stands on its parameter's slider.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, vec2};
use lavmfx_core::Id;
use lavmfx_core::control::{self, Value};
use lavmfx_core::takeover::{Takeover, TakeoverRun};

use super::{LavmfxApp, theme};

/// A waiting fader's mark goes this long after its last move.
const MARK: Duration = Duration::from_secs(4);

/// Runtime state (the settings are in `shortcuts.json`).
#[derive(Default)]
pub struct TakeoverState {
    run: TakeoverRun,
    /// Waiting faders by the parameter they're mapped to: position, last move.
    waiting: HashMap<Id, (f64, Instant)>,
}

fn marks_id() -> egui::Id {
    egui::Id::unique("takeover-marks")
}

impl LavmfxApp {
    /// What the fader `device` / `label` (at `v`, 0..1) sends to `address`;
    /// `None` while it waits to meet the parameter. `own` is the mapping's
    /// setting, else the general one counts. Animated parameters move all
    /// the time, so there's nothing to meet: they take the value as it is.
    pub(super) fn take_over(
        &mut self,
        device: &str,
        label: &str,
        address: &str,
        own: Option<Takeover>,
        v: f64,
    ) -> Option<Value> {
        let mode = own.unwrap_or(self.shortcuts.takeover);
        if mode == Takeover::Off {
            return Some(Value::Float(v));
        }
        let sel = self.control_selection();
        let param = control::with_range(&mut self.comp, &sel, address, |p| {
            ((p.id, p.normalized(), p.is_driven() || p.has_inputs()), false)
        });
        // Not a range (a switch, a command), or moved by something else.
        let Some((id, cur, false)) = param else {
            return Some(Value::Float(v));
        };
        let key = format!("{device}|{label}|{address}");
        let out = self.takeover.run.step(&key, mode, cur, v);
        if self.takeover.run.linked(&key) {
            self.takeover.waiting.remove(&id);
        } else {
            self.takeover.waiting.insert(id, (v, Instant::now()));
            if out.is_none() {
                self.status = format!("{label}: move it to {:.0} % to take over {address}", cur * 100.0);
            }
        }
        out.map(Value::Float)
    }

    /// Debug hook: a mapping on layer 1's master, picked in the MIDI learn
    /// window, with its fader waiting (its mark stays for the screenshot).
    pub(super) fn debug_takeover(&mut self) {
        use super::shortcuts::{LearnKind, MidiShortcut};
        let address = "/composition/layers/1/master";
        self.shortcuts.midi.push(MidiShortcut {
            device: Some("Test controller".into()),
            kind: lavmfx_io::midi::MidiKind::Cc,
            channel: 0,
            number: 7,
            address: address.into(),
            action: super::live::KeyKind::Absolute,
            takeover: Some(Takeover::Pickup),
        });
        self.take_over("Test controller", "CC7 ch1", address, Some(Takeover::Pickup), 0.3);
        for (_, at) in self.takeover.waiting.values_mut() {
            *at += Duration::from_secs(30);
        }
        self.start_learn(LearnKind::Midi);
        if let Some(l) = &mut self.learn {
            l.target = Some(address.into());
        }
    }

    /// Before the panels: the marks sliders draw.
    pub(super) fn publish_takeover(&mut self, ctx: &egui::Context) {
        self.takeover.waiting.retain(|_, (_, at)| at.elapsed() < MARK);
        let marks: HashMap<Id, f64> = self.takeover.waiting.iter().map(|(id, (v, _))| (*id, *v)).collect();
        ctx.data_mut(|d| {
            if marks.is_empty() {
                d.remove::<Arc<HashMap<Id, f64>>>(marks_id());
            } else {
                d.insert_temp(marks_id(), Arc::new(marks));
            }
        });
    }
}

/// On the slider in `rect`: a line where the waiting fader of parameter `id`
/// stands. `at` turns its position into the slider's.
pub fn mark(ui: &egui::Ui, rect: egui::Rect, id: Id, vertical: bool, at: impl FnOnce(f64) -> f64) {
    let marks = ui.data(|d| d.get_temp::<Arc<HashMap<Id, f64>>>(marks_id()));
    let Some(v) = marks.and_then(|m| m.get(&id).copied()) else {
        return;
    };
    let t = at(v).clamp(0.0, 1.0) as f32;
    let line = if vertical {
        let c = egui::pos2(rect.center().x, rect.bottom() - t * rect.height());
        egui::Rect::from_center_size(c, vec2(rect.width(), 2.0))
    } else {
        let c = egui::pos2(rect.left() + t * rect.width(), rect.center().y);
        egui::Rect::from_center_size(c, vec2(2.0, rect.height()))
    };
    ui.painter()
        .rect_filled(line.intersect(rect), 0.0, theme::pal(ui).pending);
}

/// Picker for a takeover mode; `default` adds "Default" (`None`) with the
/// general setting's name. True when it changed.
pub fn picker(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    v: &mut Option<Takeover>,
    default: Option<Takeover>,
) -> bool {
    let before = *v;
    let text = v.map_or("Default", Takeover::label);
    egui::ComboBox::from_id_salt(salt)
        .width(84.0)
        .selected_text(text)
        .show_ui(ui, |ui| {
            if let Some(d) = default {
                ui.selectable_value(v, None, "Default")
                    .on_hover_text(format!("The setting for all mappings: {}", d.label()));
            }
            for m in Takeover::ALL {
                ui.selectable_value(v, Some(m), m.label()).on_hover_text(m.hover());
            }
        })
        .response
        .on_hover_text(v.or(default).unwrap_or_default().hover());
    *v != before
}

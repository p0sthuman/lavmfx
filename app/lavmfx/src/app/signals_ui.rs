//! Signals panel (the signal bus: hand-set values and formulas with live
//! meters) and the parameter side of it: binding signals to a parameter
//! (drag a signal onto a parameter row, or the cogwheel menu's Inputs), and
//! the per-input rows under a bound parameter.
//!
//! Widgets are free functions without the composition, so the app publishes
//! the signal list (id, name, output) into egui's memory once a frame
//! ([`publish`]) for parameter rows to read.

use std::sync::Arc;

use eframe::egui::{self, RichText, vec2};
use lavmfx_core::Id;
use lavmfx_core::signal::inputs::{Combine, Transform};
use lavmfx_core::signal::lfo::{self, Lfo, LoopMode, Unit, Wave};
use lavmfx_core::signal::{NodeKind, Signals};

use super::{LavmfxApp, theme, widgets};

/// A signal being dragged from the Signals panel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SignalDrag(pub Id);

/// What parameter rows know about a signal.
#[derive(Debug, Clone)]
pub struct SignalInfo {
    pub id: Id,
    pub name: String,
    pub out: f64,
}

#[derive(Clone, Default)]
struct Registry(Arc<Vec<SignalInfo>>);

fn registry_id() -> egui::Id {
    egui::Id::unique("lavmfx-signal-registry")
}

/// Once a frame, before the panels: the signals parameter rows can show.
pub fn publish(ctx: &egui::Context, s: &Signals) {
    let list: Vec<SignalInfo> = s
        .nodes
        .iter()
        .map(|n| SignalInfo {
            id: n.id,
            name: n.name.clone(),
            out: n.out,
        })
        .collect();
    ctx.data_mut(|d| d.insert_temp(registry_id(), Registry(Arc::new(list))));
}

fn registry(ctx: &egui::Context) -> Arc<Vec<SignalInfo>> {
    ctx.data(|d| d.get_temp::<Registry>(registry_id()).unwrap_or_default().0)
}

/// Bind `signal` to `p`; true if it wasn't bound yet.
fn bind(p: &mut lavmfx_core::RangeParam, signal: Id) -> bool {
    p.inputs.get_or_insert_with(Default::default).bind(signal)
}

/// A parameter row as a drop target for a dragged signal: outlined while
/// one hovers it, bound on release.
pub fn row_drop(ui: &egui::Ui, rect: egui::Rect, p: &mut lavmfx_core::RangeParam) {
    let ctx = ui.ctx();
    if !egui::DragAndDrop::has_payload_of_type::<SignalDrag>(ctx) {
        return;
    }
    let over = ctx.pointer_hover_pos().is_some_and(|q| rect.contains(q)) && ui.clip_rect().intersects(rect);
    if !over {
        return;
    }
    let pal = theme::pal(ui);
    ui.painter().rect_stroke(
        rect.expand(1.0),
        2.0,
        egui::Stroke::new(1.5, pal.drop),
        egui::StrokeKind::Inside,
    );
    if ui.input(|i| i.pointer.any_released())
        && let Some(d) = super::effects_ui::take::<SignalDrag>(ctx)
    {
        bind(p, d.0);
    }
}

/// The cogwheel menu's Inputs part: bind / unbind signals, combine mode.
pub fn inputs_menu(ui: &mut egui::Ui, p: &mut lavmfx_core::RangeParam) {
    let list = registry(ui.ctx());
    ui.separator();
    ui.label(RichText::new("Inputs (signals)").weak());
    if list.is_empty() {
        ui.label(
            RichText::new("No signals yet: add some in View › Panels › Signals")
                .small()
                .weak(),
        );
        return;
    }
    ui.menu_button("Bind signal", |ui| {
        ui.set_min_width(140.0);
        for s in list.iter() {
            let bound = p
                .inputs
                .as_ref()
                .is_some_and(|i| i.bindings.iter().any(|b| b.signal == s.id));
            let mark = if bound { "●" } else { " " };
            let label = format!("{mark}  {}  ({:.2})", s.name, s.out);
            if ui.button(label).clicked() {
                if bound {
                    if let Some(i) = p.inputs.as_mut() {
                        i.bindings.retain(|b| b.signal != s.id);
                    }
                } else {
                    bind(p, s.id);
                }
                ui.close();
            }
        }
    });
    if let Some(inp) = p.inputs.as_mut().filter(|i| !i.bindings.is_empty()) {
        ui.menu_button(format!("Combine: {}", inp.combine.name()), |ui| {
            for (c, name) in Combine::ALL {
                let label = if c == inp.combine {
                    format!("●  {name}")
                } else {
                    format!("    {name}")
                };
                if ui.button(label).on_hover_text(combine_hover(c)).clicked() {
                    inp.combine = c;
                    ui.close();
                }
            }
        });
        if ui.button("    Remove all inputs").clicked() {
            p.inputs = None;
            ui.close();
        }
    }
}

fn combine_hover(c: Combine) -> &'static str {
    match c {
        Combine::LastChanged => {
            "Whatever moved last sets the value: a signal, or your own move (slider, MIDI, OSC, cue)"
        }
        Combine::Add => "Your value plus each signal's share of the range",
        Combine::Multiply => "Your value scaled by each signal (0..1 of the range)",
        Combine::Max => "The largest of your value and the signals",
        Combine::Min => "The smallest of your value and the signals",
    }
}

/// Bound parameters show this in the cogwheel's hover.
pub fn inputs_hover(p: &lavmfx_core::RangeParam) -> Option<String> {
    let inp = p.inputs.as_ref().filter(|i| i.is_active())?;
    let n = inp.bindings.iter().filter(|b| b.enabled).count();
    Some(format!(
        "{n} signal input{} ({})",
        if n == 1 { "" } else { "s" },
        inp.combine.name()
    ))
}

/// One line per bound signal under a parameter row: name, meter, on / off,
/// transform settings, remove.
pub fn inputs_rows(ui: &mut egui::Ui, p: &mut lavmfx_core::RangeParam) {
    let Some(inp) = p.inputs.as_mut() else { return };
    if inp.bindings.is_empty() {
        return;
    }
    let list = registry(ui.ctx());
    let pal = theme::pal(ui);
    let (min, max) = (p.min, p.max);
    let pid = p.id;
    let active = inp.active();
    let combine = inp.combine;
    let mut remove = None;
    for (k, b) in inp.bindings.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            ui.add_space(widgets::LABEL_W - 14.0);
            let info = list.iter().find(|s| s.id == b.signal);
            let name = info.map_or("(deleted)".to_owned(), |s| s.name.clone());
            let leads = combine == Combine::LastChanged && active == Some(k) && b.enabled;
            let col = if info.is_none() || !b.enabled {
                pal.text_weak
            } else if leads {
                pal.accent
            } else {
                pal.text
            };
            ui.label(RichText::new("←").small().color(col));
            ui.add_sized(
                [64.0, 16.0],
                egui::Label::new(RichText::new(&name).small().color(col)).truncate(),
            )
            .on_hover_text(if leads {
                format!("{name}: sets the value now (it moved last)")
            } else {
                name.clone()
            });
            // Meter: this input's output within the parameter's range.
            let (rect, _) = ui.allocate_exact_size(vec2(48.0, 6.0), egui::Sense::hover());
            ui.painter().rect_filled(rect, 2.0, pal.field);
            if let Some(v) = b.last_out() {
                let f = if max > min {
                    ((v - min) / (max - min)).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let mut fill = rect;
                fill.set_width(rect.width() * f as f32);
                ui.painter().rect_filled(fill, 2.0, col);
            }
            let mut on = b.enabled;
            if ui.checkbox(&mut on, "").on_hover_text("Input on / off").changed() {
                b.enabled = on;
            }
            let shaped = b.transform != Transform::default();
            let r = ui
                .add(
                    egui::Button::new(RichText::new("…").small())
                        .selected(shaped)
                        .frame(false),
                )
                .on_hover_text("How the signal maps onto the parameter (invert, range, steps, smoothing, formula)");
            egui::Popup::menu(&r)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| transform_editor(ui, &mut b.transform, (pid, k)));
            if ui
                .add(egui::Button::new(RichText::new("×").small()).frame(false))
                .on_hover_text("Unbind")
                .clicked()
            {
                remove = Some(k);
            }
        });
    }
    if let Some(k) = remove {
        inp.bindings.remove(k);
        if inp.bindings.is_empty() {
            p.inputs = None;
        }
    }
}

fn transform_editor(ui: &mut egui::Ui, t: &mut Transform, salt: (Id, usize)) {
    ui.set_min_width(220.0);
    ui.checkbox(&mut t.invert, "Invert").on_hover_text("1 − the signal");
    ui.horizontal(|ui| {
        ui.label("Range");
        ui.add(
            egui::DragValue::new(&mut t.lo)
                .range(-1.0..=2.0)
                .speed(0.005)
                .max_decimals(3),
        )
        .on_hover_text("Where the signal's 0 lands (0..1 of the parameter's range)");
        ui.label("…");
        ui.add(
            egui::DragValue::new(&mut t.hi)
                .range(-1.0..=2.0)
                .speed(0.005)
                .max_decimals(3),
        )
        .on_hover_text("Where the signal's 1 lands");
    });
    ui.horizontal(|ui| {
        ui.label("Steps");
        ui.add(egui::DragValue::new(&mut t.steps).range(0..=128))
            .on_hover_text("Snap to this many levels (0 = smooth)");
    });
    ui.horizontal(|ui| {
        ui.label("Smooth");
        ui.add(
            egui::DragValue::new(&mut t.smooth)
                .range(0.0..=10.0)
                .speed(0.005)
                .suffix(" s"),
        )
        .on_hover_text("Glide towards the signal over this time (0 = off)");
    });
    ui.horizontal(|ui| {
        ui.label("Dead band");
        ui.add(
            egui::DragValue::new(&mut t.deadband)
                .range(0.0..=0.5)
                .speed(0.001)
                .max_decimals(3),
        )
        .on_hover_text("Ignore signal changes smaller than this (0..1): stops jitter from taking over");
    });
    let mut on = t.curve.is_some();
    if ui
        .checkbox(&mut on, "Curve")
        .on_hover_text("Shape the signal with a curve")
        .changed()
    {
        t.curve = on.then(Default::default);
    }
    // Formula: edited as text, used once it compiles.
    let key = egui::Id::unique(("input-formula", salt));
    let mut text = if ui.memory(|m| m.has_focus(key)) {
        ui.data(|d| d.get_temp::<String>(key))
            .unwrap_or_else(|| t.formula.clone().unwrap_or_default())
    } else {
        t.formula.clone().unwrap_or_default()
    };
    ui.label("Formula (optional)");
    let r = ui.add(
        egui::TextEdit::singleline(&mut text)
            .id(key)
            .hint_text("e.g. $MAX - $VAL")
            .desired_width(210.0),
    );
    let r = r.on_hover_text("$VAL = the value so far (parameter units), $MIN / $MAX = the parameter's range");
    let check = if text.trim().is_empty() {
        Ok(())
    } else {
        Transform::check_formula(&text)
    };
    match &check {
        Ok(()) => {
            if r.changed() {
                t.formula = (!text.trim().is_empty()).then(|| text.trim().to_owned());
            }
        }
        Err(e) => {
            ui.label(RichText::new(e).small().color(theme::pal(ui).danger));
        }
    }
    ui.data_mut(|d| d.insert_temp(key, text));
    if ui.button("Reset").clicked() {
        *t = Transform::default();
        ui.data_mut(|d| d.remove::<String>(key));
    }
}

impl LavmfxApp {
    /// The Signals panel: add, name, set and remove signals; drag one onto a
    /// parameter to bind it.
    pub(super) fn signals_panel(&mut self, ui: &mut egui::Ui) {
        let pal = theme::pal(ui);
        ui.horizontal_wrapped(|ui| {
            if ui
                .button("+ Value")
                .on_hover_text("A value you set here or over OSC / MIDI")
                .clicked()
            {
                self.comp.signals.add_value(&mut self.comp.ids, 0.0);
            }
            if ui
                .button("+ Formula")
                .on_hover_text("A value computed from other signals, e.g. avg(value_1, value_2)")
                .clicked()
            {
                self.comp
                    .signals
                    .add(&mut self.comp.ids, NodeKind::Expr { formula: "0".into() });
            }
            if ui
                .button("+ LFO")
                .on_hover_text(
                    "A repeating wave over beats or seconds: sine, triangle, saw, square, random or a drawn curve",
                )
                .clicked()
            {
                let l = Lfo::new(&mut self.comp.ids);
                self.comp.signals.add(&mut self.comp.ids, NodeKind::Lfo(Box::new(l)));
            }
        });
        if self.comp.signals.is_empty() {
            ui.label(
                RichText::new(
                    "Signals are values parameters can follow. Add one, then drag its handle (≡) onto \
                     any parameter row, or bind it from the parameter's cogwheel menu.",
                )
                .weak(),
            );
            return;
        }
        ui.label(
            RichText::new("Drag ≡ onto a parameter to bind it. Double-click a name to rename.")
                .small()
                .weak(),
        );
        ui.separator();
        let ids: Vec<Id> = self.comp.signals.nodes.iter().map(|n| n.id).collect();
        let mut remove = None;
        for id in ids {
            let snapshot = self.comp.signals.clone();
            let Some(node) = self.comp.signals.node_mut(id) else {
                continue;
            };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                // Drag handle.
                let handle = ui
                    .dnd_drag_source(egui::Id::unique(("signal-drag", id)), SignalDrag(id), |ui| {
                        ui.label(RichText::new("≡").strong().color(pal.accent));
                    })
                    .response
                    .on_hover_text("Drag onto a parameter to bind it");
                if handle.dragged() {
                    super::effects_ui::drag_label(ui.ctx(), &node.name);
                }
                name_field(ui, &snapshot, id, &mut node.name);
                // Live meter of the output (0..1; formulas may leave it).
                let (rect, _) = ui.allocate_exact_size(vec2(60.0, 8.0), egui::Sense::hover());
                ui.painter().rect_filled(rect, 2.0, pal.field);
                let f = node.out.clamp(0.0, 1.0) as f32;
                let mut fill = rect;
                fill.set_width(rect.width() * f);
                let col = if node.error().is_some() { pal.danger } else { pal.accent };
                ui.painter().rect_filled(fill, 2.0, col);
                ui.add_sized(
                    [44.0, 16.0],
                    egui::Label::new(RichText::new(format!("{:.3}", node.out)).small().monospace()),
                );
                if ui
                    .add(egui::Button::new(RichText::new("×").small()).frame(false))
                    .on_hover_text("Remove this signal (parameters bound to it go back to their own value)")
                    .clicked()
                {
                    remove = Some(id);
                }
            });
            match &mut node.kind {
                NodeKind::Value { value } => {
                    let address = format!("/composition/signals/{}", lavmfx_core::control::norm(&node.name));
                    let row = ui.horizontal(|ui| {
                        ui.add_space(14.0);
                        ui.spacing_mut().slider_width = (ui.available_width() - 70.0).max(40.0);
                        let mut v = value.value;
                        if ui
                            .add(egui::Slider::new(&mut v, 0.0..=1.0).max_decimals(3))
                            .on_hover_text(format!("OSC / REST: {address}"))
                            .changed()
                        {
                            value.set(v);
                        }
                    });
                    // Keys, MIDI, DMX and pads can be learned onto it.
                    super::shortcuts::learn_target(
                        ui,
                        row.response.rect,
                        super::shortcuts::LearnTarget::Param(value.id),
                    );
                }
                NodeKind::Expr { formula } => {
                    formula_field(ui, &snapshot, id, formula);
                }
                NodeKind::Lfo(l) => {
                    let address = format!("/composition/signals/{}", lavmfx_core::control::norm(&node.name));
                    lfo_body(ui, &snapshot, id, l, &address);
                }
            }
            if let Some(e) = node.error() {
                ui.horizontal(|ui| {
                    ui.add_space(14.0);
                    ui.add(egui::Label::new(RichText::new(e).small().color(pal.danger)).wrap());
                });
            }
            ui.separator();
        }
        if let Some(id) = remove {
            self.comp.signals.remove(id);
        }
    }
}

/// A combo over a fixed list of `(value, name)`.
fn enum_combo<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    hover: &str,
    v: &mut T,
    all: &[(T, &str)],
    width: f32,
) {
    let shown = all.iter().find(|(t, _)| t == v).map_or("?", |(_, n)| n);
    egui::ComboBox::from_id_salt(salt)
        .width(width)
        .truncate()
        .selected_text(shown)
        .show_ui(ui, |ui| {
            for (t, n) in all {
                ui.selectable_value(v, *t, *n);
            }
        })
        .response
        .on_hover_text(hover);
}

/// An LFO's settings: wave, unit, mode, restart, recording, its parameters
/// and the wave (the curve editor for Curve).
fn lfo_body(ui: &mut egui::Ui, bus: &Signals, id: Id, l: &mut Lfo, address: &str) {
    let pal = theme::pal(ui);
    ui.horizontal_wrapped(|ui| {
        ui.add_space(14.0);
        ui.spacing_mut().item_spacing.x = 3.0;
        enum_combo(ui, ("lfo-wave", id), "Wave shape", &mut l.wave, &Wave::ALL, 96.0);
        enum_combo(
            ui,
            ("lfo-unit", id),
            "Length in beats (on the clock's beat grid) or in seconds",
            &mut l.unit,
            &Unit::ALL,
            62.0,
        );
        let mode_before = l.mode;
        enum_combo(
            ui,
            ("lfo-mode", id),
            "Loop · Bounce: there and back · Once: plays after Restart, then holds",
            &mut l.mode,
            &LoopMode::ALL,
            58.0,
        );
        let restart = ui.button("Restart").on_hover_text(format!(
            "Back to the start of the cycle · OSC / MIDI: {address}/restart"
        ));
        if restart.clicked() || (l.mode == LoopMode::Once && mode_before != LoopMode::Once) {
            lavmfx_core::trigger::fire(l.restart.id);
        }
        super::shortcuts::learn_target(ui, restart.rect, super::shortcuts::LearnTarget::Param(l.restart.id));
    });
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        ui.spacing_mut().item_spacing.x = 4.0;
        match &l.rec {
            Some(r) => {
                let name = bus.node(r.source).map_or("?", |n| n.name.as_str());
                ui.add(
                    egui::ProgressBar::new(r.done.clamp(0.0, 1.0) as f32)
                        .desired_width(90.0)
                        .text(RichText::new("rec").small()),
                );
                ui.add(
                    egui::Label::new(RichText::new(format!("Recording {name}")).small().color(pal.danger)).truncate(),
                );
                if ui
                    .small_button("Stop")
                    .on_hover_text("Stop without changing the curve")
                    .clicked()
                {
                    l.rec = None;
                }
            }
            None => {
                ui.menu_button(RichText::new("Record ▾").small(), |ui| {
                    ui.label(RichText::new("One cycle of a signal becomes the curve").small().weak());
                    let mut any = false;
                    for n in bus.nodes.iter().filter(|n| n.id != id) {
                        any = true;
                        if ui.button(&n.name).clicked() {
                            l.record(n.id);
                            ui.close();
                        }
                    }
                    if !any {
                        ui.label(RichText::new("Add another signal first").small().weak());
                    }
                })
                .response
                .on_hover_text("Sample another signal over one cycle of this LFO into its curve");
            }
        }
    });
    let unit = match l.unit {
        Unit::Beats => "One cycle in beats",
        Unit::Seconds => "One cycle in seconds",
    };
    let row = |ui: &mut egui::Ui, label: &str, p: &mut lavmfx_core::RangeParam, hover: &str| {
        // Lengths span 0.01 to 64: a log slider gives every octave room.
        let wheel = (label == "Length").then_some(widgets::Wheel::Log { smallest: 0.01 });
        widgets::param_row(
            ui,
            label,
            p,
            widgets::RowOpts {
                animate: true,
                wheel,
                hover,
                ..Default::default()
            },
        );
    };
    row(ui, "Length", &mut l.length, unit);
    row(ui, "Phase", &mut l.phase, "Where in the cycle it starts (0..1)");
    if l.wave.has_width() {
        let hover = if l.wave == Wave::Square {
            "Part of the cycle it's on"
        } else {
            "Where the peak is"
        };
        row(ui, "Width", &mut l.width, hover);
    }
    let phase = l.phase_now();
    if l.wave == Wave::Curve {
        widgets::envelope_editor(ui, &mut l.curve, phase, l.restart.id, 14.0);
    } else {
        wave_preview(ui, l, lfo::seed(id), phase);
    }
}

/// The wave over one cycle with the live phase.
fn wave_preview(ui: &mut egui::Ui, l: &Lfo, seed: u64, phase: f64) {
    let t = theme::cur();
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        let w = (ui.available_width() - 4.0).max(60.0);
        let (rect, _) = ui.allocate_exact_size(vec2(w, 34.0), egui::Sense::hover());
        let p = ui.painter_at(rect.expand(3.0));
        p.rect_filled(rect, 2.0, t.field);
        let cycle = l.cycle();
        let at = |x: f64| {
            egui::pos2(
                rect.left() + x as f32 * rect.width(),
                rect.bottom() - l.wave_at(x, cycle, seed) as f32 * rect.height(),
            )
        };
        let line: Vec<egui::Pos2> = (0..=96).map(|k| at(k as f64 / 96.0)).collect();
        p.add(egui::Shape::line(line, (1.5, t.accent)));
        let x = rect.left() + phase as f32 * rect.width();
        p.line_segment(
            [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
            (1.0, t.text_weak),
        );
        p.circle_filled(at(phase), 3.0, t.text_strong);
    });
}

/// The name, double-click to rename (refused names show why).
fn name_field(ui: &mut egui::Ui, bus: &Signals, id: Id, name: &mut String) {
    let key = egui::Id::unique(("signal-rename", id));
    let editing: Option<String> = ui.data(|d| d.get_temp(key));
    let Some(mut text) = editing else {
        let r = ui
            .add_sized(
                [110.0, 16.0],
                egui::Label::new(RichText::new(name.as_str()).strong())
                    .truncate()
                    .sense(egui::Sense::click()),
            )
            .on_hover_text(format!("{name} · formulas: {}", name.replace(' ', "_")));
        if r.double_clicked() {
            ui.data_mut(|d| d.insert_temp(key, name.clone()));
        }
        return;
    };
    let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(110.0));
    r.request_focus();
    let mut test = bus.clone();
    let check = test.rename(id, &text);
    let done = r.lost_focus();
    if let Err(e) = &check {
        r.on_hover_text(e.to_string());
    }
    if done {
        if check.is_ok() {
            *name = text.trim().to_owned();
        }
        ui.data_mut(|d| d.remove::<String>(key));
    } else {
        ui.data_mut(|d| d.insert_temp(key, text));
    }
}

/// A formula's text: applied when it checks out (syntax, names, no cycle).
fn formula_field(ui: &mut egui::Ui, bus: &Signals, id: Id, formula: &mut String) {
    let key = egui::Id::unique(("signal-formula", id));
    // While the field isn't being edited it shows the formula that runs
    // (also after an undo or a load).
    let editing = ui.memory(|m| m.has_focus(key));
    let mut text: String = if editing {
        ui.data(|d| d.get_temp(key)).unwrap_or_else(|| formula.clone())
    } else {
        formula.clone()
    };
    let mut err = None;
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        let r = ui.add(
            egui::TextEdit::singleline(&mut text)
                .id(key)
                .code_editor()
                .desired_width(ui.available_width() - 4.0),
        );
        let r = r.on_hover_text(
            "Other signals by name (spaces as _), $BEATS, $TEMPO, + − × ÷ ^, comparisons, and / or / not, \
             a ? b : c, min max avg clamp mix step pow abs sqrt sin cos floor round fract…",
        );
        if r.changed() {
            match bus.check_formula(id, &text) {
                Ok(()) => *formula = text.clone(),
                Err(e) => err = Some(e),
            }
        } else if text != *formula {
            err = bus.check_formula(id, &text).err();
        }
        if r.lost_focus() && err.is_some() {
            // Leaving a broken edit: show the formula that runs.
            text = formula.clone();
            err = None;
        }
    });
    if let Some(e) = err {
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            ui.add(
                egui::Label::new(
                    RichText::new(format!("not applied: {e}"))
                        .small()
                        .color(theme::pal(ui).danger),
                )
                .wrap(),
            );
        });
    }
    ui.data_mut(|d| d.insert_temp(key, text));
}

#[cfg(test)]
mod tests {
    use super::*;
    use lavmfx_core::signal::inputs::ParamInputs;

    #[test]
    fn hover_counts_enabled_inputs() {
        let mut p = lavmfx_core::RangeParam::new(1, 0.0, 1.0, 0.0);
        assert_eq!(inputs_hover(&p), None);
        let inp: &mut ParamInputs = p.inputs.get_or_insert_with(Default::default);
        inp.bind(5);
        inp.bind(6);
        assert_eq!(inputs_hover(&p).as_deref(), Some("2 signal inputs (Last Changed)"));
        p.inputs.as_mut().unwrap().bindings[0].enabled = false;
        assert_eq!(inputs_hover(&p).as_deref(), Some("1 signal input (Last Changed)"));
    }
}

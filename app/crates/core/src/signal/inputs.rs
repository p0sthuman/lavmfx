//! Parameter inputs: a range parameter can follow several signals at once.
//!
//! Each [`Binding`] reads one signal through its own [`Transform`] (curve,
//! invert, steps, sub-range, formula, smoothing), giving a value in the
//! parameter's units. [`Combine`] decides what the parameter shows:
//!
//! - **Last Changed** (default): whichever input moved most recently. The
//!   parameter's *own* value counts as an input too: a hand on the slider,
//!   an OSC / MIDI message, a cue recall or the parameter's drive (P menu).
//!   It wins until a bound signal moves again.
//! - **Add**: the own value plus each input's offset above the minimum.
//! - **Multiply**: the own value scaled by each input (as 0..1 of the range).
//! - **Max** / **Min**: the largest / smallest of the own value and the inputs.
//!
//! The own value is told apart from what this pass wrote by comparing with
//! the last output, so no panel or protocol has to report its edits. It is
//! kept (and saved): removing a parameter's last input puts it back, so the
//! parameter returns to where it was before the inputs, or to where a hand,
//! OSC, a cue… put it since ([`crate::RangeParam::remove_inputs`]).

use serde::{Deserialize, Serialize};

use super::SignalFrame;
use super::expr::{Env, Program};
use crate::control::skip_runtime;
use crate::drive::{Envelope, Inputs};
use crate::id::Id;

/// A colour parameter's bound colour tracks (on
/// [`crate::param::ColorParam::inputs`]). The colour that changed last
/// wins, the parameter's own colour too (a pick in the panel, OSC, a cue):
/// it stays until a bound track changes colour again.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ColorInputs {
    pub bindings: Vec<ColorBinding>,
    /// The parameter's own colour: what it had before the tracks took over,
    /// then each pick / OSC / cue since. Back when the last track goes.
    #[serde(skip_serializing_if = "Option::is_none")]
    own: Option<String>,
    /// [`Self::apply`] has run since the inputs were made or loaded (runtime).
    #[serde(rename = "rt_started", skip_serializing_if = "skip_runtime")]
    started: bool,
    /// What this pass wrote last (runtime).
    #[serde(rename = "rt_last", skip_serializing_if = "skip_runtime")]
    last: Option<String>,
    /// The binding that sets the colour now; None = the own colour (runtime).
    #[serde(rename = "rt_active", skip_serializing_if = "skip_runtime")]
    active: Option<usize>,
}

/// One colour track a colour parameter follows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColorBinding {
    pub signal: Id,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Colour last frame (runtime).
    #[serde(default, rename = "rt_in", skip_serializing_if = "skip_runtime")]
    last_in: Option<[f32; 4]>,
}

impl ColorInputs {
    /// Inputs that take part (enabled bindings).
    pub fn is_active(&self) -> bool {
        self.bindings.iter().any(|b| b.enabled)
    }

    /// The binding that sets the colour now (None = the own colour).
    pub fn active(&self) -> Option<usize> {
        self.active
    }

    /// Bind colour track `signal`; `false` if it's bound already.
    pub fn bind(&mut self, signal: Id) -> bool {
        if self.bindings.iter().any(|b| b.signal == signal) {
            return false;
        }
        self.bindings.push(ColorBinding {
            signal,
            enabled: true,
            last_in: None,
        });
        true
    }

    /// Unbind `signal` (None: all); true if any went. Use
    /// [`crate::param::ColorParam::unbind_input`] to put the own colour back.
    pub fn unbind(&mut self, signal: Option<Id>) -> bool {
        let before = self.bindings.len();
        self.bindings.retain(|b| signal.is_some_and(|s| s != b.signal));
        self.active = None;
        self.bindings.len() != before
    }

    /// The parameter's own colour (see [`Self::own`]); `None` before the
    /// first frame with inputs.
    pub fn own_colour(&self) -> Option<&str> {
        self.own.as_deref()
    }

    /// The colour for this frame, given the parameter's colour now.
    /// `None`: leave it as it is.
    pub fn apply(&mut self, value: &str, frame: &SignalFrame) -> Option<String> {
        let started = std::mem::replace(&mut self.started, true);
        if !started && self.own.is_none() {
            // The first frame: the colour from before the tracks.
            self.own = Some(value.to_owned());
        } else if started && self.last.as_deref() != Some(value) {
            self.own = Some(value.to_owned());
        }
        if self.last.as_deref() != Some(value) {
            // Changed by something else: the own colour leads.
            self.active = None;
        }
        for (k, b) in self.bindings.iter_mut().enumerate() {
            if !b.enabled {
                continue;
            }
            let Some(c) = frame.colour(b.signal) else {
                b.last_in = None;
                continue;
            };
            if b.last_in != Some(c) {
                self.active = Some(k);
            }
            b.last_in = Some(c);
        }
        let c = self.bindings.get(self.active?)?.last_in?;
        let text = crate::effects::format_color(c);
        self.last = Some(text.clone());
        (text != value).then_some(text)
    }
}

impl crate::param::ColorParam {
    /// Follow the bound colour tracks for this frame.
    pub fn drive_step(&mut self, i: &Inputs) {
        if let (Some(inp), Some(frame)) = (&mut self.inputs, i.signals)
            && inp.is_active()
            && let Some(v) = inp.apply(&self.value, frame)
        {
            self.value = v;
        }
    }

    /// Has enabled bound colour tracks.
    pub fn has_inputs(&self) -> bool {
        self.inputs.as_ref().is_some_and(|i| i.is_active())
    }

    /// Unbind colour track `signal` (`None`: all). When no enabled track is
    /// left, the colour goes back to the own one (from before the tracks, or
    /// the last pick / OSC / cue since); with none left at all the inputs go.
    /// True if any went.
    pub fn unbind_input(&mut self, signal: Option<Id>) -> bool {
        let was_active = self.has_inputs();
        let Some(inp) = &mut self.inputs else { return false };
        let own = inp.own_colour().map(str::to_owned);
        let gone = inp.unbind(signal);
        if inp.bindings.is_empty() {
            self.inputs = None;
        }
        if was_active
            && !self.has_inputs()
            && let Some(c) = own
        {
            self.value = c;
        }
        gone
    }
}

/// How a parameter's inputs combine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Combine {
    #[default]
    LastChanged,
    Add,
    Multiply,
    Max,
    Min,
}

impl Combine {
    pub const ALL: [(Combine, &'static str); 5] = [
        (Combine::LastChanged, "Last Changed"),
        (Combine::Add, "Add"),
        (Combine::Multiply, "Multiply"),
        (Combine::Max, "Max"),
        (Combine::Min, "Min"),
    ];

    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|(c, _)| *c == self).map_or("?", |(_, n)| n)
    }
}

/// A parameter's bound signals (stored boxed on [`crate::RangeParam`]).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ParamInputs {
    pub bindings: Vec<Binding>,
    pub combine: Combine,
    /// The parameter's own value: what it had before the inputs took over,
    /// then each change by a hand, OSC / MIDI, a cue or its drive. Saved, so
    /// Add / Multiply / Max / Min and [`crate::RangeParam::remove_inputs`]
    /// still know it after a reload.
    #[serde(skip_serializing_if = "Option::is_none")]
    own: Option<f64>,
    #[serde(rename = "rt_state", skip_serializing_if = "skip_runtime")]
    state: State,
}

/// What the last frame left (runtime).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    /// Value this pass wrote last frame (`None`: not run since the inputs
    /// were made or loaded).
    last_out: Option<f64>,
    /// Last Changed: binding index that moved last; `None` = the own value.
    active: Option<usize>,
}

fn yes() -> bool {
    true
}

/// One bound signal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Binding {
    /// Signal node id ([`super::SignalNode::id`]).
    pub signal: Id,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub transform: Transform,
    #[serde(default, rename = "rt", skip_serializing_if = "skip_runtime")]
    rt: BindState,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
struct BindState {
    /// Signal value taken last frame (after the dead band).
    last_in: Option<f64>,
    /// Output last frame (param units, after smoothing).
    out: Option<f64>,
}

fn one() -> f64 {
    1.0
}

/// How a signal becomes a parameter value. Applied in this order: curve,
/// invert, steps, sub-range (→ parameter units), formula, smoothing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transform {
    /// Shape 0..1 → 0..1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curve: Option<Envelope>,
    #[serde(default)]
    pub invert: bool,
    /// Quantise 0..1 to this many levels (0 or 1 = off).
    #[serde(default)]
    pub steps: u32,
    /// Part of the parameter's range the signal's 0..1 covers. A range other
    /// than the full one is also a limit: signals outside 0..1 stop at it.
    #[serde(default)]
    pub lo: f64,
    #[serde(default = "one")]
    pub hi: f64,
    /// Formula in parameter units: `$VAL` is the value so far, `$MIN` /
    /// `$MAX` the parameter's range (also `$BEATS $TEMPO $DT`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub formula: Option<String>,
    /// Smoothing time constant, seconds (0 = off).
    #[serde(default)]
    pub smooth: f64,
    /// Signal changes smaller than this (0..1) are ignored.
    #[serde(default)]
    pub deadband: f64,
    #[serde(skip)]
    compiled: Compiled,
}

impl Default for Transform {
    fn default() -> Self {
        Self {
            curve: None,
            invert: false,
            steps: 0,
            lo: 0.0,
            hi: 1.0,
            formula: None,
            smooth: 0.0,
            deadband: 0.0,
            compiled: Compiled::default(),
        }
    }
}

/// The transform formula, compiled when its text changes (runtime; never
/// part of equality).
#[derive(Debug, Clone, Default)]
struct Compiled(Option<(String, Option<Program>)>);

impl PartialEq for Compiled {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// `v` as 0..1 of `min..max`; `None` when the range is empty.
fn fraction(v: f64, min: f64, max: f64) -> Option<f64> {
    let u = (v - min) / (max - min);
    u.is_finite().then(|| u.clamp(0.0, 1.0))
}

impl Transform {
    /// Can `formula` be used here? Binding formulas work in parameter units
    /// and can't read other signals (make a Formula signal for that).
    pub fn check_formula(formula: &str) -> Result<(), String> {
        let p = Program::compile(formula).map_err(|e| e.to_string())?;
        match p.refs().first() {
            Some(r) => Err(format!(
                "'{r}': an input's formula can't read signals (use $VAL, $MIN, $MAX), make a Formula signal for that"
            )),
            None => Ok(()),
        }
    }

    /// Covers something else than the parameter's full range.
    pub fn has_range(&self) -> bool {
        (self.lo, self.hi) != (0.0, 1.0)
    }

    /// Where the signal's 0 and 1 land, in the units of a `min..max` parameter.
    pub fn range_in(&self, min: f64, max: f64) -> (f64, f64) {
        let at = |u: f64| min + u * (max - min);
        (at(self.lo), at(self.hi))
    }

    /// Put the signal's 0 at `v` (parameter units, kept inside `min..max`).
    /// Moving it past the upper end takes that along.
    pub fn set_low(&mut self, v: f64, min: f64, max: f64) {
        if let Some(u) = fraction(v, min, max) {
            // A range saved upside down stays that way.
            if self.lo <= self.hi {
                self.hi = self.hi.max(u);
            }
            self.lo = u;
        }
    }

    /// Put the signal's 1 at `v`, like [`Self::set_low`].
    pub fn set_high(&mut self, v: f64, min: f64, max: f64) {
        if let Some(u) = fraction(v, min, max) {
            if self.lo <= self.hi {
                self.lo = self.lo.min(u);
            }
            self.hi = u;
        }
    }

    /// The signal's value `s` in parameter units `min..max`, before smoothing.
    fn map(&mut self, s: f64, min: f64, max: f64, i: &Inputs) -> f64 {
        let mut u = s;
        if let Some(c) = &self.curve {
            u = c.eval(u.clamp(0.0, 1.0));
        }
        if self.invert {
            u = 1.0 - u;
        }
        if self.steps >= 2 {
            let n = (self.steps - 1) as f64;
            u = (u.clamp(0.0, 1.0) * n).round() / n;
        }
        if self.has_range() {
            u = u.clamp(0.0, 1.0);
        }
        let u = self.lo + u * (self.hi - self.lo);
        let mut v = min + u * (max - min);
        if let Some(f) = &self.formula {
            if self.compiled.0.as_ref().is_none_or(|(src, _)| src != f) {
                let p = Program::compile(f).ok().filter(|p| p.refs().is_empty());
                self.compiled.0 = Some((f.clone(), p));
            }
            if let Some((_, Some(p))) = &self.compiled.0 {
                let env = Env {
                    val: v,
                    min,
                    max,
                    beats: i.beats,
                    tempo: i.tempo,
                    dt: i.dt,
                };
                v = p.eval(&env, &[]);
            }
        }
        v
    }
}

impl Binding {
    pub fn new(signal: Id) -> Self {
        Self {
            signal,
            enabled: true,
            transform: Transform::default(),
            rt: BindState::default(),
        }
    }

    /// Output last frame, in parameter units (for the panel's meter).
    pub fn last_out(&self) -> Option<f64> {
        self.rt.out
    }

    /// This frame's output and whether it moved; `None` when the signal is
    /// missing (deleted, or no frame yet).
    fn step(&mut self, frame: &SignalFrame, min: f64, max: f64, i: &Inputs, eps: f64) -> Option<(f64, bool)> {
        let mut s = frame.get(self.signal)?;
        if let Some(last) = self.rt.last_in
            && (s - last).abs() < self.transform.deadband
        {
            s = last;
        }
        self.rt.last_in = Some(s);
        let target = self.transform.map(s, min, max, i);
        let out = match self.rt.out {
            Some(prev) if self.transform.smooth > 0.0 => {
                let k = 1.0 - (-i.dt.max(0.0) / self.transform.smooth).exp();
                prev + (target - prev) * k
            }
            _ => target,
        };
        let moved = self.rt.out.is_none_or(|prev| (out - prev).abs() > eps);
        self.rt.out = Some(out);
        Some((out, moved))
    }
}

impl ParamInputs {
    /// Inputs that take part (enabled bindings).
    pub fn is_active(&self) -> bool {
        self.bindings.iter().any(|b| b.enabled)
    }

    /// Binding index that sets the value now (Last Changed); `None` = the
    /// parameter's own value.
    pub fn active(&self) -> Option<usize> {
        self.state.active
    }

    /// Bind `signal` (it takes over at once); `false` if it's bound already.
    pub fn bind(&mut self, signal: Id) -> bool {
        if self.bindings.iter().any(|b| b.signal == signal) {
            return false;
        }
        self.bindings.push(Binding::new(signal));
        true
    }

    /// Unbind `signal` (`None`: all); true if any went. Last Changed keeps
    /// following the input that leads, if it stays. Use
    /// [`crate::RangeParam::unbind_input`] to put the own value back.
    pub fn unbind(&mut self, signal: Option<Id>) -> bool {
        let leads = self.state.active.and_then(|k| self.bindings.get(k)).map(|b| b.signal);
        let n = self.bindings.len();
        self.bindings.retain(|b| signal.is_some_and(|s| s != b.signal));
        self.state.active = leads.and_then(|id| self.bindings.iter().position(|b| b.signal == id));
        self.bindings.len() != n
    }

    /// The parameter's own value (see [`Self::own`]); `None` before the first
    /// frame with inputs.
    pub fn own_value(&self) -> Option<f64> {
        self.own
    }

    /// The value for this frame. `value` is the parameter's value now: what
    /// this pass wrote last frame unless something else (hand, OSC, drive…)
    /// changed it since.
    pub fn apply(&mut self, min: f64, max: f64, value: f64, i: &Inputs) -> f64 {
        let Some(frame) = i.signals else {
            return value;
        };
        let eps = (max - min).abs() * 1e-9 + 1e-12;
        let st = self.state;
        let before = self.own;
        let own = match (st.last_out, before) {
            // Loaded with its own value: that, not the value saved with what the inputs made of it.
            (None, Some(o)) => o,
            // The own value moved if it isn't what this pass wrote.
            (Some(o), Some(b)) if (value - o).abs() <= eps => b,
            _ => value,
        };
        let own_moved = before.is_none_or(|o| (own - o).abs() > eps);
        let mut active = st.active;
        if own_moved {
            active = None;
        }
        let mut outs: Vec<(usize, f64)> = Vec::with_capacity(self.bindings.len());
        for (k, b) in self.bindings.iter_mut().enumerate() {
            if !b.enabled {
                continue;
            }
            if let Some((v, moved)) = b.step(frame, min, max, i, eps) {
                if moved {
                    active = Some(k);
                }
                outs.push((k, v));
            }
        }
        let span = max - min;
        let out = match self.combine {
            Combine::LastChanged => active
                .and_then(|k| outs.iter().find(|(j, _)| *j == k))
                .map_or(own, |(_, v)| *v),
            Combine::Add => own + outs.iter().map(|(_, v)| v - min).sum::<f64>(),
            Combine::Multiply => {
                let f: f64 = outs
                    .iter()
                    .map(|(_, v)| if span.abs() > 0.0 { (v - min) / span } else { 0.0 })
                    .product();
                min + (own - min) * f
            }
            Combine::Max => outs.iter().map(|(_, v)| *v).fold(own, f64::max),
            Combine::Min => outs.iter().map(|(_, v)| *v).fold(own, f64::min),
        };
        let (lo, hi) = if min <= max { (min, max) } else { (max, min) };
        let out = out.clamp(lo, hi);
        // Last Changed keeps pointing at a binding only while it's there.
        if active.is_some_and(|k| !outs.iter().any(|(j, _)| *j == k)) {
            active = None;
        }
        self.own = Some(own);
        self.state = State {
            last_out: Some(out),
            active,
        };
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drive::Source;
    use crate::id::IdGen;
    use crate::model::Composition;
    use crate::param::RangeParam;
    use crate::signal::{SignalCtx, Signals};

    /// A bus with two hand-set signals, and a 0..100 parameter.
    struct Rig {
        ids: IdGen,
        bus: Signals,
        a: Id,
        b: Id,
        p: RangeParam,
    }

    impl Rig {
        fn new() -> Self {
            let mut ids = IdGen::new();
            let mut bus = Signals::default();
            let a = bus.add_value(&mut ids, 0.0);
            let b = bus.add_value(&mut ids, 0.0);
            let p = RangeParam::new(ids.alloc(), 0.0, 100.0, 50.0);
            Self { ids, bus, a, b, p }
        }

        fn set(&mut self, id: Id, v: f64) {
            self.bus.set_value(id, v);
        }

        fn inputs(&mut self) -> &mut ParamInputs {
            self.p.inputs.get_or_insert_with(Default::default)
        }

        /// One frame of `dt` seconds; the parameter's value after it.
        fn frame(&mut self, dt: f64) -> f64 {
            let f = self.bus.step(&SignalCtx {
                dt,
                ..SignalCtx::default()
            });
            let i = Inputs {
                dt,
                signals: Some(&f),
                ..Inputs::default()
            };
            self.p.drive_step(&i);
            self.p.value
        }
    }

    #[test]
    fn last_changed_follows_whatever_moved_last() {
        let mut r = Rig::new();
        r.set(r.a, 0.2);
        r.set(r.b, 0.9);
        let (a, b) = (r.a, r.b);
        r.inputs().bind(a);
        assert_eq!(r.frame(0.016), 20.0, "a new input takes over");
        r.inputs().bind(b);
        assert_eq!(r.frame(0.016), 90.0);
        r.set(a, 0.3);
        assert_eq!(r.frame(0.016), 30.0, "a moved");
        assert_eq!(r.p.inputs.as_ref().unwrap().active(), Some(0));
        assert_eq!(r.frame(0.016), 30.0, "nothing moved: holds");
        // A hand move (or OSC, a cue…) wins until a signal moves.
        r.p.set(75.0);
        assert_eq!(r.frame(0.016), 75.0);
        assert_eq!(r.p.inputs.as_ref().unwrap().active(), None);
        assert_eq!(r.frame(0.016), 75.0);
        r.set(b, 0.1);
        assert_eq!(r.frame(0.016), 10.0);
        // Disabling the active input hands back the own value.
        r.inputs().bindings[1].enabled = false;
        assert_eq!(r.frame(0.016), 75.0);
    }

    #[test]
    fn combine_modes() {
        let mut r = Rig::new();
        r.set(r.a, 0.2);
        r.set(r.b, 0.1);
        let (a, b) = (r.a, r.b);
        r.inputs().bind(a);
        r.inputs().bind(b);
        let mut run = |c: Combine, own: f64| {
            r.inputs().combine = c;
            r.p.set(own);
            r.frame(0.016)
        };
        assert_eq!(run(Combine::Add, 50.0), 80.0, "50 + 20 + 10");
        assert_eq!(run(Combine::Add, 90.0), 100.0, "clamped");
        assert!((run(Combine::Multiply, 50.0) - 1.0).abs() < 1e-9, "50 × 0.2 × 0.1");
        assert_eq!(run(Combine::Max, 15.0), 20.0);
        assert_eq!(run(Combine::Min, 15.0), 10.0);
        // The own value stays the base while the signals move.
        r.inputs().combine = Combine::Add;
        r.p.set(40.0);
        assert_eq!(r.frame(0.016), 70.0);
        r.set(a, 0.5);
        assert_eq!(r.frame(0.016), 100.0, "40 + 50 + 10, clamped");
        r.set(a, 0.0);
        assert_eq!(r.frame(0.016), 50.0, "not 100 + 10: the base is still 40");
    }

    #[test]
    fn range_in_parameter_units() {
        // Like Scale: 0..1000.
        let mut t = Transform::default();
        assert_eq!(t.range_in(0.0, 1000.0), (0.0, 1000.0));
        t.set_low(50.0, 0.0, 1000.0);
        t.set_high(200.0, 0.0, 1000.0);
        assert_eq!((t.lo, t.hi), (0.05, 0.2));
        assert_eq!(t.range_in(0.0, 1000.0), (50.0, 200.0));
        // One end pushes the other, and both stay inside the parameter.
        t.set_low(500.0, 0.0, 1000.0);
        assert_eq!(t.range_in(0.0, 1000.0), (500.0, 500.0));
        t.set_high(-20.0, 0.0, 1000.0);
        assert_eq!((t.lo, t.hi), (0.0, 0.0));
        // A parameter that starts below 0.
        t.set_high(45.0, -180.0, 180.0);
        assert_eq!(t.range_in(-180.0, 180.0), (-180.0, 45.0));
        // Saved upside down: an end moves alone.
        let mut down = Transform {
            lo: 0.8,
            hi: 0.2,
            ..Transform::default()
        };
        down.set_low(90.0, 0.0, 100.0);
        assert_eq!((down.lo, down.hi), (0.9, 0.2));
        // An empty parameter range changes nothing.
        let before = down.clone();
        down.set_high(5.0, 5.0, 5.0);
        assert_eq!(down, before);
    }

    #[test]
    fn a_set_range_is_a_limit() {
        let mut r = Rig::new();
        let id = r.bus.add(
            &mut r.ids,
            crate::signal::NodeKind::Expr {
                formula: "$BEATS * 0 + 3".into(),
            },
        );
        r.inputs().bind(id);
        r.inputs().bindings[0].transform.set_high(20.0, 0.0, 100.0);
        assert_eq!(r.frame(0.016), 20.0, "a formula's 3 stops at the max");
    }

    #[test]
    fn transforms() {
        let mut r = Rig::new();
        let a = r.a;
        r.inputs().bind(a);
        let mut out = |t: Transform, s: f64| {
            r.inputs().bindings[0].transform = t;
            r.inputs().bindings[0].rt = BindState::default();
            r.set(a, s);
            r.frame(0.016)
        };
        assert_eq!(
            out(
                Transform {
                    invert: true,
                    ..Transform::default()
                },
                0.25
            ),
            75.0
        );
        assert_eq!(
            out(
                Transform {
                    lo: 0.5,
                    hi: 0.75,
                    ..Transform::default()
                },
                0.5
            ),
            62.5,
            "sub-range"
        );
        assert_eq!(
            out(
                Transform {
                    steps: 3,
                    ..Transform::default()
                },
                0.3
            ),
            50.0,
            "levels 0, 0.5, 1"
        );
        let mut steep = Envelope::default();
        steep.points[1].y = 0.5;
        assert_eq!(
            out(
                Transform {
                    curve: Some(steep),
                    ..Transform::default()
                },
                1.0
            ),
            50.0,
            "curve"
        );
        assert_eq!(
            out(
                Transform {
                    formula: Some("$MAX - $VAL / 2".into()),
                    ..Transform::default()
                },
                0.4
            ),
            80.0,
            "formula in param units"
        );
        assert_eq!(
            out(
                Transform {
                    formula: Some("1 +".into()),
                    ..Transform::default()
                },
                0.4
            ),
            40.0,
            "a broken formula is skipped"
        );
    }

    #[test]
    fn smoothing_and_dead_band() {
        let mut r = Rig::new();
        let a = r.a;
        r.inputs().bind(a);
        r.inputs().bindings[0].transform.smooth = 0.1;
        assert_eq!(r.frame(0.016), 0.0);
        r.set(a, 1.0);
        let first = r.frame(0.1);
        assert!(
            (first - 100.0 * (1.0 - (-1.0f64).exp())).abs() < 1e-9,
            "one time constant: {first}"
        );
        for _ in 0..100 {
            r.frame(0.1);
        }
        assert!((r.p.value - 100.0).abs() < 1e-3, "settles");
        // Dead band: small wobbles don't move (or take over) the parameter.
        let b = r.b;
        r.inputs().bindings[0].transform.smooth = 0.0;
        r.inputs().bindings[0].transform.deadband = 0.05;
        r.inputs().bind(b);
        r.set(b, 0.4);
        assert_eq!(r.frame(0.016), 40.0);
        r.set(a, 0.98);
        assert_eq!(r.frame(0.016), 40.0, "a wobbled inside the dead band");
        r.set(a, 0.5);
        assert_eq!(r.frame(0.016), 50.0);
    }

    #[test]
    fn drive_counts_as_the_own_value() {
        let mut r = Rig::new();
        r.set(r.a, 0.1);
        let a = r.a;
        r.p.set_source(Source::Timeline);
        r.inputs().bind(a);
        // Bound signal took over on the first frame; the drive moves every
        // frame after, so it wins from then on (Last Changed).
        r.frame(0.016);
        let v = r.frame(0.016);
        assert_ne!(v, 10.0);
        assert_eq!(r.p.inputs.as_ref().unwrap().active(), None);
        // With Max the signal still lifts it.
        r.inputs().combine = Combine::Max;
        r.set(a, 1.0);
        assert_eq!(r.frame(0.016), 100.0);
    }

    #[test]
    fn missing_signals_and_no_frame() {
        let mut r = Rig::new();
        r.set(r.a, 0.3);
        let a = r.a;
        r.inputs().bind(a);
        assert!(!r.inputs().bind(a), "bound once");
        assert_eq!(r.frame(0.016), 30.0);
        assert!(r.bus.remove(a));
        assert_eq!(r.frame(0.016), 50.0, "deleted signal: back to the own value");
        // Without a signal frame (e.g. a render) nothing changes.
        let i = Inputs::default();
        r.p.set(12.0);
        r.p.drive_step(&i);
        assert_eq!(r.p.value, 12.0);
        let _ = &mut r.ids;
    }

    #[test]
    fn formulas_that_read_signals_are_refused() {
        assert!(Transform::check_formula("$VAL * 2").is_ok());
        assert!(
            Transform::check_formula("$VAL * lfo")
                .unwrap_err()
                .contains("Formula signal")
        );
        assert!(Transform::check_formula("(").is_err());
    }

    #[test]
    fn saved_but_runtime_isnt_and_animation_isnt_an_edit() {
        let mut c = Composition::new("T", 1, 1);
        let s = c.signals.add_value(&mut c.ids, 0.5);
        let plain = serde_json::to_string(&c.layers[0].master).unwrap();
        assert!(!plain.contains("inputs"), "no inputs, no field (REST shape)");
        let mut h = crate::history::History::default();
        h.reset(&c);
        c.layers[0].master.inputs.get_or_insert_with(Default::default).bind(s);
        assert!(h.commit(&c), "binding is an edit");
        let f = c.signals.step(&SignalCtx::default());
        c.drive(&crate::drive::DriveFrame {
            signals: Some(&f),
            ..Default::default()
        });
        assert_eq!(c.layers[0].master.value, 0.5, "layer master follows the signal");
        assert!(!h.commit(&c), "the moving value isn't an edit");
        let json = serde_json::to_string(&c).unwrap();
        assert!(
            !json.contains("rt_state") && !json.contains("\"rt\""),
            "runtime not saved"
        );
        let back: Composition = serde_json::from_str(&json).unwrap();
        assert_eq!(back.layers[0].master.inputs.as_ref().unwrap().bindings[0].signal, s);
    }

    /// Remove all inputs: the value from before them comes back.
    #[test]
    fn removing_inputs_restores_the_value_from_before() {
        let mut r = Rig::new();
        r.set(r.a, 0.2);
        let a = r.a;
        r.inputs().bind(a);
        assert_eq!(r.frame(0.016), 20.0);
        r.set(a, 0.9);
        assert_eq!(r.frame(0.016), 90.0);
        assert!(r.p.remove_inputs());
        assert_eq!(r.p.value, 50.0, "back to before the input");
        assert!(r.p.inputs.is_none());
        assert_eq!(r.frame(0.016), 50.0, "and stays");
        assert!(!r.p.remove_inputs(), "nothing left to remove");
    }

    /// A hand move while bound is the newer own value: that one comes back.
    #[test]
    fn removing_inputs_keeps_the_last_hand_move() {
        let mut r = Rig::new();
        r.set(r.a, 0.2);
        let a = r.a;
        r.inputs().bind(a);
        r.frame(0.016);
        r.p.set(75.0);
        assert_eq!(r.frame(0.016), 75.0);
        r.set(a, 0.4);
        assert_eq!(r.frame(0.016), 40.0);
        r.p.remove_inputs();
        assert_eq!(r.p.value, 75.0);
    }

    /// Unbinding one of two keeps the other driving; the last one going
    /// restores the value. Every path (panels, REST) unbinds through here.
    #[test]
    fn the_last_unbind_restores_the_value() {
        let mut r = Rig::new();
        r.set(r.a, 0.2);
        r.set(r.b, 0.9);
        let (a, b) = (r.a, r.b);
        r.inputs().bind(a);
        r.inputs().bind(b);
        assert_eq!(r.frame(0.016), 90.0);
        assert!(r.p.unbind_input(Some(b)));
        assert_eq!(r.p.value, 90.0, "a is still bound: no jump yet");
        assert_eq!(
            r.frame(0.016),
            50.0,
            "Last Changed: b led; the own value leads now, as when b is switched off"
        );
        r.set(a, 0.3);
        assert_eq!(r.frame(0.016), 30.0);
        assert!(!r.p.unbind_input(Some(b)), "gone already");
        assert!(r.p.remove_input_at(0));
        assert_eq!(r.p.value, 50.0);
        assert!(r.p.inputs.is_none());
        // Unbinding one that doesn't lead keeps the leader (its place moves up).
        r.inputs().bind(b);
        r.inputs().bind(a);
        r.set(a, 0.6);
        assert_eq!(r.frame(0.016), 60.0);
        r.p.unbind_input(Some(b));
        assert_eq!(r.frame(0.016), 60.0, "a still leads");
        r.p.remove_inputs();
        // Unbind everything at once.
        r.inputs().bind(a);
        r.inputs().bind(b);
        r.frame(0.016);
        assert!(r.p.unbind_input(None));
        assert_eq!(r.p.value, 50.0);
    }

    /// Disabled inputs don't drive: removing them leaves the value alone.
    #[test]
    fn removing_disabled_inputs_keeps_the_value() {
        let mut r = Rig::new();
        r.set(r.a, 0.2);
        let a = r.a;
        r.inputs().bind(a);
        r.frame(0.016);
        r.inputs().bindings[0].enabled = false;
        r.p.set(60.0);
        r.frame(0.016);
        r.p.remove_inputs();
        assert_eq!(r.p.value, 60.0);
    }

    /// The own value is saved: after a reload it still comes back, and Add
    /// still adds to it (not to the value saved with the signal in it).
    #[test]
    fn the_own_value_survives_a_reload() {
        let mut r = Rig::new();
        r.set(r.a, 0.2);
        let a = r.a;
        r.inputs().bind(a);
        r.frame(0.016);
        let json = serde_json::to_string(&r.p).unwrap();
        assert!(json.contains("\"own\":50"), "{json}");
        r.p = serde_json::from_str(&json).unwrap();
        assert_eq!(r.p.value, 20.0);
        assert_eq!(r.frame(0.016), 20.0, "Last Changed: the signal still shows");
        r.p.remove_inputs();
        assert_eq!(r.p.value, 50.0);

        let mut r = Rig::new();
        r.set(r.a, 0.2);
        let a = r.a;
        r.inputs().bind(a);
        r.inputs().combine = Combine::Add;
        assert_eq!(r.frame(0.016), 70.0);
        r.p = serde_json::from_str(&serde_json::to_string(&r.p).unwrap()).unwrap();
        assert_eq!(r.frame(0.016), 70.0, "50 + 20, not 70 + 20");
    }

    /// P menu › Basic drops the inputs and the animation: the value from
    /// before both comes back, whichever came first.
    #[test]
    fn basic_restores_the_value_from_before_inputs_and_drive() {
        for drive_first in [false, true] {
            let mut r = Rig::new();
            r.set(r.a, 0.2);
            let a = r.a;
            if drive_first {
                r.p.set_source(Source::BpmSync);
                r.frame(0.016);
            }
            r.inputs().bind(a);
            r.frame(0.016);
            if !drive_first {
                r.p.set_source(Source::BpmSync);
                r.frame(0.016);
            }
            r.p.remove_inputs();
            r.p.set_source(Source::Basic);
            assert_eq!(r.p.value, 50.0, "drive first: {drive_first}");
        }
    }

    /// Calculate…: another signal (a Math signal) takes an input's place,
    /// with its settings; nothing jumps.
    #[test]
    fn an_input_is_replaced_in_place() {
        let mut r = Rig::new();
        r.set(r.a, 0.2);
        r.set(r.b, 0.2);
        let (a, b) = (r.a, r.b);
        r.inputs().bind(a);
        r.inputs().bindings[0].transform.invert = true;
        assert_eq!(r.frame(0.016), 80.0);
        assert!(r.p.replace_input(a, b));
        assert_eq!(r.p.value, 80.0, "no jump");
        assert_eq!(r.p.inputs.as_ref().unwrap().bindings[0].signal, b);
        assert!(
            r.p.inputs.as_ref().unwrap().bindings[0].transform.invert,
            "settings kept"
        );
        assert_eq!(r.frame(0.016), 80.0, "b through the same settings");
        r.set(b, 0.6);
        assert_eq!(r.frame(0.016), 40.0);
        assert!(!r.p.replace_input(a, b), "a isn't bound any more");
        assert!(!r.p.replace_input(b, b), "b is bound already");
        // The own value from before the inputs is still the one that comes back.
        r.p.remove_inputs();
        assert_eq!(r.p.value, 50.0);
    }
}

//! Math signals: a chain of simple steps on another signal (add, multiply,
//! smooth…), picked from a list instead of written as a formula. Each step
//! works on the result of the one before it, top to bottom, and its operand
//! is a number or a signal. Signals are kept by id, so renaming them is
//! fine.

use serde::{Deserialize, Serialize};

use crate::id::Id;

/// Most steps in one chain.
pub const MAX_STEPS: usize = 32;

/// What a step does to the value `x` so far, with its operand `n`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Op {
    Add,
    Subtract,
    Multiply,
    Divide,
    Average,
    Highest,
    Lowest,
    Power,
    Invert,
    Absolute,
    Wrap,
    Limit,
    Steps,
    Above,
    Smooth,
    Fall,
}

impl Op {
    pub const ALL: [(Op, &'static str); 16] = [
        (Op::Add, "Add"),
        (Op::Subtract, "Subtract"),
        (Op::Multiply, "Multiply"),
        (Op::Divide, "Divide"),
        (Op::Average, "Average"),
        (Op::Highest, "Highest"),
        (Op::Lowest, "Lowest"),
        (Op::Power, "Power"),
        (Op::Invert, "Invert"),
        (Op::Absolute, "Absolute"),
        (Op::Wrap, "Wrap"),
        (Op::Limit, "Limit"),
        (Op::Steps, "Steps"),
        (Op::Above, "Above"),
        (Op::Smooth, "Smooth"),
        (Op::Fall, "Fall"),
    ];

    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|(o, _)| *o == self).map_or("?", |(_, n)| n)
    }

    /// Whether it works with a number or a second signal.
    pub fn takes_operand(self) -> bool {
        !matches!(self, Op::Invert | Op::Absolute | Op::Wrap | Op::Limit)
    }

    /// The number a new step starts with. Plain arithmetic changes nothing
    /// until it's set.
    pub fn start(self) -> f64 {
        match self {
            Op::Multiply | Op::Divide | Op::Power | Op::Lowest => 1.0,
            Op::Average | Op::Above => 0.5,
            Op::Steps => 4.0,
            Op::Smooth => 0.1,
            Op::Fall => 1.0,
            _ => 0.0,
        }
    }

    /// The result, without [`Op::Smooth`] and [`Op::Fall`], which need time
    /// ([`Math::run`]).
    fn apply(self, x: f64, n: f64) -> f64 {
        match self {
            Op::Add => x + n,
            Op::Subtract => x - n,
            Op::Multiply => x * n,
            Op::Divide => x / n,
            Op::Average => (x + n) / 2.0,
            Op::Highest => x.max(n),
            Op::Lowest => x.min(n),
            Op::Power => x.powf(n),
            Op::Invert => 1.0 - x,
            Op::Absolute => x.abs(),
            Op::Wrap => x.rem_euclid(1.0),
            Op::Limit => x.clamp(0.0, 1.0),
            Op::Steps => {
                let n = n.round() - 1.0;
                if n >= 1.0 { (x * n).round() / n } else { x }
            }
            Op::Above => f64::from(u8::from(x >= n)),
            Op::Smooth | Op::Fall => x,
        }
    }
}

/// A number, or another signal.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Operand {
    Number(f64),
    Signal(Id),
}

impl Operand {
    pub fn signal(self) -> Option<Id> {
        match self {
            Operand::Signal(id) => Some(id),
            Operand::Number(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub op: Op,
    pub by: Operand,
    /// Off: passed over.
    #[serde(default = "yes")]
    pub on: bool,
}

fn yes() -> bool {
    true
}

impl Step {
    pub fn new(op: Op) -> Self {
        Self {
            op,
            by: Operand::Number(op.start()),
            on: true,
        }
    }

    /// Another operation; a number nobody changed becomes the new one's.
    pub fn set_op(&mut self, op: Op) {
        if self.by == Operand::Number(self.op.start()) {
            self.by = Operand::Number(op.start());
        }
        self.op = op;
    }

    /// The signal it reads now.
    fn reads(&self) -> Option<Id> {
        self.by.signal().filter(|_| self.on && self.op.takes_operand())
    }
}

/// The settings of a math signal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Math {
    /// What it starts with.
    pub from: Operand,
    #[serde(default)]
    pub steps: Vec<Step>,
}

impl Default for Math {
    fn default() -> Self {
        Self::of(Operand::Number(0.0))
    }
}

impl Math {
    pub fn of(from: Operand) -> Self {
        Self {
            from,
            steps: Vec::new(),
        }
    }

    /// The signals it reads: what it starts with, then per step (`None`:
    /// nothing to read there).
    pub fn reads(&self) -> impl Iterator<Item = Option<Id>> {
        std::iter::once(self.from.signal()).chain(self.steps.iter().map(Step::reads))
    }

    /// The start value and the result after each step. `read` holds the
    /// values of [`reads`](Self::reads), `before` the last frame's results
    /// (what Smooth and Fall go on from), `dt` the seconds since.
    pub(super) fn run(&self, read: &[f64], before: &[f64], dt: f64) -> Vec<f64> {
        let value = |k: usize, o: Operand| match o {
            Operand::Number(n) => n,
            Operand::Signal(_) => read.get(k).copied().unwrap_or(0.0),
        };
        let sane = |v: f64| if v.is_finite() { v } else { 0.0 };
        let mut x = sane(value(0, self.from));
        let mut out = Vec::with_capacity(self.steps.len() + 1);
        out.push(x);
        // Steps were added or removed: nothing to go on from.
        let before = (before.len() == self.steps.len() + 1).then_some(before);
        for (k, s) in self.steps.iter().enumerate() {
            if s.on {
                let n = value(k + 1, s.by);
                x = match (s.op, before) {
                    (Op::Smooth, Some(b)) if n > 1e-6 => b[k + 1] + (x - b[k + 1]) * (1.0 - (-dt.max(0.0) / n).exp()),
                    (Op::Fall, Some(b)) => crate::fft::fallen(b[k + 1], x, n, dt),
                    _ => s.op.apply(x, n),
                };
                x = sane(x);
            }
            out.push(x);
        }
        out
    }

    /// In one line, the signals called by `name`: "FFT Low × 2 − LFO 1".
    pub fn summary(&self, name: impl Fn(Id) -> String) -> String {
        let text = |o: Operand| match o {
            Operand::Number(n) => format!("{}", (n * 1000.0).round() / 1000.0),
            Operand::Signal(id) => name(id),
        };
        let mut t = text(self.from);
        for s in self.steps.iter().filter(|s| s.on) {
            let n = text(s.by);
            t += &match s.op {
                Op::Add => format!(" + {n}"),
                Op::Subtract => format!(" − {n}"),
                Op::Multiply => format!(" × {n}"),
                Op::Divide => format!(" ÷ {n}"),
                Op::Smooth | Op::Fall => format!(" · {} {n} s", s.op.name().to_lowercase()),
                op if op.takes_operand() => format!(" · {} {n}", op.name().to_lowercase()),
                op => format!(" · {}", op.name().to_lowercase()),
            };
        }
        t
    }
}

#[cfg(test)]
mod tests {
    use super::super::{NodeKind, SignalCtx, Signals, fft_id};
    use super::*;
    use crate::fft::{TrackId, TrackLevels, Tracks};
    use crate::id::IdGen;

    fn step(op: Op, by: Operand) -> Step {
        Step { op, by, on: true }
    }

    fn math(s: &mut Signals, id: Id) -> &mut Math {
        match &mut s.node_mut(id).unwrap().kind {
            NodeKind::Math(m) => m,
            _ => unreachable!(),
        }
    }

    #[test]
    fn every_operation() {
        let of = |op, x, n| {
            let m = Math {
                from: Operand::Number(x),
                steps: vec![step(op, Operand::Number(n))],
            };
            m.run(&[], &[], 0.1)[1]
        };
        for (op, x, n, want) in [
            (Op::Add, 0.5, 0.25, 0.75),
            (Op::Subtract, 0.5, 0.75, -0.25),
            (Op::Multiply, 0.5, 3.0, 1.5),
            (Op::Divide, 0.5, 2.0, 0.25),
            (Op::Divide, 0.5, 0.0, 0.0),
            (Op::Average, 0.5, 1.0, 0.75),
            (Op::Highest, 0.5, 0.7, 0.7),
            (Op::Lowest, 0.5, 0.2, 0.2),
            (Op::Power, 0.5, 2.0, 0.25),
            (Op::Power, -0.5, 0.5, 0.0),
            (Op::Invert, 0.25, 9.0, 0.75),
            (Op::Absolute, -0.5, 9.0, 0.5),
            (Op::Wrap, 1.25, 9.0, 0.25),
            (Op::Wrap, -0.25, 9.0, 0.75),
            (Op::Limit, 1.5, 9.0, 1.0),
            (Op::Steps, 0.4, 3.0, 0.5),
            (Op::Steps, 0.4, 0.0, 0.4),
            (Op::Above, 0.5, 0.5, 1.0),
            (Op::Above, 0.4, 0.5, 0.0),
            (Op::Smooth, 0.4, 0.5, 0.4),
            (Op::Fall, 0.4, 0.5, 0.4),
        ] {
            assert!((of(op, x, n) - want).abs() < 1e-12, "{op:?} {x} {n}: {}", of(op, x, n));
        }
    }

    #[test]
    fn a_chain_on_an_fft_track() {
        let mut ids = IdGen::new();
        let mut s = Signals::default();
        let (tracks, mut levels) = (Tracks::default(), TrackLevels::default());
        let mut heard = crate::fft::SILENT;
        heard[3] = 0.25;
        levels.step(&tracks, &heard, 0.0);
        s.set_fft(&tracks, &levels);
        let low = Operand::Signal(fft_id(TrackId::Low));
        // Listed before the fader it reads.
        let m = s.add(&mut ids, NodeKind::Math(Box::new(Math::of(low))));
        let fader = s.add_value(&mut ids, 0.5);
        math(&mut s, m).steps = vec![
            step(Op::Multiply, Operand::Number(2.0)),
            step(Op::Add, Operand::Signal(fader)),
            Step {
                on: false,
                ..step(Op::Invert, Operand::Number(0.0))
            },
        ];
        assert_eq!(s.node(m).unwrap().name, "Math 1");
        let fr = s.step(&SignalCtx::default());
        assert_eq!(fr.get(m), Some(1.0));
        assert_eq!(s.node(m).unwrap().math_results(), [0.25, 0.5, 1.0, 1.0]);
        s.rename(fader, "Knob").unwrap();
        let text = math(&mut s, m).clone().summary(|id| s.name_of(id).unwrap());
        assert_eq!(text, "FFT Low × 2 + Knob");
        // Saved and read back.
        let back: Signals = serde_json::from_value(serde_json::to_value(&s).unwrap()).unwrap();
        assert_eq!(back.node(m).unwrap().kind, s.node(m).unwrap().kind);
        // A deleted signal: 0 and the reason; not while its step is off.
        s.remove(fader);
        assert_eq!(s.step(&SignalCtx::default()).get(m), Some(0.0));
        assert!(s.node(m).unwrap().error().unwrap().contains("deleted"));
        math(&mut s, m).steps[1].on = false;
        assert_eq!(s.step(&SignalCtx::default()).get(m), Some(0.5));
        assert!(s.node(m).unwrap().error().is_none());
    }

    #[test]
    fn it_cannot_read_itself() {
        let mut ids = IdGen::new();
        let mut s = Signals::default();
        let a = s.add(&mut ids, NodeKind::Math(Box::default()));
        let b = s.add(&mut ids, NodeKind::Math(Box::new(Math::of(Operand::Signal(a)))));
        let v = s.add_value(&mut ids, 0.5);
        let f = s.add(
            &mut ids,
            NodeKind::Expr {
                formula: "math_2 + 1".into(),
            },
        );
        assert_eq!(s.math_choices(a), [v, -1, -2, -3], "not itself, nor what reads it");
        assert_eq!(s.math_choices(b), [a, v, -1, -2, -3]);
        math(&mut s, a).from = Operand::Signal(f);
        s.step(&SignalCtx::default());
        assert!(s.node(a).unwrap().error().unwrap().contains("itself"));
    }

    #[test]
    fn smooth_and_fall_take_real_time() {
        let mut ids = IdGen::new();
        let mut s = Signals::default();
        let v = s.add_value(&mut ids, 0.0);
        let m = s.add(&mut ids, NodeKind::Math(Box::new(Math::of(Operand::Signal(v)))));
        math(&mut s, m).steps = vec![step(Op::Smooth, Operand::Number(0.1))];
        // At composition speed 0.
        let ctx = SignalCtx {
            wall_dt: Some(0.1),
            ..Default::default()
        };
        s.step(&ctx);
        s.set_value(v, 1.0);
        let one = s.step(&ctx).get(m).unwrap();
        assert!((one - 0.632).abs() < 0.001, "{one}");
        for _ in 0..20 {
            s.step(&ctx);
        }
        assert!(s.output(m).unwrap() > 0.999);
        // Fall: up at once, down over its time.
        math(&mut s, m).steps = vec![step(Op::Fall, Operand::Number(1.0))];
        assert_eq!(s.step(&ctx).get(m), Some(1.0));
        s.set_value(v, 0.0);
        assert!((s.step(&ctx).get(m).unwrap() - 0.9).abs() < 1e-9);
        s.set_value(v, 1.0);
        assert_eq!(s.step(&ctx).get(m), Some(1.0));
        // Off: at once.
        math(&mut s, m).steps[0].by = Operand::Number(0.0);
        s.set_value(v, 0.0);
        assert_eq!(s.step(&ctx).get(m), Some(0.0));
    }

    #[test]
    fn changing_the_operation() {
        let mut st = Step::new(Op::Add);
        st.set_op(Op::Multiply);
        assert_eq!(st.by, Operand::Number(1.0), "untouched: the new one's start");
        st.by = Operand::Number(3.0);
        st.set_op(Op::Divide);
        assert_eq!(st.by, Operand::Number(3.0));
    }
}

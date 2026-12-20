//! Signal bus: named values that producers publish once a frame and that
//! parameters (and later senders, panels, bins) read.
//!
//! A [`SignalNode`] is one producer: a hand-set value now, later LFOs, step
//! sequencers, a gesture looper, panel controls and formulas. Each has a
//! unique name (case, spaces and `_` ignored, like control addresses), so
//! formulas and `/composition/signals/<name>` can refer to it. Signals are
//! plain numbers, by convention 0..1 (formulas may leave that range).
//!
//! Saved in the composition ([`crate::Composition::signals`]); each node's
//! output this frame is runtime state and isn't saved.
//!
//! LFO nodes ([`NodeKind::Lfo`], [`lfo`]) make waves over seconds or beats.
//!
//! Formula nodes ([`NodeKind::Expr`], language in [`expr`]) read other
//! signals by name. Each frame they are evaluated after the nodes they read;
//! a formula that reads itself through others (a cycle), or names a signal
//! that doesn't exist, outputs 0 and reports why ([`SignalNode::error`]).

pub mod api;
pub mod expr;
pub mod inputs;
pub mod lfo;

use serde::{Deserialize, Serialize};

use self::expr::{Env, ExprError, Program};

use crate::control::{norm, skip_runtime};
use crate::id::{Id, IdGen};
use crate::param::RangeParam;

/// All signal nodes of a composition, in panel order. Saved as a plain list
/// of named nodes, so the control address walk finds a value node's
/// parameter at `/composition/signals/<name>/value`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Signals {
    pub nodes: Vec<SignalNode>,
}

/// One producer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SignalNode {
    pub id: Id,
    pub name: String,
    #[serde(flatten)]
    pub kind: NodeKind,
    /// Output this frame (not saved; kept through param round trips).
    #[serde(default, rename = "rt_out", skip_serializing_if = "skip_runtime")]
    pub out: f64,
    #[serde(skip)]
    rt: NodeRuntime,
}

/// Compiled formula and last error (runtime; never part of equality).
#[derive(Debug, Clone, Default)]
struct NodeRuntime {
    /// Source the program was compiled from, and the result.
    compiled: Option<(String, Result<Program, ExprError>)>,
    /// Signal node index per program ref, resolved this frame.
    deps: Vec<Option<usize>>,
    error: Option<String>,
}

impl PartialEq for NodeRuntime {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl SignalNode {
    /// Why this node outputs 0 instead of its formula (last frame), if so.
    pub fn error(&self) -> Option<&str> {
        self.rt.error.as_deref()
    }
}

/// What a node does. Tagged by `type` so new kinds can be added without
/// breaking older files.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum NodeKind {
    /// A value set by hand, or by OSC / MIDI / cues through its parameter
    /// (0..1, `/composition/signals/<name>/value`).
    Value { value: RangeParam },
    /// A formula over other signals ([`expr`]).
    Expr { formula: String },
    /// A wave over seconds or beats ([`lfo`]); its settings are parameters
    /// (`/composition/signals/<name>/length`, `phase`, `width`, `restart`).
    Lfo(Box<lfo::Lfo>),
}

impl NodeKind {
    /// A hand-set value node at `v` (0..1).
    pub fn value(ids: &mut IdGen, v: f64) -> Self {
        NodeKind::Value {
            value: RangeParam::new(ids.alloc(), 0.0, 1.0, v),
        }
    }

    /// Name stem for a new node of this kind ("Value 1", "Value 2"…).
    pub fn stem(&self) -> &'static str {
        match self {
            NodeKind::Value { .. } => "Value",
            NodeKind::Expr { .. } => "Formula",
            NodeKind::Lfo(_) => "LFO",
        }
    }
}

/// What nodes can read this frame.
#[derive(Debug, Clone, Copy, Default)]
pub struct SignalCtx<'a> {
    /// Seconds since the last frame.
    pub dt: f64,
    /// Composition beats (clock).
    pub beats: f64,
    /// Composition tempo (BPM).
    pub tempo: f64,
    /// Event parameters pressed since the last frame ([`crate::trigger`]).
    pub fired: &'a [Id],
}

/// Every node's output this frame, for parameters to read. Sorted by id.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SignalFrame {
    values: Vec<(Id, f64)>,
}

impl SignalFrame {
    /// Output of node `id` this frame.
    pub fn get(&self, id: Id) -> Option<f64> {
        self.values
            .binary_search_by_key(&id, |(i, _)| *i)
            .ok()
            .map(|k| self.values[k].1)
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    pub fn len(&self) -> usize {
        self.values.len()
    }
}

/// Why a name was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameError {
    Empty,
    /// Another node already has this name (compared as addresses compare).
    Taken,
    /// Names must start with an ASCII letter and hold ASCII letters, digits,
    /// spaces and `_` only, so formulas and addresses can use them.
    Invalid,
}

impl std::fmt::Display for NameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            NameError::Empty => "the name is empty",
            NameError::Taken => "another signal has this name",
            NameError::Invalid => "use letters, digits, spaces and _ only, starting with a letter",
        })
    }
}

/// `true` if `name` can name a signal (see [`NameError::Invalid`]).
pub fn valid_name(name: &str) -> bool {
    let mut chars = name.trim().chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == ' ' || c == '_')
}

impl Signals {
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn node(&self, id: Id) -> Option<&SignalNode> {
        self.nodes.iter().find(|n| n.id == id)
    }

    pub fn node_mut(&mut self, id: Id) -> Option<&mut SignalNode> {
        self.nodes.iter_mut().find(|n| n.id == id)
    }

    /// The node called `name` (case, spaces and `_` ignored).
    pub fn by_name(&self, name: &str) -> Option<&SignalNode> {
        let n = norm(name);
        self.nodes.iter().find(|s| norm(&s.name) == n)
    }

    /// A free name `"<stem> <n>"` with the lowest n ≥ 1.
    pub fn free_name(&self, stem: &str) -> String {
        (1..)
            .map(|i| format!("{stem} {i}"))
            .find(|s| self.by_name(s).is_none())
            .unwrap_or_default()
    }

    /// Add a node with a free name; returns its id.
    pub fn add(&mut self, ids: &mut IdGen, kind: NodeKind) -> Id {
        let id = ids.alloc();
        let name = self.free_name(kind.stem());
        self.nodes.push(SignalNode {
            id,
            name,
            kind,
            out: 0.0,
            rt: NodeRuntime::default(),
        });
        id
    }

    /// Add a hand-set value node at `v`; returns its id.
    pub fn add_value(&mut self, ids: &mut IdGen, v: f64) -> Id {
        let kind = NodeKind::value(ids, v);
        self.add(ids, kind)
    }

    /// The hand-set value of value node `id`.
    pub fn value_of(&self, id: Id) -> Option<f64> {
        match &self.node(id)?.kind {
            NodeKind::Value { value } => Some(value.value),
            _ => None,
        }
    }

    /// Set value node `id` (clamped to 0..1); `false` if it isn't one.
    pub fn set_value(&mut self, id: Id, v: f64) -> bool {
        match self.node_mut(id).map(|n| &mut n.kind) {
            Some(NodeKind::Value { value }) => {
                value.set(v);
                true
            }
            _ => false,
        }
    }

    /// Every node's range parameters (value, LFO settings), for the drive.
    pub fn range_params_mut(&mut self) -> impl Iterator<Item = &mut RangeParam> {
        self.nodes.iter_mut().flat_map(|n| -> Vec<&mut RangeParam> {
            match &mut n.kind {
                NodeKind::Value { value } => vec![value],
                NodeKind::Expr { .. } => vec![],
                NodeKind::Lfo(l) => vec![&mut l.length, &mut l.phase, &mut l.width],
            }
        })
    }

    /// Remove node `id`; `false` if there's none.
    pub fn remove(&mut self, id: Id) -> bool {
        let before = self.nodes.len();
        self.nodes.retain(|n| n.id != id);
        self.nodes.len() != before
    }

    /// Rename node `id` (trimmed). Its own current name is allowed.
    pub fn rename(&mut self, id: Id, name: &str) -> Result<(), NameError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(NameError::Empty);
        }
        if !valid_name(name) {
            return Err(NameError::Invalid);
        }
        if self.by_name(name).is_some_and(|n| n.id != id) {
            return Err(NameError::Taken);
        }
        let node = self.node_mut(id).ok_or(NameError::Empty)?;
        node.name = name.to_owned();
        Ok(())
    }

    /// Move node `from` to position `to` (panel order).
    pub fn reorder(&mut self, from: usize, to: usize) {
        if from < self.nodes.len() && to < self.nodes.len() && from != to {
            let n = self.nodes.remove(from);
            self.nodes.insert(to, n);
        }
    }

    /// Advance every node one frame and collect the outputs.
    pub fn step(&mut self, ctx: &SignalCtx<'_>) -> SignalFrame {
        self.resolve();
        let order = self.order();
        let env = Env {
            min: 0.0,
            max: 1.0,
            beats: ctx.beats,
            tempo: ctx.tempo,
            dt: ctx.dt,
            ..Env::default()
        };
        // Up to this many referenced values live on the stack.
        let mut buf = [0.0f64; 32];
        for i in order {
            // A recording LFO reads its source's latest output (this frame's
            // if it came first, else last frame's).
            let rec_src = match &self.nodes[i].kind {
                NodeKind::Lfo(l) => l.rec.as_ref().map(|r| self.node(r.source).map(|n| n.out)),
                _ => None,
            };
            let seed = lfo::seed(self.nodes[i].id);
            if let NodeKind::Lfo(l) = &mut self.nodes[i].kind {
                self.nodes[i].out = l.step(ctx, seed, rec_src.flatten());
                continue;
            }
            let out = match &self.nodes[i].kind {
                NodeKind::Value { value } => value.value,
                NodeKind::Lfo(_) => unreachable!("stepped above"),
                NodeKind::Expr { .. } => {
                    let n = &self.nodes[i];
                    match (&n.rt.compiled, &n.rt.error) {
                        (Some((_, Ok(p))), None) => {
                            let k = n.rt.deps.len();
                            let read = |d: &Option<usize>| d.map_or(0.0, |j| self.nodes[j].out);
                            if k <= buf.len() {
                                for (b, d) in buf.iter_mut().zip(&n.rt.deps) {
                                    *b = read(d);
                                }
                                p.eval(&env, &buf[..k])
                            } else {
                                let vals: Vec<f64> = n.rt.deps.iter().map(read).collect();
                                p.eval(&env, &vals)
                            }
                        }
                        _ => 0.0,
                    }
                }
            };
            self.nodes[i].out = out;
        }
        let mut values: Vec<(Id, f64)> = self.nodes.iter().map(|n| (n.id, n.out)).collect();
        values.sort_unstable_by_key(|(i, _)| *i);
        SignalFrame { values }
    }

    /// Compile changed formulas and find the nodes they read.
    fn resolve(&mut self) {
        let index: std::collections::HashMap<String, usize> =
            self.nodes.iter().enumerate().map(|(i, n)| (norm(&n.name), i)).collect();
        for n in &mut self.nodes {
            let NodeKind::Expr { formula } = &n.kind else {
                n.rt = NodeRuntime::default();
                continue;
            };
            if n.rt.compiled.as_ref().is_none_or(|(src, _)| src != formula) {
                n.rt.compiled = Some((formula.clone(), Program::compile(formula)));
            }
            n.rt.error = None;
            n.rt.deps.clear();
            match &n.rt.compiled {
                Some((_, Ok(p))) => {
                    for r in p.refs() {
                        let d = index.get(r).copied();
                        if d.is_none() && n.rt.error.is_none() {
                            n.rt.error = Some(format!("no signal called '{r}'"));
                        }
                        n.rt.deps.push(d);
                    }
                }
                Some((_, Err(e))) => n.rt.error = Some(e.to_string()),
                None => {}
            }
        }
    }

    /// Evaluation order: every node after the nodes its formula reads.
    /// Nodes in a cycle get an error (and output 0).
    fn order(&mut self) -> Vec<usize> {
        #[derive(Clone, Copy, PartialEq)]
        enum Mark {
            New,
            Open,
            Done,
        }
        fn visit(
            i: usize,
            nodes: &[SignalNode],
            mark: &mut [Mark],
            stack: &mut Vec<usize>,
            out: &mut Vec<usize>,
            cyc: &mut Vec<usize>,
        ) {
            match mark[i] {
                Mark::Done => return,
                Mark::Open => {
                    // Everyone from `i` up the stack is in the loop.
                    if let Some(p) = stack.iter().position(|&s| s == i) {
                        cyc.extend_from_slice(&stack[p..]);
                    }
                    return;
                }
                Mark::New => {}
            }
            mark[i] = Mark::Open;
            stack.push(i);
            for d in nodes[i].rt.deps.iter().flatten() {
                visit(*d, nodes, mark, stack, out, cyc);
            }
            stack.pop();
            mark[i] = Mark::Done;
            out.push(i);
        }
        let n = self.nodes.len();
        let mut mark = vec![Mark::New; n];
        let (mut stack, mut out, mut cyc) = (Vec::new(), Vec::with_capacity(n), Vec::new());
        for i in 0..n {
            visit(i, &self.nodes, &mut mark, &mut stack, &mut out, &mut cyc);
        }
        for i in cyc {
            let me = self.nodes[i].name.clone();
            self.nodes[i].rt.error = Some(format!("'{me}' depends on itself"));
        }
        out
    }

    /// Would node `id` with `formula` work? The error the node would show
    /// (bad syntax, an unknown signal, a cycle), checked before an edit is
    /// accepted.
    pub fn check_formula(&self, id: Id, formula: &str) -> Result<(), String> {
        let mut t = self.clone();
        let node = t.node_mut(id).ok_or("no such signal")?;
        node.kind = NodeKind::Expr {
            formula: formula.to_owned(),
        };
        t.resolve();
        t.order();
        match t.node(id).and_then(SignalNode::error) {
            Some(e) => Err(e.to_owned()),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{History, undo_key};
    use crate::model::Composition;

    #[test]
    fn add_names_and_step() {
        let mut ids = IdGen::new();
        let mut s = Signals::default();
        let a = s.add_value(&mut ids, 0.25);
        let b = s.add_value(&mut ids, 0.75);
        assert_eq!(s.node(a).unwrap().name, "Value 1");
        assert_eq!(s.node(b).unwrap().name, "Value 2");
        let f = s.step(&SignalCtx::default());
        assert_eq!(f.len(), 2);
        assert_eq!(f.get(a), Some(0.25));
        assert_eq!(f.get(b), Some(0.75));
        assert_eq!(f.get(999), None);
        assert_eq!(s.node(b).unwrap().out, 0.75);
        // Freed names are reused.
        assert!(s.remove(a));
        assert!(!s.remove(a));
        let c = s.add_value(&mut ids, 0.0);
        assert_eq!(s.node(c).unwrap().name, "Value 1");
    }

    #[test]
    fn names_are_unique_and_formula_safe() {
        let mut ids = IdGen::new();
        let mut s = Signals::default();
        let a = s.add_value(&mut ids, 0.0);
        let b = s.add_value(&mut ids, 0.0);
        assert_eq!(s.rename(a, "  Kick Level "), Ok(()));
        assert_eq!(s.node(a).unwrap().name, "Kick Level");
        assert_eq!(s.rename(b, "kick_level"), Err(NameError::Taken), "same as an address");
        assert_eq!(s.rename(a, "KICK LEVEL"), Ok(()), "its own name is fine");
        assert_eq!(s.rename(b, ""), Err(NameError::Empty));
        assert_eq!(s.rename(b, "1st"), Err(NameError::Invalid));
        assert_eq!(s.rename(b, "a+b"), Err(NameError::Invalid));
        assert_eq!(
            s.rename(b, "Düzey"),
            Err(NameError::Invalid),
            "ASCII only, as addresses compare"
        );
        assert_eq!(s.by_name("kicklevel").map(|n| n.id), Some(a));
    }

    fn formula(f: &str) -> NodeKind {
        NodeKind::Expr { formula: f.into() }
    }

    #[test]
    fn formulas_read_other_signals_in_any_order() {
        let mut ids = IdGen::new();
        let mut s = Signals::default();
        // Listed before the nodes it reads: still evaluated after them.
        let f = s.add(&mut ids, formula("value_1 * 2 + Formula_2"));
        let g = s.add(&mut ids, formula("value1 + 0.25"));
        let v = s.add_value(&mut ids, 0.25);
        assert_eq!(s.node(g).unwrap().name, "Formula 2");
        let fr = s.step(&SignalCtx::default());
        assert_eq!(fr.get(v), Some(0.25));
        assert_eq!(fr.get(g), Some(0.5));
        assert_eq!(fr.get(f), Some(1.0));
        assert!(s.node(f).unwrap().error().is_none());
        // Same frame after an edit: the program is recompiled.
        s.node_mut(f).unwrap().kind = formula("$TEMPO / 2 + $beats");
        let fr = s.step(&SignalCtx {
            tempo: 120.0,
            beats: 1.0,
            ..Default::default()
        });
        assert_eq!(fr.get(f), Some(61.0));
    }

    #[test]
    fn bad_formulas_output_zero_with_a_reason() {
        let mut ids = IdGen::new();
        let mut s = Signals::default();
        let a = s.add(&mut ids, formula("1 +"));
        let b = s.add(&mut ids, formula("nothing_here + 1"));
        let fr = s.step(&SignalCtx::default());
        assert_eq!(fr.get(a), Some(0.0));
        assert!(s.node(a).unwrap().error().unwrap().contains("unexpected end"));
        assert_eq!(fr.get(b), Some(0.0));
        assert_eq!(s.node(b).unwrap().error(), Some("no signal called 'nothinghere'"));
        // Renaming a node can repair a formula.
        let v = s.add_value(&mut ids, 0.5);
        s.rename(v, "Nothing Here").unwrap();
        assert_eq!(s.step(&SignalCtx::default()).get(b), Some(1.5));
        assert!(s.node(b).unwrap().error().is_none());
    }

    #[test]
    fn cycles_are_refused() {
        let mut ids = IdGen::new();
        let mut s = Signals::default();
        let a = s.add(&mut ids, formula("1"));
        let b = s.add(&mut ids, formula("formula_1 + 1"));
        let c = s.add(&mut ids, formula("formula_2 * 2"));
        assert_eq!(s.step(&SignalCtx::default()).get(c), Some(4.0));
        assert_eq!(
            s.check_formula(a, "formula_3 + 1"),
            Err("'Formula 1' depends on itself".into())
        );
        assert_eq!(
            s.check_formula(a, "formula_1"),
            Err("'Formula 1' depends on itself".into())
        );
        assert!(s.check_formula(a, "2 +").unwrap_err().contains("unexpected end"));
        assert_eq!(s.check_formula(a, "5"), Ok(()));
        assert_eq!(s.check_formula(999, "5"), Err("no such signal".into()));
        // A cycle made anyway (e.g. by a file) stops the loop, not the bus.
        s.node_mut(a).unwrap().kind = formula("formula_3");
        let v = s.add_value(&mut ids, 0.7);
        let fr = s.step(&SignalCtx::default());
        for id in [a, b, c] {
            assert_eq!(fr.get(id), Some(0.0));
            assert!(s.node(id).unwrap().error().unwrap().contains("depends on itself"));
        }
        assert_eq!(fr.get(v), Some(0.7));
    }

    #[test]
    fn formulas_with_many_inputs() {
        let mut ids = IdGen::new();
        let mut s = Signals::default();
        let names: Vec<String> = (0..40)
            .map(|_| {
                let id = s.add_value(&mut ids, 1.0);
                s.node(id).unwrap().name.replace(' ', "_")
            })
            .collect();
        let f = s.add(&mut ids, formula(&names.join(" + ")));
        assert_eq!(
            s.step(&SignalCtx::default()).get(f),
            Some(40.0),
            "more inputs than the stack buffer"
        );
    }

    #[test]
    fn values_are_reachable_by_address() {
        use crate::control::{self, Outcome, Selection, Value};
        let mut c = Composition::new("T", 1, 1);
        let id = c.signals.add_value(&mut c.ids, 0.2);
        c.signals.rename(id, "Kick Level").unwrap();
        c.signals.add(
            &mut c.ids,
            NodeKind::Expr {
                formula: "kick_level".into(),
            },
        );
        let sel = Selection::default();
        for addr in [
            "/composition/signals/kicklevel",
            "/composition/signals/Kick_Level/value",
        ] {
            assert_eq!(
                control::apply(&mut c, &sel, addr, &Value::Float(0.75)),
                Outcome::Changed,
                "{addr}"
            );
            assert_eq!(c.signals.value_of(id), Some(0.75));
            assert_eq!(control::read(&mut c, &sel, addr), Some(Value::Float(0.75)));
            c.signals.set_value(id, 0.2);
        }
        // Formulas have no parameter to set.
        assert_eq!(
            control::apply(&mut c, &sel, "/composition/signals/formula1", &Value::Float(0.5)),
            Outcome::Unknown
        );
        // Listed with every other parameter (OSC Query, learn, cues).
        let addrs = control::param_addresses(&c);
        let value_param = match &c.signals.node(id).unwrap().kind {
            NodeKind::Value { value } => value.id,
            _ => unreachable!(),
        };
        assert_eq!(
            addrs.get(&value_param).map(String::as_str),
            Some("/composition/signals/kicklevel/value")
        );
        // Wildcards reach every value node.
        // (lists expand by number, as everywhere).
        let n = control::expand(&mut c, &sel, "/composition/signals/*/value");
        assert_eq!(n.len(), 1, "formulas have no value: {n:?}");
        assert_eq!(control::read(&mut c, &sel, &n[0]), Some(Value::Float(0.2)));
    }

    #[test]
    fn saved_as_a_named_list() {
        let mut c = Composition::new("T", 1, 1);
        c.signals.add_value(&mut c.ids, 0.5);
        let j = serde_json::to_value(&c).unwrap();
        let list = j["signals"].as_array().expect("a list");
        assert_eq!(list[0]["name"], "Value 1");
        assert_eq!(list[0]["type"], "Value");
        assert_eq!(list[0]["value"]["value"], 0.5);
    }

    #[test]
    fn reorder_keeps_nodes() {
        let mut ids = IdGen::new();
        let mut s = Signals::default();
        let a = s.add_value(&mut ids, 0.0);
        let b = s.add_value(&mut ids, 0.0);
        let c = s.add_value(&mut ids, 0.0);
        s.reorder(0, 2);
        assert_eq!(s.nodes.iter().map(|n| n.id).collect::<Vec<_>>(), [b, c, a]);
        s.reorder(5, 0);
        assert_eq!(s.nodes.len(), 3);
    }

    #[test]
    fn saved_with_the_composition() {
        let mut c = Composition::new("T", 1, 1);
        let plain = serde_json::to_string(&c).unwrap();
        assert!(!plain.contains("signals"), "empty bus isn't written");
        let old: Composition = serde_json::from_str(&plain).unwrap();
        assert!(old.signals.is_empty(), "older files load");
        let id = c.signals.add_value(&mut c.ids, 0.4);
        c.signals.step(&SignalCtx::default());
        let json = serde_json::to_string(&c).unwrap();
        assert!(!json.contains("rt_out"), "output isn't saved");
        let back: Composition = serde_json::from_str(&json).unwrap();
        assert_eq!(back.signals.value_of(id), Some(0.4));
        assert_eq!(back.signals.node(id).unwrap().name, "Value 1");
    }

    #[test]
    fn lfos_save_settings_not_time() {
        let mut c = Composition::new("T", 1, 1);
        let mut h = History::default();
        h.reset(&c);
        let lfo = lfo::Lfo::new(&mut c.ids);
        let id = c.signals.add(&mut c.ids, NodeKind::Lfo(Box::new(lfo)));
        assert_eq!(c.signals.node(id).unwrap().name, "LFO 1");
        assert!(h.commit(&c));
        let key = undo_key(&c);
        let f = c.signals.step(&SignalCtx {
            beats: 2.0,
            ..Default::default()
        });
        assert_eq!(f.get(id), Some(1.0), "sine over 4 beats, at the top half-way");
        assert_eq!(undo_key(&c), key, "running isn't an edit");
        let json = serde_json::to_string(&c).unwrap();
        assert!(!json.contains("rt_t"), "time isn't saved");
        let back: Composition = serde_json::from_str(&json).unwrap();
        let NodeKind::Lfo(l) = &back.signals.node(id).unwrap().kind else {
            panic!("an LFO")
        };
        assert_eq!(l.length.value, 4.0);
        assert_eq!(l.t, 0.0, "loads from the start");
        // A param write by address keeps the running time.
        let sel = crate::control::Selection::default();
        crate::control::apply(
            &mut c,
            &sel,
            "/composition/signals/lfo1/phase",
            &crate::control::Value::Float(0.5),
        );
        let NodeKind::Lfo(l) = &c.signals.node(id).unwrap().kind else {
            unreachable!()
        };
        assert_eq!(l.t, 0.5);
        assert_eq!(l.phase.value, 0.5);
    }

    #[test]
    fn lfo_settings_follow_signals() {
        let mut c = Composition::new("T", 1, 1);
        let v = c.signals.add_value(&mut c.ids, 1.0);
        let lfo = lfo::Lfo::new(&mut c.ids);
        let id = c.signals.add(&mut c.ids, NodeKind::Lfo(Box::new(lfo)));
        let NodeKind::Lfo(l) = &mut c.signals.node_mut(id).unwrap().kind else {
            unreachable!()
        };
        l.width.inputs.get_or_insert_with(Default::default).bind(v);
        let f = c.signals.step(&SignalCtx::default());
        c.drive(&crate::drive::DriveFrame {
            signals: Some(&f),
            ..Default::default()
        });
        let NodeKind::Lfo(l) = &c.signals.node(id).unwrap().kind else {
            unreachable!()
        };
        assert_eq!(l.width.value, 1.0, "bound to Value 1");
    }

    /// A bound clip follows wherever it plays from: the grid, a Media Bin
    /// (the bin's clip and the staged copy the layer plays), another deck.
    #[test]
    fn clips_follow_signals_outside_the_grid() {
        let mut c = Composition::new("T", 1, 2);
        let v = c.signals.add_value(&mut c.ids, 0.3);
        let info = crate::model::VideoFileInfo {
            path: "/m/x.mov".into(),
            exists: true,
            duration: "00:00:02.00".into(),
            duration_ms: 2000.0,
            framerate: crate::model::FrameRate { num: 30, denom: 1 },
            width: 64,
            height: 36,
        };
        let mut clip = c.layers[0].clips[0].clone();
        clip.load_video(&mut c.ids, "x", info);
        let opacity = |c: &crate::model::Clip| c.video.as_ref().unwrap().track.opacity.value;
        let bind = |c: &mut crate::model::Clip| {
            let o = &mut c.video.as_mut().unwrap().track.opacity;
            o.inputs.get_or_insert_with(Default::default).bind(v);
        };
        bind(&mut clip);
        c.layers[0].clips[0] = clip.clone();
        let bin = c.add_bin("");
        let mut in_bin = clip.clone();
        in_bin.id = c.ids.alloc();
        let bin_id = in_bin.id;
        c.bin_mut(bin).unwrap().pages[0].clips.push(in_bin);
        let staged = crate::bin::stage(&mut c, bin_id).unwrap();
        // Deck 2 active: deck 1's grid clip is in its stash.
        c.add_deck("B");
        c.select_deck(1);
        let run = |c: &mut Composition, v_now: f64| {
            c.signals.set_value(v, v_now);
            let f = c.signals.step(&SignalCtx::default());
            c.drive(&crate::drive::DriveFrame {
                signals: Some(&f),
                ..Default::default()
            });
        };
        run(&mut c, 0.3);
        c.signals.set_value(v, 0.6);
        let key = undo_key(&c);
        run(&mut c, 0.6);
        assert_eq!(undo_key(&c), key, "clips following a signal isn't an edit");
        assert_eq!(opacity(&c.timeline.staged[staged]), 0.6, "staged copy");
        assert_eq!(opacity(&c.bins[0].pages[0].clips[0]), 0.6, "bin clip");
        assert_eq!(opacity(c.clip(0, 0, 0).unwrap()), 0.6, "other deck");
        c.select_deck(0);
        run(&mut c, 0.2);
        assert_eq!(opacity(&c.layers[0].clips[0]), 0.2, "grid");
    }

    #[test]
    fn edits_are_undo_steps_outputs_are_not() {
        let mut c = Composition::new("T", 1, 1);
        let mut h = History::default();
        h.reset(&c);
        let id = c.signals.add_value(&mut c.ids, 0.0);
        assert!(h.commit(&c), "adding a node is an edit");
        let key = undo_key(&c);
        c.signals.step(&SignalCtx::default());
        c.signals.node_mut(id).unwrap().out = 0.9;
        assert_eq!(undo_key(&c), key, "outputs aren't edits");
        c.signals.rename(id, "Fader").unwrap();
        assert!(h.commit(&c));
        c.signals.set_value(id, 0.5);
        assert!(h.commit(&c));
        let prev = h.undo(&c).unwrap();
        assert_eq!(prev.signals.value_of(id), Some(0.0));
        let first = h.undo(&prev).unwrap();
        assert_eq!(first.signals.node(id).unwrap().name, "Value 1");
    }
}

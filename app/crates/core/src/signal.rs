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

use serde::{Deserialize, Serialize};

use crate::control::{norm, skip_runtime};
use crate::id::{Id, IdGen};

/// All signal nodes of a composition, in panel order.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Signals {
    pub nodes: Vec<SignalNode>,
}

/// One producer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SignalNode {
    pub id: Id,
    pub name: String,
    pub kind: NodeKind,
    /// Output this frame (not saved; kept through param round trips).
    #[serde(default, rename = "rt_out", skip_serializing_if = "skip_runtime")]
    pub out: f64,
}

/// What a node does. Tagged by `type` so new kinds can be added without
/// breaking older files.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum NodeKind {
    /// A value set by hand (or by OSC / MIDI through its address).
    Value { value: f64 },
}

impl NodeKind {
    /// Name stem for a new node of this kind ("Value 1", "Value 2"…).
    pub fn stem(&self) -> &'static str {
        match self {
            NodeKind::Value { .. } => "Value",
        }
    }
}

/// What nodes can read this frame.
#[derive(Debug, Clone, Copy, Default)]
pub struct SignalCtx {
    /// Seconds since the last frame.
    pub dt: f64,
    /// Composition beats (clock).
    pub beats: f64,
    /// Composition tempo (BPM).
    pub tempo: f64,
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
    /// Names must start with a letter and hold letters, digits, spaces and
    /// `_` only, so formulas can use them.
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
    chars.next().is_some_and(char::is_alphabetic) && chars.all(|c| c.is_alphanumeric() || c == ' ' || c == '_')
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
        });
        id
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
    pub fn step(&mut self, _ctx: &SignalCtx) -> SignalFrame {
        for n in &mut self.nodes {
            n.out = match &n.kind {
                NodeKind::Value { value } => *value,
            };
        }
        let mut values: Vec<(Id, f64)> = self.nodes.iter().map(|n| (n.id, n.out)).collect();
        values.sort_unstable_by_key(|(i, _)| *i);
        SignalFrame { values }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{History, undo_key};
    use crate::model::Composition;

    fn value(v: f64) -> NodeKind {
        NodeKind::Value { value: v }
    }

    #[test]
    fn add_names_and_step() {
        let mut ids = IdGen::new();
        let mut s = Signals::default();
        let a = s.add(&mut ids, value(0.25));
        let b = s.add(&mut ids, value(0.75));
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
        let c = s.add(&mut ids, value(0.0));
        assert_eq!(s.node(c).unwrap().name, "Value 1");
    }

    #[test]
    fn names_are_unique_and_formula_safe() {
        let mut ids = IdGen::new();
        let mut s = Signals::default();
        let a = s.add(&mut ids, value(0.0));
        let b = s.add(&mut ids, value(0.0));
        assert_eq!(s.rename(a, "  Kick Level "), Ok(()));
        assert_eq!(s.node(a).unwrap().name, "Kick Level");
        assert_eq!(s.rename(b, "kick_level"), Err(NameError::Taken), "same as an address");
        assert_eq!(s.rename(a, "KICK LEVEL"), Ok(()), "its own name is fine");
        assert_eq!(s.rename(b, ""), Err(NameError::Empty));
        assert_eq!(s.rename(b, "1st"), Err(NameError::Invalid));
        assert_eq!(s.rename(b, "a+b"), Err(NameError::Invalid));
        assert_eq!(s.by_name("kicklevel").map(|n| n.id), Some(a));
    }

    #[test]
    fn reorder_keeps_nodes() {
        let mut ids = IdGen::new();
        let mut s = Signals::default();
        let a = s.add(&mut ids, value(0.0));
        let b = s.add(&mut ids, value(0.0));
        let c = s.add(&mut ids, value(0.0));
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
        let id = c.signals.add(&mut c.ids, value(0.4));
        c.signals.step(&SignalCtx::default());
        let json = serde_json::to_string(&c).unwrap();
        assert!(!json.contains("rt_out"), "output isn't saved");
        let back: Composition = serde_json::from_str(&json).unwrap();
        assert_eq!(back.signals.node(id).unwrap().kind, value(0.4));
        assert_eq!(back.signals.node(id).unwrap().name, "Value 1");
    }

    #[test]
    fn edits_are_undo_steps_outputs_are_not() {
        let mut c = Composition::new("T", 1, 1);
        let mut h = History::default();
        h.reset(&c);
        let id = c.signals.add(&mut c.ids, value(0.0));
        assert!(h.commit(&c), "adding a node is an edit");
        let key = undo_key(&c);
        c.signals.step(&SignalCtx::default());
        c.signals.node_mut(id).unwrap().out = 0.9;
        assert_eq!(undo_key(&c), key, "outputs aren't edits");
        c.signals.rename(id, "Fader").unwrap();
        assert!(h.commit(&c));
        c.signals.node_mut(id).unwrap().kind = value(0.5);
        assert!(h.commit(&c));
        let prev = h.undo(&c).unwrap();
        assert_eq!(prev.signals.node(id).unwrap().kind, value(0.0));
        let first = h.undo(&prev).unwrap();
        assert_eq!(first.signals.node(id).unwrap().name, "Value 1");
    }
}

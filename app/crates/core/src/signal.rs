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
//! Step sequencers ([`NodeKind::Sequencer`], [`seq`]) hold tracks, and each
//! track is a signal of its own: it has its own id and a name from the same
//! name space as the nodes, so it binds, appears in formulas and meters
//! like a node. Colour tracks also put their colour on the frame
//! ([`SignalFrame::colour`]) for colour parameters to follow.
//!
//! Gesture loopers ([`NodeKind::Looper`], [`looper`]) record a signal, a
//! parameter or their own fader on the clock's grid and loop the take. A
//! parameter reaches the bus through [`Taps`]: the drive notes the values
//! of the parameters loopers record, and the next frame's [`SignalCtx`]
//! hands them over.
//!
//! Formula nodes ([`NodeKind::Expr`], language in [`expr`]) read other
//! signals by name. Each frame they are evaluated after the nodes they read;
//! a formula that reads itself through others (a cycle), or names a signal
//! that doesn't exist, outputs 0 and reports why ([`SignalNode::error`]).

pub mod api;
pub mod expr;
pub mod inputs;
pub mod lfo;
pub mod links;
pub mod looper;
pub mod seq;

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
    /// Per program ref: the node it reads and, for a sequencer track, which
    /// track; resolved this frame.
    deps: Vec<Option<(usize, Option<usize>)>>,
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
    /// A step sequencer ([`seq`]); each of its tracks is a signal. Its
    /// settings are parameters (`…/length`, `position`, `restart`, `next`,
    /// `prev`); the node's own output is the playing step, 0..1.
    Sequencer(Box<seq::Sequencer>),
    /// A gesture looper ([`looper`]); its presses are parameters (`…/record`,
    /// `play`, `playonce`, `overdub`, `replace`, `stop`) and so is its own
    /// fader (`…/input`).
    Looper(Box<looper::Looper>),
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
            NodeKind::Sequencer(_) => "Sequencer",
            NodeKind::Looper(_) => "Looper",
        }
    }
}

/// One signal as the bus publishes it: a node, or a sequencer track.
#[derive(Debug, Clone, PartialEq)]
pub struct Output {
    pub id: Id,
    pub name: String,
    pub out: f64,
    /// Colour tracks: the colour this frame.
    pub colour: Option<[f32; 4]>,
    /// The sequencer a track belongs to (None for nodes).
    pub parent: Option<Id>,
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
    /// Parameters loopers record: (id, value 0..1 across the range), sorted
    /// by id, as the drive left them last frame ([`Taps`]).
    pub params: &'a [(Id, f64)],
}

impl SignalCtx<'_> {
    /// Value of tapped parameter `id` (0..1).
    pub fn param(&self, id: Id) -> Option<f64> {
        self.params
            .binary_search_by_key(&id, |(i, _)| *i)
            .ok()
            .map(|k| self.params[k].1)
    }
}

/// Parameters to note during the drive (what loopers record), and what
/// they held. Filled by [`crate::RangeParam::drive_step`].
#[derive(Debug, Default)]
pub struct Taps {
    want: Vec<Id>,
    got: std::cell::RefCell<Vec<(Id, f64)>>,
}

impl Taps {
    pub fn new(mut want: Vec<Id>) -> Self {
        want.sort_unstable();
        want.dedup();
        Self {
            want,
            got: Default::default(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.want.is_empty()
    }

    /// Note `p`'s value if it's wanted.
    pub fn note(&self, p: &RangeParam) {
        if self.want.binary_search(&p.id).is_ok() {
            let span = p.max - p.min;
            let v = if span.abs() > 0.0 {
                (p.value - p.min) / span
            } else {
                0.0
            };
            self.got.borrow_mut().push((p.id, v.clamp(0.0, 1.0)));
        }
    }

    /// What was noted, sorted by id (the first note of each param).
    pub fn into_values(self) -> Vec<(Id, f64)> {
        let mut v = self.got.into_inner();
        v.sort_by_key(|(i, _)| *i);
        v.dedup_by_key(|(i, _)| *i);
        v
    }
}

/// Every node's output this frame, for parameters to read. Sorted by id.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SignalFrame {
    values: Vec<(Id, f64)>,
    /// Colour tracks' colours, sorted by id.
    colours: Vec<(Id, [f32; 4])>,
}

impl SignalFrame {
    /// Output of node `id` this frame.
    pub fn get(&self, id: Id) -> Option<f64> {
        self.values
            .binary_search_by_key(&id, |(i, _)| *i)
            .ok()
            .map(|k| self.values[k].1)
    }

    /// Colour of colour track `id` this frame.
    pub fn colour(&self, id: Id) -> Option<[f32; 4]> {
        self.colours
            .binary_search_by_key(&id, |(i, _)| *i)
            .ok()
            .map(|k| self.colours[k].1)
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

    /// The signal (node or sequencer track) called `name`.
    pub fn id_by_name(&self, name: &str) -> Option<Id> {
        let n = norm(name);
        self.outputs_iter()
            .find(|(_, nm, _)| norm(nm) == n)
            .map(|(id, _, _)| id)
    }

    /// Every signal: (id, name, parent sequencer for tracks), nodes before
    /// their tracks.
    fn outputs_iter(&self) -> impl Iterator<Item = (Id, &str, Option<Id>)> {
        self.nodes.iter().flat_map(|n| {
            let tracks: &[seq::Track] = match &n.kind {
                NodeKind::Sequencer(q) => &q.tracks,
                _ => &[],
            };
            std::iter::once((n.id, n.name.as_str(), None))
                .chain(tracks.iter().map(|t| (t.id, t.name.as_str(), Some(n.id))))
        })
    }

    /// Every signal with this frame's output, in panel order (a
    /// sequencer's tracks right after it).
    pub fn outputs(&self) -> Vec<Output> {
        let mut v = Vec::new();
        for n in &self.nodes {
            v.push(Output {
                id: n.id,
                name: n.name.clone(),
                out: n.out,
                colour: None,
                parent: None,
            });
            if let NodeKind::Sequencer(q) = &n.kind {
                v.extend(q.tracks.iter().map(|t| Output {
                    id: t.id,
                    name: t.name.clone(),
                    out: t.out,
                    colour: (t.kind == seq::TrackKind::Colour).then_some(t.rgba),
                    parent: Some(n.id),
                }));
            }
        }
        v
    }

    /// This frame's output of signal `id` (a node or a track).
    pub fn output(&self, id: Id) -> Option<f64> {
        if let Some(n) = self.node(id) {
            return Some(n.out);
        }
        self.track(id).map(|(_, t)| t.out)
    }

    /// Name of signal `id` (a node or a track).
    pub fn name_of(&self, id: Id) -> Option<&str> {
        self.outputs_iter().find(|(i, _, _)| *i == id).map(|(_, n, _)| n)
    }

    /// Sequencer track `id`, with its sequencer's node id.
    pub fn track(&self, id: Id) -> Option<(Id, &seq::Track)> {
        self.nodes.iter().find_map(|n| match &n.kind {
            NodeKind::Sequencer(q) => q.track(id).map(|t| (n.id, t)),
            _ => None,
        })
    }

    pub fn track_mut(&mut self, id: Id) -> Option<&mut seq::Track> {
        self.nodes.iter_mut().find_map(|n| match &mut n.kind {
            NodeKind::Sequencer(q) => q.track_mut(id),
            _ => None,
        })
    }

    /// The node whose speed sets signal `id`'s: an LFO, or a sequencer that
    /// runs on time (for itself or one of its tracks).
    fn timed_node(&self, id: Id) -> Option<Id> {
        let node = self.track(id).map_or(id, |(q, _)| q);
        match &self.node(node)?.kind {
            NodeKind::Lfo(_) => Some(node),
            NodeKind::Sequencer(q) if q.advance.timed() => Some(node),
            _ => None,
        }
    }

    /// RESYNC: every LFO and sequencer back to its start at clock position
    /// `beats` (the new bar 1), so they line up with the bar again, also
    /// ones restarted off the grid by hand. Manual / Position sequencers
    /// keep their step (nothing runs them on time).
    pub fn restart_all(&mut self, beats: f64) {
        for n in &mut self.nodes {
            match &mut n.kind {
                NodeKind::Lfo(l) => l.restart_at(beats),
                NodeKind::Sequencer(q) if q.advance.timed() => q.restart_at(beats),
                _ => {}
            }
        }
    }

    /// Whether [`scale_speed`](Self::scale_speed) does anything for `id`.
    pub fn has_speed(&self, id: Id) -> bool {
        self.timed_node(id).is_some()
    }

    /// Speed signal `id` up by `factor` (2: twice as fast, 0.5: half): an
    /// LFO's length or its sequencer's step length (a track's: the
    /// sequencer's). False when it has no speed.
    pub fn scale_speed(&mut self, id: Id, factor: f64) -> bool {
        let Some(node) = self.timed_node(id) else { return false };
        match &mut self.node_mut(node).map(|n| &mut n.kind) {
            Some(NodeKind::Lfo(l)) => l.scale_speed(factor),
            Some(NodeKind::Sequencer(q)) => q.scale_speed(factor),
            _ => return false,
        }
        true
    }

    /// Sequencer node `id`.
    pub fn sequencer_mut(&mut self, id: Id) -> Option<&mut seq::Sequencer> {
        match &mut self.node_mut(id)?.kind {
            NodeKind::Sequencer(q) => Some(q),
            _ => None,
        }
    }

    /// A free name `"<stem> <n>"` with the lowest n ≥ 1 (unused by nodes
    /// and tracks).
    pub fn free_name(&self, stem: &str) -> String {
        (1..)
            .map(|i| format!("{stem} {i}"))
            .find(|s| self.id_by_name(s).is_none())
            .unwrap_or_default()
    }

    /// Add a sequencer with one number track; returns the node's id.
    pub fn add_sequencer(&mut self, ids: &mut IdGen) -> Id {
        let q = seq::Sequencer::new(ids);
        let id = self.add(ids, NodeKind::Sequencer(Box::new(q)));
        self.add_track(ids, id, seq::TrackKind::Number);
        id
    }

    /// Add a sequencer with one colour track, a rainbow over its steps (for
    /// a colour parameter to follow); returns the track's id.
    pub fn add_colour_sequencer(&mut self, ids: &mut IdGen) -> Id {
        let q = seq::Sequencer::new(ids);
        let node = self.add(ids, NodeKind::Sequencer(Box::new(q)));
        let track = self.add_track(ids, node, seq::TrackKind::Colour).unwrap_or_default();
        if let Some(q) = self.sequencer_mut(node) {
            let steps = q.steps;
            if let Some(t) = q.track_mut(track) {
                t.fill(seq::Fill::Ramp, steps, 0);
            }
        }
        track
    }

    /// The colour track a colour parameter takes from signal `id`: the
    /// track itself, or a sequencer's first colour track.
    pub fn colour_track(&self, id: Id) -> Option<Id> {
        if let Some((_, t)) = self.track(id) {
            return (t.kind == seq::TrackKind::Colour).then_some(id);
        }
        match &self.node(id)?.kind {
            NodeKind::Sequencer(q) => q.tracks.iter().find(|t| t.kind == seq::TrackKind::Colour).map(|t| t.id),
            _ => None,
        }
    }

    /// Add a track of `kind` to sequencer `seq_id`, with a free name;
    /// returns its signal id (None if `seq_id` isn't a sequencer).
    pub fn add_track(&mut self, ids: &mut IdGen, seq_id: Id, kind: seq::TrackKind) -> Option<Id> {
        let name = self.free_name("Track");
        let q = self.sequencer_mut(seq_id)?;
        let id = ids.alloc();
        q.tracks.push(seq::Track::new(id, name, kind, q.steps));
        Some(id)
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

    /// Every node's range parameters (value, LFO and sequencer settings),
    /// for the drive.
    pub fn range_params_mut(&mut self) -> impl Iterator<Item = &mut RangeParam> {
        self.nodes.iter_mut().flat_map(|n| -> Vec<&mut RangeParam> {
            match &mut n.kind {
                NodeKind::Value { value } => vec![value],
                NodeKind::Expr { .. } => vec![],
                NodeKind::Lfo(l) => vec![&mut l.length, &mut l.phase, &mut l.width],
                NodeKind::Sequencer(q) => vec![&mut q.length, &mut q.position],
                NodeKind::Looper(l) => vec![&mut l.input],
            }
        })
    }

    /// Parameters the loopers record (for [`Taps`]).
    pub fn param_sources(&self) -> Vec<Id> {
        self.nodes
            .iter()
            .filter_map(|n| match &n.kind {
                NodeKind::Looper(l) => match l.source {
                    looper::Source::Param { id, .. } => Some(id),
                    _ => None,
                },
                _ => None,
            })
            .collect()
    }

    /// Looper node `id`.
    pub fn looper_mut(&mut self, id: Id) -> Option<&mut looper::Looper> {
        match &mut self.node_mut(id)?.kind {
            NodeKind::Looper(l) => Some(l),
            _ => None,
        }
    }

    /// Remove node or sequencer track `id`; `false` if there's none.
    pub fn remove(&mut self, id: Id) -> bool {
        let before = self.nodes.len();
        self.nodes.retain(|n| n.id != id);
        if self.nodes.len() != before {
            return true;
        }
        for n in &mut self.nodes {
            if let NodeKind::Sequencer(q) = &mut n.kind
                && let Some(i) = q.tracks.iter().position(|t| t.id == id)
            {
                q.tracks.remove(i);
                return true;
            }
        }
        false
    }

    /// Rename node or track `id` (trimmed). Its own current name is allowed.
    pub fn rename(&mut self, id: Id, name: &str) -> Result<(), NameError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(NameError::Empty);
        }
        if !valid_name(name) {
            return Err(NameError::Invalid);
        }
        if self.id_by_name(name).is_some_and(|other| other != id) {
            return Err(NameError::Taken);
        }
        if let Some(node) = self.node_mut(id) {
            node.name = name.to_owned();
        } else {
            self.track_mut(id).ok_or(NameError::Empty)?.name = name.to_owned();
        }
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
                NodeKind::Lfo(l) => l.rec.as_ref().map(|r| self.output(r.source)),
                _ => None,
            };
            let seed = lfo::seed(self.nodes[i].id);
            if let NodeKind::Lfo(l) = &mut self.nodes[i].kind {
                self.nodes[i].out = l.step(ctx, seed, rec_src.flatten());
                continue;
            }
            let looper_src = match &self.nodes[i].kind {
                NodeKind::Looper(l) => match &l.source {
                    looper::Source::Input => None,
                    looper::Source::Signal(s) => self.output(*s),
                    looper::Source::Param { id, .. } => ctx.param(*id),
                },
                _ => None,
            };
            if let NodeKind::Looper(l) = &mut self.nodes[i].kind {
                self.nodes[i].out = l.step(ctx, looper_src);
                continue;
            }
            if let NodeKind::Sequencer(q) = &mut self.nodes[i].kind {
                q.step(ctx, seed);
                let n = q.len();
                self.nodes[i].out = if n > 1 { q.cur as f64 / (n - 1) as f64 } else { 0.0 };
                continue;
            }
            let out = match &self.nodes[i].kind {
                NodeKind::Value { value } => value.value,
                NodeKind::Lfo(_) | NodeKind::Sequencer(_) | NodeKind::Looper(_) => unreachable!("stepped above"),
                NodeKind::Expr { .. } => {
                    let n = &self.nodes[i];
                    match (&n.rt.compiled, &n.rt.error) {
                        (Some((_, Ok(p))), None) => {
                            let k = n.rt.deps.len();
                            let read = |d: &Option<(usize, Option<usize>)>| match *d {
                                None => 0.0,
                                Some((j, None)) => self.nodes[j].out,
                                Some((j, Some(t))) => match &self.nodes[j].kind {
                                    NodeKind::Sequencer(q) => q.tracks.get(t).map_or(0.0, |t| t.out),
                                    _ => 0.0,
                                },
                            };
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
        let mut values = Vec::with_capacity(self.nodes.len());
        let mut colours = Vec::new();
        for n in &self.nodes {
            // A looper that hasn't read its parameter yet stays off the
            // frame, so what follows it keeps its value.
            if let NodeKind::Looper(l) = &n.kind
                && !l.ready()
            {
                continue;
            }
            values.push((n.id, n.out));
            if let NodeKind::Sequencer(q) = &n.kind {
                for t in &q.tracks {
                    values.push((t.id, t.out));
                    if t.kind == seq::TrackKind::Colour {
                        colours.push((t.id, t.rgba));
                    }
                }
            }
        }
        values.sort_unstable_by_key(|(i, _)| *i);
        colours.sort_unstable_by_key(|(i, _)| *i);
        SignalFrame { values, colours }
    }

    /// Compile changed formulas and find the nodes (and tracks) they read.
    fn resolve(&mut self) {
        let mut index: std::collections::HashMap<String, (usize, Option<usize>)> = Default::default();
        for (i, n) in self.nodes.iter().enumerate() {
            index.insert(norm(&n.name), (i, None));
            if let NodeKind::Sequencer(q) = &n.kind {
                for (k, t) in q.tracks.iter().enumerate() {
                    index.insert(norm(&t.name), (i, Some(k)));
                }
            }
        }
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
            for (d, _) in nodes[i].rt.deps.iter().flatten() {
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
    fn resync_restarts_lfos_and_timed_sequencers() {
        let mut ids = IdGen::new();
        let mut s = Signals::default();
        let q = s.add_sequencer(&mut ids);
        let manual = s.add_sequencer(&mut ids);
        s.sequencer_mut(manual).unwrap().advance = seq::Advance::Manual;
        let ctx = |beats| SignalCtx {
            beats,
            ..Default::default()
        };
        // Restarted by hand half a beat off the grid, then RESYNC at beat 0.
        s.sequencer_mut(q).unwrap().restart_at(10.5);
        s.step(&ctx(12.0));
        s.restart_all(0.0);
        s.step(&ctx(0.0));
        let step = |s: &mut Signals, id| match &s.node(id).unwrap().kind {
            NodeKind::Sequencer(q) => q.t,
            _ => unreachable!(),
        };
        assert_eq!(step(&mut s, q), 0.0, "on step 1 at the new bar 1");
        s.step(&ctx(1.0));
        let len = s.sequencer_mut(q).unwrap().length.value;
        assert_eq!(step(&mut s, q), 1.0 / len, "and on the grid after it");
    }

    #[test]
    fn colour_sequencer_and_colour_tracks() {
        let mut ids = IdGen::new();
        let mut s = Signals::default();
        let v = s.add_value(&mut ids, 0.5);
        let plain = s.add_sequencer(&mut ids);
        let track = s.add_colour_sequencer(&mut ids);
        let (q, t) = s.track(track).unwrap();
        assert_eq!(t.kind, seq::TrackKind::Colour);
        assert_ne!(t.colours.first(), t.colours.last(), "a rainbow, not all white");
        assert_eq!(s.colour_track(q), Some(track), "the sequencer: its colour track");
        assert_eq!(s.colour_track(track), Some(track));
        assert_eq!(s.colour_track(plain), None, "only a number track");
        assert_eq!(s.colour_track(v), None);
    }

    #[test]
    fn speed_of_lfos_and_timed_sequencers() {
        let mut ids = IdGen::new();
        let mut s = Signals::default();
        let v = s.add_value(&mut ids, 0.5);
        let wave = NodeKind::Lfo(Box::new(lfo::Lfo::new(&mut ids)));
        let l = s.add(&mut ids, wave);
        let q = s.add_sequencer(&mut ids);
        let track = match &s.node(q).unwrap().kind {
            NodeKind::Sequencer(q) => q.tracks[0].id,
            _ => unreachable!(),
        };
        let lfo_len = |s: &Signals| match &s.node(l).unwrap().kind {
            NodeKind::Lfo(l) => l.length.value,
            _ => unreachable!(),
        };
        let step_len = |s: &mut Signals| s.sequencer_mut(q).unwrap().length.value;
        assert!(!s.has_speed(v) && !s.scale_speed(v, 2.0), "a value has no speed");
        let before = lfo_len(&s);
        assert!(s.scale_speed(l, 2.0));
        assert_eq!(lfo_len(&s), before / 2.0);
        let before = step_len(&mut s);
        assert!(s.has_speed(track), "a track: its sequencer's speed");
        assert!(s.scale_speed(track, 0.5));
        assert_eq!(step_len(&mut s), before * 2.0);
        s.sequencer_mut(q).unwrap().advance = seq::Advance::Manual;
        assert!(!s.has_speed(track), "a manual sequencer has none");
    }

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

    /// Each sequencer track is a signal: named in the bus's name space,
    /// read by formulas, bound by parameters, on the frame.
    #[test]
    fn sequencer_tracks_are_signals() {
        use seq::TrackKind;
        let mut c = Composition::new("T", 1, 1);
        let q = c.signals.add_sequencer(&mut c.ids);
        assert_eq!(c.signals.node(q).unwrap().name, "Sequencer 1");
        let NodeKind::Sequencer(sq) = &c.signals.node(q).unwrap().kind else {
            panic!("a sequencer")
        };
        let t1 = sq.tracks[0].id;
        assert_eq!(c.signals.name_of(t1), Some("Track 1"));
        let t2 = c.signals.add_track(&mut c.ids, q, TrackKind::Bool).unwrap();
        assert_eq!(c.signals.name_of(t2), Some("Track 2"));
        assert_eq!(c.signals.add_track(&mut c.ids, 999, TrackKind::Bool), None);
        // One name space: a value can't take a track's name, and the other way.
        let v = c.signals.add_value(&mut c.ids, 0.5);
        assert_eq!(c.signals.rename(v, "track_1"), Err(NameError::Taken));
        assert_eq!(c.signals.rename(t1, "Value 1"), Err(NameError::Taken));
        c.signals.rename(t1, "Kick").unwrap();
        assert_eq!(c.signals.id_by_name("kick"), Some(t1));
        assert_eq!(c.signals.free_name("Track"), "Track 1", "freed by the rename");
        {
            let sq = c.signals.sequencer_mut(q).unwrap();
            sq.set_steps(4);
            for (i, v) in [0.2, 0.4, 0.6, 0.8].into_iter().enumerate() {
                sq.tracks[0].set(i, v);
            }
            sq.tracks[1].set(1, 1.0);
        }
        let f = c.signals.add(
            &mut c.ids,
            NodeKind::Expr {
                formula: "kick * 10 + track_2".into(),
            },
        );
        c.layers[0].master.inputs.get_or_insert_with(Default::default).bind(t1);
        let ctx = SignalCtx {
            beats: 0.3,
            ..Default::default()
        };
        let fr = c.signals.step(&ctx);
        assert_eq!(fr.get(t1), Some(0.4), "step 2");
        assert_eq!(fr.get(t2), Some(1.0));
        assert_eq!(fr.get(f), Some(5.0));
        assert!((fr.get(q).unwrap() - 1.0 / 3.0).abs() < 1e-12, "the node: step 2 of 4");
        assert_eq!(c.signals.output(t1), Some(0.4));
        c.drive(&crate::drive::DriveFrame {
            signals: Some(&fr),
            ..Default::default()
        });
        assert_eq!(c.layers[0].master.value, 0.4, "bound to the track");
        let outs = c.signals.outputs();
        let names: Vec<&str> = outs.iter().map(|o| o.name.as_str()).collect();
        assert_eq!(names, ["Sequencer 1", "Kick", "Track 2", "Value 1", "Formula 1"]);
        assert_eq!(outs[1].parent, Some(q));
        // Removing a track: formulas reading it report it.
        assert!(c.signals.remove(t2));
        c.signals.step(&ctx);
        assert_eq!(c.signals.node(f).unwrap().error(), Some("no signal called 'track2'"));
        // Settings are parameters; tracks aren't addresses.
        let sel = crate::control::Selection::default();
        for (addr, v) in [
            ("/composition/signals/sequencer1/length", 0.5),
            ("/composition/signals/sequencer1/position", 0.5),
        ] {
            assert_eq!(
                crate::control::apply(&mut c, &sel, addr, &crate::control::Value::Float(v)),
                crate::control::Outcome::Changed,
                "{addr}"
            );
        }
        let NodeKind::Sequencer(sq) = &c.signals.node(q).unwrap().kind else {
            unreachable!()
        };
        assert_eq!(sq.position.value, 0.5);
        // Save and load.
        let back: Composition = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(back.signals.name_of(t1), Some("Kick"));
        assert_eq!(
            serde_json::to_string(&back.signals).unwrap(),
            serde_json::to_string(&c.signals).unwrap()
        );
    }

    /// A colour parameter follows a colour track; picking a colour by hand
    /// wins until the track changes colour.
    #[test]
    fn colour_params_follow_colour_tracks() {
        use crate::param::{ColorParam, Param};
        let mut c = Composition::new("T", 1, 1);
        let q = c.signals.add_sequencer(&mut c.ids);
        let t = c.signals.add_track(&mut c.ids, q, seq::TrackKind::Colour).unwrap();
        {
            let sq = c.signals.sequencer_mut(q).unwrap();
            sq.set_steps(2);
            let tr = sq.track_mut(t).unwrap();
            tr.set_colour(0, [1.0, 0.0, 0.0, 1.0]);
            tr.set_colour(1, [0.0, 0.0, 1.0, 1.0]);
        }
        let mut col = ColorParam::new(c.ids.alloc(), "#00ff00ff");
        col.inputs.get_or_insert_with(Default::default).bind(t);
        c.dashboard.insert("Tint".into(), Param::Color(col));
        let mut h = History::default();
        h.reset(&c);
        let run = |c: &mut Composition, beats: f64| {
            let f = c.signals.step(&SignalCtx {
                beats,
                ..Default::default()
            });
            assert_eq!(f.colour(t), Some(c.signals.track(t).unwrap().1.rgba));
            c.drive(&crate::drive::DriveFrame {
                signals: Some(&f),
                ..Default::default()
            });
            match c.dashboard.get("Tint") {
                Some(Param::Color(p)) => p.value.clone(),
                _ => unreachable!(),
            }
        };
        assert_eq!(run(&mut c, 0.0), "#ff0000ff");
        assert_eq!(run(&mut c, 0.3), "#0000ffff");
        assert!(!h.commit(&c), "following isn't an edit");
        // A hand pick leads until the track's colour changes.
        if let Some(Param::Color(p)) = c.dashboard.get_mut("Tint") {
            p.value = "#123456ff".into();
        }
        assert_eq!(run(&mut c, 0.4), "#123456ff");
        assert_eq!(run(&mut c, 0.5), "#ff0000ff");
        // Saved with the binding, not the runtime state.
        let json = serde_json::to_string(&c.dashboard).unwrap();
        assert!(json.contains("\"bindings\"") && !json.contains("rt_last"), "{json}");
        // A plain colour keeps its JSON.
        let plain = serde_json::to_value(ColorParam::new(1, "#fff")).unwrap();
        assert!(plain.get("inputs").is_none());
    }

    /// A parameter loops its own moves: the drive taps it, the looper
    /// records it, and once bound it plays the take back. Playing isn't an
    /// edit; the finished take is one.
    #[test]
    fn a_parameter_loops_its_own_moves() {
        use looper::{Looper, Quantise, Source};
        let mut c = Composition::new("T", 1, 1);
        c.layers[0].master.set(0.25);
        let mut l = Looper::new(&mut c.ids);
        let pid = c.layers[0].master.id;
        l.source = Source::Param {
            id: pid,
            label: "/composition/layers/1/master".into(),
        };
        l.quantise = Quantise::Off;
        l.bars = 1;
        let (rec, play) = (l.record.id, l.play.id);
        let id = c.signals.add(&mut c.ids, NodeKind::Looper(Box::new(l)));
        c.layers[0].master.inputs.get_or_insert_with(Default::default).bind(id);
        let mut h = History::default();
        h.reset(&c);
        let mut tapped: Vec<(Id, f64)> = Vec::new();
        let mut beats = 0.0;
        let mut frame = |c: &mut Composition, fired: &[Id], hand: Option<f64>| {
            if let Some(v) = hand {
                c.layers[0].master.set(v);
            }
            beats += 1.0 / 30.0;
            let f = c.signals.step(&SignalCtx {
                beats,
                dt: 1.0 / 60.0,
                fired,
                params: &tapped,
                ..Default::default()
            });
            let taps = Taps::new(c.signals.param_sources());
            c.drive(&crate::drive::DriveFrame {
                signals: Some(&f),
                taps: Some(&taps),
                ..Default::default()
            });
            tapped = taps.into_values();
            c.layers[0].master.value
        };
        // Not read yet: off the frame, the parameter keeps its value.
        assert_eq!(frame(&mut c, &[], None), 0.25);
        assert_eq!(frame(&mut c, &[], None), 0.25, "stopped: passes through");
        assert!(!h.commit(&c));
        frame(&mut c, &[rec], None);
        // A hand ramp over the bar.
        for k in 0..120 {
            frame(&mut c, &[], Some(k as f64 / 120.0));
        }
        frame(&mut c, &[], None);
        let looper = |c: &Composition| match &c.signals.node(id).unwrap().kind {
            NodeKind::Looper(l) => l.state,
            _ => unreachable!(),
        };
        assert_eq!(looper(&c), looper::State::Playing);
        assert!(h.commit(&c), "the take is an edit");
        // Plays the ramp back by itself.
        let mut seen = Vec::new();
        for _ in 0..60 {
            seen.push(frame(&mut c, &[], None));
        }
        assert!(seen.windows(2).filter(|w| w[1] > w[0]).count() > 50, "{seen:?}");
        assert!(!h.commit(&c), "playing isn't an edit");
        let _ = play;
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

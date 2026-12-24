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
//! Control panels ([`NodeKind::Panel`], [`panel`]) hold controls (sliders,
//! buttons, XY pads…); each value of a control is a signal of its own, and
//! a control may carry a formula too.
//!
//! The FFT tracks ([`fft_id`]) are signals too, "FFT Low", "FFT Mid", "FFT
//! High" and the user's own by their names, without a node: formulas, links and senders read them like
//! any other. A parameter follows one through its External FFT drive
//! ([`crate::RangeParam::follow_signal`]), so there is one way to do it.
//!
//! Formula nodes ([`NodeKind::Expr`], language in [`expr`]) read other
//! signals by name. Each frame they are evaluated after the nodes they read;
//! a formula that reads itself through others (a cycle), or names a signal
//! that doesn't exist, outputs 0 and reports why ([`SignalNode::error`]).
//!
//! Math nodes ([`NodeKind::Math`], [`math`]) do the same without a formula:
//! a chain of steps (add, multiply, smooth…) on a signal, read by id.

pub mod api;
pub mod expr;
pub mod inputs;
pub mod lfo;
pub mod links;
pub mod looper;
pub mod math;
pub mod panel;
pub mod send;
pub mod seq;
pub mod web;

use serde::{Deserialize, Serialize};

use self::expr::{Env, ExprError, Program};

use crate::control::{norm, skip_runtime};
use crate::fft::{TrackId, TrackLevels, Tracks};
use crate::id::{Id, IdGen};
use crate::param::RangeParam;

/// All signal nodes of a composition, in panel order. Saved as a plain list
/// of named nodes, so the control address walk finds a value node's
/// parameter at `/composition/signals/<name>/value`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Signals {
    pub nodes: Vec<SignalNode>,
    /// The FFT tracks' levels this frame.
    #[serde(skip)]
    fft: FftLevels,
}

/// An FFT track on the bus.
#[derive(Debug, Clone)]
struct FftSignal {
    id: Id,
    name: String,
    out: f64,
}

/// Runtime state: never part of equality.
#[derive(Debug, Clone)]
struct FftLevels(Vec<FftSignal>);

impl Default for FftLevels {
    fn default() -> Self {
        Self::new(&Tracks::default(), &TrackLevels::default())
    }
}

impl FftLevels {
    fn new(tracks: &Tracks, levels: &TrackLevels) -> Self {
        let signal = |(t, name, _): (TrackId, &str, _)| FftSignal {
            id: fft_id(t),
            name: match t {
                TrackId::Custom(_) => name.to_owned(),
                _ => format!("FFT {name}"),
            },
            out: levels.get(t),
        };
        Self(tracks.list().into_iter().map(signal).collect())
    }
}

impl PartialEq for FftLevels {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// Signals of the user's own FFT tracks: below this.
const CUSTOM_FFT: Id = -1000;

/// The signal of FFT track `t`, an id no [`IdGen`] hands out.
pub fn fft_id(t: TrackId) -> Id {
    match t {
        TrackId::Low => -1,
        TrackId::Mid => -2,
        TrackId::High => -3,
        TrackId::Custom(n) => CUSTOM_FFT - n,
    }
}

/// The FFT track signal `id` stands for (one of the user's own may have
/// been removed).
pub fn fft_track(id: Id) -> Option<TrackId> {
    if id < CUSTOM_FFT {
        return Some(TrackId::Custom(CUSTOM_FFT - id));
    }
    TrackId::BUILT_IN.into_iter().find(|t| fft_id(*t) == id)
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
    /// Per program ref: the signal it reads, resolved this frame.
    deps: Vec<Option<Dep>>,
    error: Option<String>,
    /// Math nodes: the start value and each step's result, this frame's.
    results: Vec<f64>,
}

/// A signal by position: a node, or a part of one.
type Dep = (usize, Sub);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Sub {
    Node,
    /// Sequencer track.
    Track(usize),
    /// Panel control, and which of its values.
    Control(usize, usize),
    /// FFT track; it has no node.
    Fft(usize),
}

impl NodeRuntime {
    /// Compile `formula` if it changed and find the signals it reads.
    fn resolve(&mut self, formula: &str, index: &std::collections::HashMap<String, Dep>) {
        if self.compiled.as_ref().is_none_or(|(src, _)| src != formula) {
            self.compiled = Some((formula.to_owned(), Program::compile(formula)));
        }
        self.error = None;
        self.deps.clear();
        match &self.compiled {
            Some((_, Ok(p))) => {
                for r in p.refs() {
                    let d = index.get(r).copied();
                    if d.is_none() && self.error.is_none() {
                        self.error = Some(format!("no signal called '{r}'"));
                    }
                    self.deps.push(d);
                }
            }
            Some((_, Err(e))) => self.error = Some(e.to_string()),
            None => {}
        }
    }
}

impl NodeRuntime {
    /// Find the signals `m` reads.
    fn resolve_math(&mut self, m: &math::Math, by_id: &std::collections::HashMap<Id, Dep>) {
        self.compiled = None;
        self.error = None;
        self.deps.clear();
        for id in m.reads() {
            let d = id.and_then(|id| by_id.get(&id).copied());
            if id.is_some() && d.is_none() {
                self.error = Some("a signal it reads was deleted".into());
            }
            self.deps.push(d);
        }
    }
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

    /// A math node's start value and each step's result, this frame's
    /// (empty while it can't run).
    pub fn math_results(&self) -> &[f64] {
        &self.rt.results
    }
}

/// What a node does. Tagged by `type` so new kinds can be added without
/// breaking older files.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum NodeKind {
    /// A value set by hand, or by OSC / MIDI / cues through its parameter
    /// (`/composition/signals/<name>/value`). It moves between the
    /// parameter's `min` and `max`: 0 and 1 unless the user set others.
    Value { value: RangeParam },
    /// A formula over other signals ([`expr`]).
    Expr { formula: String },
    /// Steps of simple math on another signal ([`math`]).
    Math(Box<math::Math>),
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
    /// A control panel ([`panel`]); its controls are signals, their values
    /// parameters (`/composition/signals/<panel>/<control>`).
    Panel(Box<panel::Panel>),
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
            NodeKind::Math(_) => "Math",
            NodeKind::Lfo(_) => "LFO",
            NodeKind::Sequencer(_) => "Sequencer",
            NodeKind::Looper(_) => "Looper",
            NodeKind::Panel(_) => "Panel",
        }
    }
}

/// One signal as the bus publishes it: a node, a sequencer track, or a
/// value of a panel control.
#[derive(Debug, Clone, PartialEq)]
pub struct Output {
    pub id: Id,
    pub name: String,
    pub out: f64,
    /// Colour tracks and controls: the colour this frame.
    pub colour: Option<[f32; 4]>,
    /// The sequencer or panel it belongs to (None for nodes).
    pub parent: Option<Id>,
}

/// What nodes can read this frame.
#[derive(Debug, Clone, Copy, Default)]
pub struct SignalCtx<'a> {
    /// Seconds since the last frame, times the composition's speed.
    pub dt: f64,
    /// The same in real time (`None`: `dt`), for smoothing, which must go on
    /// at speed 0.
    pub wall_dt: Option<f64>,
    /// Composition beats (clock).
    pub beats: f64,
    /// Composition tempo (BPM).
    pub tempo: f64,
    /// Event parameters pressed since the last frame ([`crate::trigger`]).
    pub fired: &'a [Id],
    /// Event parameters held down now ([`crate::trigger::held`]).
    pub held: &'a [Id],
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
    /// Colours of colour tracks and controls, sorted by id.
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

    /// Colour of colour track (or colour control) `id` this frame.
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

    /// The FFT tracks and their levels now, before
    /// [`step`](Self::step) each frame.
    pub fn set_fft(&mut self, tracks: &Tracks, levels: &TrackLevels) {
        self.fft = FftLevels::new(tracks, levels);
    }

    /// The node called `name` (case, spaces and `_` ignored).
    pub fn by_name(&self, name: &str) -> Option<&SignalNode> {
        let n = norm(name);
        self.nodes.iter().find(|s| norm(&s.name) == n)
    }

    /// What is called `name`: a signal (its id), else a panel control with
    /// several signals (the control's id).
    pub fn id_by_name(&self, name: &str) -> Option<Id> {
        let n = norm(name);
        self.names()
            .into_iter()
            .find(|(_, nm, _)| norm(nm) == n)
            .map(|(id, _, _)| id)
            .or_else(|| self.controls().find(|c| norm(&c.name) == n).map(|c| c.id))
    }

    /// Every name on the bus: (id, name, parent for tracks and controls),
    /// nodes before what's in them.
    fn names(&self) -> Vec<(Id, std::borrow::Cow<'_, str>, Option<Id>)> {
        let mut v = Vec::with_capacity(self.nodes.len());
        for n in &self.nodes {
            v.push((n.id, n.name.as_str().into(), None));
            match &n.kind {
                NodeKind::Sequencer(q) => {
                    v.extend(q.tracks.iter().map(|t| (t.id, t.name.as_str().into(), Some(n.id))));
                }
                NodeKind::Panel(p) => {
                    for c in &p.controls {
                        v.extend(c.signals().map(|(id, name)| (id, name.into(), Some(n.id))));
                    }
                }
                _ => {}
            }
        }
        // Last: a signal of an older file with such a name comes first.
        v.extend(self.fft.0.iter().map(|f| (f.id, f.name.as_str().into(), None)));
        v
    }

    /// Every signal with this frame's output, in panel order (a
    /// sequencer's tracks and a panel's controls right after it), then the
    /// FFT tracks. Panels themselves have no output and aren't listed.
    pub fn outputs(&self) -> Vec<Output> {
        let mut v = Vec::new();
        for n in &self.nodes {
            if let NodeKind::Panel(p) = &n.kind {
                for c in &p.controls {
                    v.extend(c.signals().enumerate().map(|(k, (id, name))| Output {
                        id,
                        name,
                        out: c.out(k),
                        colour: c.rgba(),
                        parent: Some(n.id),
                    }));
                }
                continue;
            }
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
        v.extend(self.fft.0.iter().map(|f| Output {
            id: f.id,
            name: f.name.clone(),
            out: f.out,
            colour: None,
            parent: None,
        }));
        v
    }

    /// This frame's output of signal `id` (None for panels: only their
    /// controls are signals).
    pub fn output(&self, id: Id) -> Option<f64> {
        if fft_track(id).is_some() {
            return self.fft.0.iter().find(|f| f.id == id).map(|f| f.out);
        }
        if let Some(n) = self.node(id) {
            return (!matches!(n.kind, NodeKind::Panel(_))).then_some(n.out);
        }
        if let Some((_, t)) = self.track(id) {
            return Some(t.out);
        }
        self.controls().find_map(|c| {
            (0..c.body.parts())
                .find(|&k| c.body.part_id(k) == Some(id))
                .map(|k| c.out(k))
        })
    }

    /// Name of signal `id` (or of a panel, or a control by its own id).
    pub fn name_of(&self, id: Id) -> Option<String> {
        self.names()
            .into_iter()
            .find(|(i, _, _)| *i == id)
            .map(|(_, n, _)| n.into_owned())
            .or_else(|| self.controls().find(|c| c.id == id).map(|c| c.name.clone()))
    }

    /// Every panel's controls.
    pub fn controls(&self) -> impl Iterator<Item = &panel::Control> {
        self.nodes
            .iter()
            .filter_map(|n| match &n.kind {
                NodeKind::Panel(p) => Some(&p.controls),
                _ => None,
            })
            .flatten()
    }

    /// Panel node `id`.
    pub fn panel(&self, id: Id) -> Option<&panel::Panel> {
        match &self.node(id)?.kind {
            NodeKind::Panel(p) => Some(p),
            _ => None,
        }
    }

    pub fn panel_mut(&mut self, id: Id) -> Option<&mut panel::Panel> {
        match &mut self.node_mut(id)?.kind {
            NodeKind::Panel(p) => Some(p),
            _ => None,
        }
    }

    /// Panel control `id` (its own id or a value's), with its panel's id.
    pub fn control(&self, id: Id) -> Option<(Id, &panel::Control)> {
        self.nodes.iter().find_map(|n| match &n.kind {
            NodeKind::Panel(p) => p.control(id).map(|c| (n.id, c)),
            _ => None,
        })
    }

    /// Signal `id` is a panel button or toggle (one of a group's too): it is
    /// only ever off or on.
    pub fn is_on_off(&self, id: Id) -> bool {
        use panel::Kind;
        self.control(id).is_some_and(|(_, c)| {
            matches!(
                c.body.kind(),
                Kind::Button | Kind::Toggle | Kind::Toggles | Kind::Select
            )
        })
    }

    pub fn control_mut(&mut self, id: Id) -> Option<&mut panel::Control> {
        self.nodes.iter_mut().find_map(|n| match &mut n.kind {
            NodeKind::Panel(p) => p.control_mut(id),
            _ => None,
        })
    }

    /// The panel nodes, in list order.
    pub fn panels(&self) -> impl Iterator<Item = &SignalNode> {
        self.nodes.iter().filter(|n| matches!(n.kind, NodeKind::Panel(_)))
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

    /// Whether any of `names` is used on the bus by something other than
    /// `me` (a node, track or control id).
    fn taken(&self, me: Option<Id>, names: &[String]) -> bool {
        let own = |id: Id| me.is_some_and(|m| m == id || self.control(id).is_some_and(|(_, c)| c.id == m));
        let names: Vec<String> = names.iter().map(|n| norm(n)).collect();
        self.names()
            .iter()
            .any(|(id, n, _)| !own(*id) && names.contains(&norm(n)))
            || self
                .controls()
                .any(|c| Some(c.id) != me && names.contains(&norm(&c.name)))
    }

    /// Add a control of `kind` to panel `id`, at a free place, with a free
    /// name; its id. `None` if there's no such panel or no room.
    pub fn add_control(&mut self, ids: &mut IdGen, id: Id, kind: panel::Kind) -> Option<Id> {
        let (w, h) = panel::Panel::default_size(kind);
        let cells = self.panel_mut(id)?.make_room(w, h)?;
        let control = panel::Control {
            id: ids.alloc(),
            name: String::new(),
            cells,
            formula: None,
            body: panel::Body::new(ids, kind),
            seen: Vec::new(),
            layer_names: Vec::new(),
            outs: Vec::new(),
            rt: NodeRuntime::default(),
        };
        Some(self.insert_control(id, control, kind.stem()))
    }

    /// Put `c` on panel `id` as `<stem> <n>`.
    fn insert_control(&mut self, id: Id, mut c: panel::Control, stem: &str) -> Id {
        c.name = (1..)
            .map(|i| format!("{stem} {i}"))
            .find(|s| !self.taken(None, &c.names_as(s)))
            .unwrap_or_default();
        let cid = c.id;
        if let Some(p) = self.panel_mut(id) {
            p.controls.push(c);
        }
        cid
    }

    /// A copy of control `id` on the same panel (its values and formula,
    /// not what it follows); the copy's id. `None` when there's no room.
    pub fn duplicate_control(&mut self, ids: &mut IdGen, id: Id) -> Option<Id> {
        let (panel, c) = self.control(id)?;
        let mut c = c.clone();
        c.cells = self.panel_mut(panel)?.make_room(c.cells.w, c.cells.h)?;
        c.renew(ids);
        let stem = c
            .name
            .trim_end_matches(|x: char| x.is_ascii_digit())
            .trim_end()
            .to_owned();
        Some(self.insert_control(panel, c, &stem))
    }

    /// Give multi-slider `id` `n` faders, or a group `n` toggles (their names
    /// must be free).
    pub fn set_control_count(&mut self, ids: &mut IdGen, id: Id, n: u32) -> Result<(), NameError> {
        let Some((_, c)) = self.control(id) else {
            return Err(NameError::Empty);
        };
        let mut c = c.clone();
        let mut next = ids.clone();
        c.set_count(&mut next, n);
        if self.taken(Some(c.id), &c.names_as(&c.name)) {
            return Err(NameError::Taken);
        }
        if let Some(slot) = self.control_mut(id) {
            *slot = c;
            *ids = next;
        }
        Ok(())
    }

    /// Once a frame, before [`step`](Self::step): the controls whose toggles
    /// stand for the layers show `selected` (0-based), the layers being
    /// called `names`. Answers the layer one of them picked, to select it.
    pub fn sync_layers(&mut self, selected: Option<usize>, names: &[&str]) -> Option<usize> {
        self.sync(panel::Stands::Layers, selected, names)
    }

    /// The same for toggles that stand for the layer groups: `selected` and
    /// `names` are the groups'; the answer is a group picked here.
    pub fn sync_groups(&mut self, selected: Option<usize>, names: &[&str]) -> Option<usize> {
        self.sync(panel::Stands::Groups, selected, names)
    }

    fn sync(&mut self, what: panel::Stands, selected: Option<usize>, names: &[&str]) -> Option<usize> {
        let picked = self
            .controls()
            .filter_map(|c| c.picked(what))
            .find(|l| *l < names.len());
        let shown = picked.or(selected);
        for n in &mut self.nodes {
            if let NodeKind::Panel(p) = &mut n.kind {
                p.controls.iter_mut().for_each(|c| c.show(what, shown, names));
            }
        }
        picked
    }

    /// Any control's toggles stand for the layers.
    pub fn has_layer_toggles(&self) -> bool {
        self.controls().any(panel::Control::is_layers)
    }

    /// Any control's toggles stand for the layer groups.
    pub fn has_group_toggles(&self) -> bool {
        self.controls().any(panel::Control::is_groups)
    }

    /// Panel `id` as a file. What its controls follow (signals, drives)
    /// belongs to this composition and stays behind.
    pub fn export_panel(&self, id: Id) -> Option<panel::PanelFile> {
        let mut p = self.panel(id)?.clone();
        let mut ids = IdGen::new();
        for c in &mut p.controls {
            c.renew(&mut ids);
        }
        Some(panel::PanelFile {
            lavmfx_panel: panel::PanelFile::VERSION,
            name: self.node(id)?.name.clone(),
            panel: p,
        })
    }

    /// Add panel `f` (an imported file, or a copy) with fresh ids. Names in
    /// use here get a number, and the panel's formulas follow the new names.
    pub fn import_panel(&mut self, ids: &mut IdGen, f: panel::PanelFile) -> Id {
        let name = if !valid_name(&f.name) {
            None // an odd name in the file: the usual "Panel n"
        } else if self.taken(None, std::slice::from_ref(&f.name)) {
            let stem = f.name.trim_end_matches(|x: char| x.is_ascii_digit()).trim_end();
            Some(self.free_name(stem))
        } else {
            Some(f.name.trim().to_owned())
        };
        let id = self.add(ids, NodeKind::Panel(Box::default()));
        if let (Some(name), Some(n)) = (name, self.node_mut(id)) {
            n.name = name;
        }
        if let Some(p) = self.panel_mut(id) {
            (p.cols, p.rows) = (f.panel.cols, f.panel.rows);
        }
        let mut renamed: Vec<(String, String)> = Vec::new();
        for mut c in f.panel.controls {
            c.renew(ids);
            let old: Vec<String> = c.signals().map(|(_, n)| n).collect();
            let wanted = c.name.clone();
            let cid = if self.taken(None, &c.names_as(&wanted)) {
                let stem = wanted
                    .trim_end_matches(|x: char| x.is_ascii_digit())
                    .trim_end()
                    .to_owned();
                self.insert_control(id, c, &stem)
            } else {
                let cid = c.id;
                if let Some(p) = self.panel_mut(id) {
                    p.controls.push(c);
                }
                cid
            };
            if let Some((_, c)) = self.control(cid) {
                renamed.extend(old.into_iter().zip(c.signals().map(|(_, n)| n)));
            }
        }
        renamed.retain(|(a, b)| a != b);
        if !renamed.is_empty()
            && let Some(p) = self.panel_mut(id)
        {
            for f in p.controls.iter_mut().filter_map(|c| c.formula.as_mut()) {
                *f = expr::rename_refs(f, &renamed);
            }
        }
        id
    }

    /// A free name `"<stem> <n>"` with the lowest n ≥ 1 (unused by nodes
    /// and tracks).
    pub fn free_name(&self, stem: &str) -> String {
        (1..)
            .map(|i| format!("{stem} {i}"))
            .find(|s| !self.taken(None, std::slice::from_ref(s)))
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

    /// The colour a colour parameter takes from signal `id`: a colour track
    /// or colour control itself, or a sequencer's first colour track.
    pub fn colour_track(&self, id: Id) -> Option<Id> {
        if let Some((_, c)) = self.control(id) {
            return c.rgba().and(c.body.part_id(0));
        }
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

    /// Set value node `id` (clamped to its min..max); `false` if it isn't one.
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
                NodeKind::Expr { .. } | NodeKind::Math(_) => vec![],
                NodeKind::Lfo(l) => vec![&mut l.length, &mut l.phase, &mut l.width],
                NodeKind::Sequencer(q) => vec![&mut q.length, &mut q.position],
                NodeKind::Looper(l) => vec![&mut l.input],
                NodeKind::Panel(p) => p.controls.iter_mut().flat_map(|c| c.body.ranges_mut()).collect(),
            }
        })
    }

    /// Every panel's colour parameters, for the drive.
    pub fn color_params_mut(&mut self) -> impl Iterator<Item = &mut crate::param::ColorParam> {
        self.nodes
            .iter_mut()
            .filter_map(|n| match &mut n.kind {
                NodeKind::Panel(p) => Some(&mut p.controls),
                _ => None,
            })
            .flatten()
            .filter_map(|c| match &mut c.body {
                panel::Body::Colour { colour } => Some(colour),
                _ => None,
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

    /// Remove node, sequencer track or panel control `id`; `false` if there's none.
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
            if let NodeKind::Panel(p) = &mut n.kind
                && let Some(cid) = p.control(id).map(|c| c.id)
            {
                p.controls.retain(|c| c.id != cid);
                return true;
            }
        }
        false
    }

    /// Rename node, track or panel control `id` (trimmed). Its own current name is allowed.
    pub fn rename(&mut self, id: Id, name: &str) -> Result<(), NameError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(NameError::Empty);
        }
        if !valid_name(name) {
            return Err(NameError::Invalid);
        }
        if let Some((_, c)) = self.control(id) {
            if self.taken(Some(c.id), &c.names_as(name)) {
                return Err(NameError::Taken);
            }
            if let Some(c) = self.control_mut(id) {
                c.name = name.to_owned();
            }
            return Ok(());
        }
        if self.taken(Some(id), &[name.to_owned()]) {
            return Err(NameError::Taken);
        }
        if let Some(TrackId::Custom(_)) = fft_track(id) {
            // Its name lives with the tracks ([`Tracks::custom`]).
            let f = self.fft.0.iter_mut().find(|f| f.id == id).ok_or(NameError::Empty)?;
            f.name = name.to_owned();
        } else if let Some(node) = self.node_mut(id) {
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
        for (i, control) in order {
            if let NodeKind::Panel(p) = &mut self.nodes[i].kind {
                // The panel comes before its controls: every hand-set value
                // is there when their formulas run.
                let Some(k) = control else {
                    p.controls.iter_mut().for_each(|c| c.read(ctx));
                    continue;
                };
                let c = &p.controls[k];
                if c.formula.is_none() || c.rt.error.is_some() || c.rgba().is_some() {
                    continue;
                }
                for part in 0..c.outs.len() {
                    let NodeKind::Panel(p) = &self.nodes[i].kind else { break };
                    let c = &p.controls[k];
                    let env = Env {
                        val: c.out(part),
                        ..env
                    };
                    let v = self.eval(&c.rt, &env);
                    if let NodeKind::Panel(p) = &mut self.nodes[i].kind {
                        p.controls[k].outs[part] = v;
                    }
                }
                continue;
            }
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
            if let NodeKind::Math(m) = &self.nodes[i].kind {
                let rt = &self.nodes[i].rt;
                let results = if rt.error.is_none() {
                    let read: Vec<f64> = rt.deps.iter().map(|d| self.read(d)).collect();
                    m.run(&read, &rt.results, ctx.wall_dt.unwrap_or(ctx.dt))
                } else {
                    Vec::new()
                };
                let n = &mut self.nodes[i];
                n.out = results.last().copied().unwrap_or(0.0);
                n.rt.results = results;
                continue;
            }
            let out = match &self.nodes[i].kind {
                NodeKind::Value { value } => value.value,
                NodeKind::Lfo(_)
                | NodeKind::Sequencer(_)
                | NodeKind::Looper(_)
                | NodeKind::Panel(_)
                | NodeKind::Math(_) => unreachable!("stepped above"),
                NodeKind::Expr { .. } => self.eval(&self.nodes[i].rt, &env),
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
            if let NodeKind::Panel(p) = &n.kind {
                for c in &p.controls {
                    for k in 0..c.outs.len() {
                        let Some(id) = c.body.part_id(k) else { continue };
                        values.push((id, c.out(k)));
                        colours.extend(c.rgba().map(|rgba| (id, rgba)));
                    }
                }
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
        values.extend(self.fft.0.iter().map(|f| (f.id, f.out)));
        values.sort_unstable_by_key(|(i, _)| *i);
        colours.sort_unstable_by_key(|(i, _)| *i);
        SignalFrame { values, colours }
    }

    /// The latest output of the signal at `d` (none: 0).
    fn read(&self, d: &Option<Dep>) -> f64 {
        let Some((j, sub)) = *d else { return 0.0 };
        if let Sub::Fft(k) = sub {
            return self.fft.0.get(k).map_or(0.0, |f| f.out);
        }
        match (&self.nodes[j].kind, sub) {
            (_, Sub::Node) => self.nodes[j].out,
            (NodeKind::Sequencer(q), Sub::Track(t)) => q.tracks.get(t).map_or(0.0, |t| t.out),
            (NodeKind::Panel(p), Sub::Control(c, k)) => p.controls.get(c).map_or(0.0, |c| c.out(k)),
            _ => 0.0,
        }
    }

    /// Result of a resolved formula, 0 when it can't run.
    fn eval(&self, rt: &NodeRuntime, env: &Env) -> f64 {
        let (Some((_, Ok(p))), None) = (&rt.compiled, &rt.error) else {
            return 0.0;
        };
        // Up to this many referenced values live on the stack.
        let mut buf = [0.0f64; 32];
        let k = rt.deps.len();
        if k <= buf.len() {
            for (b, d) in buf.iter_mut().zip(&rt.deps) {
                *b = self.read(d);
            }
            p.eval(env, &buf[..k])
        } else {
            let vals: Vec<f64> = rt.deps.iter().map(|d| self.read(d)).collect();
            p.eval(env, &vals)
        }
    }

    /// Compile changed formulas and find the signals they read.
    fn resolve(&mut self) {
        let mut index: std::collections::HashMap<String, Dep> = Default::default();
        let mut by_id: std::collections::HashMap<Id, Dep> = Default::default();
        for (k, f) in self.fft.0.iter().enumerate() {
            index.insert(norm(&f.name), (0, Sub::Fft(k)));
            by_id.insert(f.id, (0, Sub::Fft(k)));
        }
        for (i, n) in self.nodes.iter().enumerate() {
            match &n.kind {
                // A panel has no value of its own.
                NodeKind::Panel(p) => {
                    for (c, ctl) in p.controls.iter().enumerate() {
                        for (k, (id, name)) in ctl.signals().enumerate() {
                            index.insert(norm(&name), (i, Sub::Control(c, k)));
                            by_id.insert(id, (i, Sub::Control(c, k)));
                        }
                    }
                    continue;
                }
                NodeKind::Sequencer(q) => {
                    for (k, t) in q.tracks.iter().enumerate() {
                        index.insert(norm(&t.name), (i, Sub::Track(k)));
                        by_id.insert(t.id, (i, Sub::Track(k)));
                    }
                }
                _ => {}
            }
            index.insert(norm(&n.name), (i, Sub::Node));
            by_id.insert(n.id, (i, Sub::Node));
        }
        for n in &mut self.nodes {
            if let NodeKind::Panel(p) = &mut n.kind {
                for c in &mut p.controls {
                    match &c.formula {
                        Some(f) => c.rt.resolve(f, &index),
                        None => c.rt = NodeRuntime::default(),
                    }
                }
            }
            match &n.kind {
                NodeKind::Expr { formula } => n.rt.resolve(formula, &index),
                NodeKind::Math(m) => n.rt.resolve_math(m, &by_id),
                _ => n.rt = NodeRuntime::default(),
            }
        }
    }

    /// Evaluation order: every node, and every panel control on its own
    /// (`Some(k)`), after what its formula reads; a panel before its
    /// controls. What is in a cycle gets an error.
    fn order(&mut self) -> Vec<(usize, Option<usize>)> {
        #[derive(Clone, Copy, PartialEq)]
        enum Mark {
            New,
            Open,
            Done,
        }
        struct Walk<'a> {
            deps: &'a [Vec<usize>],
            mark: Vec<Mark>,
            stack: Vec<usize>,
            out: Vec<usize>,
            cyc: Vec<usize>,
        }
        fn visit(w: &mut Walk<'_>, i: usize) {
            match w.mark[i] {
                Mark::Done => return,
                Mark::Open => {
                    // Everyone from `i` up the stack is in the loop.
                    if let Some(p) = w.stack.iter().position(|&s| s == i) {
                        w.cyc.extend_from_slice(&w.stack[p..]);
                    }
                    return;
                }
                Mark::New => {}
            }
            w.mark[i] = Mark::Open;
            w.stack.push(i);
            let deps = w.deps;
            for &d in &deps[i] {
                visit(w, d);
            }
            w.stack.pop();
            w.mark[i] = Mark::Done;
            w.out.push(i);
        }
        // Units: each node, a panel's controls right after it.
        let mut units: Vec<(usize, Option<usize>)> = Vec::with_capacity(self.nodes.len());
        let mut first = Vec::with_capacity(self.nodes.len());
        for (i, n) in self.nodes.iter().enumerate() {
            first.push(units.len());
            units.push((i, None));
            if let NodeKind::Panel(p) = &n.kind {
                units.extend((0..p.controls.len()).map(|k| (i, Some(k))));
            }
        }
        // FFT tracks come before everything: nothing to wait for.
        let unit = |d: &Dep| match d.1 {
            Sub::Fft(_) => None,
            Sub::Control(c, _) => Some(first[d.0] + 1 + c),
            _ => Some(first[d.0]),
        };
        let deps: Vec<Vec<usize>> = units
            .iter()
            .map(|&(i, k)| match (&self.nodes[i].kind, k) {
                (NodeKind::Panel(p), Some(k)) => std::iter::once(first[i])
                    .chain(p.controls[k].rt.deps.iter().flatten().filter_map(unit))
                    .collect(),
                _ => self.nodes[i].rt.deps.iter().flatten().filter_map(unit).collect(),
            })
            .collect();
        let mut w = Walk {
            deps: &deps,
            mark: vec![Mark::New; units.len()],
            stack: Vec::new(),
            out: Vec::with_capacity(units.len()),
            cyc: Vec::new(),
        };
        for i in 0..units.len() {
            visit(&mut w, i);
        }
        for &u in &w.cyc {
            let n = &mut self.nodes[units[u].0];
            let (name, rt) = match (&mut n.kind, units[u].1) {
                (NodeKind::Panel(p), Some(k)) => {
                    let c = &mut p.controls[k];
                    (&c.name, &mut c.rt)
                }
                _ => (&n.name, &mut n.rt),
            };
            rt.error = Some(format!("'{name}' depends on itself"));
        }
        w.out.into_iter().map(|u| units[u]).collect()
    }

    /// The signals math node `id` may read, in panel order: all but itself
    /// and those that depend on it.
    pub fn math_choices(&self, id: Id) -> Vec<Id> {
        let mut t = self.clone();
        t.resolve();
        // What depends on `id`, as (node, control).
        type Unit = (usize, Option<usize>);
        let unit = |d: &Dep| match d.1 {
            Sub::Fft(_) => None,
            Sub::Control(c, _) => Some((d.0, Some(c))),
            _ => Some((d.0, None)),
        };
        let mut reads: Vec<(Unit, Vec<Unit>)> = Vec::new();
        let mut tainted: Vec<Unit> = Vec::new();
        for (i, n) in t.nodes.iter().enumerate() {
            if n.id == id {
                tainted.push((i, None));
            }
            reads.push(((i, None), n.rt.deps.iter().flatten().filter_map(unit).collect()));
            if let NodeKind::Panel(p) = &n.kind {
                for (k, c) in p.controls.iter().enumerate() {
                    let deps = c.rt.deps.iter().flatten().filter_map(unit).collect();
                    reads.push(((i, Some(k)), deps));
                }
            }
        }
        while let Some(at) = reads
            .iter()
            .position(|(u, d)| !tainted.contains(u) && d.iter().any(|d| tainted.contains(d)))
        {
            tainted.push(reads[at].0);
        }
        let mut bad: Vec<Id> = Vec::new();
        for &(i, k) in &tainted {
            match (&t.nodes[i].kind, k) {
                (NodeKind::Panel(p), Some(k)) => bad.extend(p.controls[k].signals().map(|(id, _)| id)),
                _ => bad.push(t.nodes[i].id),
            }
        }
        let all = t.outputs().into_iter().map(|o| o.id);
        all.filter(|o| !bad.contains(o)).collect()
    }

    /// Would math node `id` as `m` work? As [`check_formula`](Self::check_formula).
    pub fn check_math(&self, id: Id, m: &math::Math) -> Result<(), String> {
        self.check_kind(id, NodeKind::Math(Box::new(m.clone())))
    }

    /// Would control `id` with `formula` work? As
    /// [`check_formula`](Self::check_formula).
    pub fn check_control_formula(&self, id: Id, formula: &str) -> Result<(), String> {
        let mut t = self.clone();
        let c = t.control_mut(id).ok_or("no such control")?;
        if c.rgba().is_some() {
            return Err("colour controls take no formula".into());
        }
        c.formula = Some(formula.to_owned());
        t.resolve();
        t.order();
        match t.control(id).and_then(|(_, c)| c.error()) {
            Some(e) => Err(e.to_owned()),
            None => Ok(()),
        }
    }

    /// Would node `id` with `formula` work? The error the node would show
    /// (bad syntax, an unknown signal, a cycle), checked before an edit is
    /// accepted.
    pub fn check_formula(&self, id: Id, formula: &str) -> Result<(), String> {
        let formula = formula.to_owned();
        self.check_kind(id, NodeKind::Expr { formula })
    }

    fn check_kind(&self, id: Id, kind: NodeKind) -> Result<(), String> {
        let mut t = self.clone();
        t.node_mut(id).ok_or("no such signal")?.kind = kind;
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

    /// The FFT tracks are signals without a node; a parameter follows one
    /// through its External FFT drive, whichever way it was connected.
    #[test]
    fn fft_tracks_are_signals() {
        let mut c = crate::Composition::new("T", 1, 1);
        let [low, _, high] = TrackId::BUILT_IN.map(fft_id);
        assert_eq!(
            (fft_track(low), fft_track(0), fft_track(1)),
            (Some(TrackId::Low), None, None)
        );
        assert_eq!(c.signals.id_by_name("fft_low"), Some(low));
        let f = c.signals.add(
            &mut c.ids,
            NodeKind::Expr {
                formula: "fft_low * 2".into(),
            },
        );
        assert_eq!(c.signals.rename(f, "FFT High"), Err(NameError::Taken));
        let before = c.signals.clone();
        let mut heard = crate::fft::SILENT;
        (heard[3], heard[30]) = (0.25, 0.75);
        let mut levels = TrackLevels::default();
        levels.step(&Tracks::default(), &heard, 0.0);
        c.signals.set_fft(&Tracks::default(), &levels);
        assert_eq!(c.signals, before, "a level isn't an edit");
        let fr = c.signals.step(&SignalCtx::default());
        assert_eq!((fr.get(high), fr.get(f)), (Some(0.75), Some(0.5)));
        assert_eq!(c.signals.output(high), Some(0.75));
        let saved = serde_json::to_value(&c.signals).unwrap();
        assert_eq!(saved.as_array().map(Vec::len), Some(1), "only the formula is saved");

        let m = &mut c.layers[0].master;
        assert!(m.follow_signal(high));
        assert!(!m.follow_signal(high), "it does already");
        assert_eq!((m.followed_track(), m.inputs.is_none()), (Some(TrackId::High), true));
        m.drive.as_mut().unwrap().fft.gain = 2.0;
        assert!(m.follow_signal(low));
        assert_eq!(m.drive.as_ref().unwrap().fft.gain, 2.0, "its settings stay");
        let n = crate::fft::Followers::default();
        c.drive(&crate::drive::DriveFrame {
            fft_followers: Some(&n),
            ..Default::default()
        });
        assert_eq!(n.into_list(), [(TrackId::Low, c.layers[0].master.id)]);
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
        assert_eq!(f.len(), 2 + 3, "and the FFT tracks");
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
        assert_eq!(c.signals.name_of(t1).as_deref(), Some("Track 1"));
        let t2 = c.signals.add_track(&mut c.ids, q, TrackKind::Bool).unwrap();
        assert_eq!(c.signals.name_of(t2).as_deref(), Some("Track 2"));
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
        assert_eq!(names[..5], ["Sequencer 1", "Kick", "Track 2", "Value 1", "Formula 1"]);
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
        assert_eq!(back.signals.name_of(t1).as_deref(), Some("Kick"));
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
        assert!(!h.commit(&c), "a hand pick under a track isn't an edit either");
        // Saved with the binding, not the runtime state.
        let json = serde_json::to_string(&c.dashboard).unwrap();
        assert!(json.contains("\"bindings\"") && !json.contains("rt_last"), "{json}");
        // A plain colour keeps its JSON.
        let plain = serde_json::to_value(ColorParam::new(1, "#fff")).unwrap();
        assert!(plain.get("inputs").is_none());
        // Unbinding the track puts back the own colour: the last hand pick.
        if let Some(Param::Color(p)) = c.dashboard.get_mut("Tint") {
            assert!(p.unbind_input(None));
            assert_eq!(p.value, "#123456ff");
            assert!(p.inputs.is_none());
        }
        assert!(h.commit(&c), "removing the input is an edit");
        // Without a hand pick: the colour from before the track.
        if let Some(Param::Color(p)) = c.dashboard.get_mut("Tint") {
            p.inputs.get_or_insert_with(Default::default).bind(t);
        }
        assert_eq!(run(&mut c, 1.0), "#ff0000ff");
        if let Some(Param::Color(p)) = c.dashboard.get_mut("Tint") {
            p.unbind_input(Some(t));
            assert_eq!(p.value, "#123456ff");
        }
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

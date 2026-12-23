//! Control addresses, shared by keyboard shortcuts, OSC, MIDI and REST.
//!
//! Everything is addressed with OSC-style paths: `/composition/layers/2/clips/3/connect`,
//! `/composition/selectedlayer/video/opacity`,
//! `/composition/layers/1/video/effects/transform/positionx`.
//!
//! Commands (connect a clip, launch a column, tap tempo…) come back as an
//! [`Action`] for the app to run. Anything else is looked up as a parameter in
//! the composition's REST-shaped JSON: each segment matches a key with case,
//! spaces and `_` ignored, numbers are 1-based list indices, effects match by
//! name, and the `params` / `effect` / `mixer` levels may be skipped (common
//! OSC paths leave some of them out). So every param is reachable without a
//! hand-written table.

use std::cell::Cell;

use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value as J};

use crate::model::Composition;

mod pattern;
pub use pattern::{expand, is_pattern};

/// A value sent to an address.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// Button press without a value (keyboard, REST trigger).
    Trigger,
    /// OSC float: **normalised 0..1** over a range param's min..max.
    Float(f64),
    /// OSC int: a choice index, or a value in the param's own units.
    Int(i64),
    Bool(bool),
    Str(String),
    /// Add this many units (keyboard tempo −/+, choice next/previous).
    Step(f64),
}

impl Value {
    /// Button semantics: press (true) or release (false).
    pub fn pressed(&self) -> bool {
        match self {
            Value::Trigger | Value::Step(_) => true,
            Value::Bool(b) => *b,
            Value::Int(i) => *i != 0,
            Value::Float(f) => *f >= 0.5,
            Value::Str(_) => false,
        }
    }
}

/// What `selectedlayer` / `selectedclip` / `selectedgroup` stand for (0-based).
#[derive(Debug, Clone, Copy, Default)]
pub struct Selection {
    pub layer: Option<usize>,
    /// (layer, column) in the active deck.
    pub clip: Option<(usize, usize)>,
    /// The selected layer group (what a Group panel following it shows).
    pub group: Option<usize>,
}

/// Commands the app runs (indices 0-based).
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// `on` = false is the release of a press (piano trigger style).
    ConnectClip {
        layer: usize,
        column: usize,
        on: bool,
    },
    SelectClip {
        layer: usize,
        column: usize,
    },
    /// Remove the clip's content (REST `…/clips/{i}/clear`).
    ClearClip {
        layer: usize,
        column: usize,
    },
    /// A fader or signal over the layer's clips stands on this one: launch
    /// it, unless it launched it last.
    SweepClip {
        layer: usize,
        column: usize,
    },
    ConnectColumn(usize),
    /// [`SweepClip`](Self::SweepClip) for columns.
    SweepColumn(usize),
    ConnectPrevColumn,
    ConnectNextColumn,
    ConnectPrevClip(usize),
    ConnectNextClip(usize),
    ClearLayer(usize),
    DisconnectAll,
    SelectLayer(usize),
    /// Select layer group `n` (the Group panel shows it).
    SelectGroup(usize),
    /// A fader or signal over the groups stands on this one: select it,
    /// unless it stood there last (a hand may have selected another since).
    SweepGroup(usize),
    /// The group after / before the selected one (wraps round).
    SelectPrevGroup,
    SelectNextGroup,
    /// Making, filling and emptying layer groups, as the Group panel does.
    Group(GroupCmd),
    SelectDeck(usize),
    SelectPrevDeck,
    SelectNextDeck,
    TempoTap,
    Resync,
    /// The toolbar's other tempo buttons (`/composition/tempocontroller/…`).
    Tempo(TempoCmd),
    /// Start / stop recording the composition (`/composition/record`).
    ToggleRecord,
    /// Jump to a cue of a clip (`column` None = the layer's playing clip).
    JumpCue {
        layer: usize,
        column: Option<usize>,
        cue: CueTarget,
    },
    /// Recall a parameter cue (`/composition/cuelist/…`): cue n, or GO / back
    /// through the list.
    RecallCue(CueTarget),
    /// Show cues' Auto on / off (`/composition/cuelist/auto`).
    ToggleCueAuto,
    /// Timeline transport (`/composition/timeline/…`).
    Timeline(TimelineCmd),
    /// The timecode we send (`/composition/timecode/…`).
    Timecode(TimecodeCmd),
    /// Set cue `cue` at the playhead (None, or past the last: a new one).
    SetCue {
        layer: usize,
        column: Option<usize>,
        cue: Option<usize>,
    },
    /// A Media Bin command (`/composition/bins/<b>/…`), for the bin with this id.
    Bin {
        bin: crate::Id,
        cmd: BinCmd,
    },
}

/// Layer group edits (indices 0-based); the app runs them like the grid's
/// and the Group panel's buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupCmd {
    /// A new group with the selected layer (out of its old group); with
    /// none selected, with a new empty layer on top (`/composition/newgroup`).
    New,
    /// A new group with this layer, out of its old group (`…/layers/<n>/newgroup`).
    NewWith(usize),
    /// Dissolve the group; its layers stay (`…/layergroups/<g>/ungroup`).
    Ungroup(usize),
    /// Remove the group and its layers (`…/layergroups/<g>/delete`).
    Delete(usize),
    /// Into the group: `layer`, or (None) the selected layer when it isn't
    /// in it yet, else a new empty layer on top of the group
    /// (`…/layergroups/<g>/addlayer`, `…/addlayer/<n>`).
    AddLayer { group: usize, layer: Option<usize> },
    /// A new empty layer on top of the group (`…/layergroups/<g>/newlayer`).
    NewLayer(usize),
    /// Take the layer out of its group (`…/layers/<n>/ungroup`).
    Leave(usize),
    /// Move the layer one up / down: inside its group, or over a whole
    /// group when it's in none (`…/layers/<n>/moveup`, `…/movedown`).
    Move { layer: usize, up: bool },
    /// Move the group's block of layers one up / down in the grid: past the
    /// group or layer next to it (`…/layergroups/<g>/moveup`, `…/movedown`).
    MoveGroup { group: usize, up: bool },
}

/// Media Bin commands. Slots and pages are 0-based; a slot keeps its number
/// while clips around it are removed (they leave gaps).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinCmd {
    /// Launch the clip in `slot` of `page` (None: the page the bin shows).
    /// `fresh`: not when it's the clip the bin launched last (a fader
    /// sweeping over the slots launches each once).
    Connect {
        page: Option<usize>,
        slot: usize,
        fresh: bool,
    },
    /// The next (1) / previous (-1) clip of the shown page.
    Step(isize),
    /// A random clip of the shown page.
    Random,
    /// Stop the bin's clips on their layers (and drop its waiting launches).
    Clear,
    /// Show page n.
    Page(usize),
    /// The next (1) / previous (-1) page.
    StepPage(isize),
    /// Settings of the bin's bar (`voice`, `trigger`, `layer`, `layers/<n>`,
    /// `autoeject`, `preload`, `clickpreview`, `autopilot`), resolved against
    /// the bin as it is.
    Voice(crate::bin::Voice),
    /// A [`CLIP_BEAT_SNAP`](crate::defaults::CLIP_BEAT_SNAP) option.
    Trigger(&'static str),
    /// Play on these layers only (by id); none = the selected layer.
    Targets(TargetSet),
    /// Tick (or untick) one layer.
    Target {
        layer: crate::Id,
        on: bool,
    },
    AutoEject(bool),
    Preload(bool),
    /// A click previews instead of playing.
    ClickPreviews(bool),
    AutoPilot(crate::bin::BinAutoPilot),
}

/// The bin's layers when one address sets them all: none (the selected
/// layer) or one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetSet {
    Selected,
    Only(crate::Id),
}

/// One of `n` options picked by a value: a number from 1, a float 0..1 over
/// them, a step or a press (the next / previous after `cur`, wrapping), or a
/// name (`by_name`) or number as text.
pub fn pick_option(n: usize, cur: usize, v: &Value, by_name: impl Fn(&str) -> Option<usize>) -> Option<usize> {
    if n == 0 {
        return None;
    }
    match v {
        Value::Int(i) if *i >= 1 => Some((*i as usize - 1).min(n - 1)),
        Value::Float(f) => Some(((f.clamp(0.0, 1.0) * n as f64) as usize).min(n - 1)),
        Value::Step(d) if *d < 0.0 => Some((cur + n - 1) % n),
        Value::Step(d) if *d > 0.0 => Some((cur + 1) % n),
        Value::Trigger => Some((cur + 1) % n),
        Value::Str(s) => match s.trim().parse::<usize>() {
            Ok(i) => i.checked_sub(1).filter(|&i| i < n),
            Err(_) => by_name(s),
        },
        _ => None,
    }
}

/// What a value sent to a row of slots (`…/clip`, `…/column`) picks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SlotPick {
    /// This slot (0-based).
    At(usize),
    /// The slot a fader stands on: launched once, however often it moves there.
    Sweep(usize),
    /// The next (1) / previous (-1) one.
    Step(isize),
}

/// An int is a slot number (from 1), a float 0..1 sweeps over the `n` slots,
/// a step moves to the next / previous (a bare press: the next); text is a
/// slot number or a name (`by_name`).
fn pick_slot(n: usize, v: &Value, by_name: impl Fn(&str) -> Option<usize>) -> Option<SlotPick> {
    match v {
        Value::Int(i) if *i >= 1 => Some(SlotPick::At(*i as usize - 1)),
        Value::Float(f) if n > 0 => Some(SlotPick::Sweep(((f.clamp(0.0, 1.0) * n as f64) as usize).min(n - 1))),
        Value::Step(d) if *d != 0.0 => Some(SlotPick::Step(d.signum() as isize)),
        Value::Trigger => Some(SlotPick::Step(1)),
        Value::Str(s) => match s.trim().parse::<usize>() {
            Ok(i) => i.checked_sub(1),
            Err(_) => by_name(s),
        }
        .map(SlotPick::At),
        _ => None,
    }
}

/// How many slots of layer `l` a fader sweeps over: up to its last clip.
pub fn clip_slots(l: &crate::model::Layer) -> usize {
    l.clips.iter().rposition(|c| !c.is_empty()).map_or(0, |i| i + 1)
}

/// How many columns a fader sweeps over: not the spare one on the right.
pub fn column_slots(comp: &Composition) -> usize {
    comp.columns.len().saturating_sub(1).max(1).min(comp.columns.len())
}

/// `/composition/layers/<l>/clip`, `/composition/column` and
/// `/composition/group`: a grid clip, a column or the selected layer group
/// picked by value ([`pick_slot`]). `None`: another address.
fn pick_action(comp: &Composition, segs: &[&str], v: &Value) -> Option<Outcome> {
    let out = |a| Some(Outcome::Action(a));
    match segs {
        ["layers", l, "clip"] => {
            let layer = index(l)?;
            let x = comp.layers.get(layer)?;
            let by_name = |s: &str| {
                x.clips
                    .iter()
                    .position(|c| !c.is_empty() && norm(&c.name.value) == norm(s))
            };
            match pick_slot(clip_slots(x), v, by_name) {
                Some(SlotPick::At(column)) => out(Action::ConnectClip {
                    layer,
                    column,
                    on: true,
                }),
                Some(SlotPick::Sweep(column)) => out(Action::SweepClip { layer, column }),
                Some(SlotPick::Step(1)) => out(Action::ConnectNextClip(layer)),
                Some(SlotPick::Step(_)) => out(Action::ConnectPrevClip(layer)),
                None => Some(Outcome::Ignored),
            }
        }
        ["column"] => {
            let by_name = |s: &str| comp.columns.iter().position(|c| norm(&c.name.value) == norm(s));
            match pick_slot(column_slots(comp), v, by_name) {
                Some(SlotPick::At(c)) => out(Action::ConnectColumn(c)),
                Some(SlotPick::Sweep(c)) => out(Action::SweepColumn(c)),
                Some(SlotPick::Step(1)) => out(Action::ConnectNextColumn),
                Some(SlotPick::Step(_)) => out(Action::ConnectPrevColumn),
                None => Some(Outcome::Ignored),
            }
        }
        ["group"] => {
            let groups = &comp.layergroups;
            let by_name = |s: &str| groups.iter().position(|g| norm(&g.name.value) == norm(s));
            match pick_slot(groups.len(), v, by_name) {
                Some(SlotPick::At(g)) if g < groups.len() => out(Action::SelectGroup(g)),
                Some(SlotPick::Sweep(g)) => out(Action::SweepGroup(g)),
                Some(SlotPick::Step(_)) if groups.is_empty() => Some(Outcome::Ignored),
                Some(SlotPick::Step(1)) => out(Action::SelectNextGroup),
                Some(SlotPick::Step(_)) => out(Action::SelectPrevGroup),
                _ => Some(Outcome::Ignored),
            }
        }
        _ => None,
    }
}

/// A switch set by a value: on / off as given (a float from 0.5 is on), a
/// press or step flips `cur`.
fn switch_value(cur: bool, v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        Value::Int(i) => Some(*i != 0),
        Value::Float(f) => Some(*f >= 0.5),
        Value::Trigger | Value::Step(_) => Some(!cur),
        Value::Str(s) => match norm(s).as_str() {
            "on" | "true" | "1" => Some(true),
            "off" | "false" | "0" => Some(false),
            _ => None,
        },
    }
}

/// What a bin address lights on a controller (see [`bin_lamp`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinLamp {
    /// Lit while this bin clip plays.
    Clip(crate::Id),
    /// Lit while the bin shows this page.
    Page { bin: crate::Id, page: usize },
    /// A slot with nothing in it (a gap, past the end): dark.
    Off,
}

/// The bin a segment names: its number (1-based) or its name (compared as
/// [`norm`] makes it).
fn find_bin<'a>(comp: &'a Composition, seg: &str) -> Option<&'a crate::bin::MediaBin> {
    match seg.parse::<usize>() {
        Ok(n) => comp.bins.get(n.checked_sub(1)?),
        Err(_) => comp.bins.iter().find(|b| norm(&b.name) == seg),
    }
}

/// `/composition/bins/<b>/…` (segments after `bins`) with value `v`.
/// `None`: no such bin or address.
fn bin_action(comp: &Composition, sel: &Selection, segs: &[&str], v: &Value) -> Option<Outcome> {
    use BinCmd::*;
    let (b, rest) = segs.split_first()?;
    let bin = find_bin(comp, b)?;
    let out = |cmd| Outcome::Action(Action::Bin { bin: bin.id, cmd });
    let press = |cmd| Some(if v.pressed() { out(cmd) } else { Outcome::Ignored });
    match rest {
        ["clips", i, "connect"] => press(Connect {
            page: None,
            slot: index(i)?,
            fresh: false,
        }),
        ["pages", p, "clips", i, "connect"] => press(Connect {
            page: Some(index(p)?),
            slot: index(i)?,
            fresh: false,
        }),
        ["pages", p, "select"] => press(Page(index(p)?)),
        ["connectnextclip" | "next"] => press(Step(1)),
        ["connectprevclip" | "prev" | "previous"] => press(Step(-1)),
        ["connectrandomclip" | "random"] => press(Random),
        ["clear" | "disconnect"] => press(Clear),
        ["selectnextpage" | "nextpage"] => press(StepPage(1)),
        ["selectprevpage" | "prevpage" | "previouspage"] => press(StepPage(-1)),
        // By value: an int is a slot number (1-based), a float 0..1 sweeps
        // over the shown page's slots, a step moves to the next / previous
        // (a bare press: the next); text (REST) is a slot number or a clip name.
        ["clip"] => {
            let page = bin.current()?;
            let by_name = |s: &str| {
                page.clips
                    .iter()
                    .position(|c| !c.is_empty() && norm(&c.name.value) == norm(s))
            };
            let at = |slot, fresh| {
                out(Connect {
                    page: None,
                    slot,
                    fresh,
                })
            };
            Some(match pick_slot(page.clips.len(), v, by_name) {
                Some(SlotPick::At(slot)) => at(slot, false),
                Some(SlotPick::Sweep(slot)) => at(slot, true),
                Some(SlotPick::Step(d)) => out(Step(d)),
                None => Outcome::Ignored,
            })
        }
        ["voice"] => {
            use crate::bin::Voice as V;
            let cur = V::ALL.iter().position(|x| *x == bin.voice).unwrap_or(0);
            let i = pick_option(V::ALL.len(), cur, v, |s| {
                V::from_name(s).and_then(|x| V::ALL.iter().position(|y| *y == x))
            });
            Some(i.map_or(Outcome::Ignored, |i| out(BinCmd::Voice(V::ALL[i]))))
        }
        // A press on one mode: `voice/cycle`.
        ["voice", name] => {
            let voice = crate::bin::Voice::from_name(name)?;
            Some(if v.pressed() {
                out(BinCmd::Voice(voice))
            } else {
                Outcome::Ignored
            })
        }
        ["autopilot"] => {
            use crate::bin::BinAutoPilot as A;
            // The autopilot of the layer the bin plays on.
            let selected = sel.layer.and_then(|l| comp.layers.get(l)).map(|l| l.id);
            let now = comp.bin_autopilot(bin, selected);
            let cur = A::ALL.iter().position(|x| *x == now).unwrap_or(0);
            let i = pick_option(A::ALL.len(), cur, v, |s| {
                A::from_name(s).and_then(|x| A::ALL.iter().position(|y| *y == x))
            });
            Some(i.map_or(Outcome::Ignored, |i| out(BinCmd::AutoPilot(A::ALL[i]))))
        }
        ["trigger" | "quantise"] => {
            use crate::defaults::CLIP_BEAT_SNAP as OPTS;
            let cur = OPTS.iter().position(|o| *o == bin.quantise).unwrap_or(0);
            let i = pick_option(OPTS.len(), cur, v, |s| {
                let s = match norm(s).as_str() {
                    "immediately" => "none".to_owned(),
                    "composition" => norm(OPTS[0]),
                    n => n.to_owned(),
                };
                OPTS.iter().position(|o| norm(o) == s)
            });
            Some(i.map_or(Outcome::Ignored, |i| out(BinCmd::Trigger(OPTS[i]))))
        }
        // One layer to play on (0 / "selected": the selected layer), or a
        // float over "selected" and each layer, a press: the next of those.
        ["layer"] => {
            let ids: Vec<crate::Id> = comp.layers.iter().map(|l| l.id).collect();
            let cur = match bin.targets.as_slice() {
                [one] => ids.iter().position(|i| i == one).map_or(0, |k| k + 1),
                _ => 0,
            };
            let pick = match v {
                Value::Int(0) => Some(0),
                Value::Int(i) if *i >= 1 => Some((*i as usize).min(ids.len())),
                Value::Str(s) if norm(s) == "selected" => Some(0),
                Value::Str(s) => match s.trim().parse::<usize>() {
                    Ok(i) => Some(i.min(ids.len())),
                    Err(_) => comp
                        .layers
                        .iter()
                        .position(|l| norm(&l.name.value) == norm(s))
                        .map(|k| k + 1),
                },
                _ => pick_option(ids.len() + 1, cur, v, |_| None),
            };
            Some(match pick {
                Some(0) => out(Targets(TargetSet::Selected)),
                Some(k) => out(Targets(TargetSet::Only(ids[k - 1]))),
                None => Outcome::Ignored,
            })
        }
        // A press on one layer: the bin plays there (`layer/2`).
        ["layer", n] => {
            let layer = comp.layers.get(index(n)?)?.id;
            Some(if v.pressed() {
                out(Targets(TargetSet::Only(layer)))
            } else {
                Outcome::Ignored
            })
        }
        ["layers", n] => {
            let layer = comp.layers.get(index(n)?)?.id;
            let cur = bin.targets.contains(&layer);
            Some(switch_value(cur, v).map_or(Outcome::Ignored, |on| out(Target { layer, on })))
        }
        ["autoeject"] => Some(switch_value(bin.auto_eject, v).map_or(Outcome::Ignored, |on| out(AutoEject(on)))),
        ["preload"] => Some(switch_value(bin.preload, v).map_or(Outcome::Ignored, |on| out(Preload(on)))),
        ["clickpreview"] => {
            Some(switch_value(bin.click_previews, v).map_or(Outcome::Ignored, |on| out(ClickPreviews(on))))
        }
        ["page"] => Some(match *v {
            Value::Str(ref s) => {
                let page = match s.trim().parse::<usize>() {
                    Ok(n) => n.checked_sub(1),
                    Err(_) => bin.pages.iter().position(|p| norm(&p.name) == norm(s)),
                };
                page.map_or(Outcome::Ignored, |p| out(Page(p)))
            }
            Value::Int(n) if n >= 1 => out(Page(n as usize - 1)),
            Value::Float(f) => {
                let n = bin.pages.len().max(1);
                out(Page(((f.clamp(0.0, 1.0) * n as f64) as usize).min(n - 1)))
            }
            Value::Step(d) if d != 0.0 => out(StepPage(d.signum() as isize)),
            Value::Trigger => out(StepPage(1)),
            _ => Outcome::Ignored,
        }),
        _ => None,
    }
}

/// The bin clip or page a control address lights (MIDI feedback): a slot's
/// `connect` (the clip in it now) or a page's `select`.
pub fn bin_lamp(comp: &Composition, address: &str) -> Option<BinLamp> {
    let segs = segments(address, &Selection::default())?;
    let refs: Vec<&str> = segs.iter().map(String::as_str).collect();
    let ["bins", b, rest @ ..] = refs.as_slice() else {
        return None;
    };
    let bin = find_bin(comp, b)?;
    let (page, slot) = match rest {
        ["clips", i, "connect"] => (bin.page, index(i)?),
        ["pages", p, "clips", i, "connect"] => (index(p)?, index(i)?),
        ["pages", p, "select"] => {
            return Some(BinLamp::Page {
                bin: bin.id,
                page: index(p)?,
            });
        }
        _ => return None,
    };
    Some(
        bin.clip((page, slot))
            .filter(|c| !c.is_empty())
            .map_or(BinLamp::Off, |c| BinLamp::Clip(c.id)),
    )
}

/// Commands to the free-running timecode generator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimecodeCmd {
    Start,
    Stop,
    Toggle,
    /// Back to the start timecode (running or not stays as it is).
    Restart,
}

/// Tempo commands: the toolbar's buttons next to BPM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TempoCmd {
    /// −1 BPM (`tempominus`).
    Minus,
    /// +1 BPM (`tempoplus`).
    Plus,
    /// Half the tempo (`tempohalve`).
    Halve,
    /// Double the tempo (`tempodouble`).
    Double,
    /// Nudge slower while `true` (held: `tempopull`).
    Pull(bool),
    /// Nudge faster while `true` (held: `tempopush`).
    Push(bool),
    /// Follow the tempo detected on the External FFT input, on / off (`autotempo`).
    ToggleAuto,
    /// Stop / run the beat clock (`pause`).
    TogglePause,
    /// Ableton Link on / off (`link`).
    ToggleLink,
}

/// Addresses held from press to release: the press is `true`, the release
/// `false` (tempo nudge).
pub fn is_held(address: &str) -> bool {
    matches!(
        address.rsplit('/').next().map(norm).as_deref(),
        Some("tempopull" | "tempopush")
    )
}

/// Timeline transport commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimelineCmd {
    Play,
    Stop,
    /// Play when stopped, stop when playing.
    Toggle,
    /// Back to the start (of the loop region while looping).
    Restart,
    /// Loop region on / off.
    Loop,
}

/// Which cue a jump goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CueTarget {
    /// 0-based.
    Index(usize),
    Next,
    Prev,
}

/// Cue address tail (after `…/clips/{c}` or `…/layers/{l}`):
/// `cues/{n}/jump`, `cues/next`, `cues/prev`, `cues/{n}/set`, `cues/add`.
fn cue_action(layer: usize, column: Option<usize>, tail: &[&str]) -> Option<Action> {
    Some(match tail {
        ["cues", "next"] => Action::JumpCue {
            layer,
            column,
            cue: CueTarget::Next,
        },
        ["cues", "prev"] => Action::JumpCue {
            layer,
            column,
            cue: CueTarget::Prev,
        },
        ["cues", "add"] => Action::SetCue {
            layer,
            column,
            cue: None,
        },
        ["cues", n, "jump"] => Action::JumpCue {
            layer,
            column,
            cue: CueTarget::Index(index(n)?),
        },
        ["cues", n, "set"] => Action::SetCue {
            layer,
            column,
            cue: Some(index(n)?),
        },
        _ => return None,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Action(Action),
    /// A parameter was written.
    Changed,
    /// Known address, nothing to do (a button release).
    Ignored,
    /// No such address here.
    Unknown,
}

/// `address` of a layer's own control (not one of its clips') written for
/// whichever layer is selected: `/composition/layers/2/autopilot/next` →
/// `/composition/selectedlayer/autopilot/next`. `None` for other addresses.
pub fn on_selected_layer(address: &str) -> Option<String> {
    let rest = address.strip_prefix("/composition/layers/")?;
    let (n, tail) = rest.split_once('/')?;
    if index(n).is_none() || tail.is_empty() || norm(tail.split('/').next()?) == "clips" {
        return None;
    }
    Some(format!("/composition/selectedlayer/{tail}"))
}

/// Address segment as compared: lowercase letters and digits only.
pub fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Split an address into normalised segments with the selection substituted;
/// `None` when it isn't a `/composition/…` address or names an empty selection.
fn segments(address: &str, sel: &Selection) -> Option<Vec<String>> {
    let mut it = address.split('/').filter(|s| !s.is_empty()).map(norm);
    if it.next()? != "composition" {
        return None;
    }
    let mut out = Vec::new();
    for s in it {
        match s.as_str() {
            "selectedlayer" => {
                out.push("layers".into());
                out.push((sel.layer? + 1).to_string());
            }
            "selectedclip" => {
                let (l, c) = sel.clip?;
                out.extend([
                    "layers".into(),
                    (l + 1).to_string(),
                    "clips".into(),
                    (c + 1).to_string(),
                ]);
            }
            "selectedgroup" => {
                out.push("layergroups".into());
                out.push((sel.group? + 1).to_string());
            }
            _ => out.push(s),
        }
    }
    // `/composition/signals/<name>` is short for the value node's `…/value`.
    if out.len() == 2 && out[0] == "signals" {
        out.push("value".into());
    }
    Some(out)
}

fn index(s: &str) -> Option<usize> {
    s.parse::<usize>().ok().filter(|&n| n > 0).map(|n| n - 1)
}

fn action(segs: &[&str]) -> Option<Action> {
    use Action::*;
    Some(match segs {
        ["connectprevcolumn"] => ConnectPrevColumn,
        ["connectnextcolumn"] => ConnectNextColumn,
        ["disconnectall"] => DisconnectAll,
        ["selectprevdeck"] => SelectPrevDeck,
        ["selectnextdeck"] => SelectNextDeck,
        ["selectprevgroup"] => SelectPrevGroup,
        ["selectnextgroup"] => SelectNextGroup,
        ["layergroups" | "groups", n, "select"] => SelectGroup(index(n)?),
        ["newgroup"] => Group(GroupCmd::New),
        ["layergroups" | "groups", g, "ungroup"] => Group(GroupCmd::Ungroup(index(g)?)),
        ["layergroups" | "groups", g, "delete"] => Group(GroupCmd::Delete(index(g)?)),
        ["layergroups" | "groups", g, "newlayer"] => Group(GroupCmd::NewLayer(index(g)?)),
        ["layergroups" | "groups", g, "addlayer"] => Group(GroupCmd::AddLayer {
            group: index(g)?,
            layer: None,
        }),
        ["layergroups" | "groups", g, "addlayer", n] => Group(GroupCmd::AddLayer {
            group: index(g)?,
            layer: Some(index(n)?),
        }),
        ["layergroups" | "groups", g, "moveup"] => Group(GroupCmd::MoveGroup {
            group: index(g)?,
            up: true,
        }),
        ["layergroups" | "groups", g, "movedown"] => Group(GroupCmd::MoveGroup {
            group: index(g)?,
            up: false,
        }),
        ["layers", n, "newgroup"] => Group(GroupCmd::NewWith(index(n)?)),
        ["layers", n, "ungroup"] => Group(GroupCmd::Leave(index(n)?)),
        ["layers", n, "moveup"] => Group(GroupCmd::Move {
            layer: index(n)?,
            up: true,
        }),
        ["layers", n, "movedown"] => Group(GroupCmd::Move {
            layer: index(n)?,
            up: false,
        }),
        ["tempocontroller", "tempotap"] => TempoTap,
        ["tempocontroller", "resync"] => Resync,
        ["tempocontroller", "tempominus"] => Tempo(TempoCmd::Minus),
        ["tempocontroller", "tempoplus"] => Tempo(TempoCmd::Plus),
        ["tempocontroller", "tempohalve"] => Tempo(TempoCmd::Halve),
        ["tempocontroller", "tempodouble"] => Tempo(TempoCmd::Double),
        ["tempocontroller", "tempopull"] => Tempo(TempoCmd::Pull(true)),
        ["tempocontroller", "tempopush"] => Tempo(TempoCmd::Push(true)),
        ["tempocontroller", "autotempo"] => Tempo(TempoCmd::ToggleAuto),
        ["tempocontroller", "pause"] => Tempo(TempoCmd::TogglePause),
        ["tempocontroller", "link"] => Tempo(TempoCmd::ToggleLink),
        ["record"] => ToggleRecord,
        ["cuelist", "go"] => RecallCue(CueTarget::Next),
        ["cuelist", "back"] => RecallCue(CueTarget::Prev),
        ["cuelist", "auto"] => ToggleCueAuto,
        ["cuelist", n, "go"] => RecallCue(CueTarget::Index(index(n)?)),
        ["timecode", "start"] => Timecode(TimecodeCmd::Start),
        ["timecode", "stop"] => Timecode(TimecodeCmd::Stop),
        ["timecode", "toggle"] => Timecode(TimecodeCmd::Toggle),
        ["timecode", "restart"] => Timecode(TimecodeCmd::Restart),
        ["timeline", "play"] => Timeline(TimelineCmd::Play),
        ["timeline", "stop"] => Timeline(TimelineCmd::Stop),
        ["timeline", "toggle"] => Timeline(TimelineCmd::Toggle),
        ["timeline", "restart"] => Timeline(TimelineCmd::Restart),
        ["timeline", "loop"] => Timeline(TimelineCmd::Loop),
        ["columns", n, "connect"] => ConnectColumn(index(n)?),
        ["decks", n, "select"] => SelectDeck(index(n)?),
        ["layers", n, "select"] => SelectLayer(index(n)?),
        ["layers", n, "clear"] => ClearLayer(index(n)?),
        ["layers", n, "connectprevclip"] => ConnectPrevClip(index(n)?),
        ["layers", n, "connectnextclip"] => ConnectNextClip(index(n)?),
        ["layers", l, "clips", c, "connect"] => ConnectClip {
            layer: index(l)?,
            column: index(c)?,
            on: true,
        },
        ["layers", l, "clips", c, "select"] => SelectClip {
            layer: index(l)?,
            column: index(c)?,
        },
        ["layers", l, "clips", c, "clear"] => ClearClip {
            layer: index(l)?,
            column: index(c)?,
        },
        ["layers", l, "clips", c, tail @ ..] => cue_action(index(l)?, Some(index(c)?), tail)?,
        ["layers", l, tail @ ..] => cue_action(index(l)?, None, tail)?,
        _ => return None,
    })
}

/// Send `v` to `address`.
pub fn apply(comp: &mut Composition, sel: &Selection, address: &str, v: &Value) -> Outcome {
    let Some(segs) = segments(address, sel) else {
        return Outcome::Unknown;
    };
    let refs: Vec<&str> = segs.iter().map(String::as_str).collect();
    if let ["bins", rest @ ..] = refs.as_slice() {
        return bin_action(comp, sel, rest, v).unwrap_or(Outcome::Unknown);
    }
    if let Some(out) = pick_action(comp, &refs, v) {
        return out;
    }
    if let ["mixers", m, cmd] = refs.as_slice()
        && crate::mixer::COMMANDS.iter().any(|(c, _)| c == cmd)
    {
        let Some(i) = crate::mixer::find(&comp.mixers, m) else {
            return Outcome::Unknown;
        };
        if !v.pressed() {
            return Outcome::Ignored;
        }
        crate::mixer::command(&mut comp.mixers[i], cmd);
        return Outcome::Changed;
    }
    if let Some(out) = layer_autopilot(comp, &refs, v) {
        return out;
    }
    if let Some(mut a) = action(&refs) {
        let pressed = v.pressed();
        if let Action::ConnectClip { on, .. } | Action::Tempo(TempoCmd::Pull(on) | TempoCmd::Push(on)) = &mut a {
            *on = pressed;
            return Outcome::Action(a);
        }
        return if pressed { Outcome::Action(a) } else { Outcome::Ignored };
    }
    if let Some((path, mark)) = mark_path(&refs)
        && let Some(found) = with_mark(comp, &path, mark, v.pressed())
    {
        return if found { Outcome::Changed } else { Outcome::Ignored };
    }
    let r = with_param(comp, &refs, true, |p| write(p, v));
    match r {
        Some(true) => Outcome::Changed,
        Some(false) => Outcome::Ignored,
        None => Outcome::Unknown,
    }
}

/// A layer's Autopilot buttons: `…/layers/{l}/autopilot/previous` (`prev`),
/// `off`, `next` and `random` pick that way on a press; `onbeat` switches
/// changing on the beat (made when the layer has no such setting yet).
/// `…/autopilot/target` stays the plain parameter.
fn layer_autopilot(comp: &mut Composition, refs: &[&str], v: &Value) -> Option<Outcome> {
    use crate::autopilot::Step;
    let ["layers", l, "autopilot", cmd] = refs else {
        return None;
    };
    let step = match *cmd {
        "previous" | "prev" => Some(Some(Step::Previous)),
        "off" => Some(None),
        "next" => Some(Some(Step::Next)),
        "random" => Some(Some(Step::Random)),
        "onbeat" => None,
        _ => return None,
    };
    let ids = &mut comp.ids;
    let Some(layer) = index(l).and_then(|l| comp.layers.get_mut(l)) else {
        return Some(Outcome::Unknown);
    };
    Some(match step {
        Some(step) if v.pressed() && layer.autopilot_step() != step => {
            layer.set_autopilot(ids, step);
            Outcome::Changed
        }
        Some(_) => Outcome::Ignored,
        None => match switch_value(layer.autopilot_on_beat(), v) {
            Some(on) if on != layer.autopilot_on_beat() => {
                layer.set_autopilot_on_beat(ids, on);
                Outcome::Changed
            }
            _ => Outcome::Ignored,
        },
    })
}

/// `f` on the range parameter at `address` as a [`crate::RangeParam`]
/// (drive, inputs and all), written back when `f` says it changed. `None`
/// when there's no range parameter there.
pub fn with_range<R>(
    comp: &mut Composition,
    sel: &Selection,
    address: &str,
    f: impl FnOnce(&mut crate::RangeParam) -> (R, bool),
) -> Option<R> {
    let segs = segments(address, sel)?;
    let refs: Vec<&str> = segs.iter().map(String::as_str).collect();
    with_param(comp, &refs, true, |m| {
        if m.get("valuetype").and_then(J::as_str) != Some("ParamRange") {
            return (None, false);
        }
        let Ok(mut p) = serde_json::from_value::<crate::RangeParam>(J::Object(m.clone())) else {
            return (None, false);
        };
        let (r, changed) = f(&mut p);
        if changed {
            ROUND_TRIP.with(|r| r.set(true));
            let back = serde_json::to_value(&p);
            ROUND_TRIP.with(|r| r.set(false));
            match back {
                Ok(J::Object(n)) => *m = n,
                _ => return (None, false),
            }
        }
        (Some(r), changed)
    })
    .flatten()
}

/// `f` on the colour parameter at `address` as a [`crate::param::ColorParam`]
/// (inputs and all), written back when `f` says it changed. `None` when
/// there's no colour parameter there.
pub fn with_color<R>(
    comp: &mut Composition,
    sel: &Selection,
    address: &str,
    f: impl FnOnce(&mut crate::param::ColorParam) -> (R, bool),
) -> Option<R> {
    let segs = segments(address, sel)?;
    let refs: Vec<&str> = segs.iter().map(String::as_str).collect();
    with_param(comp, &refs, true, |m| {
        if m.get("valuetype").and_then(J::as_str) != Some("ParamColor") {
            return (None, false);
        }
        let Ok(mut p) = serde_json::from_value::<crate::param::ColorParam>(J::Object(m.clone())) else {
            return (None, false);
        };
        let (r, changed) = f(&mut p);
        if changed {
            match serde_json::to_value(&p) {
                Ok(J::Object(n)) => *m = n,
                _ => return (None, false),
            }
        }
        (Some(r), changed)
    })
    .flatten()
}

/// Current value of the param at `address`: ranges normalised 0..1 (as OSC
/// sends them), booleans, choice indices, strings.
pub fn read(comp: &mut Composition, sel: &Selection, address: &str) -> Option<Value> {
    let segs = segments(address, sel)?;
    let refs: Vec<&str> = segs.iter().map(String::as_str).collect();
    if let Some((path, Mark::At(n))) = mark_path(&refs)
        && let Some(on) = with_param(comp, &path, false, |p| {
            let p = serde_json::from_value::<crate::RangeParam>(J::Object(p.clone())).ok();
            (
                p.filter(|p| n < p.marks.len()).map(|p| p.mark_at(p.value) == Some(n)),
                false,
            )
        })
        .flatten()
    {
        return Some(Value::Bool(on));
    }
    with_param(comp, &refs, false, |p| (read_param(p), false))?
}

/// Snap marks of a range parameter: `<parameter>/marks/<n>` (from 1),
/// `<parameter>/nextmark`, `<parameter>/prevmark` jump to one when pressed.
/// Reading `marks/<n>` says whether the parameter stands on it.
#[derive(Clone, Copy)]
enum Mark {
    At(usize),
    Next,
    Prev,
}

/// The parameter's path and the mark, if `segs` name one.
fn mark_path<'a>(segs: &[&'a str]) -> Option<(Vec<&'a str>, Mark)> {
    let (path, mark) = match segs {
        [path @ .., "marks", n] => (path, Mark::At(index(n)?)),
        [path @ .., "nextmark"] => (path, Mark::Next),
        [path @ .., "prevmark"] => (path, Mark::Prev),
        _ => return None,
    };
    let mut path = path.to_vec();
    // The short form of a value signal, as in [`segments`].
    if path.len() == 2 && path[0] == "signals" {
        path.push("value");
    }
    Some((path, mark))
}

/// Jump to `mark` of the range parameter at `path` when `pressed`. `None`:
/// no range parameter there, or no such mark.
fn with_mark(comp: &mut Composition, path: &[&str], mark: Mark, pressed: bool) -> Option<bool> {
    with_param(comp, path, true, |m| {
        if m.get("valuetype").and_then(J::as_str) != Some("ParamRange") {
            return (None, false);
        }
        let Ok(p) = serde_json::from_value::<crate::RangeParam>(J::Object(m.clone())) else {
            return (None, false);
        };
        let to = match mark {
            Mark::At(n) => p.marks.get(n).copied(),
            Mark::Next => p.step_mark(true),
            Mark::Prev => p.step_mark(false),
        };
        let Some(to) = to else { return (None, false) };
        if pressed {
            m.insert("value".into(), J::from(to.clamp(p.min, p.max)));
        }
        (Some(pressed), pressed)
    })
    .flatten()
}

/// The id of the param (a value, a switch, a button) at `address`.
pub fn param_id(comp: &mut Composition, sel: &Selection, address: &str) -> Option<crate::Id> {
    let segs = segments(address, sel)?;
    let refs: Vec<&str> = segs.iter().map(String::as_str).collect();
    with_param(comp, &refs, false, |p| (p.get("id").and_then(J::as_i64), false))?
}

/// The param at `address` as its REST JSON (value in its own units, with
/// `min` / `max` / `options`…), without ids and animation state. For callers
/// that want more than [`read`]'s normalised value (the MCP server).
pub fn param_json(comp: &mut Composition, sel: &Selection, address: &str) -> Option<J> {
    let segs = segments(address, sel)?;
    let refs: Vec<&str> = segs.iter().map(String::as_str).collect();
    let mut p = with_param(comp, &refs, false, |p| (p.clone(), false))?;
    for k in ["id", "drive", "view"] {
        p.remove(k);
    }
    Some(J::Object(p))
}

/// The effect chain an address names: `/composition`, `…/layers/2`,
/// `…/layers/2/clips/3` (active deck), `…/layergroups/1`, `selectedlayer`,
/// `selectedclip`; a trailing `/video/effects` is allowed.
pub fn fx_target(address: &str, sel: &Selection) -> Option<crate::effects::FxTarget> {
    use crate::effects::FxTarget;
    let segs = segments(address, sel)?;
    let mut refs: Vec<&str> = segs.iter().map(String::as_str).collect();
    if refs.ends_with(&["video", "effects"]) {
        refs.truncate(refs.len() - 2);
    }
    Some(match refs.as_slice() {
        [] => FxTarget::Composition,
        ["layers", l] => FxTarget::Layer(index(l)?),
        ["layers", l, "clips", c] => FxTarget::Clip(index(l)?, index(c)?),
        ["groups" | "layergroups", g] => FxTarget::Group(index(g)?),
        _ => return None,
    })
}

/// [`read`] for many addresses at once: each owner (composition, layer,
/// clip…) is serialised once. `None` where an address isn't a readable param.
pub fn read_many(comp: &mut Composition, sel: &Selection, addresses: &[String]) -> Vec<Option<Value>> {
    let mut cache = OwnerCache::new();
    addresses
        .iter()
        .map(|a| {
            let segs = segments(a, sel)?;
            let refs: Vec<&str> = segs.iter().map(String::as_str).collect();
            read_fast(comp, &refs).or_else(|| read_json(comp, &mut cache, &refs))
        })
        .collect()
}

/// Owner JSON by owner path, built once per [`read_many`].
type OwnerCache = std::collections::HashMap<Vec<String>, Option<J>>;

/// Read a param through its owner's JSON (any address).
fn read_json(comp: &mut Composition, cache: &mut OwnerCache, refs: &[&str]) -> Option<Value> {
    let n = owner_len(refs);
    let key: Vec<String> = refs[..n].iter().map(|s| (*s).to_owned()).collect();
    let owner = cache
        .entry(key)
        .or_insert_with(|| owner_light_json(comp, &refs[..n]))
        .as_ref()?;
    let mut steps = Vec::new();
    if !locate(owner, &refs[n..], &mut steps) {
        return None;
    }
    let mut p = owner;
    for s in &steps {
        p = match s {
            Step::Key(k) => p.get(k.as_str())?,
            Step::Idx(i) => p.get(*i)?,
        };
    }
    read_param(&mut p.as_object()?.clone())
}

/// The params OSC feedback reads on every tick (faders, bypass / solo,
/// crossfader, tempo, dashboard links), read straight from the model: the
/// JSON path serialises the whole owner (a layer with its effects) for each
/// tick. `None` = not one of these (or an unusual value type): use the JSON
/// path. Test `fast_reads_match_the_json_path` keeps the two equal.
fn read_fast(comp: &Composition, segs: &[&str]) -> Option<Value> {
    use crate::param::{BoolParam, Param, ParameterCollection, RangeParam};
    fn range(p: &RangeParam) -> Option<Value> {
        match p.valuetype.as_str() {
            "ParamRange" => Some(Value::Float(p.normalized())),
            _ => None,
        }
    }
    fn boolean(p: &BoolParam) -> Option<Value> {
        (p.valuetype == "ParamBoolean").then_some(Value::Bool(p.value))
    }
    fn link(d: &ParameterCollection, seg: &str) -> Option<Value> {
        match d.iter().find(|(k, _)| norm(k) == seg)?.1 {
            Param::Range(r) => range(r),
            Param::Bool(b) => boolean(b),
            _ => None,
        }
    }
    match segs {
        ["master"] => range(&comp.master),
        ["speed"] => range(&comp.speed),
        ["bypassed"] => boolean(&comp.bypassed),
        ["crossfader", "phase"] => range(&comp.crossfader.phase),
        ["tempocontroller", "tempo"] => range(&comp.tempo_controller.tempo),
        ["dashboard", s] => link(&comp.dashboard, s),
        ["layers", l, "clips", c, "dashboard", s] => {
            link(&comp.layers.get(index(l)?)?.clips.get(index(c)?)?.dashboard, s)
        }
        ["layers", l, rest @ ..] => {
            let layer = comp.layers.get(index(l)?)?;
            match rest {
                ["master"] => range(&layer.master),
                ["bypassed"] => boolean(&layer.bypassed),
                ["solo"] => boolean(&layer.solo),
                ["video", "opacity"] => range(&layer.video.as_ref()?.track.opacity),
                ["audio", "volume"] => range(&layer.audio.as_ref()?.volume),
                ["dashboard", s] => link(&layer.dashboard, s),
                _ => None,
            }
        }
        ["groups" | "layergroups", g, rest @ ..] => {
            let group = comp.layergroups.get(index(g)?)?;
            match rest {
                ["master"] => range(&group.master),
                ["bypassed"] => boolean(&group.bypassed),
                ["solo"] => boolean(&group.solo),
                ["dashboard", s] => link(&group.dashboard, s),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Segments naming the owner object at the start of a param path.
fn owner_len(path: &[&str]) -> usize {
    match path {
        ["layers", _, "clips", _, ..] => 4,
        ["layers" | "groups" | "layergroups" | "columns" | "decks", _, ..] => 2,
        _ => 0,
    }
}

/// The owner's JSON without its child lists (as [`with_param`] sees it).
fn owner_light_json(comp: &mut Composition, owner: &[&str]) -> Option<J> {
    match owner {
        ["layers", l, "clips", c] => serde_json::to_value(comp.layers.get(index(l)?)?.clips.get(index(c)?)?).ok(),
        ["layers", l] => {
            let layer = comp.layers.get_mut(index(l)?)?;
            let clips = std::mem::take(&mut layer.clips);
            let v = serde_json::to_value(&*layer).ok();
            layer.clips = clips;
            v
        }
        ["groups" | "layergroups", g] => serde_json::to_value(comp.layergroups.get(index(g)?)?).ok(),
        ["columns", c] => serde_json::to_value(comp.columns.get(index(c)?)?).ok(),
        ["decks", d] => serde_json::to_value(comp.decks.get(index(d)?)?).ok(),
        [] => {
            let decks = std::mem::take(&mut comp.decks);
            let layers = std::mem::take(&mut comp.layers);
            let columns = std::mem::take(&mut comp.columns);
            let groups = std::mem::take(&mut comp.layergroups);
            let cues = std::mem::take(&mut comp.cuelist);
            let bins = std::mem::take(&mut comp.bins);
            let v = serde_json::to_value(&*comp).ok();
            comp.bins = bins;
            comp.decks = decks;
            comp.layers = layers;
            comp.columns = columns;
            comp.layergroups = groups;
            comp.cuelist = cues;
            v
        }
        _ => None,
    }
}

/// Whether `address` names a parameter (not a command).
pub fn is_param(comp: &mut Composition, sel: &Selection, address: &str) -> bool {
    let Some(segs) = segments(address, sel) else {
        return false;
    };
    let refs: Vec<&str> = segs.iter().map(String::as_str).collect();
    with_param(comp, &refs, false, |_| ((), false)).is_some()
}

// ------------------------------------------------------------------ REST

/// An object addressed by a REST path (`/composition`, `…/layers/2`,
/// `…/layers/2/clips/3`, `…/columns/1`, `…/decks/1`, `…/layergroups/1`;
/// `selectedlayer` / `selectedclip` already substituted, see [`rest_path`]).
fn owner_segments(address: &str, sel: &Selection) -> Option<Vec<String>> {
    segments(address, sel)
}

/// JSON of the object at a REST path, as GET returns it.
pub fn owner_json(comp: &Composition, sel: &Selection, address: &str) -> Option<J> {
    let segs = owner_segments(address, sel)?;
    let refs: Vec<&str> = segs.iter().map(String::as_str).collect();
    let mut v = match refs.as_slice() {
        [] => serde_json::to_value(comp).ok()?,
        ["layers", l] => serde_json::to_value(comp.layers.get(index(l)?)?).ok()?,
        ["layers", l, "clips", c] => serde_json::to_value(comp.layers.get(index(l)?)?.clips.get(index(c)?)?).ok()?,
        ["columns", c] => serde_json::to_value(comp.columns.get(index(c)?)?).ok()?,
        ["decks", d] => serde_json::to_value(comp.decks.get(index(d)?)?).ok()?,
        ["layergroups" | "groups", g] => serde_json::to_value(comp.layergroups.get(index(g)?)?).ok()?,
        ["cuelist"] => serde_json::to_value(&comp.cuelist).ok()?,
        _ => return None,
    };
    if let Some(m) = v.as_object_mut() {
        m.remove("ids");
        m.remove("chase");
        m.remove("cuelist");
        m.remove("timeline");
        m.remove("bins");
        m.remove("mixers");
        m.remove("dmx");
        m.remove("view_state");
    }
    Some(v)
}

/// REST PUT: write the param values found in `patch` (partial JSON,
/// e.g. `{"video":{"opacity":{"value":0.5}}}`) into the object at `address`.
/// Only values change (`value`, or `index` of a choice); lists match by
/// position. Returns how many params changed, `None` for a bad path.
pub fn patch(comp: &mut Composition, sel: &Selection, address: &str, patch: &J) -> Option<usize> {
    let segs = owner_segments(address, sel)?;
    let refs: Vec<&str> = segs.iter().map(String::as_str).collect();
    let mut n = 0;
    let f = |v: &mut J| {
        merge(v, patch, &mut n);
        n > 0
    };
    match refs.as_slice() {
        [] => owner_round_trip(comp, f),
        ["layers", l] => owner_round_trip(comp.layers.get_mut(index(l)?)?, f),
        ["layers", l, "clips", c] => owner_round_trip(comp.layers.get_mut(index(l)?)?.clips.get_mut(index(c)?)?, f),
        ["columns", c] => owner_round_trip(comp.columns.get_mut(index(c)?)?, f),
        ["decks", d] => owner_round_trip(comp.decks.get_mut(index(d)?)?, f),
        ["layergroups" | "groups", g] => owner_round_trip(comp.layergroups.get_mut(index(g)?)?, f),
        _ => return None,
    }?;
    Some(n)
}

fn owner_round_trip<T: Serialize + DeserializeOwned>(t: &mut T, f: impl FnOnce(&mut J) -> bool) -> Option<()> {
    ROUND_TRIP.with(|r| r.set(true));
    let json = serde_json::to_value(&*t);
    ROUND_TRIP.with(|r| r.set(false));
    let mut json = json.ok()?;
    if f(&mut json) {
        *t = serde_json::from_value(json).ok()?;
    }
    Some(())
}

fn merge(target: &mut J, patch: &J, n: &mut usize) {
    match (target, patch) {
        (J::Object(t), J::Object(p)) => {
            if is_param_json(&J::Object(t.clone())) {
                let v = match (p.get("value"), p.get("index")) {
                    (_, Some(i)) if i.is_i64() => Value::Int(i.as_i64().unwrap_or(0)),
                    (Some(J::Bool(b)), _) => Value::Bool(*b),
                    (Some(J::Number(x)), _) => Value::Str(x.to_string()),
                    (Some(J::String(s)), _) => Value::Str(s.clone()),
                    _ => return,
                };
                if write(t, &v).0 {
                    *n += 1;
                }
                return;
            }
            for (k, pv) in p {
                if let Some(tv) = t.get_mut(k) {
                    merge(tv, pv, n);
                }
            }
        }
        (J::Array(t), J::Array(p)) => {
            for (tv, pv) in t.iter_mut().zip(p) {
                merge(tv, pv, n);
            }
        }
        _ => {}
    }
}

/// REST path (after `/api/v1`) → control address: `layers/selected` →
/// `selectedlayer`, `clips/selected` → `selectedclip`, `…/by-id/{id}` → the
/// object's index in the active deck.
pub fn rest_path(comp: &Composition, path: &str) -> Option<String> {
    let parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if parts.first() != Some(&"composition") {
        return None;
    }
    let mut out = vec!["composition".to_owned()];
    let mut i = 1;
    while i < parts.len() {
        match (parts[i], parts.get(i + 1).copied(), parts.get(i + 2).copied()) {
            ("layers", Some("selected"), _) => {
                out.push("selectedlayer".into());
                i += 2;
            }
            ("clips", Some("selected"), _) => {
                out.push("selectedclip".into());
                i += 2;
            }
            (kind @ ("layers" | "clips" | "columns" | "decks" | "layergroups"), Some("by-id"), Some(id)) => {
                let id: crate::Id = id.parse().ok()?;
                match kind {
                    "layers" => out.extend([
                        "layers".into(),
                        (comp.layers.iter().position(|l| l.id == id)? + 1).to_string(),
                    ]),
                    "clips" => {
                        let (l, c) = comp
                            .layers
                            .iter()
                            .enumerate()
                            .find_map(|(l, x)| x.clips.iter().position(|c| c.id == id).map(|c| (l, c)))?;
                        out.extend([
                            "layers".into(),
                            (l + 1).to_string(),
                            "clips".into(),
                            (c + 1).to_string(),
                        ]);
                    }
                    "columns" => out.extend([
                        "columns".into(),
                        (comp.columns.iter().position(|c| c.id == id)? + 1).to_string(),
                    ]),
                    "decks" => out.extend([
                        "decks".into(),
                        (comp.decks.iter().position(|d| d.id == id)? + 1).to_string(),
                    ]),
                    _ => out.extend([
                        "layergroups".into(),
                        (comp.layergroups.iter().position(|g| g.id == id)? + 1).to_string(),
                    ]),
                }
                i += 3;
            }
            (p, _, _) => {
                out.push(p.to_owned());
                i += 1;
            }
        }
    }
    Some(format!("/{}", out.join("/")))
}

// ------------------------------------------------------- id → address

/// Control address of every parameter in the composition (active deck),
/// by param id: `/composition/layers/2/video/effects/blur/params/blurriness`.
/// Effects go by name (`blur`), or by position when the name repeats.
pub fn param_addresses(comp: &Composition) -> std::collections::HashMap<crate::Id, String> {
    let mut out = std::collections::HashMap::new();
    let mut c = comp.clone();
    c.decks.clear();
    if let Ok(v) = serde_json::to_value(&c) {
        walk_ids(&v, "/composition".to_owned(), &mut out);
    }
    out
}

/// A cheap fingerprint of what moves parameters to other addresses: the
/// order of layers, groups and clips, the effect chains, the columns, bins
/// and signals. Equal keys: an address still names the same parameter.
/// Hashes ids only, nothing is serialised (a large composition takes
/// ~8 ms to serialise per lookup, so looking addresses up again on a timer
/// stuttered playback).
pub fn shape_key(comp: &Composition) -> u64 {
    use crate::effects::FxTarget;
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let chain = |h: &mut std::collections::hash_map::DefaultHasher, t: FxTarget| {
        comp.effects(t)
            .map(|e| e.iter().map(|x| x.id).collect::<Vec<_>>())
            .hash(h);
        comp.audio_effects(t)
            .map(|e| e.iter().map(|x| x.id).collect::<Vec<_>>())
            .hash(h);
    };
    chain(&mut h, FxTarget::Composition);
    for (g, group) in comp.layergroups.iter().enumerate() {
        group.id.hash(&mut h);
        chain(&mut h, FxTarget::Group(g));
    }
    for (l, layer) in comp.layers.iter().enumerate() {
        layer.id.hash(&mut h);
        chain(&mut h, FxTarget::Layer(l));
        for (c, clip) in layer.clips.iter().enumerate() {
            clip.id.hash(&mut h);
            chain(&mut h, FxTarget::Clip(l, c));
        }
    }
    comp.columns.len().hash(&mut h);
    comp.bins.len().hash(&mut h);
    comp.mixers.len().hash(&mut h);
    for o in comp.signals.outputs() {
        (o.id, o.name).hash(&mut h);
    }
    h.finish()
}

/// [`param_addresses`] of one effect chain only: cheap enough for every
/// second (the full map serialises the whole composition, ~100 ms for a
/// 10 000-slot `.avc`).
pub fn chain_addresses(
    comp: &Composition,
    t: crate::effects::FxTarget,
) -> std::collections::HashMap<crate::Id, String> {
    let mut out = std::collections::HashMap::new();
    let prefix = chain_prefix(t);
    if let Some(chain) = comp.effects(t)
        && let Ok(v) = serde_json::to_value(chain)
    {
        walk_ids(&v, prefix, &mut out);
    }
    out
}

/// Address of an effect chain: `/composition/layers/2/video/effects`.
fn chain_prefix(t: crate::effects::FxTarget) -> String {
    use crate::effects::FxTarget;
    match t {
        FxTarget::Composition => "/composition/video/effects".to_owned(),
        FxTarget::Group(g) => format!("/composition/layergroups/{}/video/effects", g + 1),
        FxTarget::Layer(l) => format!("/composition/layers/{}/video/effects", l + 1),
        FxTarget::Clip(l, c) => format!("/composition/layers/{}/clips/{}/video/effects", l + 1, c + 1),
    }
}

/// Address of effect `i` (0-based) of a chain, named as [`param_addresses`]
/// names it: by name, or by position when the name repeats in the chain.
pub fn effect_address(comp: &Composition, t: crate::effects::FxTarget, i: usize) -> Option<String> {
    let names: Vec<&str> = comp.effects(t)?.iter().map(|e| e.name.as_str()).collect();
    Some(format!("{}/{}", chain_prefix(t), effect_segment(&names, i)?))
}

/// [`effect_address`] for an audio effect: `…/audio/effects/lowpass`.
pub fn audio_effect_address(comp: &Composition, t: crate::effects::FxTarget, i: usize) -> Option<String> {
    let names: Vec<&str> = comp.audio_effects(t)?.iter().map(|e| e.name.as_str()).collect();
    let video = chain_prefix(t);
    let owner = video.strip_suffix("/video/effects")?;
    Some(format!("{owner}/audio/effects/{}", effect_segment(&names, i)?))
}

/// Effect `i`'s address segment: its name, or its position when the name repeats.
fn effect_segment(names: &[&str], i: usize) -> Option<String> {
    let n = norm(names.get(i)?);
    let unique = names.iter().filter(|x| norm(x) == n).count() == 1 && index(&n).is_none();
    Some(if unique { n } else { (i + 1).to_string() })
}

fn walk_ids(v: &J, path: String, out: &mut std::collections::HashMap<crate::Id, String>) {
    walk_params(v, path, &mut |path, p| {
        if let Some(id) = p.get("id").and_then(J::as_u64) {
            out.insert(id as crate::Id, path);
        }
    });
}

/// Every parameter in `v` (composition JSON) with its control address.
pub(crate) fn walk_params(v: &J, path: String, f: &mut dyn FnMut(String, &J)) {
    match v {
        J::Object(m) => {
            if is_param_json(v) {
                f(path, v);
                return;
            }
            for (k, x) in m {
                if k == "drive" || k == "view" {
                    continue;
                }
                if k == "controls" && x.is_array() {
                    walk_params(x, path.clone(), f); // left out of a panel's addresses
                    continue;
                }
                walk_params(x, format!("{path}/{}", norm(k)), f);
            }
        }
        J::Array(a) => {
            let names: Vec<Option<String>> = a.iter().map(|e| e.get("name").and_then(J::as_str).map(norm)).collect();
            for (i, e) in a.iter().enumerate() {
                let seg = match &names[i] {
                    Some(n) if names.iter().filter(|x| x.as_ref() == Some(n)).count() == 1 && index(n).is_none() => {
                        n.clone()
                    }
                    _ => (i + 1).to_string(),
                };
                walk_params(e, format!("{path}/{seg}"), f);
            }
        }
        _ => {}
    }
}

// ----------------------------------------------------------- JSON round trip

thread_local! {
    static ROUND_TRIP: Cell<bool> = const { Cell::new(false) };
}

/// `skip_serializing_if` for runtime state (param drive phases) that isn't
/// saved but must survive a [`with_param`] round trip.
pub(crate) fn skip_runtime<T>(_: &T) -> bool {
    !ROUND_TRIP.with(Cell::get)
}

/// Serialise `t`, let `f` find the param at `path` and change it, and write
/// the JSON back into `t` when `f` says it changed something.
/// `f` on the param at `path` inside an owner's JSON.
fn param_in<R>(json: &mut J, path: &[&str], f: impl FnOnce(&mut Map<String, J>) -> (R, bool)) -> Option<(R, bool)> {
    let mut steps = Vec::new();
    if !locate(json, path, &mut steps) {
        return None;
    }
    let mut p = json;
    for s in &steps {
        p = match s {
            Step::Key(k) => p.get_mut(k.as_str())?,
            Step::Idx(i) => p.get_mut(*i)?,
        };
    }
    Some(f(p.as_object_mut()?))
}

/// `t` as JSON for `g`, and back into `t` when `g` changed it (and `write_back`).
fn round_trip_json<T: Serialize + DeserializeOwned, R>(
    t: &mut T,
    write_back: bool,
    g: impl FnOnce(&mut J) -> Option<(R, bool)>,
) -> Option<R> {
    ROUND_TRIP.with(|r| r.set(true));
    let json = serde_json::to_value(&*t);
    ROUND_TRIP.with(|r| r.set(false));
    let mut json = json.ok()?;
    let (r, changed) = g(&mut json)?;
    if changed && write_back {
        match serde_json::from_value(json) {
            Ok(back) => *t = back,
            Err(_) => return None,
        }
    }
    Some(r)
}

/// Find the object that owns `path` (composition, layer, clip, group, column,
/// deck) and round-trip only it, with its child lists moved out meanwhile.
fn with_param<R>(
    comp: &mut Composition,
    path: &[&str],
    write_back: bool,
    f: impl FnOnce(&mut Map<String, J>) -> (R, bool),
) -> Option<R> {
    with_owner(comp, path, write_back, |json, rest| param_in(json, rest, f))
}

/// `g` on the JSON of the object owning `path`, with the rest of the path
/// (see [`owner_len`]). The composition goes without its child lists, cue
/// list and (unless `path` is in one) Media Bins: they'd make every write
/// cost as much as the whole show.
fn with_owner<R>(
    comp: &mut Composition,
    path: &[&str],
    write_back: bool,
    g: impl FnOnce(&mut J, &[&str]) -> Option<(R, bool)>,
) -> Option<R> {
    match path {
        ["layers", l, "clips", c, rest @ ..] => {
            let clip = comp.layers.get_mut(index(l)?)?.clips.get_mut(index(c)?)?;
            round_trip_json(clip, write_back, |j| g(j, rest))
        }
        ["layers", l, rest @ ..] => {
            let layer = comp.layers.get_mut(index(l)?)?;
            let clips = std::mem::take(&mut layer.clips);
            let r = round_trip_json(layer, write_back, |j| g(j, rest));
            layer.clips = clips;
            r
        }
        ["groups" | "layergroups", g_, rest @ ..] => {
            round_trip_json(comp.layergroups.get_mut(index(g_)?)?, write_back, |j| g(j, rest))
        }
        ["columns", c, rest @ ..] => round_trip_json(comp.columns.get_mut(index(c)?)?, write_back, |j| g(j, rest)),
        ["decks", d, rest @ ..] => round_trip_json(comp.decks.get_mut(index(d)?)?, write_back, |j| g(j, rest)),
        // A Media Bin's clip, or the bin without its pages: a bin holds every
        // staged clip, megabytes in a big show.
        ["bins", b, "pages", p, "clips", c, rest @ ..] if index(b).is_some() => {
            let clip = comp
                .bins
                .get_mut(index(b)?)?
                .pages
                .get_mut(index(p)?)?
                .clips
                .get_mut(index(c)?)?;
            round_trip_json(clip, write_back, |j| g(j, rest))
        }
        ["bins", b, rest @ ..] if index(b).is_some() && rest.first() != Some(&"pages") => {
            let bin = comp.bins.get_mut(index(b)?)?;
            let pages = std::mem::take(&mut bin.pages);
            let cycle = bin.cycle; // runtime: where Cycle sends the next clip
            let r = round_trip_json(bin, write_back, |j| g(j, rest));
            bin.pages = pages;
            bin.cycle = cycle;
            r
        }
        _ => {
            let decks = std::mem::take(&mut comp.decks);
            let layers = std::mem::take(&mut comp.layers);
            let columns = std::mem::take(&mut comp.columns);
            let groups = std::mem::take(&mut comp.layergroups);
            let cues = std::mem::take(&mut comp.cuelist);
            // Media Bins hold every staged clip (megabytes in a big show):
            // only an address inside one needs them.
            let bins = if path.first() == Some(&"bins") {
                Vec::new()
            } else {
                std::mem::take(&mut comp.bins)
            };
            // Signals keep runtime state (FFT levels, compiled formulas) a
            // rebuild from JSON would reset: only their own addresses need them.
            let in_signals = path.first() == Some(&"signals");
            let signals = if in_signals {
                Default::default()
            } else {
                std::mem::take(&mut comp.signals)
            };
            // The clips Media Bins and the timeline play are staged here and
            // never saved: rebuilt from JSON they'd be gone and their layers
            // black.
            let staged = std::mem::take(&mut comp.timeline.staged);
            let r = round_trip_json(comp, write_back, |j| g(j, path));
            comp.timeline.staged = staged;
            if !in_signals {
                comp.signals = signals;
            }
            if path.first() != Some(&"bins") {
                comp.bins = bins;
            }
            comp.decks = decks;
            comp.layers = layers;
            comp.columns = columns;
            comp.layergroups = groups;
            comp.cuelist = cues;
            r
        }
    }
}

/// A parameter address of a grid clip of the active deck, split as
/// (layer, column, the parameter's path inside the clip), all 0-based:
/// `/composition/layers/2/clips/3/video/opacity` → (1, 2, ["video", "opacity"]).
pub fn split_clip_address(address: &str, sel: &Selection) -> Option<(usize, usize, Vec<String>)> {
    let segs = segments(address, sel)?;
    match segs.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["layers", l, "clips", c, rest @ ..] if !rest.is_empty() => {
            Some((index(l)?, index(c)?, rest.iter().map(|s| (*s).to_owned()).collect()))
        }
        _ => None,
    }
}

/// Write values into parameters of `clip` by their path inside the clip
/// (from [`split_clip_address`]), e.g. into a copy of a grid clip; how many
/// changed.
pub fn write_clip_params(clip: &mut crate::model::Clip, writes: &[(Vec<String>, Value)]) -> usize {
    let mut n = 0;
    owner_round_trip(clip, |json| {
        for (rest, v) in writes {
            let rest: Vec<&str> = rest.iter().map(String::as_str).collect();
            if param_in(json, &rest, |p| write(p, v)).is_some_and(|(c, _)| c) {
                n += 1;
            }
        }
        n > 0
    });
    n
}

/// Write many params at once (a cue fade's glides): each owner (layer,
/// clip, composition…) is converted once for all of its params, not once per
/// param. Commands among the addresses go through [`apply`]. Returns how
/// many params changed.
pub fn apply_many(comp: &mut Composition, sel: &Selection, entries: &[(String, Value)]) -> usize {
    // Owner path → (rest of path, value), in first-seen order.
    type Writes<'a> = Vec<(Vec<String>, &'a Value)>;
    let mut groups: Vec<(Vec<String>, Writes)> = Vec::new();
    let mut changed = 0;
    for (address, v) in entries {
        let Some(segs) = segments(address, sel) else { continue };
        let refs: Vec<&str> = segs.iter().map(String::as_str).collect();
        if action(&refs).is_some() {
            if apply(comp, sel, address, v) == Outcome::Changed {
                changed += 1;
            }
            continue;
        }
        let n = owner_len(&refs);
        let (owner, rest) = segs.split_at(n);
        match groups.iter_mut().find(|(o, _)| o.as_slice() == owner) {
            Some((_, list)) => list.push((rest.to_vec(), v)),
            None => groups.push((owner.to_vec(), vec![(rest.to_vec(), v)])),
        }
    }
    for (owner, list) in &groups {
        let owner_refs: Vec<&str> = owner.iter().map(String::as_str).collect();
        let n = with_owner(comp, &owner_refs, true, |json, _| {
            let mut n = 0;
            for (rest, v) in list {
                let rest: Vec<&str> = rest.iter().map(String::as_str).collect();
                if param_in(json, &rest, |p| write(p, v)).is_some_and(|(c, _)| c) {
                    n += 1;
                }
            }
            Some((n, n > 0))
        });
        changed += n.unwrap_or(0);
    }
    changed
}

enum Step {
    Key(String),
    Idx(usize),
}

/// Levels OSC paths may leave out.
const SKIPPABLE: &[&str] = &["params", "effect", "mixer", "sourceparams", "track", "controls"];

/// Where a panel control with a single value keeps it.
const CONTROL_VALUES: [&str; 3] = ["value", "press", "colour"];

fn is_param_json(v: &J) -> bool {
    v.get("valuetype").is_some_and(J::is_string)
}

fn locate(v: &J, segs: &[&str], out: &mut Vec<Step>) -> bool {
    let Some((seg, rest)) = segs.split_first() else {
        // A panel control with one value stands for it.
        if v.get("control").is_some_and(J::is_string)
            && let Some(k) = CONTROL_VALUES.iter().find(|k| v.get(**k).is_some_and(is_param_json))
        {
            out.push(Step::Key((*k).to_owned()));
            return true;
        }
        return is_param_json(v);
    };
    match v {
        J::Object(m) => {
            if let Some(k) = m.keys().find(|k| norm(k) == *seg) {
                out.push(Step::Key(k.clone()));
                if locate(&m[k], rest, out) {
                    return true;
                }
                out.pop();
            }
            for k in SKIPPABLE {
                // A panel's `controls` are a list of named ones.
                if let Some(child) = m
                    .get(*k)
                    .filter(|c| c.is_object() || (*k == "controls" && c.is_array()))
                {
                    out.push(Step::Key((*k).to_owned()));
                    if locate(child, segs, out) {
                        return true;
                    }
                    out.pop();
                }
            }
            false
        }
        J::Array(a) => {
            let i = index(seg).or_else(|| {
                a.iter().position(|e| {
                    ["name", "display_name"]
                        .iter()
                        .any(|k| e.get(*k).and_then(J::as_str).is_some_and(|n| norm(n) == *seg))
                })
            });
            let Some(i) = i.filter(|&i| i < a.len()) else {
                return false;
            };
            out.push(Step::Idx(i));
            if locate(&a[i], rest, out) {
                return true;
            }
            out.pop();
            false
        }
        _ => false,
    }
}

fn num(p: &Map<String, J>, k: &str) -> Option<f64> {
    p.get(k).and_then(J::as_f64)
}

/// A switch's value as text; numbers are on from 0.5.
fn switch_text(s: &str) -> Option<bool> {
    let s = s.trim();
    match s.to_ascii_lowercase().as_str() {
        "true" | "on" => Some(true),
        "false" | "off" => Some(false),
        _ => s.parse::<f64>().ok().map(|x| x >= 0.5),
    }
}

/// An option's index (from 0) as text.
fn option_index(s: &str, options: usize) -> Option<usize> {
    s.trim().parse().ok().filter(|&i| i < options)
}

/// Why the text `s` can't be a value of the parameter at `address`, with
/// what it takes; `None` when it can, or when no parameter is there.
pub fn refusal(comp: &mut Composition, sel: &Selection, address: &str, s: &str) -> Option<String> {
    let p = param_json(comp, sel, address)?;
    let takes = match p.get("valuetype")?.as_str()? {
        "ParamRange" | "ParamNumber" if s.trim().parse::<f64>().is_err() => match (&p["min"], &p["max"]) {
            (J::Null, _) | (_, J::Null) => "a number".to_owned(),
            (min, max) => format!("a number {min}..{max}"),
        },
        "ParamBoolean" if switch_text(s).is_none() => "true or false".to_owned(),
        "ParamChoice" => {
            let opts: Vec<&str> = p["options"].as_array()?.iter().filter_map(J::as_str).collect();
            if opts.iter().any(|o| o.eq_ignore_ascii_case(s.trim())) || option_index(s, opts.len()).is_some() {
                return None;
            }
            format!("one of {}", opts.join(", "))
        }
        "ParamColor" if !crate::effects::is_color(s) => "a colour like \"#rrggbb\" or \"#rrggbbaa\"".to_owned(),
        _ => return None,
    };
    Some(format!("'{s}' doesn't fit {address}: it takes {takes}"))
}

/// Write `v` into the param object; true when its value changed.
fn write(p: &mut Map<String, J>, v: &Value) -> (bool, bool) {
    let vt = p.get("valuetype").and_then(J::as_str).unwrap_or_default().to_owned();
    let before = p.get("value").cloned();
    match vt.as_str() {
        "ParamRange" | "ParamNumber" => {
            let cur = num(p, "value").unwrap_or(0.0);
            let (min, max) = (num(p, "min"), num(p, "max"));
            let (lo, hi) = (min.unwrap_or(f64::MIN), max.unwrap_or(f64::MAX));
            let x = match v {
                Value::Float(f) => match (min, max) {
                    (Some(a), Some(b)) => a + f.clamp(0.0, 1.0) * (b - a),
                    _ => *f,
                },
                Value::Int(i) => *i as f64,
                Value::Bool(b) => {
                    if *b {
                        hi
                    } else {
                        lo
                    }
                }
                Value::Step(d) => cur + d,
                Value::Trigger => {
                    if cur > (lo + hi) * 0.5 {
                        lo
                    } else {
                        hi
                    }
                }
                Value::Str(s) => match s.trim().parse() {
                    Ok(x) => x,
                    Err(_) => return (false, false),
                },
            };
            let x = x.clamp(lo, hi);
            let x = if vt == "ParamNumber" { x.round() } else { x };
            p.insert("value".into(), J::from(x));
        }
        "ParamBoolean" => {
            let cur = p.get("value").and_then(J::as_bool).unwrap_or(false);
            let b = match v {
                Value::Trigger | Value::Step(_) => !cur,
                Value::Str(s) => match switch_text(s) {
                    Some(b) => b,
                    None => return (false, false),
                },
                v => v.pressed(),
            };
            p.insert("value".into(), J::Bool(b));
        }
        "ParamChoice" => {
            let opts: Vec<String> = p
                .get("options")
                .and_then(J::as_array)
                .map(|a| a.iter().filter_map(|o| o.as_str().map(str::to_owned)).collect())
                .unwrap_or_default();
            if opts.is_empty() {
                return (false, false);
            }
            let n = opts.len() as i64;
            let cur = p.get("index").and_then(J::as_i64).unwrap_or(0);
            let i = match v {
                Value::Int(i) => *i,
                Value::Float(f) => (f.clamp(0.0, 1.0) * (n - 1) as f64).round() as i64,
                Value::Trigger => (cur + 1) % n,
                Value::Step(d) => (cur + *d as i64).rem_euclid(n),
                Value::Bool(b) => *b as i64,
                Value::Str(s) => match opts.iter().position(|o| o.eq_ignore_ascii_case(s.trim())) {
                    Some(i) => i as i64,
                    None => match option_index(s, opts.len()) {
                        Some(i) => i as i64,
                        None => return (false, false),
                    },
                },
            }
            .clamp(0, n - 1);
            p.insert("index".into(), J::from(i));
            p.insert("value".into(), J::from(opts[i as usize].clone()));
        }
        "ParamString" | "ParamText" | "ParamColor" => {
            let Value::Str(s) = v else { return (false, false) };
            p.insert("value".into(), J::from(s.clone()));
        }
        "ParamEvent" => {
            // A button: pressed fires it (nothing in the composition changes).
            // A value also says when it's let go (panel buttons hold).
            if let Some(id) = p.get("id").and_then(J::as_i64) {
                match v {
                    Value::Trigger | Value::Step(_) => crate::trigger::fire(id),
                    _ if p.get("holds") == Some(&J::Bool(true)) => crate::trigger::hold(id, v.pressed()),
                    _ if v.pressed() => crate::trigger::fire(id),
                    _ => {}
                }
            }
            return (false, false);
        }
        _ => return (false, false),
    }
    let changed = p.get("value") != before.as_ref();
    (changed, changed)
}

fn read_param(p: &mut Map<String, J>) -> Option<Value> {
    let vt = p.get("valuetype").and_then(J::as_str)?;
    Some(match vt {
        "ParamRange" => {
            let (v, a, b) = (num(p, "value")?, num(p, "min")?, num(p, "max")?);
            Value::Float(if b > a { (v - a) / (b - a) } else { 0.0 })
        }
        "ParamNumber" => Value::Int(num(p, "value")? as i64),
        "ParamBoolean" => Value::Bool(p.get("value")?.as_bool()?),
        "ParamChoice" => Value::Int(p.get("index")?.as_i64()?),
        "ParamString" | "ParamText" | "ParamColor" => Value::Str(p.get("value")?.as_str()?.to_owned()),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drive::Source;

    #[test]
    fn snap_marks() {
        let mut c = Composition::new("T", 2, 1);
        let a = "/composition/layers/1/master";
        c.layers[0].master.set(0.1);
        let go = |c: &mut Composition, end: &str, v: Value| apply(c, &sel(), &format!("{a}/{end}"), &v);
        assert_eq!(go(&mut c, "marks/1", Value::Trigger), Outcome::Unknown, "no marks yet");
        for m in [0.75, 0.25, 0.25] {
            c.layers[0].master.add_mark(m);
        }
        assert_eq!(c.layers[0].master.marks, [0.25, 0.75]);
        assert_eq!(go(&mut c, "marks/2", Value::Trigger), Outcome::Changed);
        assert_eq!(c.layers[0].master.value, 0.75);
        assert_eq!(read(&mut c, &sel(), &format!("{a}/marks/2")), Some(Value::Bool(true)));
        assert_eq!(read(&mut c, &sel(), &format!("{a}/marks/1")), Some(Value::Bool(false)));
        assert_eq!(go(&mut c, "marks/1", Value::Bool(false)), Outcome::Ignored, "a release");
        go(&mut c, "nextmark", Value::Trigger);
        assert_eq!(c.layers[0].master.value, 0.25, "round to the first");
        go(&mut c, "prevmark", Value::Trigger);
        assert_eq!(c.layers[0].master.value, 0.75);
        assert_eq!(go(&mut c, "marks/3", Value::Trigger), Outcome::Unknown);
        // The parameter itself is as before, and marks are saved with it.
        assert_eq!(read(&mut c, &sel(), a), Some(Value::Float(0.75)));
        let j = serde_json::to_string(&c).unwrap();
        assert_eq!(
            serde_json::from_str::<Composition>(&j).unwrap().layers[0].master.marks,
            [0.25, 0.75]
        );
        // A value signal's short address too.
        let id = c.signals.add_value(&mut c.ids, 0.0);
        c.signals.rename(id, "Fader").unwrap();
        with_range(&mut c, &sel(), "/composition/signals/fader", |p| {
            (p.add_mark(0.5), true)
        });
        assert_eq!(
            apply(&mut c, &sel(), "/composition/signals/fader/marks/1", &Value::Trigger),
            Outcome::Changed
        );
        assert_eq!(c.signals.value_of(id), Some(0.5));
    }

    #[test]
    fn shape_key_follows_what_moves_addresses() {
        let mut c = Composition::new("T", 2, 2);
        let k = shape_key(&c);
        c.layers[0].master.set(0.3);
        assert_eq!(shape_key(&c), k, "a value isn't a shape");
        c.layers.swap(0, 1);
        let swapped = shape_key(&c);
        assert_ne!(swapped, k, "layers moved");
        let id = c.signals.add_value(&mut c.ids, 0.0);
        assert_ne!(shape_key(&c), swapped, "a new signal");
        c.signals.rename(id, "Fader").unwrap();
        let named = shape_key(&c);
        c.signals.rename(id, "Other").unwrap();
        assert_ne!(shape_key(&c), named, "signals are addressed by name");
    }

    #[test]
    fn layer_controls_on_the_selected_layer() {
        let f = on_selected_layer;
        assert_eq!(
            f("/composition/layers/2/autopilot/next").as_deref(),
            Some("/composition/selectedlayer/autopilot/next")
        );
        assert_eq!(
            f("/composition/layers/12/dashboard/link1").as_deref(),
            Some("/composition/selectedlayer/dashboard/link1")
        );
        assert_eq!(
            f("/composition/layers/2/clips/3/connect"),
            None,
            "a clip stays where it is"
        );
        assert_eq!(f("/composition/layers/2"), None);
        assert_eq!(f("/composition/master"), None);
        // The rewritten address reaches the selected layer.
        let mut c = Composition::new("T", 3, 1);
        let s = Selection {
            layer: Some(2),
            ..sel()
        };
        let a = f("/composition/layers/1/autopilot/next").unwrap();
        assert_eq!(apply(&mut c, &s, &a, &Value::Trigger), Outcome::Changed);
        assert!(c.layers[2].autopilot_step().is_some() && c.layers[0].autopilot_step().is_none());
    }

    #[test]
    fn layer_autopilot_buttons() {
        use crate::autopilot::Step;
        let mut c = Composition::new("T", 2, 1);
        let go = |c: &mut Composition, end: &str, v: Value| {
            apply(c, &sel(), &format!("/composition/layers/2/autopilot/{end}"), &v)
        };
        assert_eq!(go(&mut c, "next", Value::Trigger), Outcome::Changed);
        assert_eq!(c.layers[1].autopilot_step(), Some(Step::Next));
        assert_eq!(go(&mut c, "next", Value::Bool(false)), Outcome::Ignored, "a release");
        assert_eq!(go(&mut c, "next", Value::Trigger), Outcome::Ignored, "already on");
        go(&mut c, "prev", Value::Float(1.0));
        assert_eq!(c.layers[1].autopilot_step(), Some(Step::Previous));
        go(&mut c, "random", Value::Trigger);
        assert_eq!(c.layers[1].autopilot_step(), Some(Step::Random));
        go(&mut c, "off", Value::Trigger);
        assert_eq!(c.layers[1].autopilot_step(), None);
        assert!(!c.layers[1].autopilot_on_beat());
        assert_eq!(go(&mut c, "onbeat", Value::Bool(true)), Outcome::Changed);
        assert!(c.layers[1].autopilot_on_beat());
        go(&mut c, "onbeat", Value::Trigger);
        assert!(!c.layers[1].autopilot_on_beat(), "a press flips it");
        assert_eq!(go(&mut c, "sideways", Value::Trigger), Outcome::Unknown);
        assert_eq!(
            apply(&mut c, &sel(), "/composition/layers/9/autopilot/next", &Value::Trigger),
            Outcome::Unknown
        );
        // The setting itself is still a plain parameter.
        assert_eq!(
            read(&mut c, &sel(), "/composition/layers/2/autopilot/target"),
            Some(Value::Int(1)),
            "Off"
        );
    }

    fn sel() -> Selection {
        Selection {
            layer: Some(1),
            clip: Some((0, 2)),
            group: None,
        }
    }

    #[test]
    fn clips_and_columns_by_value() {
        use crate::{FrameRate, VideoFileInfo};
        let mut c = Composition::new("T", 3, 6);
        for (l, k, name) in [(0, 0, "Red"), (0, 1, "Blue Sky"), (0, 3, "Green"), (2, 4, "X")] {
            let info = VideoFileInfo {
                path: format!("{name}.mov"),
                exists: true,
                duration: String::new(),
                duration_ms: 1000.0,
                framerate: FrameRate { num: 30, denom: 1 },
                width: 2,
                height: 2,
            };
            let ids = &mut c.ids;
            c.layers[l].clips[k].load_video(ids, name, info);
        }
        let mut go = |a: &str, v: Value| apply(&mut c, &sel(), a, &v);
        let a = "/composition/layers/1/clip";
        let clip = |column| {
            Outcome::Action(Action::ConnectClip {
                layer: 0,
                column,
                on: true,
            })
        };
        let sweep = |column| Outcome::Action(Action::SweepClip { layer: 0, column });
        assert_eq!(go(a, Value::Int(2)), clip(1));
        assert_eq!(go(a, Value::Int(0)), Outcome::Ignored);
        assert_eq!(go(a, Value::Str("blue sky".into())), clip(1));
        assert_eq!(go(a, Value::Str("4".into())), clip(3));
        assert_eq!(go(a, Value::Str("nope".into())), Outcome::Ignored);
        // Four slots: up to the last clip, the gap counts.
        for (f, k) in [(0.0, 0), (0.24, 0), (0.25, 1), (0.6, 2), (0.75, 3), (1.0, 3)] {
            assert_eq!(go(a, Value::Float(f)), sweep(k), "{f}");
        }
        assert_eq!(go(a, Value::Trigger), Outcome::Action(Action::ConnectNextClip(0)));
        assert_eq!(go(a, Value::Bool(true)), Outcome::Ignored, "as for a bin's clip");
        assert_eq!(go(a, Value::Step(-1.0)), Outcome::Action(Action::ConnectPrevClip(0)));
        // An empty layer has nothing to sweep; `selectedlayer` is layer 2.
        let empty = go("/composition/selectedlayer/clip", Value::Float(0.5));
        assert_eq!(empty, Outcome::Ignored);
        assert_eq!(go("/composition/layers/9/clip", Value::Float(0.5)), Outcome::Unknown);
        // Columns: five and the spare one.
        let a = "/composition/column";
        assert_eq!(go(a, Value::Int(3)), Outcome::Action(Action::ConnectColumn(2)));
        assert_eq!(go(a, Value::Float(1.0)), Outcome::Action(Action::SweepColumn(4)));
        assert_eq!(go(a, Value::Float(0.2)), Outcome::Action(Action::SweepColumn(1)));
        assert_eq!(
            go(a, Value::Str("Column 2".into())),
            Outcome::Action(Action::ConnectColumn(1))
        );
        assert_eq!(go(a, Value::Trigger), Outcome::Action(Action::ConnectNextColumn));
        // No groups yet: nothing to select.
        assert_eq!(go("/composition/group", Value::Trigger), Outcome::Ignored);
        assert_eq!(
            expand(&mut c, &sel(), "/composition/layers/*/clip"),
            [
                "/composition/layers/1/clip",
                "/composition/layers/2/clip",
                "/composition/layers/3/clip"
            ]
        );
        // A signal dropped there sweeps, one on a button presses.
        use crate::signal::links::LinkMode;
        let s = c.signals.add_value(&mut c.ids, 0.0);
        for a in [
            "/composition/layers/1/clip",
            "/composition/column",
            "/composition/layers/1/clear",
        ] {
            crate::signal::api::connect(&mut c, &sel(), a, s).unwrap();
        }
        let modes: Vec<LinkMode> = c.signal_links.iter().map(|l| l.mode).collect();
        assert_eq!(modes, [LinkMode::Follow, LinkMode::Follow, LinkMode::Press]);
    }

    /// Selecting a layer group: by its own address, or by value over them all.
    #[test]
    fn group_select_addresses() {
        let mut c = Composition::new("T", 4, 1);
        c.new_group(&[0], "Drums");
        c.new_group(&[1, 2], "Pads");
        c.new_group(&[3], "Fx");
        let mut go = |a: &str, v: Value| apply(&mut c, &sel(), a, &v);
        let act = |a| Outcome::Action(a);
        assert_eq!(
            go("/composition/layergroups/2/select", Value::Trigger),
            act(Action::SelectGroup(1))
        );
        assert_eq!(
            go("/composition/groups/3/select", Value::Trigger),
            act(Action::SelectGroup(2))
        );
        let a = "/composition/group";
        assert_eq!(go(a, Value::Int(1)), act(Action::SelectGroup(0)));
        assert_eq!(go(a, Value::Int(4)), Outcome::Ignored, "no group 4");
        for (f, g) in [(0.0, 0), (0.4, 1), (0.7, 2), (1.0, 2)] {
            assert_eq!(go(a, Value::Float(f)), act(Action::SweepGroup(g)), "{f}");
        }
        assert_eq!(go(a, Value::Str("pads".into())), act(Action::SelectGroup(1)));
        assert_eq!(go(a, Value::Trigger), act(Action::SelectNextGroup));
        assert_eq!(go(a, Value::Step(-1.0)), act(Action::SelectPrevGroup));
        assert_eq!(
            go("/composition/selectnextgroup", Value::Trigger),
            act(Action::SelectNextGroup)
        );
        // Making and filling groups.
        let cmd = |c| act(Action::Group(c));
        use GroupCmd as G;
        assert_eq!(go("/composition/newgroup", Value::Trigger), cmd(G::New));
        assert_eq!(
            go("/composition/layergroups/2/ungroup", Value::Trigger),
            cmd(G::Ungroup(1))
        );
        assert_eq!(
            go("/composition/layergroups/2/delete", Value::Trigger),
            cmd(G::Delete(1))
        );
        assert_eq!(
            go("/composition/layergroups/1/newlayer", Value::Trigger),
            cmd(G::NewLayer(0))
        );
        let add = |layer| cmd(G::AddLayer { group: 2, layer });
        assert_eq!(go("/composition/layergroups/3/addlayer", Value::Trigger), add(None));
        assert_eq!(
            go("/composition/layergroups/3/addlayer/2", Value::Trigger),
            add(Some(1))
        );
        assert_eq!(go("/composition/layers/4/newgroup", Value::Trigger), cmd(G::NewWith(3)));
        assert_eq!(go("/composition/layers/2/ungroup", Value::Trigger), cmd(G::Leave(1)));
        let up = |up| cmd(G::Move { layer: 1, up });
        assert_eq!(go("/composition/layers/2/moveup", Value::Trigger), up(true));
        assert_eq!(go("/composition/layers/2/movedown", Value::Trigger), up(false));
        let g = |up| cmd(G::MoveGroup { group: 1, up });
        assert_eq!(go("/composition/layergroups/2/moveup", Value::Trigger), g(true));
        assert_eq!(go("/composition/layergroups/2/movedown", Value::Trigger), g(false));
        // `selectedgroup`: the group the selection names; none selected: unknown.
        let s = Selection {
            group: Some(1),
            ..sel()
        };
        let a = "/composition/selectedgroup/newlayer";
        assert_eq!(apply(&mut c, &s, a, &Value::Trigger), cmd(G::NewLayer(1)));
        assert_eq!(apply(&mut c, &sel(), a, &Value::Trigger), Outcome::Unknown);
        assert_eq!(
            expand(&mut c, &sel(), "/composition/layergroups/*/select"),
            [
                "/composition/layergroups/1/select",
                "/composition/layergroups/2/select",
                "/composition/layergroups/3/select"
            ]
        );
        // A signal dropped on the Group panel's strip sweeps, one on a group's select presses.
        use crate::signal::links::LinkMode;
        let s = c.signals.add_value(&mut c.ids, 0.0);
        for a in ["/composition/group", "/composition/layergroups/1/select"] {
            crate::signal::api::connect(&mut c, &sel(), a, s).unwrap();
        }
        let modes: Vec<LinkMode> = c.signal_links.iter().map(|l| l.mode).collect();
        assert_eq!(modes, [LinkMode::Follow, LinkMode::Press]);
    }

    /// `/composition/bins/<b>/…`: by number or name, presses, values, lamps.
    #[test]
    fn bin_bar_addresses() {
        use crate::bin::Voice as V;
        use BinCmd::*;
        let mut c = Composition::new("T", 3, 1);
        let id = c.add_bin("Bin 1");
        let layers: Vec<crate::Id> = c.layers.iter().map(|l| l.id).collect();
        c.bin_mut(id).unwrap().voice = V::Mono;
        c.bin_mut(id).unwrap().auto_eject = true;
        let s = Selection::default();
        let mut go = |a: &str, v: Value| apply(&mut c, &s, &format!("/composition/bins/1/{a}"), &v);
        let bin = |cmd| Outcome::Action(Action::Bin { bin: id, cmd });
        // Voice: press = next after Mono, float sweeps, number, name.
        assert_eq!(go("voice", Value::Trigger), bin(Voice(V::Cycle)));
        assert_eq!(go("voice", Value::Step(-1.0)), bin(Voice(V::Selected)));
        assert_eq!(go("voice", Value::Float(0.99)), bin(Voice(V::Poly)));
        assert_eq!(go("voice", Value::Int(1)), bin(Voice(V::Selected)));
        assert_eq!(go("voice", Value::Str("poly".into())), bin(Voice(V::Poly)));
        assert_eq!(go("voice", Value::Bool(true)), Outcome::Ignored);
        // One mode or one layer by a press of its own.
        assert_eq!(go("voice/cycle", Value::Trigger), bin(Voice(V::Cycle)));
        assert_eq!(go("voice/selected", Value::Bool(false)), Outcome::Ignored, "a release");
        assert_eq!(go("voice/nope", Value::Trigger), Outcome::Unknown);
        let only = |l| bin(Targets(TargetSet::Only(l)));
        assert_eq!(go("layer/2", Value::Trigger), only(layers[1]));
        assert_eq!(go("layer/9", Value::Trigger), Outcome::Unknown);
        assert_eq!(go("clear", Value::Trigger), bin(Clear));
        assert_eq!(go("clear", Value::Float(0.0)), Outcome::Ignored, "a release");
        // Autopilot: Off, Next, Previous, Random.
        {
            use crate::bin::BinAutoPilot as A;
            assert_eq!(go("autopilot", Value::Trigger), bin(AutoPilot(A::Next)));
            assert_eq!(go("autopilot", Value::Str("random".into())), bin(AutoPilot(A::Random)));
            assert_eq!(
                go("autopilot", Value::Str("Play Previous Clip".into())),
                bin(AutoPilot(A::Previous))
            );
            assert_eq!(go("autopilot", Value::Float(0.0)), bin(AutoPilot(A::Off)));
        }
        // Trigger: the Beat Snap options; Immediately = None.
        assert_eq!(go("trigger", Value::Trigger), bin(Trigger("None")));
        assert_eq!(go("trigger", Value::Str("Immediately".into())), bin(Trigger("None")));
        assert_eq!(go("trigger", Value::Str("1 bar".into())), bin(Trigger("1 Bar")));
        assert_eq!(go("trigger", Value::Float(0.0)), bin(Trigger("Composition Determined")));
        // Layer: one layer, 0 = selected; a press walks selected → 1 → 2 → 3.
        assert_eq!(go("layer", Value::Int(2)), bin(Targets(TargetSet::Only(layers[1]))));
        assert_eq!(go("layer", Value::Int(0)), bin(Targets(TargetSet::Selected)));
        assert_eq!(go("layer", Value::Trigger), bin(Targets(TargetSet::Only(layers[0]))));
        assert_eq!(go("layer", Value::Float(1.0)), bin(Targets(TargetSet::Only(layers[2]))));
        assert_eq!(
            go("layer", Value::Str("selected".into())),
            bin(Targets(TargetSet::Selected))
        );
        // Layer ticks and switches: a press flips, a value sets.
        assert_eq!(
            go("layers/3", Value::Trigger),
            bin(Target {
                layer: layers[2],
                on: true
            })
        );
        assert_eq!(
            go("layers/3", Value::Float(0.2)),
            bin(Target {
                layer: layers[2],
                on: false
            })
        );
        assert_eq!(go("layers/9", Value::Trigger), Outcome::Unknown);
        assert_eq!(go("autoeject", Value::Trigger), bin(AutoEject(false)), "it was on");
        assert_eq!(go("autoeject", Value::Float(0.7)), bin(AutoEject(true)));
        assert_eq!(go("preload", Value::Trigger), bin(Preload(true)));
        assert_eq!(go("preload", Value::Str("off".into())), bin(Preload(false)));
        assert_eq!(go("clickpreview", Value::Trigger), bin(ClickPreviews(true)));
        assert_eq!(go("clickpreview", Value::Float(0.2)), bin(ClickPreviews(false)));
    }

    #[test]
    fn composition_writes_keep_staged_clips_and_signals() {
        let mut c = Composition::new("T", 1, 1);
        let staged = crate::model::Clip::empty(&mut c.ids);
        c.timeline.staged.push(staged.clone());
        let fader = c.signals.add_value(&mut c.ids, 0.25);
        c.signals.rename(fader, "Fader").unwrap();
        let s = Selection::default();
        for (a, v) in [
            ("/composition/bypassed", Value::Bool(true)),
            ("/composition/master", Value::Float(0.5)),
        ] {
            assert_eq!(apply(&mut c, &s, a, &v), Outcome::Changed, "{a}");
            assert_eq!(
                c.timeline.staged,
                std::slice::from_ref(&staged),
                "{a}: a playing bin clip is staged here"
            );
        }
        assert!(c.bypassed.value);
        assert_eq!(c.signals.value_of(fader), Some(0.25));
        // A signal's own address still writes it.
        assert_eq!(
            apply(&mut c, &s, "/composition/signals/fader", &Value::Float(0.75)),
            Outcome::Changed
        );
        assert_eq!(c.signals.value_of(fader), Some(0.75));
        assert_eq!(c.timeline.staged.len(), 1);
    }

    #[test]
    fn bin_clip_parameters_and_composition_ones_skip_the_bins() {
        let mut c = Composition::new("T", 1, 1);
        let id = c.add_bin("Bin 1");
        let mut clip = crate::model::Clip::empty(&mut c.ids);
        let info = crate::model::VideoFileInfo {
            path: "/m/a.mov".into(),
            exists: true,
            duration: String::new(),
            duration_ms: 1000.0,
            framerate: crate::model::FrameRate { num: 30, denom: 1 },
            width: 1,
            height: 1,
        };
        clip.load_video(&mut c.ids, "c", info);
        c.bin_mut(id).unwrap().insert(0, usize::MAX, clip);
        let s = Selection::default();
        let a = "/composition/bins/1/pages/1/clips/1/video/opacity";
        let before = read(&mut c, &s, a);
        assert!(
            matches!(before, Some(Value::Float(_))),
            "read through the clip alone: {before:?}"
        );
        assert!(param_id(&mut c, &s, a).is_some());
        assert_eq!(
            param_id(&mut c, &s, "/composition/bins/1/connectnextclip"),
            None,
            "a command"
        );
        // A composition parameter written with the bins left out keeps them.
        assert_eq!(
            apply(&mut c, &s, "/composition/master", &Value::Float(0.5)),
            Outcome::Changed
        );
        assert_eq!(c.bins.len(), 1);
        assert_eq!(c.bins[0].pages[0].clips.len(), 1, "the bin's clips are back");
        assert_eq!(read(&mut c, &s, a), before);
    }

    #[test]
    fn bin_addresses() {
        use BinCmd::*;
        let mut c = Composition::new("T", 1, 1);
        c.add_bin("Bin 1");
        let id = c.add_bin("My Loops");
        let page = c.add_bin_page(id, "Two").unwrap();
        let clips: Vec<crate::Id> = (0..4)
            .map(|i| {
                let mut clip = crate::model::Clip::empty(&mut c.ids);
                let info = crate::model::VideoFileInfo {
                    path: format!("/m/{i}.mov"),
                    exists: true,
                    duration: String::new(),
                    duration_ms: 1000.0,
                    framerate: crate::model::FrameRate { num: 30, denom: 1 },
                    width: 1,
                    height: 1,
                };
                clip.load_video(&mut c.ids, "c", info);
                let cid = clip.id;
                c.bin_mut(id).unwrap().insert(0, usize::MAX, clip);
                cid
            })
            .collect();
        let s = Selection::default();
        let mut go = |a: &str, v: Value| apply(&mut c, &s, a, &v);
        let bin = |cmd| Outcome::Action(Action::Bin { bin: id, cmd });
        let conn = |page, slot, fresh| bin(Connect { page, slot, fresh });
        assert_eq!(
            go("/composition/bins/2/clips/3/connect", Value::Trigger),
            conn(None, 2, false)
        );
        assert_eq!(
            go("/composition/bins/My_Loops/clips/1/connect", Value::Int(1)),
            conn(None, 0, false)
        );
        assert_eq!(
            go("/composition/bins/2/clips/1/connect", Value::Int(0)),
            Outcome::Ignored
        );
        assert_eq!(
            go("/composition/bins/2/pages/2/clips/4/connect", Value::Trigger),
            conn(Some(1), 3, false)
        );
        assert_eq!(go("/composition/bins/2/connectnextclip", Value::Trigger), bin(Step(1)));
        assert_eq!(go("/composition/bins/2/previous", Value::Trigger), bin(Step(-1)));
        assert_eq!(go("/composition/bins/2/random", Value::Trigger), bin(Random));
        assert_eq!(
            go("/composition/bins/2/pages/2/select", Value::Trigger),
            bin(Page(page))
        );
        assert_eq!(go("/composition/bins/2/nextpage", Value::Trigger), bin(StepPage(1)));
        // By value: int = slot number, float sweeps the 4 slots, steps move.
        assert_eq!(go("/composition/bins/2/clip", Value::Int(2)), conn(None, 1, false));
        assert_eq!(go("/composition/bins/2/clip", Value::Float(0.0)), conn(None, 0, true));
        assert_eq!(go("/composition/bins/2/clip", Value::Float(0.6)), conn(None, 2, true));
        assert_eq!(go("/composition/bins/2/clip", Value::Float(1.0)), conn(None, 3, true));
        assert_eq!(go("/composition/bins/2/clip", Value::Step(-1.0)), bin(Step(-1)));
        assert_eq!(
            go("/composition/bins/2/clip", Value::Trigger),
            bin(Step(1)),
            "a key: the next"
        );
        assert_eq!(go("/composition/bins/2/clip", Value::Bool(true)), Outcome::Ignored);
        assert_eq!(go("/composition/bins/2/page", Value::Float(1.0)), bin(Page(1)));
        assert_eq!(go("/composition/bins/2/page", Value::Int(1)), bin(Page(0)));
        // Text (REST): a number or a name.
        assert_eq!(
            go("/composition/bins/2/clip", Value::Str("4".into())),
            conn(None, 3, false)
        );
        assert_eq!(go("/composition/bins/2/page", Value::Str("two".into())), bin(Page(1)));
        assert_eq!(
            go("/composition/bins/2/page", Value::Str("nine".into())),
            Outcome::Ignored
        );
        // Unknown bins and addresses.
        assert_eq!(go("/composition/bins/3/next", Value::Trigger), Outcome::Unknown);
        assert_eq!(go("/composition/bins/nobin/next", Value::Trigger), Outcome::Unknown);
        assert_eq!(go("/composition/bins/2/zap", Value::Trigger), Outcome::Unknown);
        // Lamps: the clip now in the slot, the page.
        assert_eq!(
            bin_lamp(&c, "/composition/bins/2/clips/2/connect"),
            Some(BinLamp::Clip(clips[1]))
        );
        assert_eq!(
            bin_lamp(&c, "/composition/bins/2/pages/2/clips/1/connect"),
            Some(BinLamp::Off),
            "empty page"
        );
        assert_eq!(
            bin_lamp(&c, "/composition/bins/2/pages/2/select"),
            Some(BinLamp::Page { bin: id, page: 1 })
        );
        c.bins[1].remove_leaving_gaps(&mut c.ids, 0, &[clips[1]]);
        assert_eq!(
            bin_lamp(&c, "/composition/bins/2/clips/2/connect"),
            Some(BinLamp::Off),
            "a gap"
        );
        assert_eq!(
            bin_lamp(&c, "/composition/bins/2/clips/3/connect"),
            Some(BinLamp::Clip(clips[2]))
        );
        assert_eq!(bin_lamp(&c, "/composition/layers/1/clips/1/connect"), None);
    }

    /// A batch write (cue fades) gives the same composition as writing each
    /// address on its own, on every kind of owner.
    #[test]
    fn apply_many_matches_one_by_one() {
        use crate::effects::FxTarget;
        let mut c = Composition::new("T", 3, 4);
        c.new_group(&[0, 1], "G");
        c.add_effect(FxTarget::Composition, "Blur", None).unwrap();
        c.add_effect(FxTarget::Layer(1), "Tint", None).unwrap();
        c.add_effect(FxTarget::Layer(2), "Kaleidoscope", None).unwrap();
        c.cuelist.add(Vec::new()); // must survive the composition's round trip
        let s = Selection::default();
        let mut addrs: Vec<String> = crate::showcues::edit_values(&c).into_keys().collect();
        addrs.sort();
        let entries: Vec<(String, Value)> = addrs
            .iter()
            .enumerate()
            .filter_map(|(i, a)| match read(&mut c, &s, a)? {
                Value::Float(_) => Some((a.clone(), Value::Float((i % 7) as f64 / 7.0))),
                Value::Bool(b) => Some((a.clone(), Value::Bool(!b))),
                _ => None,
            })
            .collect();
        assert!(entries.len() > 40, "covers many params ({})", entries.len());
        let mut one = c.clone();
        for (a, v) in &entries {
            apply(&mut one, &s, a, v);
        }
        let mut many = c.clone();
        let n = apply_many(&mut many, &s, &entries);
        assert!(n > 0);
        let json = |c: &Composition| serde_json::to_value(c).unwrap();
        assert_eq!(json(&many), json(&one));
        assert_eq!(many.cuelist.cues.len(), 1);
    }

    #[test]
    fn fast_reads_match_the_json_path() {
        use crate::param::Param;
        let mut c = Composition::new("T", 3, 4);
        c.new_group(&[0, 1], "G");
        crate::drive::ensure_links(&mut c.dashboard, &mut c.ids);
        crate::drive::ensure_links(&mut c.layers[1].dashboard, &mut c.ids);
        crate::drive::ensure_links(&mut c.layers[1].clips[2].dashboard, &mut c.ids);
        crate::drive::ensure_links(&mut c.layergroups[0].dashboard, &mut c.ids);
        // Values other than the defaults, so a wrong field can't match by chance.
        c.master.set(0.3);
        c.speed.set(0.7);
        c.bypassed.value = true;
        c.crossfader.phase.set(0.25);
        c.tempo_controller.tempo.set(133.0);
        c.layers[1].master.set(0.4);
        c.layers[1].solo.value = true;
        c.layergroups[0].master.set(0.6);
        c.layergroups[0].bypassed.value = true;
        let set_link = |d: &mut crate::param::ParameterCollection, v: f64| {
            if let Some(Param::Range(r)) = d.get_mut("Link 3") {
                r.set(v);
            }
        };
        set_link(&mut c.dashboard, 0.2);
        set_link(&mut c.layers[1].dashboard, 0.3);
        set_link(&mut c.layers[1].clips[2].dashboard, 0.4);
        set_link(&mut c.layergroups[0].dashboard, 0.5);
        if let Some(v) = &mut c.layers[1].video {
            v.track.opacity.set(0.55);
        }
        if let Some(a) = &mut c.layers[1].audio {
            a.volume.set(0.45);
        }
        let mut addrs: Vec<String> = [
            "/composition/master",
            "/composition/speed",
            "/composition/bypassed",
            "/composition/crossfader/phase",
            "/composition/tempocontroller/tempo",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        for l in 1..=3 {
            for p in ["master", "video/opacity", "audio/volume", "bypassed", "solo"] {
                addrs.push(format!("/composition/layers/{l}/{p}"));
            }
        }
        for p in ["master", "bypassed", "solo"] {
            addrs.push(format!("/composition/layergroups/1/{p}"));
        }
        for owner in [
            "/composition",
            "/composition/selectedlayer",
            "/composition/selectedclip",
            "/composition/layergroups/1",
        ] {
            for i in 1..=8 {
                addrs.push(format!("{owner}/dashboard/link{i}"));
            }
        }
        let sel = sel(); // layer 2, clip (1, 3) → the links set above
        let sel = Selection {
            layer: sel.layer,
            clip: Some((1, 2)),
            ..sel
        };
        let mut cache = OwnerCache::new();
        for a in &addrs {
            let segs = segments(a, &sel).unwrap();
            let refs: Vec<&str> = segs.iter().map(String::as_str).collect();
            let fast = read_fast(&c, &refs);
            assert!(fast.is_some(), "{a}: no fast read");
            assert_eq!(fast, read_json(&mut c, &mut cache, &refs), "{a}");
        }
        // Anything else still reads through the JSON path.
        let other = ["/composition/layers/1/transition/duration".to_string()];
        assert!(read_many(&mut c, &sel, &other)[0].is_some());
    }

    #[test]
    fn chain_addresses_match_the_full_map() {
        use crate::effects::FxTarget;
        let mut c = Composition::new("T", 3, 4);
        let g = c.new_group(&[2], "G");
        let ids = &mut c.ids;
        assert!(c.layers[0].clips[1].load_source(ids, "Lines"));
        let targets = [
            FxTarget::Composition,
            FxTarget::Group(g),
            FxTarget::Layer(1),
            FxTarget::Clip(0, 1),
        ];
        for t in targets {
            c.add_effect(t, "Blur", None).unwrap();
            c.add_effect(t, "Blur", None).unwrap(); // repeated name → by position
            c.add_effect(t, "Invert RGB", None).unwrap();
        }
        let full = param_addresses(&c);
        for t in targets {
            let part = chain_addresses(&c, t);
            assert!(part.len() > 6, "{t:?}");
            for (id, a) in &part {
                assert_eq!(full.get(id), Some(a), "{t:?}");
            }
            // Each effect's address prefixes params of the chain; repeated names go by position.
            let n = c.effects(t).unwrap().len();
            let fx: Vec<String> = (0..n).map(|i| effect_address(&c, t, i).unwrap()).collect();
            for f in &fx {
                assert!(part.values().any(|a| a.starts_with(&format!("{f}/"))), "{t:?} {f}");
            }
            assert!(fx.iter().any(|f| f.ends_with("/invertrgb")), "{fx:?}");
            assert!(effect_address(&c, t, n).is_none());
        }
    }

    #[test]
    fn commands() {
        let mut c = Composition::new("T", 3, 4);
        let s = sel();
        let a = |c: &mut Composition, p: &str, v: Value| apply(c, &s, p, &v);
        assert_eq!(
            a(&mut c, "/composition/columns/2/connect", Value::Int(1)),
            Outcome::Action(Action::ConnectColumn(1))
        );
        assert_eq!(
            a(&mut c, "/composition/columns/2/connect", Value::Int(0)),
            Outcome::Ignored
        );
        assert_eq!(
            a(&mut c, "/composition/selectedlayer/clips/3/connect", Value::Trigger),
            Outcome::Action(Action::ConnectClip {
                layer: 1,
                column: 2,
                on: true
            })
        );
        assert_eq!(
            a(&mut c, "/composition/tempocontroller/tempotap", Value::Trigger),
            Outcome::Action(Action::TempoTap)
        );
        assert_eq!(a(&mut c, "/composition/nonsense", Value::Trigger), Outcome::Unknown);
        assert_eq!(a(&mut c, "/other/thing", Value::Trigger), Outcome::Unknown);
    }

    #[test]
    fn toolbar_buttons_have_addresses() {
        let mut c = Composition::new("T", 1, 1);
        let s = sel();
        let mut a = |addr: &str, v: Value| apply(&mut c, &s, addr, &v);
        let t = "/composition/tempocontroller";
        for (seg, cmd) in [
            ("tempominus", TempoCmd::Minus),
            ("tempoplus", TempoCmd::Plus),
            ("tempohalve", TempoCmd::Halve),
            ("tempodouble", TempoCmd::Double),
            ("autotempo", TempoCmd::ToggleAuto),
            ("pause", TempoCmd::TogglePause),
            ("link", TempoCmd::ToggleLink),
        ] {
            assert_eq!(
                a(&format!("{t}/{seg}"), Value::Trigger),
                Outcome::Action(Action::Tempo(cmd))
            );
            assert!(!is_held(&format!("{t}/{seg}")));
        }
        // Nudges are held: the release comes through as well.
        assert!(is_held("/composition/tempocontroller/tempo_pull"));
        assert_eq!(
            a(&format!("{t}/tempopull"), Value::Bool(true)),
            Outcome::Action(Action::Tempo(TempoCmd::Pull(true)))
        );
        assert_eq!(
            a(&format!("{t}/tempopush"), Value::Bool(false)),
            Outcome::Action(Action::Tempo(TempoCmd::Push(false)))
        );
        assert_eq!(
            a("/composition/record", Value::Trigger),
            Outcome::Action(Action::ToggleRecord)
        );
        assert_eq!(a("/composition/record", Value::Bool(false)), Outcome::Ignored);
    }

    #[test]
    fn unusable_texts_are_explained() {
        let mut c = Composition::new("T", 3, 4);
        let s = sel();
        let (fader, mode, switch) = (
            "/composition/layers/1/video/opacity",
            "/composition/layers/1/video/mixer/blendmode",
            "/composition/layers/1/bypassed",
        );
        let options = param_json(&mut c, &s, mode).expect("a blend mode")["options"].clone();
        let second = options[1].as_str().unwrap().to_owned();
        for (a, text, says) in [
            (fader, "loud", "a number 0"),
            (mode, "Nope", second.as_str()),
            (mode, "9999", second.as_str()),
            (switch, "maybe", "true or false"),
        ] {
            let why = refusal(&mut c, &s, a, text).unwrap_or_default();
            assert!(why.contains(says), "{a} {text}: {why}");
            assert_eq!(apply(&mut c, &s, a, &Value::Str(text.into())), Outcome::Ignored);
        }
        for (a, text) in [
            (fader, "0.5"),
            (mode, "1"),
            (mode, second.as_str()),
            (switch, "true"),
            ("/nothing", "x"),
        ] {
            assert_eq!(refusal(&mut c, &s, a, text), None, "{a} {text}");
        }
        assert_eq!(apply(&mut c, &s, mode, &Value::Str("1".into())), Outcome::Changed);
        assert_eq!(param_json(&mut c, &s, mode).unwrap()["value"], second.as_str());
    }

    #[test]
    fn show_cue_commands() {
        let mut c = Composition::new("T", 1, 1);
        let s = sel();
        let mut a = |p: &str, v: Value| apply(&mut c, &s, p, &v);
        assert_eq!(
            a("/composition/cuelist/go", Value::Trigger),
            Outcome::Action(Action::RecallCue(CueTarget::Next))
        );
        assert_eq!(
            a("/composition/cuelist/back", Value::Int(1)),
            Outcome::Action(Action::RecallCue(CueTarget::Prev))
        );
        assert_eq!(
            a("/composition/cuelist/3/go", Value::Float(1.0)),
            Outcome::Action(Action::RecallCue(CueTarget::Index(2)))
        );
        assert_eq!(
            a("/composition/cuelist/go", Value::Bool(false)),
            Outcome::Ignored,
            "a release"
        );
        assert_eq!(a("/composition/cuelist/0/go", Value::Trigger), Outcome::Unknown);
        assert_eq!(
            a("/composition/cuelist/auto", Value::Trigger),
            Outcome::Action(Action::ToggleCueAuto)
        );
        for (seg, cmd) in [
            ("play", TimelineCmd::Play),
            ("stop", TimelineCmd::Stop),
            ("toggle", TimelineCmd::Toggle),
            ("restart", TimelineCmd::Restart),
            ("loop", TimelineCmd::Loop),
        ] {
            assert_eq!(
                a(&format!("/composition/timeline/{seg}"), Value::Trigger),
                Outcome::Action(Action::Timeline(cmd))
            );
        }
        for (seg, cmd) in [
            ("start", TimecodeCmd::Start),
            ("stop", TimecodeCmd::Stop),
            ("toggle", TimecodeCmd::Toggle),
            ("restart", TimecodeCmd::Restart),
        ] {
            assert_eq!(
                a(&format!("/composition/timecode/{seg}"), Value::Trigger),
                Outcome::Action(Action::Timecode(cmd))
            );
        }
        let mut c = Composition::new("T", 1, 1);
        c.cuelist.add(Vec::new());
        let j = owner_json(&c, &s, "/composition/cuelist").unwrap();
        assert_eq!(j["cues"][0]["name"], "Cue 1");
    }

    #[test]
    fn cue_commands() {
        let mut c = Composition::new("T", 3, 4);
        let s = sel();
        let mut a = |p: &str| apply(&mut c, &s, p, &Value::Trigger);
        assert_eq!(
            a("/composition/layers/2/clips/3/cues/4/jump"),
            Outcome::Action(Action::JumpCue {
                layer: 1,
                column: Some(2),
                cue: CueTarget::Index(3)
            })
        );
        assert_eq!(
            a("/composition/layers/1/cues/next"),
            Outcome::Action(Action::JumpCue {
                layer: 0,
                column: None,
                cue: CueTarget::Next
            })
        );
        assert_eq!(
            a("/composition/selectedclip/cues/prev"),
            Outcome::Action(Action::JumpCue {
                layer: 0,
                column: Some(2),
                cue: CueTarget::Prev
            })
        );
        assert_eq!(
            a("/composition/layers/1/clips/1/cues/2/set"),
            Outcome::Action(Action::SetCue {
                layer: 0,
                column: Some(0),
                cue: Some(1)
            })
        );
        assert_eq!(
            a("/composition/selectedlayer/cues/add"),
            Outcome::Action(Action::SetCue {
                layer: 1,
                column: None,
                cue: None
            })
        );
        assert_eq!(
            a("/composition/layers/1/cues/0/jump"),
            Outcome::Unknown,
            "cues count from 1"
        );
        assert_eq!(a("/composition/layers/1/cues/sideways"), Outcome::Unknown);
        // Release of a press: nothing.
        assert_eq!(
            apply(&mut c, &s, "/composition/layers/1/cues/next", &Value::Int(0)),
            Outcome::Ignored
        );
    }

    #[test]
    fn params_by_path() {
        let mut c = Composition::new("T", 3, 4);
        let s = sel();
        let mut a = |p: &str, v: Value| apply(&mut c, &s, p, &v);
        assert_eq!(a("/composition/master", Value::Float(0.25)), Outcome::Changed);
        assert_eq!(a("/composition/layers/1/bypassed", Value::Trigger), Outcome::Changed);
        assert_eq!(a("/composition/selectedlayer/solo", Value::Int(1)), Outcome::Changed);
        assert_eq!(
            a("/composition/layers/3/video/opacity", Value::Float(0.5)),
            Outcome::Changed
        );
        assert_eq!(
            a("/composition/tempocontroller/tempo", Value::Step(1.0)),
            Outcome::Changed
        );
        assert_eq!(
            a("/composition/layers/1/video/blendmode", Value::Str("Multiply".into())),
            Outcome::Changed
        );
        assert_eq!(c.master.value, 0.25);
        assert!(c.layers[0].bypassed.value);
        assert!(c.layers[1].solo.value);
        assert_eq!(c.layers[2].video.as_ref().unwrap().track.opacity.value, 0.5);
        assert_eq!(c.tempo_controller.tempo.value, 121.0);
        assert_eq!(read(&mut c, &s, "/composition/master"), Some(Value::Float(0.25)));
        assert_eq!(
            read(&mut c, &s, "/composition/layers/1/bypassed"),
            Some(Value::Bool(true))
        );
    }

    #[test]
    fn audio_effect_addresses_resolve() {
        use crate::effects::FxTarget;
        let mut c = Composition::new("T", 2, 2);
        let t = FxTarget::Layer(0);
        c.add_audio_effect(t, "LowPass", None).unwrap();
        c.add_audio_effect(t, "Flanger", None).unwrap();
        c.add_audio_effect(t, "Flanger", None).unwrap();
        let s = sel();
        assert_eq!(
            audio_effect_address(&c, t, 0).as_deref(),
            Some("/composition/layers/1/audio/effects/lowpass")
        );
        let a = audio_effect_address(&c, t, 2).unwrap();
        assert_eq!(a, "/composition/layers/1/audio/effects/3");
        assert!(is_param(
            &mut c,
            &s,
            "/composition/layers/1/audio/effects/lowpass/frequency"
        ));
        assert!(is_param(&mut c, &s, &format!("{a}/depth")));
        assert!(audio_effect_address(&c, t, 3).is_none());
    }

    #[test]
    fn param_json_in_own_units() {
        let mut c = Composition::new("T", 2, 2);
        let s = sel();
        assert_eq!(
            apply(
                &mut c,
                &s,
                "/composition/tempocontroller/tempo",
                &Value::Str("98".into())
            ),
            Outcome::Changed
        );
        let p = param_json(&mut c, &s, "/composition/tempocontroller/tempo").unwrap();
        assert_eq!(p["value"], 98.0);
        assert!(p.get("min").is_some() && p.get("id").is_none());
        assert!(param_json(&mut c, &s, "/composition/nonsense").is_none());
    }

    #[test]
    fn fx_targets() {
        use crate::effects::FxTarget;
        let s = sel();
        assert_eq!(fx_target("/composition", &s), Some(FxTarget::Composition));
        assert_eq!(fx_target("/composition/video/effects", &s), Some(FxTarget::Composition));
        assert_eq!(fx_target("/composition/layers/2", &s), Some(FxTarget::Layer(1)));
        assert_eq!(fx_target("/composition/selectedlayer", &s), Some(FxTarget::Layer(1)));
        assert_eq!(
            fx_target("/composition/layers/1/clips/3/video/effects", &s),
            Some(FxTarget::Clip(0, 2))
        );
        assert_eq!(fx_target("/composition/selectedclip", &s), Some(FxTarget::Clip(0, 2)));
        assert_eq!(fx_target("/composition/layergroups/1", &s), Some(FxTarget::Group(0)));
        assert_eq!(fx_target("/composition/layers/0", &s), None);
        assert_eq!(fx_target("/composition/master", &s), None);
    }

    #[test]
    fn effect_params_skip_levels() {
        let mut c = Composition::new("T", 1, 3);
        let s = sel();
        let info = crate::VideoFileInfo {
            path: "x.mov".into(),
            exists: true,
            duration: String::new(),
            duration_ms: 1000.0,
            framerate: crate::FrameRate { num: 30, denom: 1 },
            width: 2,
            height: 2,
        };
        let ids = &mut c.ids;
        c.layers[0].clips[2].load_video(ids, "x", info);
        let fx = &mut c.layers[0].clips[2].video.as_mut().unwrap().track.effects;
        crate::effects::ensure_transform(fx, &mut c.ids);
        let addr = "/composition/selectedclip/video/effects/transform/positionx";
        assert!(is_param(&mut c, &s, addr), "clip Transform's Position X");
        assert_eq!(apply(&mut c, &s, addr, &Value::Float(1.0)), Outcome::Changed);
        assert_eq!(read(&mut c, &s, addr), Some(Value::Float(1.0)));
    }

    #[test]
    fn rest_get_put_paths() {
        let mut c = Composition::new("T", 2, 3);
        let s = sel();
        let id = c.layers[1].clips[2].id;
        assert_eq!(
            rest_path(&c, &format!("/composition/clips/by-id/{id}/connect")).as_deref(),
            Some("/composition/layers/2/clips/3/connect")
        );
        assert_eq!(
            rest_path(&c, "/composition/layers/selected").as_deref(),
            Some("/composition/selectedlayer")
        );
        let j = owner_json(&c, &s, "/composition/layers/2").unwrap();
        assert!(j.get("master").is_some());
        assert!(owner_json(&c, &s, "/composition").unwrap().get("ids").is_none());
        let p = serde_json::json!({"master": {"value": 0.25}, "video": {"opacity": {"value": 0.5}}, "bypassed": {"value": true}});
        assert_eq!(patch(&mut c, &s, "/composition/layers/1", &p), Some(3));
        assert_eq!(c.layers[0].master.value, 0.25);
        assert!(c.layers[0].bypassed.value);
        let p = serde_json::json!({"tempo_controller": {"tempo": {"value": 128}}});
        assert_eq!(patch(&mut c, &s, "/composition", &p), Some(1));
        assert_eq!(c.tempo_controller.tempo.value, 128.0);
    }

    #[test]
    fn addresses_of_ids_resolve_back() {
        let mut c = Composition::new("T", 2, 2);
        crate::effects::ensure_transform(&mut c.layers[1].video.as_mut().unwrap().track.effects, &mut c.ids);
        let map = param_addresses(&c);
        let s = Selection::default();
        let opacity = c.layers[1].video.as_ref().unwrap().track.opacity.id;
        assert_eq!(map[&opacity], "/composition/layers/2/video/opacity");
        let fx = &c.layers[1].video.as_ref().unwrap().track.effects[0];
        let (_, px) = fx.params.iter().find(|(k, _)| k.as_str() == "Position X").unwrap();
        let position_x_id = match px {
            crate::Param::Range(r) => r.id,
            _ => panic!("range"),
        };
        let addr = map[&position_x_id].clone();
        assert!(addr.contains("/effects/transform/"), "{addr}");
        assert!(is_param(&mut c, &s, &addr), "{addr} resolves");
        for a in map.values() {
            assert!(is_param(&mut c, &s, a), "{a} resolves");
        }
    }

    #[test]
    fn chase_params_by_chain_address() {
        use crate::effects::FxTarget;
        let mut c = Composition::new("T", 2, 2);
        let t = FxTarget::Layer(1);
        c.add_effect(t, "Slice Chase Sequencer", None).unwrap();
        let s = Selection::default();
        let map = chain_addresses(&c, t);
        let id = |c: &Composition, k: &str| match c.effects(t).unwrap().last().unwrap().params.get(k) {
            Some(crate::Param::Choice(x)) => (x.id, x.index as f64),
            Some(crate::Param::Range(x)) => (x.id, x.value),
            other => panic!("{k}: {other:?}"),
        };
        for (k, v, want) in [
            ("Advance", Value::Int(1), 1.0),
            ("Step Length", Value::Int(2), 2.0),
            ("Direction", Value::Int(2), 2.0),
            ("Trail", Value::Float(0.5), 8.0),
            ("Attack", Value::Float(1.0), 1.0),
        ] {
            let addr = map[&id(&c, k).0].clone();
            assert!(!matches!(apply(&mut c, &s, &addr, &v), Outcome::Unknown), "{k}: {addr}");
            assert_eq!(id(&c, k).1, want, "{k}: {addr}");
        }
    }

    #[test]
    fn read_many_matches_read() {
        let mut c = Composition::new("T", 3, 3);
        let s = sel();
        c.layers[1].master.value = 0.3;
        let addrs: Vec<String> = [
            "/composition/master",
            "/composition/layers/2/master",
            "/composition/selectedlayer/video/opacity",
            "/composition/layers/9/master",
            "/composition/tempocontroller/tempo",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let many = read_many(&mut c, &s, &addrs);
        for (a, v) in addrs.iter().zip(&many) {
            assert_eq!(*v, read(&mut c, &s, a), "{a}");
        }
        assert_eq!(many[1], Some(Value::Float(0.3)));
        assert_eq!(many[3], None);
    }

    #[test]
    fn round_trip_keeps_drive_phase() {
        let mut c = Composition::new("T", 1, 1);
        c.layers[0].master.set_source(Source::Timeline);
        c.layers[0].master.drive.as_mut().unwrap().phase = 0.4;
        let s = sel();
        apply(&mut c, &s, "/composition/layers/1/bypassed", &Value::Trigger);
        assert_eq!(c.layers[0].master.drive.as_ref().unwrap().phase, 0.4);
        let saved = serde_json::to_string(&c).unwrap();
        assert!(!saved.contains("rt_phase"), "runtime state isn't saved");
    }
}

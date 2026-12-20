//! REST edits of the signal bus (`/api/v1/lavmfx/signals/…`), used by the
//! MCP server. Signals are named by their name (case, spaces and `_`
//! ignored); parameters by their control address.
//!
//! | Path | Body | Answer |
//! |---|---|---|
//! | `add` | `{"type": "value" \| "formula" \| "lfo", "name"?, "value"?, "formula"?, LFO keys?}` | `{"name"}` |
//! | `remove` | `{"name"}` | `{}` |
//! | `set` | `{"name", "value"?, "formula"?, "rename"?, LFO keys?}` | `{"name"}` |
//!
//! LFO keys: `wave` (sine, triangle, saw up, saw down, square, random,
//! smooth random, curve), `unit` (beats, seconds), `mode` (loop, bounce,
//! once), `length`, `phase`, `width` (numbers), `restart: true`,
//! `record: "<signal>"` (one cycle into the curve; `null` or `""` stops).
//!
//! Sequencers: `add {"type": "sequencer", sequencer keys?}` makes one with a
//! number track; `add {"type": "track", "sequencer", "kind"?, "name"?, track
//! keys?}` adds a track. Sequencer keys: `advance` (beats, seconds,
//! position, manual), `direction` (forward, backward, ping-pong, random),
//! `steps` (1..64), `length` (one step, beats or seconds), `position`
//! (0..1), `skip` (the step numbers to pass over, from 1; replaces),
//! `restart` / `next` / `prev: true` (presses). A track is a signal: `set`
//! and `remove` take its name; track keys: `kind` (number, bool, index,
//! colour), `glide` (hold, linear, smooth, ease in, ease out), `count`
//! (index choices), `gate` (bool on time, 0..1), `values` (from step 1:
//! numbers; colour tracks take `"#rrggbb"` texts).
//! | `bind` | `{"address", "signal", "combine"?, "transform"?}` | `{"inputs"}` |
//! | `unbind` | `{"address", "signal"?}` (none = all) | `{"inputs"}` |
//!
//! A colour track binds to a colour parameter the same way; the parameter
//! then follows the track's colour. An address that isn't a parameter (a
//! command or setting, e.g. `/composition/bins/1/connectnextclip` or
//! `…/autoeject`) gets a link ([`super::links`]): `"mode": "press"` presses
//! it each time the signal rises through 0.5, `"follow"` (default) sends
//! the signal's value when it changes. The answer is then `{"link"}`.
//!
//! Gesture loopers: `add {"type": "looper", looper keys?}`. Looper keys:
//! `source` (`"input"`: its own fader; a signal's name; or a parameter's
//! address, starting with `/`), `bars` (take length, 0 = until the next
//! press), `quantise` (off, beat, bar), `input` (its fader, 0..1),
//! `press` (record, play, once, overdub, replace, stop: like the
//! parameters; clear: throws the take away). To make a parameter play the
//! loop it records, `bind` it to the looper.

use serde_json::{Value as J, json};

use super::inputs::{Combine, ParamInputs, Transform};
use super::lfo::{Lfo, LoopMode, Unit, Wave};
use super::looper::{self, Looper, Quantise};
use super::seq::{Advance, TrackKind};
use super::{NodeKind, Signals};
use crate::chase::Direction;
use crate::control::{self, Selection, norm};
use crate::drive::Curve;
use crate::model::Composition;

/// (HTTP status, message) of a refused request.
pub type ApiError = (u16, String);

fn bad(msg: impl Into<String>) -> ApiError {
    (400, msg.into())
}

fn missing(msg: impl Into<String>) -> ApiError {
    (404, msg.into())
}

fn text<'a>(body: &'a J, key: &str) -> Result<Option<&'a str>, ApiError> {
    match body.get(key) {
        None | Some(J::Null) => Ok(None),
        Some(v) => v.as_str().map(Some).ok_or_else(|| bad(format!("'{key}' must be text"))),
    }
}

fn need<'a>(body: &'a J, key: &str) -> Result<&'a str, ApiError> {
    text(body, key)?.ok_or_else(|| bad(format!("'{key}' is needed")))
}

fn num(body: &J, key: &str) -> Result<Option<f64>, ApiError> {
    match body.get(key) {
        None | Some(J::Null) => Ok(None),
        Some(v) => v
            .as_f64()
            .filter(|x| x.is_finite())
            .map(Some)
            .ok_or_else(|| bad(format!("'{key}' must be a number"))),
    }
}

/// Every signal: name, type, its value or formula, this frame's output, the
/// error that zeroes it (if any) and, for values, the control address.
pub fn view(s: &Signals) -> J {
    J::Array(
        s.nodes
            .iter()
            .map(|n| {
                let mut o = json!({ "name": n.name, "out": n.out });
                match &n.kind {
                    NodeKind::Value { value } => {
                        o["type"] = "value".into();
                        o["value"] = value.value.into();
                        o["address"] = format!("/composition/signals/{}", norm(&n.name)).into();
                    }
                    NodeKind::Expr { formula } => {
                        o["type"] = "formula".into();
                        o["formula"] = formula.clone().into();
                    }
                    NodeKind::Sequencer(q) => {
                        o["type"] = "sequencer".into();
                        o["advance"] = q.advance.name().into();
                        o["direction"] = q.direction.name().into();
                        o["steps"] = q.len().into();
                        o["length"] = q.length.value.into();
                        o["position"] = q.position.value.into();
                        o["step"] = (q.cur + 1).into();
                        let skip: Vec<usize> = (0..q.len()).filter(|&i| q.skipped(i)).map(|i| i + 1).collect();
                        o["skip"] = skip.into();
                        o["address"] = format!("/composition/signals/{}", norm(&n.name)).into();
                        o["tracks"] = q
                            .tracks
                            .iter()
                            .map(|t| {
                                let mut j = json!({
                                    "name": t.name,
                                    "kind": t.kind.name(),
                                    "out": t.out,
                                });
                                let n = q.len();
                                match t.kind {
                                    TrackKind::Colour => {
                                        j["values"] = t.colours.iter().take(n).cloned().collect::<Vec<_>>().into();
                                        j["colour"] = crate::effects::format_color(t.rgba).into();
                                    }
                                    _ => j["values"] = t.values.iter().take(n).copied().collect::<Vec<_>>().into(),
                                }
                                if t.kind.glides() {
                                    j["glide"] = t.glide.name().into();
                                }
                                match t.kind {
                                    TrackKind::Index => j["count"] = t.choices().into(),
                                    TrackKind::Bool => j["gate"] = t.gate.into(),
                                    _ => {}
                                }
                                j
                            })
                            .collect::<Vec<_>>()
                            .into();
                    }
                    NodeKind::Looper(l) => {
                        o["type"] = "looper".into();
                        o["source"] = match &l.source {
                            looper::Source::Input => "input".into(),
                            looper::Source::Signal(id) => s.name_of(*id).unwrap_or("(deleted)").into(),
                            looper::Source::Param { label, .. } => label.clone().into(),
                        };
                        o["input"] = l.input.value.into();
                        o["bars"] = l.bars.into();
                        o["quantise"] = l.quantise.name().into();
                        o["state"] = l.state.name().into();
                        if let Some((a, at)) = l.pending {
                            o["waiting"] = json!({ "action": a.name(), "at_beat": at });
                        }
                        o["length_beats"] = l.len_beats().into();
                        o["address"] = format!("/composition/signals/{}", norm(&n.name)).into();
                    }
                    NodeKind::Lfo(l) => {
                        o["type"] = "lfo".into();
                        o["wave"] = l.wave.name().into();
                        o["unit"] = l.unit.name().into();
                        o["mode"] = l.mode.name().into();
                        o["length"] = l.length.value.into();
                        o["phase"] = l.phase.value.into();
                        o["width"] = l.width.value.into();
                        o["address"] = format!("/composition/signals/{}", norm(&n.name)).into();
                        if let Some(r) = &l.rec {
                            o["recording"] = json!({
                                "signal": s.name_of(r.source),
                                "done": r.done.min(1.0),
                            });
                        }
                    }
                }
                if let Some(e) = n.error() {
                    o["error"] = e.into();
                }
                o
            })
            .collect(),
    )
}

/// The signal (node or sequencer track) called `name`.
fn find(s: &Signals, name: &str) -> Result<crate::Id, ApiError> {
    s.id_by_name(name)
        .ok_or_else(|| missing(format!("no signal called '{name}'")))
}

/// Run one edit (`path` below `signals/`).
pub fn edit(comp: &mut Composition, sel: &Selection, path: &str, body: &J) -> Result<J, ApiError> {
    match path {
        "add" => add(comp, sel, body),
        "remove" => {
            let id = find(&comp.signals, need(body, "name")?)?;
            comp.signals.remove(id);
            Ok(json!({}))
        }
        "set" => set(comp, sel, body),
        "bind" => bind(comp, sel, body),
        "unbind" => unbind(comp, sel, body),
        _ => Err(missing(format!("unknown signals edit '{path}'"))),
    }
}

fn add(comp: &mut Composition, sel: &Selection, body: &J) -> Result<J, ApiError> {
    let src = looper_source(comp, sel, body)?;
    // Work on copies, so a refused request changes nothing (ids included).
    let mut s = comp.signals.clone();
    let mut ids = comp.ids.clone();
    let kind = match need(body, "type")? {
        "value" => NodeKind::value(&mut ids, num(body, "value")?.unwrap_or(0.0)),
        "formula" => NodeKind::Expr {
            formula: text(body, "formula")?.unwrap_or("0").to_owned(),
        },
        "lfo" => NodeKind::Lfo(Box::new(Lfo::new(&mut ids))),
        "looper" => NodeKind::Looper(Box::new(Looper::new(&mut ids))),
        "sequencer" => {
            let id = s.add_sequencer(&mut ids);
            return finish_add(comp, s, ids, id, body, src);
        }
        "track" => {
            let q = find(&s, need(body, "sequencer")?)?;
            let kind = match text(body, "kind")? {
                Some(k) => by_name(&TrackKind::ALL, "kind", k)?,
                None => TrackKind::Number,
            };
            let id = s
                .add_track(&mut ids, q, kind)
                .ok_or_else(|| bad("'sequencer' must name a sequencer"))?;
            return finish_add(comp, s, ids, id, body, src);
        }
        t => {
            return Err(bad(format!(
                "unknown type '{t}' (value, formula, lfo, sequencer, track, looper)"
            )));
        }
    };
    let id = s.add(&mut ids, kind);
    finish_add(comp, s, ids, id, body, src)
}

/// The keys of an `add` onto the new signal `id`, then the copies go live.
fn finish_add(
    comp: &mut Composition,
    mut s: Signals,
    ids: crate::IdGen,
    id: crate::Id,
    body: &J,
    src: Option<looper::Source>,
) -> Result<J, ApiError> {
    lfo_keys(&mut s, id, body)?;
    seq_keys(&mut s, id, body)?;
    track_keys(&mut s, id, body)?;
    let press = looper_keys(&mut s, id, body, src)?;
    if let Some(name) = text(body, "name")? {
        s.rename(id, name).map_err(|e| bad(format!("name '{name}': {e}")))?;
    }
    if let Some(NodeKind::Expr { formula }) = s.node(id).map(|n| &n.kind) {
        s.check_formula(id, formula).map_err(bad)?;
    }
    let name = s.name_of(id).unwrap_or_default().to_owned();
    comp.signals = s;
    comp.ids = ids;
    if let Some(ev) = press {
        crate::trigger::fire(ev);
    }
    Ok(json!({ "name": name }))
}

/// The looper `source` of `body`, resolved (signal names, parameter
/// addresses).
fn looper_source(comp: &mut Composition, sel: &Selection, body: &J) -> Result<Option<looper::Source>, ApiError> {
    let Some(src) = text(body, "source")? else {
        return Ok(None);
    };
    if norm(src) == "input" {
        return Ok(Some(looper::Source::Input));
    }
    if src.starts_with('/') {
        let id = control::with_range(comp, sel, src, |p| (p.id, false))
            .ok_or_else(|| missing(format!("no range parameter at '{src}'")))?;
        return Ok(Some(looper::Source::Param {
            id,
            label: src.to_owned(),
        }));
    }
    Ok(Some(looper::Source::Signal(find(&comp.signals, src)?)))
}

/// The looper keys of `body` onto node `id` (refused on other kinds); the
/// event to fire for `press`, if any.
fn looper_keys(
    s: &mut Signals,
    id: crate::Id,
    body: &J,
    src: Option<looper::Source>,
) -> Result<Option<crate::Id>, ApiError> {
    const KEYS: [&str; 5] = ["source", "bars", "quantise", "input", "press"];
    if !KEYS.iter().any(|k| body.get(*k).is_some()) {
        return Ok(None);
    }
    let Some(l) = s.looper_mut(id) else {
        return Err(bad(format!("{} are only for looper signals", KEYS.join(", "))));
    };
    if let Some(src) = src {
        if src == looper::Source::Signal(id) {
            return Err(bad("a looper can't record itself"));
        }
        l.source = src;
    }
    if let Some(n) = num(body, "bars")? {
        l.bars = n.round().clamp(0.0, f64::from(looper::MAX_BARS)) as u32;
    }
    if let Some(q) = text(body, "quantise")? {
        l.quantise = by_name(&Quantise::ALL, "quantise", q)?;
    }
    if let Some(v) = num(body, "input")? {
        l.input.set(v);
    }
    match text(body, "press")? {
        None => Ok(None),
        Some(a) if norm(a) == "clear" => {
            l.clear();
            Ok(None)
        }
        Some(a) => {
            let a = by_name(&looper::Action::ALL, "press", a).map_err(|(c, m)| (c, format!("{m} (or clear)")))?;
            Ok(l.events().iter().find(|(x, _)| *x == a).map(|(_, e)| e.id))
        }
    }
}

fn set(comp: &mut Composition, sel: &Selection, body: &J) -> Result<J, ApiError> {
    let id = find(&comp.signals, need(body, "name")?)?;
    let src = looper_source(comp, sel, body)?;
    let mut s = comp.signals.clone();
    if let Some(v) = num(body, "value")?
        && !s.set_value(id, v)
    {
        return Err(bad("'value' is only for value signals"));
    }
    if let Some(f) = text(body, "formula")? {
        let Some(NodeKind::Expr { formula }) = s.node_mut(id).map(|n| &mut n.kind) else {
            return Err(bad("'formula' is only for formula signals"));
        };
        *formula = f.to_owned();
        s.check_formula(id, f).map_err(bad)?;
    }
    lfo_keys(&mut s, id, body)?;
    seq_keys(&mut s, id, body)?;
    track_keys(&mut s, id, body)?;
    let press = looper_keys(&mut s, id, body, src)?;
    if let Some(name) = text(body, "rename")? {
        s.rename(id, name).map_err(|e| bad(format!("name '{name}': {e}")))?;
    }
    if let Some(ev) = press {
        crate::trigger::fire(ev);
    }
    let name = s.name_of(id).unwrap_or_default().to_owned();
    if body.get("restart").and_then(J::as_bool) == Some(true)
        && let Some(NodeKind::Lfo(l)) = s.node(id).map(|n| &n.kind)
    {
        // Fired like the parameter (a press, not an edit).
        crate::trigger::fire(l.restart.id);
    }
    if let Some(NodeKind::Sequencer(q)) = s.node(id).map(|n| &n.kind) {
        for (key, ev) in [("restart", &q.restart), ("next", &q.next), ("prev", &q.prev)] {
            if body.get(key).and_then(J::as_bool) == Some(true) {
                crate::trigger::fire(ev.id);
            }
        }
    }
    comp.signals = s;
    Ok(json!({ "name": name }))
}

/// `name` in `all` (case, spaces and `_` ignored).
fn by_name<T: Copy>(all: &[(T, &str)], key: &str, name: &str) -> Result<T, ApiError> {
    all.iter()
        .find(|(_, n)| norm(n) == norm(name))
        .map(|(t, _)| *t)
        .ok_or_else(|| {
            let names: Vec<String> = all.iter().map(|(_, n)| n.to_lowercase()).collect();
            bad(format!("unknown {key} '{name}' ({})", names.join(", ")))
        })
}

/// The LFO keys of `body` onto node `id` (refused on other kinds).
fn lfo_keys(s: &mut Signals, id: crate::Id, body: &J) -> Result<(), ApiError> {
    const KEYS: [&str; 8] = ["wave", "unit", "mode", "length", "phase", "width", "restart", "record"];
    // Sequencers have a length and a restart of their own.
    let is_seq = matches!(s.node(id).map(|n| &n.kind), Some(NodeKind::Sequencer(_)));
    let ours = |k: &&&str| !(is_seq && matches!(**k, "length" | "restart"));
    if !KEYS.iter().filter(ours).any(|k| body.get(*k).is_some()) {
        return Ok(());
    }
    let record = match body.get("record") {
        None => None,
        Some(J::Null) => Some(None),
        Some(J::String(n)) if n.is_empty() => Some(None),
        Some(J::String(n)) => Some(Some(find(s, n)?)),
        Some(_) => return Err(bad("'record' must be a signal name")),
    };
    let Some(NodeKind::Lfo(l)) = s.node_mut(id).map(|n| &mut n.kind) else {
        return Err(bad(format!("{} are only for lfo signals", KEYS.join(", "))));
    };
    if let Some(w) = text(body, "wave")? {
        l.wave = by_name(&Wave::ALL, "wave", w)?;
    }
    if let Some(u) = text(body, "unit")? {
        l.unit = by_name(&Unit::ALL, "unit", u)?;
    }
    if let Some(m) = text(body, "mode")? {
        l.mode = by_name(&LoopMode::ALL, "mode", m)?;
    }
    for (key, p) in [
        ("length", &mut l.length),
        ("phase", &mut l.phase),
        ("width", &mut l.width),
    ] {
        if let Some(v) = num(body, key)? {
            p.set(v);
        }
    }
    match record {
        Some(Some(src)) => l.record(src),
        Some(None) => l.rec = None,
        None => {}
    }
    Ok(())
}

/// The sequencer keys of `body` onto node `id` (refused on other kinds).
fn seq_keys(s: &mut Signals, id: crate::Id, body: &J) -> Result<(), ApiError> {
    const KEYS: [&str; 8] = [
        "advance",
        "direction",
        "steps",
        "position",
        "skip",
        "next",
        "prev",
        "length",
    ];
    // `length` and `restart` are LFO keys too.
    let is_seq = matches!(s.node(id).map(|n| &n.kind), Some(NodeKind::Sequencer(_)));
    if !KEYS[..7].iter().any(|k| body.get(*k).is_some()) && !(is_seq && body.get("length").is_some()) {
        return Ok(());
    }
    let Some(q) = s.sequencer_mut(id) else {
        return Err(bad(format!("{} are only for sequencer signals", KEYS[..7].join(", "))));
    };
    if let Some(a) = text(body, "advance")? {
        q.advance = by_name(&Advance::ALL, "advance", a)?;
    }
    if let Some(d) = text(body, "direction")? {
        q.direction = by_name(&Direction::ALL, "direction", d)?;
    }
    if let Some(n) = num(body, "steps")? {
        q.set_steps(n.round().clamp(1.0, 64.0) as u32);
    }
    for (key, p) in [("length", &mut q.length), ("position", &mut q.position)] {
        if let Some(v) = num(body, key)? {
            p.set(v);
        }
    }
    match body.get("skip") {
        None | Some(J::Null) => {}
        Some(J::Array(a)) => {
            let mut steps = Vec::new();
            for v in a {
                match v.as_u64() {
                    Some(k) if k >= 1 && k as usize <= q.len() => steps.push(k as usize - 1),
                    _ => return Err(bad(format!("'skip' takes step numbers 1..{}", q.len()))),
                }
            }
            for i in 0..q.len() {
                q.set_skip(i, steps.contains(&i));
            }
        }
        Some(_) => return Err(bad("'skip' must be a list of step numbers")),
    }
    Ok(())
}

/// The track keys of `body` onto track `id` (refused on nodes).
fn track_keys(s: &mut Signals, id: crate::Id, body: &J) -> Result<(), ApiError> {
    const KEYS: [&str; 5] = ["kind", "glide", "count", "gate", "values"];
    if !KEYS.iter().any(|k| body.get(*k).is_some()) {
        return Ok(());
    }
    let steps = s
        .track(id)
        .and_then(|(q, _)| match &s.node(q)?.kind {
            NodeKind::Sequencer(q) => Some(q.steps),
            _ => None,
        })
        .ok_or_else(|| bad(format!("{} are only for sequencer tracks", KEYS.join(", "))))?;
    let t = s.track_mut(id).ok_or_else(|| bad("no such track"))?;
    if let Some(k) = text(body, "kind")? {
        t.set_kind(by_name(&TrackKind::ALL, "kind", k)?, steps);
    }
    if let Some(g) = text(body, "glide")? {
        t.glide = by_name(&Curve::ALL, "glide", g)?;
    }
    if let Some(n) = num(body, "count")? {
        t.count = n.round().clamp(2.0, f64::from(super::seq::MAX_COUNT)) as u32;
        t.set_kind(t.kind, steps);
    }
    if let Some(g) = num(body, "gate")? {
        t.gate = g.clamp(0.0, 1.0);
    }
    match body.get("values") {
        None | Some(J::Null) => {}
        Some(J::Array(a)) => {
            if a.len() > steps as usize {
                return Err(bad(format!("'values' has {} steps, the sequencer {steps}", a.len())));
            }
            for (i, v) in a.iter().enumerate() {
                match (t.kind, v) {
                    (TrackKind::Colour, J::String(c)) => {
                        t.set_colour(i, crate::effects::parse_color(c));
                    }
                    (TrackKind::Colour, _) => return Err(bad("colour 'values' are texts like \"#ff8800\"")),
                    (_, v) => {
                        let x = v
                            .as_f64()
                            .or_else(|| v.as_bool().map(|b| f64::from(u8::from(b))))
                            .ok_or_else(|| bad("'values' must be numbers"))?;
                        t.set(i, x);
                    }
                }
            }
        }
        Some(_) => return Err(bad("'values' must be a list")),
    }
    Ok(())
}

/// What a parameter's inputs look like over the API.
fn inputs_json(s: &Signals, inp: Option<&ParamInputs>) -> J {
    let Some(inp) = inp else { return json!([]) };
    J::Array(
        inp.bindings
            .iter()
            .map(|b| {
                json!({
                    "signal": s.name_of(b.signal).unwrap_or("(deleted)"),
                    "enabled": b.enabled,
                    "transform": serde_json::to_value(&b.transform).unwrap_or_default(),
                    "combine": inp.combine.name(),
                })
            })
            .collect(),
    )
}

/// What a colour parameter's inputs look like over the API.
fn color_inputs_json(s: &Signals, inp: Option<&super::inputs::ColorInputs>) -> J {
    let Some(inp) = inp else { return json!([]) };
    J::Array(
        inp.bindings
            .iter()
            .map(|b| {
                json!({
                    "signal": s.name_of(b.signal).unwrap_or("(deleted)"),
                    "enabled": b.enabled,
                })
            })
            .collect(),
    )
}

fn combine_by_name(name: &str) -> Result<Combine, ApiError> {
    Combine::ALL
        .iter()
        .find(|(_, n)| norm(n) == norm(name))
        .map(|(c, _)| *c)
        .ok_or_else(|| {
            bad(format!(
                "unknown combine '{name}' (Last Changed, Add, Multiply, Max, Min)"
            ))
        })
}

fn bind(comp: &mut Composition, sel: &Selection, body: &J) -> Result<J, ApiError> {
    let address = need(body, "address")?;
    let signal = find(&comp.signals, need(body, "signal")?)?;
    let combine = text(body, "combine")?.map(combine_by_name).transpose()?;
    let transform = match body.get("transform") {
        None | Some(J::Null) => None,
        Some(t) => {
            let t: Transform = serde_json::from_value(t.clone()).map_err(|e| bad(format!("'transform': {e}")))?;
            if let Some(f) = &t.formula {
                Transform::check_formula(f).map_err(bad)?;
            }
            Some(t)
        }
    };
    let signals = comp.signals.clone();
    if let Some(r) = control::with_color(comp, sel, address, |p| {
        if signals.track(signal).is_none_or(|(_, t)| t.kind != TrackKind::Colour) {
            return (None, false);
        }
        p.inputs.get_or_insert_with(Default::default).bind(signal);
        (Some(color_inputs_json(&signals, p.inputs.as_deref())), true)
    }) {
        return r
            .map(|inputs| json!({ "inputs": inputs }))
            .ok_or_else(|| bad("a colour parameter follows colour tracks only"));
    }
    if control::with_range(comp, sel, address, |_| ((), false)).is_none() {
        return link(comp, sel, address, signal, body);
    }
    control::with_range(comp, sel, address, |p| {
        let inp = p.inputs.get_or_insert_with(Default::default);
        inp.bind(signal);
        if let Some(c) = combine {
            inp.combine = c;
        }
        if let Some(t) = transform
            && let Some(b) = inp.bindings.iter_mut().find(|b| b.signal == signal)
        {
            b.transform = t;
        }
        (inputs_json(&signals, p.inputs.as_deref()), true)
    })
    .map(|inputs| json!({ "inputs": inputs }))
    .ok_or_else(|| missing(format!("no range parameter at {address}")))
}

/// Link `signal` to a command / setting address (one that answers a press).
fn link(comp: &mut Composition, sel: &Selection, address: &str, signal: crate::Id, body: &J) -> Result<J, ApiError> {
    use super::links::{self, LinkMode};
    let mode = match text(body, "mode")?.map(norm).as_deref() {
        None | Some("follow") => LinkMode::Follow,
        Some("press") => LinkMode::Press,
        Some(m) => return Err(bad(format!("unknown mode '{m}' (press, follow)"))),
    };
    let mut probe = comp.clone();
    if control::apply(&mut probe, sel, address, &control::Value::Trigger) == control::Outcome::Unknown {
        return Err(missing(format!("no parameter or command at {address}")));
    }
    links::link(&mut comp.signal_links, signal, address, mode);
    let mode = if mode == LinkMode::Press { "press" } else { "follow" };
    Ok(json!({ "link": { "address": address, "mode": mode } }))
}

fn unbind(comp: &mut Composition, sel: &Selection, body: &J) -> Result<J, ApiError> {
    let address = need(body, "address")?;
    let signal = text(body, "signal")?.map(|n| find(&comp.signals, n)).transpose()?;
    if super::links::unlink(&mut comp.signal_links, address, signal) > 0 {
        return Ok(json!({ "unlinked": true }));
    }
    let signals = comp.signals.clone();
    if let Some(inputs) = control::with_color(comp, sel, address, |p| {
        if let Some(inp) = p.inputs.as_mut() {
            inp.unbind(signal);
        }
        if p.inputs.as_ref().is_some_and(|i| i.bindings.is_empty()) {
            p.inputs = None;
        }
        (color_inputs_json(&signals, p.inputs.as_deref()), true)
    }) {
        return Ok(json!({ "inputs": inputs }));
    }
    control::with_range(comp, sel, address, |p| {
        match (signal, p.inputs.as_mut()) {
            (Some(id), Some(inp)) => inp.bindings.retain(|b| b.signal != id),
            (None, Some(inp)) => inp.bindings.clear(),
            (_, None) => {}
        }
        if p.inputs.as_ref().is_some_and(|i| i.bindings.is_empty()) {
            p.inputs = None;
        }
        (inputs_json(&signals, p.inputs.as_deref()), true)
    })
    .map(|inputs| json!({ "inputs": inputs }))
    .ok_or_else(|| missing(format!("no range parameter at {address}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signal::SignalCtx;

    fn ok(c: &mut Composition, path: &str, body: J) -> J {
        edit(c, &Selection::default(), path, &body).unwrap_or_else(|e| panic!("{path} {body}: {e:?}"))
    }

    fn err(c: &mut Composition, path: &str, body: J) -> ApiError {
        edit(c, &Selection::default(), path, &body).unwrap_err()
    }

    #[test]
    fn add_set_rename_remove() {
        let mut c = Composition::new("T", 2, 1);
        assert_eq!(
            ok(&mut c, "add", json!({ "type": "value", "value": 0.3 }))["name"],
            "Value 1"
        );
        assert_eq!(
            ok(
                &mut c,
                "add",
                json!({ "type": "formula", "name": "Double", "formula": "value_1 * 2" })
            )["name"],
            "Double"
        );
        ok(
            &mut c,
            "set",
            json!({ "name": "value 1", "value": 0.4, "rename": "Fader" }),
        );
        c.signals.step(&SignalCtx::default());
        let v = view(&c.signals);
        assert_eq!(v[0]["name"], "Fader");
        assert_eq!(v[0]["address"], "/composition/signals/fader");
        // The formula still names the old signal: it shows why it's 0.
        assert_eq!(v[1]["out"], 0.0);
        assert!(v[1]["error"].as_str().unwrap().contains("value1"));
        ok(&mut c, "set", json!({ "name": "double", "formula": "fader * 2" }));
        c.signals.step(&SignalCtx::default());
        assert_eq!(view(&c.signals)[1]["out"], 0.8);
        ok(&mut c, "remove", json!({ "name": "Double" }));
        assert_eq!(c.signals.nodes.len(), 1);
    }

    #[test]
    fn loopers() {
        let mut c = Composition::new("T", 1, 1);
        ok(&mut c, "add", json!({ "type": "value" }));
        let r = ok(
            &mut c,
            "add",
            json!({ "type": "looper", "source": "value 1", "bars": 2, "quantise": "beat" }),
        );
        assert_eq!(r["name"], "Looper 1");
        let v = view(&c.signals);
        assert_eq!(v[1]["type"], "looper");
        assert_eq!(v[1]["source"], "Value 1");
        assert_eq!(v[1]["bars"], 2);
        assert_eq!(v[1]["quantise"], "Beat");
        assert_eq!(v[1]["state"], "Stopped");
        // A parameter by address.
        let addr = "/composition/layers/1/master";
        ok(
            &mut c,
            "set",
            json!({ "name": "looper 1", "source": addr, "input": 0.5 }),
        );
        assert_eq!(view(&c.signals)[1]["source"], addr);
        assert_eq!(c.signals.param_sources(), [c.layers[0].master.id]);
        ok(&mut c, "set", json!({ "name": "looper 1", "press": "record" }));
        let l = c.signals.looper_mut(c.signals.id_by_name("looper 1").unwrap()).unwrap();
        l.data = vec![0.5; 8];
        ok(&mut c, "set", json!({ "name": "looper 1", "press": "clear" }));
        assert_eq!(view(&c.signals)[1]["length_beats"], 0.0);
        // Refused: unknown names, other kinds, itself.
        assert_eq!(
            err(&mut c, "set", json!({ "name": "looper 1", "press": "jump" })).0,
            400
        );
        assert_eq!(
            err(&mut c, "set", json!({ "name": "looper 1", "source": "/nothing/here" })).0,
            404
        );
        assert_eq!(
            err(&mut c, "set", json!({ "name": "looper 1", "source": "looper 1" })).0,
            400
        );
        assert_eq!(err(&mut c, "set", json!({ "name": "value 1", "bars": 4 })).0, 400);
    }

    #[test]
    fn refused_requests_change_nothing() {
        let mut c = Composition::new("T", 1, 1);
        ok(&mut c, "add", json!({ "type": "value" }));
        let before = c.clone();
        assert_eq!(err(&mut c, "add", json!({ "type": "noise" })).0, 400);
        assert_eq!(err(&mut c, "add", json!({ "type": "lfo", "wave": "zigzag" })).0, 400);
        assert_eq!(err(&mut c, "add", json!({ "type": "lfo", "record": "ghost" })).0, 404);
        assert_eq!(err(&mut c, "set", json!({ "name": "value 1", "wave": "sine" })).0, 400);
        assert_eq!(err(&mut c, "add", json!({ "type": "value", "name": "value_1" })).0, 400);
        assert_eq!(
            err(&mut c, "add", json!({ "type": "formula", "formula": "nope" })).0,
            400
        );
        assert_eq!(err(&mut c, "set", json!({ "name": "value 1", "formula": "1" })).0, 400);
        assert_eq!(err(&mut c, "set", json!({ "name": "ghost", "value": 1 })).0, 404);
        assert_eq!(err(&mut c, "remove", json!({})).0, 400);
        assert_eq!(err(&mut c, "nope", json!({})).0, 404);
        assert_eq!(c, before);
    }

    #[test]
    fn lfos() {
        let mut c = Composition::new("T", 1, 1);
        ok(&mut c, "add", json!({ "type": "value", "name": "Src", "value": 0.5 }));
        let r = ok(
            &mut c,
            "add",
            json!({ "type": "lfo", "wave": "saw_up", "unit": "Seconds", "mode": "bounce", "length": 2 }),
        );
        assert_eq!(r["name"], "LFO 1");
        let v = &view(&c.signals)[1];
        assert_eq!(v["type"], "lfo");
        assert_eq!(v["wave"], "Saw Up");
        assert_eq!(v["unit"], "Seconds");
        assert_eq!(v["mode"], "Bounce");
        assert_eq!(v["length"], 2.0);
        assert_eq!(v["address"], "/composition/signals/lfo1");
        ok(&mut c, "set", json!({ "name": "lfo 1", "record": "src", "width": 0.2 }));
        let v = &view(&c.signals)[1];
        assert_eq!(v["recording"]["signal"], "Src");
        assert_eq!(v["width"], 0.2);
        ok(&mut c, "set", json!({ "name": "lfo 1", "record": null }));
        assert!(view(&c.signals)[1].get("recording").is_none());
        // Its settings are parameters (OSC, MIDI, cues…).
        let sel = Selection::default();
        assert_eq!(
            control::apply(
                &mut c,
                &sel,
                "/composition/signals/lfo1/length",
                &control::Value::Int(8)
            ),
            control::Outcome::Changed
        );
        assert_eq!(view(&c.signals)[1]["length"], 8.0);
        // Restart over REST and over its address: a press, not an edit (the
        // press queue is shared by tests running at once, so it isn't read).
        let before = crate::history::undo_key(&c);
        ok(&mut c, "set", json!({ "name": "lfo 1", "restart": true }));
        control::apply(
            &mut c,
            &sel,
            "/composition/signals/lfo1/restart",
            &control::Value::Bool(true),
        );
        assert_eq!(crate::history::undo_key(&c), before);
    }

    #[test]
    fn sequencers_and_tracks() {
        let mut c = Composition::new("T", 1, 1);
        let r = ok(
            &mut c,
            "add",
            json!({ "type": "sequencer", "steps": 4, "length": 1, "direction": "ping-pong", "skip": [3] }),
        );
        assert_eq!(r["name"], "Sequencer 1");
        ok(
            &mut c,
            "set",
            json!({ "name": "track 1", "rename": "Level", "values": [0.1, 0.2, 0.3], "glide": "linear" }),
        );
        let r = ok(
            &mut c,
            "add",
            json!({ "type": "track", "sequencer": "sequencer 1", "kind": "colour", "name": "Tint",
                    "values": ["#ff0000", "#00ff00"] }),
        );
        assert_eq!(r["name"], "Tint");
        ok(
            &mut c,
            "add",
            json!({ "type": "track", "sequencer": "sequencer 1", "kind": "index", "count": 3, "values": [2, 5] }),
        );
        c.signals.step(&SignalCtx {
            beats: 1.0,
            ..Default::default()
        });
        let v = &view(&c.signals)[0];
        assert_eq!(v["type"], "sequencer");
        assert_eq!(v["direction"], "Ping-Pong");
        assert_eq!(v["steps"], 4);
        assert_eq!(v["skip"], json!([3]));
        assert_eq!(v["step"], 2);
        let tracks = v["tracks"].as_array().unwrap();
        assert_eq!(tracks[0]["name"], "Level");
        assert_eq!(tracks[0]["values"], json!([0.1, 0.2, 0.3, 0.0]));
        assert_eq!(tracks[0]["glide"], "Linear");
        assert_eq!(tracks[1]["values"][1], "#00ff00ff");
        assert_eq!(tracks[1]["colour"], "#00ff00ff");
        assert_eq!(tracks[2]["count"], 3);
        assert_eq!(tracks[2]["values"], json!([2.0, 2.0, 0.0, 0.0]));
        // A colour track binds to a colour parameter, a number track doesn't.
        let mut col = crate::param::ColorParam::new(c.ids.alloc(), "#000");
        col.view = None;
        c.dashboard.insert("Tint".into(), crate::param::Param::Color(col));
        let r = ok(
            &mut c,
            "bind",
            json!({ "address": "/composition/dashboard/tint", "signal": "tint" }),
        );
        assert_eq!(r["inputs"][0]["signal"], "Tint");
        assert_eq!(
            err(
                &mut c,
                "bind",
                json!({ "address": "/composition/dashboard/tint", "signal": "level" })
            )
            .0,
            400
        );
        let r = ok(&mut c, "unbind", json!({ "address": "/composition/dashboard/tint" }));
        assert_eq!(r["inputs"], json!([]));
        // Tracks bind to range params like any signal.
        ok(
            &mut c,
            "bind",
            json!({ "address": "/composition/master", "signal": "level" }),
        );
        // Refused requests change nothing.
        let before = c.clone();
        assert_eq!(
            err(&mut c, "set", json!({ "name": "level", "advance": "beats" })).0,
            400
        );
        assert_eq!(
            err(&mut c, "set", json!({ "name": "sequencer 1", "kind": "bool" })).0,
            400
        );
        assert_eq!(err(&mut c, "set", json!({ "name": "sequencer 1", "skip": [9] })).0, 400);
        assert_eq!(
            err(&mut c, "set", json!({ "name": "sequencer 1", "wave": "sine" })).0,
            400
        );
        assert_eq!(
            err(&mut c, "set", json!({ "name": "level", "values": [1, 2, 3, 4, 5] })).0,
            400
        );
        assert_eq!(err(&mut c, "set", json!({ "name": "tint", "values": [1] })).0, 400);
        assert_eq!(
            err(&mut c, "add", json!({ "type": "track", "sequencer": "level" })).0,
            400
        );
        assert_eq!(
            err(&mut c, "add", json!({ "type": "track", "sequencer": "ghost" })).0,
            404
        );
        assert_eq!(c, before);
        // Presses aren't edits; a track can be removed by name.
        let key = crate::history::undo_key(&c);
        ok(
            &mut c,
            "set",
            json!({ "name": "sequencer 1", "next": true, "restart": true }),
        );
        assert_eq!(crate::history::undo_key(&c), key);
        ok(&mut c, "remove", json!({ "name": "tint" }));
        assert_eq!(view(&c.signals)[0]["tracks"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn bind_links_commands_and_settings() {
        let mut c = Composition::new("T", 2, 1);
        c.add_bin("Bin 1");
        ok(&mut c, "add", json!({ "type": "value", "name": "Gate" }));
        let r = ok(
            &mut c,
            "bind",
            json!({ "address": "/composition/bins/1/connectnextclip", "signal": "gate", "mode": "press" }),
        );
        assert_eq!(r["link"]["mode"], "press");
        ok(
            &mut c,
            "bind",
            json!({ "address": "/composition/bins/1/autoeject", "signal": "gate" }),
        );
        assert_eq!(c.signal_links.len(), 2);
        assert_eq!(c.signal_links[1].mode, super::super::links::LinkMode::Follow);
        let e = edit(
            &mut c,
            &Selection::default(),
            "bind",
            &json!({ "address": "/composition/nothing/here", "signal": "gate" }),
        );
        assert_eq!(e.unwrap_err().0, 404);
        let e = edit(
            &mut c,
            &Selection::default(),
            "bind",
            &json!({ "address": "/composition/bins/1/next", "signal": "gate", "mode": "hold" }),
        );
        assert_eq!(e.unwrap_err().0, 400);
        let r = ok(&mut c, "unbind", json!({ "address": "/composition/bins/1/autoeject" }));
        assert_eq!(r["unlinked"], true);
        assert_eq!(c.signal_links.len(), 1);
    }

    #[test]
    fn bind_and_unbind_parameters() {
        let mut c = Composition::new("T", 2, 1);
        ok(&mut c, "add", json!({ "type": "value", "name": "A", "value": 0.25 }));
        ok(&mut c, "add", json!({ "type": "value", "name": "B" }));
        let r = ok(
            &mut c,
            "bind",
            json!({ "address": "/composition/layers/2/master", "signal": "a", "combine": "max",
                    "transform": { "invert": true } }),
        );
        assert_eq!(r["inputs"][0]["signal"], "A");
        assert_eq!(r["inputs"][0]["combine"], "Max");
        assert_eq!(r["inputs"][0]["transform"]["invert"], true);
        ok(
            &mut c,
            "bind",
            json!({ "address": "/composition/layers/2/master", "signal": "b" }),
        );
        let inp = c.layers[1].master.inputs.as_ref().unwrap();
        assert_eq!(inp.bindings.len(), 2);
        assert_eq!(inp.combine, Combine::Max);
        // It moves the parameter.
        let f = c.signals.step(&SignalCtx::default());
        c.layers[1].master.set(0.0);
        c.drive(&crate::drive::DriveFrame {
            signals: Some(&f),
            ..Default::default()
        });
        assert_eq!(c.layers[1].master.value, 0.75, "max(own 0, 1 − 0.25, 0)");
        let r = ok(
            &mut c,
            "unbind",
            json!({ "address": "/composition/layers/2/master", "signal": "A" }),
        );
        assert_eq!(r["inputs"].as_array().unwrap().len(), 1);
        ok(&mut c, "unbind", json!({ "address": "/composition/layers/2/master" }));
        assert!(c.layers[1].master.inputs.is_none());
        // Errors.
        assert_eq!(
            err(&mut c, "bind", json!({ "address": "/composition/x", "signal": "a" })).0,
            404
        );
        // A switch isn't a range: it gets a link (the signal turns it on from 0.5).
        assert_eq!(
            ok(
                &mut c,
                "bind",
                json!({ "address": "/composition/layers/1/bypassed", "signal": "a" })
            )["link"]["mode"],
            "follow"
        );
        assert_eq!(
            err(
                &mut c,
                "bind",
                json!({ "address": "/composition/master", "signal": "zz" })
            )
            .0,
            404
        );
        assert_eq!(
            err(
                &mut c,
                "bind",
                json!({ "address": "/composition/master", "signal": "a", "combine": "xor" })
            )
            .0,
            400
        );
        assert_eq!(
            err(
                &mut c,
                "bind",
                json!({ "address": "/composition/master", "signal": "a", "transform": { "formula": "b * 2" } })
            )
            .0,
            400
        );
    }
}

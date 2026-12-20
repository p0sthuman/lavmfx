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
//! | `bind` | `{"address", "signal", "combine"?, "transform"?}` | `{"inputs"}` |
//! | `unbind` | `{"address", "signal"?}` (none = all) | `{"inputs"}` |

use serde_json::{Value as J, json};

use super::inputs::{Combine, ParamInputs, Transform};
use super::lfo::{Lfo, LoopMode, Unit, Wave};
use super::{NodeKind, Signals};
use crate::control::{self, Selection, norm};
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
                                "signal": s.node(r.source).map(|n| n.name.clone()),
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

/// The node called `name`.
fn find(s: &Signals, name: &str) -> Result<crate::Id, ApiError> {
    s.by_name(name)
        .map(|n| n.id)
        .ok_or_else(|| missing(format!("no signal called '{name}'")))
}

/// Run one edit (`path` below `signals/`).
pub fn edit(comp: &mut Composition, sel: &Selection, path: &str, body: &J) -> Result<J, ApiError> {
    match path {
        "add" => add(comp, body),
        "remove" => {
            let id = find(&comp.signals, need(body, "name")?)?;
            comp.signals.remove(id);
            Ok(json!({}))
        }
        "set" => set(comp, body),
        "bind" => bind(comp, sel, body),
        "unbind" => unbind(comp, sel, body),
        _ => Err(missing(format!("unknown signals edit '{path}'"))),
    }
}

fn add(comp: &mut Composition, body: &J) -> Result<J, ApiError> {
    // Work on copies, so a refused request changes nothing (ids included).
    let mut s = comp.signals.clone();
    let mut ids = comp.ids.clone();
    let kind = match need(body, "type")? {
        "value" => NodeKind::value(&mut ids, num(body, "value")?.unwrap_or(0.0)),
        "formula" => NodeKind::Expr {
            formula: text(body, "formula")?.unwrap_or("0").to_owned(),
        },
        "lfo" => NodeKind::Lfo(Box::new(Lfo::new(&mut ids))),
        t => return Err(bad(format!("unknown type '{t}' (value, formula, lfo)"))),
    };
    let id = s.add(&mut ids, kind);
    lfo_keys(&mut s, id, body)?;
    if let Some(name) = text(body, "name")? {
        s.rename(id, name).map_err(|e| bad(format!("name '{name}': {e}")))?;
    }
    if let Some(NodeKind::Expr { formula }) = s.node(id).map(|n| &n.kind) {
        s.check_formula(id, formula).map_err(bad)?;
    }
    let name = s.node(id).map(|n| n.name.clone()).unwrap_or_default();
    comp.signals = s;
    comp.ids = ids;
    Ok(json!({ "name": name }))
}

fn set(comp: &mut Composition, body: &J) -> Result<J, ApiError> {
    let id = find(&comp.signals, need(body, "name")?)?;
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
    if let Some(name) = text(body, "rename")? {
        s.rename(id, name).map_err(|e| bad(format!("name '{name}': {e}")))?;
    }
    let name = s.node(id).map(|n| n.name.clone()).unwrap_or_default();
    if body.get("restart").and_then(J::as_bool) == Some(true)
        && let Some(NodeKind::Lfo(l)) = s.node(id).map(|n| &n.kind)
    {
        // Fired like the parameter (a press, not an edit).
        crate::trigger::fire(l.restart.id);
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
    if !KEYS.iter().any(|k| body.get(*k).is_some()) {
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

/// What a parameter's inputs look like over the API.
fn inputs_json(s: &Signals, inp: Option<&ParamInputs>) -> J {
    let Some(inp) = inp else { return json!([]) };
    J::Array(
        inp.bindings
            .iter()
            .map(|b| {
                json!({
                    "signal": s.node(b.signal).map_or("(deleted)".to_owned(), |n| n.name.clone()),
                    "enabled": b.enabled,
                    "transform": serde_json::to_value(&b.transform).unwrap_or_default(),
                    "combine": inp.combine.name(),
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

fn unbind(comp: &mut Composition, sel: &Selection, body: &J) -> Result<J, ApiError> {
    let address = need(body, "address")?;
    let signal = text(body, "signal")?.map(|n| find(&comp.signals, n)).transpose()?;
    let signals = comp.signals.clone();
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
        assert_eq!(
            err(
                &mut c,
                "bind",
                json!({ "address": "/composition/layers/1/bypassed", "signal": "a" })
            )
            .0,
            404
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

//! REST edits of the signal bus (`/api/v1/lavmfx/signals/…`), used by the
//! MCP server. Signals are named by their name (case, spaces and `_`
//! ignored); parameters by their control address.
//!
//! | Path | Body | Answer |
//! |---|---|---|
//! | `add` | `{"type": "value" \| "formula" \| "lfo", "name"?, "value"?, "min"?, "max"?, "formula"?, LFO keys?}` | `{"name"}` |
//! | `remove` | `{"name"}` | `{}` |
//! | `set` | `{"name", "value"?, "min"?, "max"?, "formula"?, "rename"?, LFO keys?}` | `{"name"}` |
//!
//! A value moves between `min` and `max` (0 and 1 unless set). Parameters
//! read signals as 0..1 of their range; formulas take any number.
//!
//! Math signals: `add {"type": "math", "from", "math"}`: `from` is a
//! signal's name or a number, `math` a list of steps, each working on the
//! result so far: `{"op", "by"?, "on"?}` with `op` add, subtract, multiply,
//! divide, average, highest, lowest, power, invert (1 - x), absolute, wrap
//! (the part after the point), limit (0..1), steps (that many levels), above
//! (1 from `by` on, else 0), smooth (`by` seconds) or fall (up at once, down
//! from 1 to 0 in `by` seconds), and `by` a number or a
//! signal's name. `set` takes the same keys; `math` replaces every step.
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
//! it each time the signal rises through 0.5, `"switch"` turns it on from
//! 0.5 and off below, `"follow"` (default) sends the signal's value when it
//! changes. The answer is then `{"link"}`.
//!
//! Gesture loopers: `add {"type": "looper", looper keys?}`. Looper keys:
//! `source` (`"input"`: its own fader; a signal's name; or a parameter's
//! address, starting with `/`), `bars` (take length, 0 = until the next
//! press), `quantise` (off, beat, bar), `input` (its fader, 0..1),
//! `press` (record, play, once, overdub, replace, stop: like the
//! parameters; clear: throws the take away). To make a parameter play the
//! loop it records, `bind` it to the looper.
//!
//! Control panels: `add {"type": "panel", "cols"?, "rows"?}` makes an empty
//! one, `add {"type": "control", "panel", "kind"?, "name"?, control keys?}`
//! puts a control on it. Kinds: slider, button, toggle, xy pad, colour,
//! multi slider, multi toggle, multi select. Controls are signals (an XY pad gives `<name> x` and
//! `<name> y`, a multi-slider `<name> s1`…, a multi toggle or select
//! `<name> t1`…); `set` and `remove` take the
//! control's name. Control keys: `value` (slider 0..1, toggle on from 0.5),
//! `x`, `y` (pad), `values` (multi-slider, from the first), `colour`
//! (`"#rrggbb"`), `sliders` (how many), `horizontal` (multi-slider), `orientation`
//! (slider: `"auto"` by its shape, `"vertical"`, `"horizontal"`), `snap` (slider: how many positions
//! it snaps to, e.g. one per option of a list it picks from; 0 = smooth), `at` (`[column, row]`, from 0),
//! `toggles` (how many), `labels` (a text per toggle, `""` = its number),
//! `layers` (multi select: toggle n selects layer n and shows whether it's the
//! selected one; `values` then follow the selection), `groups` (the same for
//! the layer groups),
//! `size` (`[columns, rows]`), `expression` (`$VAL` is the hand-set value,
//! other signals by name; `""` removes it). `export {"name"}` answers
//! `{"panel"}`, the panel as a file; `import {"panel"}` adds one.
//!
//! Senders ([`super::send`]) send a signal or a range parameter out:
//! `send {"signal" | "address", "to": "osc" | "midi" | "dmx", sender keys?}`
//! answers `{"sender"}`, its number in the list ([`senders_view`]);
//! `set_sender {"sender", "to"?, sender keys?}` and `unsend {"sender"}` take
//! that number. Sender keys: `enabled`, `range` (`[lo, hi]`: what 0 and 1
//! are sent as; MIDI 0..127, bend 0..16383, DMX 0..255, 16 bit 0..65535, OSC
//! any); OSC: `osc_address`, `host` (`"ip:port"`, `""` = the app's OSC
//! output), `argument` (float, int, true / false, impulse, colour, colour
//! text; the colours need a colour signal); MIDI: `device` (`""` = every output switched on), `message` (cc,
//! note, pitch bend), `channel` (1..16), `number` (0..127); DMX: `protocol`
//! (art-net, sacn), `ip`, `universe`, `channel` (1..512), `fine` (16 bit).

use serde_json::{Value as J, json};

use super::inputs::{Combine, ParamInputs, Transform};
use super::lfo::{Lfo, LoopMode, Unit, Wave};
use super::looper::{self, Looper, Quantise};
use super::math::{self, Operand};
use super::panel::{Body, Cells, Kind, PanelFile};
use super::send::{self, MidiMessage, OscArg, Sender, To};
use super::seq::{Advance, TrackKind};
use super::{NodeKind, Signals};
use crate::chase::Direction;
use crate::control::{self, Selection, norm};
use crate::dmx::{Protocol, UNIVERSE};
use crate::drive::Curve;
use crate::model::Composition;

/// Shown for a signal that isn't there any more.
fn gone() -> String {
    "(deleted)".into()
}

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
    let fft = s.outputs().into_iter().filter(|o| super::fft_track(o.id).is_some());
    J::Array(
        s.nodes
            .iter()
            .map(|n| {
                let mut o = json!({ "name": n.name, "out": n.out });
                match &n.kind {
                    NodeKind::Value { value } => {
                        o["type"] = "value".into();
                        o["value"] = value.value.into();
                        o["min"] = value.min.into();
                        o["max"] = value.max.into();
                        o["address"] = format!("/composition/signals/{}", norm(&n.name)).into();
                    }
                    NodeKind::Expr { formula } => {
                        o["type"] = "formula".into();
                        o["formula"] = formula.clone().into();
                    }
                    NodeKind::Math(m) => {
                        let operand = |v: Operand| match v {
                            Operand::Number(n) => J::from(n),
                            Operand::Signal(id) => s.name_of(id).unwrap_or_else(gone).into(),
                        };
                        o["type"] = "math".into();
                        o["from"] = operand(m.from);
                        let step = |(k, st): (usize, &math::Step)| {
                            let mut j = json!({ "op": st.op.name().to_lowercase(), "on": st.on });
                            if st.op.takes_operand() {
                                j["by"] = operand(st.by);
                            }
                            j["result"] = n.math_results().get(k + 1).copied().into();
                            j
                        };
                        o["math"] = m.steps.iter().enumerate().map(step).collect::<Vec<_>>().into();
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
                    NodeKind::Panel(p) => {
                        o["type"] = "panel".into();
                        if let Some(o) = o.as_object_mut() {
                            o.remove("out"); // only its controls are signals
                        }
                        o["cols"] = p.cols.into();
                        o["rows"] = p.rows.into();
                        o["address"] = format!("/composition/signals/{}", norm(&n.name)).into();
                        o["controls"] = p
                            .controls
                            .iter()
                            .map(|c| control_json(&n.name, c))
                            .collect::<Vec<_>>()
                            .into();
                    }
                    NodeKind::Looper(l) => {
                        o["type"] = "looper".into();
                        o["source"] = match &l.source {
                            looper::Source::Input => "input".into(),
                            looper::Source::Signal(id) => s.name_of(*id).unwrap_or_else(gone).into(),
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
            .chain(fft.map(|o| json!({ "name": o.name, "type": "fft", "out": o.out })))
            .collect(),
    )
}

/// A panel control over the API.
fn control_json(panel: &str, c: &super::panel::Control) -> J {
    let mut j = json!({
        "name": c.name,
        "kind": c.body.kind().name(),
        "at": [c.cells.x, c.cells.y],
        "size": [c.cells.w, c.cells.h],
        "address": format!("/composition/signals/{}/{}", norm(panel), norm(&c.name)),
        "signals": c.signals().enumerate().map(|(k, (_, n))| json!({ "name": n, "out": c.out(k) })).collect::<Vec<_>>(),
    });
    match &c.body {
        Body::Slider {
            value,
            orientation,
            steps,
        } => {
            j["value"] = value.value.into();
            j["orientation"] = orientation.name().into();
            j["snap"] = (*steps).into();
        }
        Body::Toggle { value } => j["value"] = value.value.into(),
        Body::Button { .. } => {}
        Body::Pad { x, y } => {
            j["x"] = x.value.into();
            j["y"] = y.value.into();
        }
        Body::Colour { colour } => j["colour"] = colour.value.clone().into(),
        Body::Multi { sliders, horizontal } => {
            j["values"] = sliders.iter().map(|p| p.value).collect::<Vec<_>>().into();
            j["horizontal"] = (*horizontal).into();
        }
        Body::Toggles {
            toggles,
            layers,
            groups,
            ..
        } => {
            j["values"] = toggles.iter().map(|t| t.value).collect::<Vec<_>>().into();
            j["labels"] = (0..toggles.len()).map(|k| c.label(k)).collect::<Vec<_>>().into();
            j["layers"] = (*layers).into();
            j["groups"] = (*groups).into();
        }
    }
    if let Some(f) = &c.formula {
        j["expression"] = f.clone().into();
    }
    if let Some(e) = c.error() {
        j["error"] = e.into();
    }
    j
}

/// The signal (node, sequencer track or panel control) called `name`.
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
            if super::fft_track(id).is_some() {
                return Err(bad("the FFT tracks are always there"));
            }
            comp.signals.remove(id);
            Ok(json!({}))
        }
        "set" => set(comp, sel, body),
        "bind" => bind(comp, sel, body),
        "export" => {
            let id = find(&comp.signals, need(body, "name")?)?;
            let f = comp
                .signals
                .export_panel(id)
                .ok_or_else(|| bad("only control panels are exported"))?;
            Ok(json!({ "panel": f }))
        }
        "import" => {
            let f = body.get("panel").ok_or_else(|| bad("'panel' is needed"))?;
            let f = PanelFile::parse(&f.to_string()).map_err(bad)?;
            let id = comp.signals.import_panel(&mut comp.ids, f);
            Ok(json!({ "name": comp.signals.name_of(id) }))
        }
        "unbind" => unbind(comp, sel, body),
        "send" => {
            let from = match (text(body, "signal")?, text(body, "address")?) {
                (Some(n), None) => {
                    let id = find(&comp.signals, n)?;
                    if comp.signals.output(id).is_none() {
                        return Err(bad(format!("'{n}' gives no signal by itself: name one of its parts")));
                    }
                    send::From::Signal { id }
                }
                (None, Some(a)) => {
                    let id = control::with_range(comp, sel, a, |p| (p.id, false))
                        .ok_or_else(|| missing(format!("no range parameter at '{a}'")))?;
                    send::From::Param { id, label: a.into() }
                }
                _ => return Err(bad("give 'signal' or 'address' (a range parameter)")),
            };
            let kind = need(body, "to")?;
            let mut s = Sender::new(0, from, new_to(kind)?);
            sender_keys(&mut s, body)?;
            s.id = comp.ids.alloc();
            comp.senders.push(s);
            Ok(json!({ "sender": comp.senders.len() }))
        }
        "set_sender" => {
            let i = sender_index(comp, body)?;
            let mut s = comp.senders[i].clone();
            if let Some(kind) = text(body, "to")? {
                let to = new_to(kind)?;
                if to.name() != s.to.name() {
                    s.set_to(to);
                }
            }
            sender_keys(&mut s, body)?;
            comp.senders[i] = s;
            Ok(json!({ "sender": i + 1 }))
        }
        "unsend" => {
            let i = sender_index(comp, body)?;
            comp.senders.remove(i);
            Ok(json!({}))
        }
        _ => Err(missing(format!("unknown signals edit '{path}'"))),
    }
}

fn add(comp: &mut Composition, sel: &Selection, body: &J) -> Result<J, ApiError> {
    let src = looper_source(comp, sel, body)?;
    // Work on copies, so a refused request changes nothing (ids included).
    let mut s = comp.signals.clone();
    let mut ids = comp.ids.clone();
    let kind = match need(body, "type")? {
        "value" => NodeKind::value(&mut ids, 0.0),
        "formula" => NodeKind::Expr {
            formula: text(body, "formula")?.unwrap_or("0").to_owned(),
        },
        "math" => NodeKind::Math(Box::default()),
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
        "panel" => NodeKind::Panel(Box::default()),
        "control" => {
            let p = find(&s, need(body, "panel")?)?;
            if s.panel(p).is_none() {
                return Err(bad("'panel' must name a control panel"));
            }
            let kind = match text(body, "kind")? {
                Some(k) => by_name(&Kind::ALL, "kind", k)?,
                None => Kind::Slider,
            };
            let id = s
                .add_control(&mut ids, p, kind)
                .ok_or_else(|| bad("no room left on the panel"))?;
            return finish_add(comp, s, ids, id, body, src);
        }
        t => {
            return Err(bad(format!(
                "unknown type '{t}' (value, math, formula, lfo, sequencer, track, looper, panel, control)"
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
    value_keys(&mut s, id, body)?;
    math_keys(&mut s, id, body)?;
    lfo_keys(&mut s, id, body)?;
    seq_keys(&mut s, id, body)?;
    track_keys(&mut s, id, body)?;
    let mut ids = ids;
    panel_keys(&mut s, &mut ids, id, body)?;
    let press = looper_keys(&mut s, id, body, src)?;
    if let Some(name) = text(body, "name")? {
        s.rename(id, name).map_err(|e| bad(format!("name '{name}': {e}")))?;
    }
    if let Some(NodeKind::Expr { formula }) = s.node(id).map(|n| &n.kind) {
        s.check_formula(id, formula).map_err(bad)?;
    }
    let name = s.name_of(id).unwrap_or_default();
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
    if super::fft_track(id).is_some() {
        return Err(bad("the FFT tracks have no settings here (External FFT panel)"));
    }
    let src = looper_source(comp, sel, body)?;
    let mut s = comp.signals.clone();
    let mut ids = comp.ids.clone();
    if s.control(id).is_some() && body.get("kind").is_some() {
        return Err(bad("a control keeps its kind; remove it and add another"));
    }
    value_keys(&mut s, id, body)?;
    math_keys(&mut s, id, body)?;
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
    panel_keys(&mut s, &mut ids, id, body)?;
    let press = looper_keys(&mut s, id, body, src)?;
    if let Some(name) = text(body, "rename")? {
        s.rename(id, name).map_err(|e| bad(format!("name '{name}': {e}")))?;
    }
    if let Some(ev) = press {
        crate::trigger::fire(ev);
    }
    let name = s.name_of(id).unwrap_or_default();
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
    comp.ids = ids;
    Ok(json!({ "name": name }))
}

/// `min`, `max` and `value` of `body` onto value node `id` (refused on other
/// kinds; a panel control's `value` is [`panel_keys`]' business).
fn value_keys(s: &mut Signals, id: crate::Id, body: &J) -> Result<(), ApiError> {
    let (min, max) = (num(body, "min")?, num(body, "max")?);
    let v = num(body, "value").ok().flatten().filter(|_| s.control(id).is_none());
    let Some(NodeKind::Value { value }) = s.node_mut(id).map(|n| &mut n.kind) else {
        return if min.is_some() || max.is_some() || v.is_some() {
            Err(bad("'value', 'min' and 'max' are only for value signals"))
        } else {
            Ok(())
        };
    };
    if body.get("value").is_some_and(|v| !v.is_null()) && v.is_none() {
        return Err(bad("'value' must be a number"));
    }
    if (min.is_some() || max.is_some()) && !value.set_limits(min.unwrap_or(value.min), max.unwrap_or(value.max)) {
        return Err(bad("'min' must be below 'max'"));
    }
    if let Some(v) = v {
        value.set(v);
    }
    Ok(())
}

/// The math keys of `body` onto node `id` (refused on other kinds).
fn math_keys(s: &mut Signals, id: crate::Id, body: &J) -> Result<(), ApiError> {
    let (from, steps) = (body.get("from"), body.get("math"));
    if from.is_none() && steps.is_none() {
        return Ok(());
    }
    let Some(NodeKind::Math(m)) = s.node(id).map(|n| &n.kind) else {
        return Err(bad("from, math are only for math signals"));
    };
    let mut m = m.clone();
    let operand = |v: &J| match v {
        J::String(name) => find(s, name).map(Operand::Signal),
        v => v
            .as_f64()
            .filter(|n| n.is_finite())
            .map(Operand::Number)
            .ok_or_else(|| bad("'from' and 'by' must be a number or a signal's name")),
    };
    if let Some(v) = from {
        m.from = operand(v)?;
    }
    if let Some(v) = steps {
        let list = v.as_array().ok_or_else(|| bad("'math' must be a list of steps"))?;
        if list.len() > math::MAX_STEPS {
            return Err(bad(format!("at most {} steps", math::MAX_STEPS)));
        }
        m.steps.clear();
        for v in list {
            let mut st = math::Step::new(by_name(&math::Op::ALL, "op", need(v, "op")?)?);
            if let Some(by) = v.get("by") {
                st.by = operand(by)?;
            }
            st.on = v.get("on").and_then(J::as_bool).unwrap_or(true);
            m.steps.push(st);
        }
    }
    s.check_math(id, &m).map_err(bad)?;
    if let Some(n) = s.node_mut(id) {
        n.kind = NodeKind::Math(m);
    }
    Ok(())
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

/// A `[a, b]` pair of whole numbers.
fn pair(body: &J, key: &str) -> Result<Option<(u32, u32)>, ApiError> {
    match body.get(key) {
        None | Some(J::Null) => Ok(None),
        Some(v) => {
            let n = |i: usize| v.get(i).and_then(J::as_u64).and_then(|n| u32::try_from(n).ok());
            match (v.as_array().map(Vec::len), n(0), n(1)) {
                (Some(2), Some(a), Some(b)) => Ok(Some((a, b))),
                _ => Err(bad(format!("'{key}' must be two whole numbers"))),
            }
        }
    }
}

/// The panel (`cols`, `rows`) or control keys of `body` onto `id`.
fn panel_keys(s: &mut Signals, ids: &mut crate::IdGen, id: crate::Id, body: &J) -> Result<(), ApiError> {
    if body.get("cols").is_some() || body.get("rows").is_some() {
        let (cols, rows) = (num(body, "cols")?, num(body, "rows")?);
        let p = s
            .panel_mut(id)
            .ok_or_else(|| bad("cols, rows are only for control panels"))?;
        let n = |v: Option<f64>, old: u32| v.map_or(old, |v| v.round().clamp(1.0, 32.0) as u32);
        p.set_grid(n(cols, p.cols), n(rows, p.rows));
    }
    const KEYS: [&str; 14] = [
        "x",
        "y",
        "colour",
        "sliders",
        "toggles",
        "labels",
        "layers",
        "groups",
        "horizontal",
        "orientation",
        "snap",
        "at",
        "size",
        "expression",
    ];
    let Some((panel, cid)) = s.control(id).map(|(p, c)| (p, c.id)) else {
        return if KEYS.iter().any(|k| body.get(*k).is_some()) {
            Err(bad(format!("{} are only for panel controls", KEYS.join(", "))))
        } else {
            Ok(())
        };
    };
    for (key, what) in [
        ("sliders", "multi-sliders"),
        ("toggles", "multi toggles and multi selects"),
    ] {
        let Some(n) = num(body, key)? else { continue };
        let fits = match s.control(cid).map(|(_, c)| &c.body) {
            Some(Body::Multi { .. }) => key == "sliders",
            Some(Body::Toggles { .. }) => key == "toggles",
            _ => false,
        };
        if !fits {
            return Err(bad(format!("'{key}' is only for {what}")));
        }
        if !(2.0..=32.0).contains(&n) {
            return Err(bad(format!("'{key}' must be 2..32")));
        }
        s.set_control_count(ids, cid, n.round() as u32)
            .map_err(|e| bad(format!("{key}: {e}")))?;
    }
    let (at, size) = (pair(body, "at")?, pair(body, "size")?);
    if let Some(p) = s.panel_mut(panel).filter(|_| at.is_some() || size.is_some())
        && let Some(old) = p.control(cid).map(|c| c.cells)
    {
        let (x, y) = at.unwrap_or((old.x, old.y));
        let (w, h) = size.unwrap_or((old.w, old.h));
        if !p.place(cid, Cells { x, y, w, h }) {
            return Err(bad("the control doesn't fit there (another one, or the panel's edge)"));
        }
    }
    if let Some(f) = text(body, "expression")? {
        if !f.trim().is_empty() {
            s.check_control_formula(cid, f).map_err(bad)?;
        }
        if let Some(c) = s.control_mut(cid) {
            c.formula = Some(f.to_owned()).filter(|f| !f.trim().is_empty());
        }
    }
    let Some(c) = s.control_mut(cid) else { return Ok(()) };
    let wrong = |key: &str| Err(bad(format!("this control has no '{key}'")));
    if let Some(v) = body.get("value").filter(|v| !v.is_null()) {
        let v = v
            .as_f64()
            .or_else(|| v.as_bool().map(|b| f64::from(u8::from(b))))
            .ok_or_else(|| bad("'value' must be a number"))?;
        match &mut c.body {
            Body::Slider { value, .. } => value.set(v),
            Body::Toggle { value } => value.value = v >= 0.5,
            _ => return wrong("value"),
        }
    }
    for key in ["x", "y"] {
        if let Some(v) = num(body, key)? {
            match &mut c.body {
                Body::Pad { x, y } => if key == "x" { x } else { y }.set(v),
                _ => return wrong(key),
            }
        }
    }
    if let Some(v) = text(body, "colour")? {
        match &mut c.body {
            Body::Colour { colour } => colour.value = crate::effects::format_color(hex_colour(v)?),
            _ => return wrong("colour"),
        }
    }
    if let Some(v) = body.get("horizontal").filter(|v| !v.is_null()) {
        let Body::Multi { horizontal, .. } = &mut c.body else {
            return wrong("horizontal");
        };
        *horizontal = v.as_bool().ok_or_else(|| bad("'horizontal' must be true or false"))?;
    }
    if let Some(v) = text(body, "orientation")? {
        let Body::Slider { orientation, .. } = &mut c.body else {
            return wrong("orientation");
        };
        *orientation = super::panel::Orientation::from_name(v)
            .ok_or_else(|| bad("'orientation' must be \"auto\", \"vertical\" or \"horizontal\""))?;
    }
    if let Some(v) = num(body, "snap")? {
        let Body::Slider { steps, value, .. } = &mut c.body else {
            return wrong("snap");
        };
        *steps = if v < 2.0 {
            0
        } else {
            (v.round() as u32).min(super::panel::MAX_STEPS)
        };
        value.set(super::panel::snap(value.value, *steps));
    }
    if let Some(v) = body.get("layers").filter(|v| !v.is_null()) {
        if c.body.kind() != Kind::Select {
            return wrong("layers");
        }
        let on = v.as_bool().ok_or_else(|| bad("'layers' must be true or false"))?;
        if on != c.is_layers() {
            c.set_layers(on);
        }
    }
    if let Some(v) = body.get("groups").filter(|v| !v.is_null()) {
        if c.body.kind() != Kind::Select {
            return wrong("groups");
        }
        let on = v.as_bool().ok_or_else(|| bad("'groups' must be true or false"))?;
        if on != c.is_groups() {
            c.set_groups(on);
        }
    }
    if let Some(v) = body.get("labels").filter(|v| !v.is_null()) {
        let Body::Toggles { toggles, .. } = &c.body else {
            return wrong("labels");
        };
        let n = toggles.len();
        let v = v.as_array().ok_or_else(|| bad("'labels' must be a list"))?;
        if v.len() > n {
            return Err(bad(format!("'labels' has {} texts for {n} toggles", v.len())));
        }
        for (k, v) in v.iter().enumerate() {
            c.set_label(k, v.as_str().ok_or_else(|| bad("'labels' must be texts"))?);
        }
    }
    if let Some(v) = body.get("values").filter(|v| !v.is_null()) {
        let v = v.as_array().ok_or_else(|| bad("'values' must be a list"))?;
        let what = match &c.body {
            Body::Multi { .. } => "sliders",
            Body::Toggles { .. } => "toggles",
            _ => return wrong("values"),
        };
        if v.len() > c.body.parts() {
            return Err(bad(format!(
                "'values' has {} values for {} {what}",
                v.len(),
                c.body.parts()
            )));
        }
        for (k, v) in v.iter().enumerate() {
            let on = v.as_bool();
            let v = v
                .as_f64()
                .or(on.map(|b| f64::from(u8::from(b))))
                .ok_or_else(|| bad("'values' must be numbers (toggles: true or false)"))?;
            match &mut c.body {
                Body::Multi { sliders, .. } => sliders[k].set(v),
                _ => c.put(k, v >= 0.5),
            }
        }
    }
    Ok(())
}

/// The track keys of `body` onto track `id` (refused on nodes; `kind` and
/// `values` are control keys too).
fn track_keys(s: &mut Signals, id: crate::Id, body: &J) -> Result<(), ApiError> {
    const KEYS: [&str; 5] = ["kind", "glide", "count", "gate", "values"];
    if s.control(id).is_some() {
        return match ["glide", "count", "gate"].iter().find(|k| body.get(**k).is_some()) {
            Some(k) => Err(bad(format!("'{k}' is only for sequencer tracks"))),
            None => Ok(()),
        };
    }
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
                        t.set_colour(i, hex_colour(c)?);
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

/// A colour from the caller.
fn hex_colour(s: &str) -> Result<[f32; 4], ApiError> {
    if !crate::effects::is_color(s) {
        return Err(bad(format!("'{s}' is not a colour: use \"#rrggbb\" or \"#rrggbbaa\"")));
    }
    Ok(crate::effects::parse_color(s))
}

/// What a parameter's inputs look like over the API.
fn inputs_json(s: &Signals, inp: Option<&ParamInputs>) -> J {
    let Some(inp) = inp else { return json!([]) };
    J::Array(
        inp.bindings
            .iter()
            .map(|b| {
                json!({
                    "signal": s.name_of(b.signal).unwrap_or_else(gone),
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
                    "signal": s.name_of(b.signal).unwrap_or_else(gone),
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
    if comp.signals.output(signal).is_none() {
        return Err(bad(match comp.signals.control(signal) {
            Some((_, c)) => {
                let n: Vec<String> = c.signals().map(|(_, n)| n).collect();
                format!("'{}' gives several signals: {}", c.name, n.join(", "))
            }
            None => "a control panel isn't a signal; name one of its controls".into(),
        }));
    }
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
        if signals.colour_track(signal) != Some(signal) {
            return (None, false);
        }
        p.inputs.get_or_insert_with(Default::default).bind(signal);
        (Some(color_inputs_json(&signals, p.inputs.as_deref())), true)
    }) {
        return r
            .map(|inputs| json!({ "inputs": inputs }))
            .ok_or_else(|| bad("a colour parameter follows colour tracks and colour controls only"));
    }
    if control::with_range(comp, sel, address, |_| ((), false)).is_none() {
        return link(comp, sel, address, signal, body);
    }
    if super::fft_track(signal).is_some() {
        if combine.is_some() || transform.is_some() {
            return Err(bad(
                "a parameter follows an FFT track by its External FFT animation: no 'combine' or 'transform' (use the \
                 track in a formula signal for that)",
            ));
        }
        let name = signals.name_of(signal);
        control::with_range(comp, sel, address, |p| (p.follow_signal(signal), true));
        return Ok(json!({ "follows": name }));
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
        Some("switch") => LinkMode::Switch,
        Some(m) => return Err(bad(format!("unknown mode '{m}' (press, switch, follow)"))),
    };
    let mut probe = comp.clone();
    if control::apply(&mut probe, sel, address, &control::Value::Trigger) == control::Outcome::Unknown {
        return Err(missing(format!("no parameter or command at {address}")));
    }
    links::link(&mut comp.signal_links, signal, address, mode);
    let mode = match mode {
        LinkMode::Press => "press",
        LinkMode::Switch => "switch",
        LinkMode::Follow => "follow",
    };
    Ok(json!({ "link": { "address": address, "mode": mode } }))
}

/// How a signal dropped on the control at `address` drives it: switches and
/// held buttons turn on and off with it, lists and sweeps follow its value,
/// everything else is a button it presses.
fn drop_mode(comp: &mut Composition, sel: &Selection, address: &str) -> super::links::LinkMode {
    use super::links::LinkMode;
    let last = address.rsplit('/').next().unwrap_or_default();
    match control::read(comp, sel, address) {
        Some(control::Value::Bool(_)) => LinkMode::Switch,
        Some(_) => LinkMode::Follow,
        None if last == "press" => LinkMode::Switch,
        // A bin's page and layer lists: swept (the bin's own picker links them so too).
        None if address.starts_with("/composition/bins/") && matches!(last, "page" | "layer") => LinkMode::Follow,
        // The app's own lists (what a monitor or panel shows): swept.
        None if address.starts_with("/lavmfx/") => LinkMode::Follow,
        // The show's other lists (the app picks from them): swept.
        None if is_list(address) => LinkMode::Follow,
        // A parameter's animation lists (`…/drive/mode`): swept.
        None if address.contains("/drive/") && !matches!(last, "backward" | "pause" | "forward") => LinkMode::Follow,
        // A slot of a bin's page or a layer, a column, the selected group: swept.
        None if matches!(last, "clip" | "column") || address == "/composition/group" => LinkMode::Follow,
        None => LinkMode::Press,
    }
}

/// The lists of the show the app answers to (`choices` there): a signal's
/// own lists, Timecode out's, the cue list's and the timeline's.
fn is_list(address: &str) -> bool {
    let segs: Vec<String> = address.split('/').filter(|s| !s.is_empty()).map(norm).collect();
    let refs: Vec<&str> = segs.iter().map(String::as_str).collect();
    matches!(
        refs.as_slice(),
        [
            "composition",
            "signals",
            _,
            "wave" | "unit" | "mode" | "advance" | "direction" | "glide" | "source" | "bars" | "quantise"
        ] | ["composition", "timecode", "source" | "fps"]
            | ["composition", "cuelist", "autoorder"]
            | ["composition", "cuelist", _, "curve"]
            | ["composition", "timeline", "source"]
            | ["composition", "timeline", "tracks", _, "layer"]
    )
}

/// A signal dropped on the control at `address`: a parameter follows it, a
/// button, switch or list gets a link that suits it.
pub fn connect(comp: &mut Composition, sel: &Selection, address: &str, signal: crate::Id) -> Result<(), String> {
    // Dropped on a colour, a sequencer means its colour track.
    if control::with_color(comp, sel, address, |_| ((), false)).is_some() {
        let track = comp
            .signals
            .colour_track(signal)
            .ok_or("A colour follows colour tracks and colour controls only")?;
        control::with_color(comp, sel, address, |p| {
            (p.inputs.get_or_insert_with(Default::default).bind(track), true)
        });
        return Ok(());
    }
    if comp.signals.output(signal).is_none() {
        return Err("This gives no signal by itself: drag one of its parts".into());
    }
    let bound = control::with_range(comp, sel, address, |p| (p.follow_signal(signal), true));
    if bound.is_none() {
        if matches!(control::read(comp, sel, address), Some(control::Value::Str(_))) {
            return Err("Texts can't follow a signal".into());
        }
        let mode = drop_mode(comp, sel, address);
        let mode = super::links::suited_mode(&comp.signals, signal, mode);
        super::links::link(&mut comp.signal_links, signal, address, mode);
    }
    Ok(())
}

/// Every sender, numbered from 1 as `set_sender` and `unsend` take them.
pub fn senders_view(comp: &Composition) -> J {
    let one = |(i, s): (usize, &Sender)| {
        let mut j = json!({ "sender": i + 1, "enabled": s.enabled, "range": [s.lo, s.hi] });
        match &s.from {
            send::From::Signal { id } => j["signal"] = json!(comp.signals.name_of(*id).unwrap_or_else(gone)),
            send::From::Param { label, .. } => j["address"] = json!(label),
        }
        let to = match &s.to {
            To::Osc { address, host, arg } => {
                json!({ "to": "osc", "osc_address": address, "host": host, "argument": norm(arg.name()) })
            }
            To::Midi {
                device,
                message,
                channel,
                number,
            } => {
                let m = MidiMessage::ALL
                    .iter()
                    .find(|(m, _)| m == message)
                    .map_or("", |(_, n)| n);
                json!({ "to": "midi", "device": device, "message": norm(m), "channel": channel + 1, "number": number })
            }
            To::Dmx {
                protocol,
                ip,
                universe,
                channel,
                fine,
            } => {
                let p = if *protocol == Protocol::Sacn { "sacn" } else { "art-net" };
                json!({ "to": "dmx", "protocol": p, "ip": ip, "universe": universe, "channel": channel, "fine": fine })
            }
        };
        if let (J::Object(j), J::Object(to)) = (&mut j, to) {
            j.extend(to);
        }
        j
    };
    J::Array(comp.senders.iter().enumerate().map(one).collect())
}

fn new_to(kind: &str) -> Result<To, ApiError> {
    match norm(kind).as_str() {
        "osc" => Ok(To::osc(String::new())),
        "midi" => Ok(To::midi()),
        "dmx" => Ok(To::dmx()),
        k => Err(bad(format!("unknown 'to' '{k}' (osc, midi, dmx)"))),
    }
}

fn sender_index(comp: &Composition, body: &J) -> Result<usize, ApiError> {
    let n = num(body, "sender")?.ok_or_else(|| bad("'sender' is needed"))?;
    let i = n as usize;
    if n.fract() != 0.0 || n < 1.0 || i > comp.senders.len() {
        return Err(missing(format!("no sender {n}")));
    }
    Ok(i - 1)
}

/// A whole number of `lo..=hi` under `key`.
fn whole(body: &J, key: &str, lo: u16, hi: u16) -> Result<Option<u16>, ApiError> {
    match num(body, key)? {
        None => Ok(None),
        Some(x) if x.fract() == 0.0 && (f64::from(lo)..=f64::from(hi)).contains(&x) => Ok(Some(x as u16)),
        Some(_) => Err(bad(format!("'{key}' must be a whole number {lo}..{hi}"))),
    }
}

fn flag(body: &J, key: &str) -> Result<Option<bool>, ApiError> {
    match body.get(key) {
        None | Some(J::Null) => Ok(None),
        Some(v) => v
            .as_bool()
            .map(Some)
            .ok_or_else(|| bad(format!("'{key}' must be true or false"))),
    }
}

/// The sender keys of `body` onto `s`.
fn sender_keys(s: &mut Sender, body: &J) -> Result<(), ApiError> {
    if let Some(on) = flag(body, "enabled")? {
        s.enabled = on;
    }
    let mut to = s.to.clone();
    match &mut to {
        To::Osc { address, host, arg } => {
            if let Some(a) = text(body, "argument")? {
                *arg = by_name(&OscArg::ALL, "argument", a)?;
            }
            if let Some(a) = text(body, "osc_address")? {
                *address = a.trim().to_owned();
            }
            if !address.starts_with('/') {
                return Err(bad("'osc_address' is needed and starts with /"));
            }
            if let Some(h) = text(body, "host")? {
                if !h.trim().is_empty() && send::parse_host(h).is_none() {
                    return Err(bad("'host' must be ip:port, like 192.168.1.20:9000"));
                }
                *host = h.trim().to_owned();
            }
        }
        To::Midi {
            device,
            message,
            channel,
            number,
        } => {
            if let Some(d) = text(body, "device")? {
                *device = d.to_owned();
            }
            if let Some(m) = text(body, "message")? {
                *message = by_name(&MidiMessage::ALL, "message", m)?;
            }
            if let Some(c) = whole(body, "channel", 1, 16)? {
                *channel = c as u8 - 1;
            }
            if let Some(n) = whole(body, "number", 0, 127)? {
                *number = n as u8;
            }
        }
        To::Dmx {
            protocol,
            ip,
            universe,
            channel,
            fine,
        } => {
            if let Some(p) = text(body, "protocol")? {
                *protocol = match norm(p).as_str() {
                    "artnet" | "art-net" => Protocol::ArtNet,
                    "sacn" => Protocol::Sacn,
                    _ => return Err(bad(format!("unknown protocol '{p}' (art-net, sacn)"))),
                };
            }
            if let Some(a) = text(body, "ip")? {
                let a = a.trim();
                if a.parse::<std::net::Ipv4Addr>().is_err() && !(a.is_empty() && *protocol == Protocol::Sacn) {
                    return Err(bad("'ip' must be an IPv4 address (sACN: \"\" = multicast)"));
                }
                *ip = a.to_owned();
            }
            if let Some(u) = whole(body, "universe", 0, 63999)? {
                *universe = u;
            }
            if let Some(c) = whole(body, "channel", 1, UNIVERSE as u16)? {
                *channel = c;
            }
            if let Some(f) = flag(body, "fine")? {
                *fine = f;
            }
        }
    }
    s.set_to(to);
    if let Some(r) = body.get("range").filter(|r| !r.is_null()) {
        let r: [f64; 2] = serde_json::from_value(r.clone()).map_err(|_| bad("'range' must be [lo, hi]"))?;
        let ok = |v: f64| v.is_finite() && s.to.max().is_none_or(|m| (0.0..=m).contains(&v));
        if !r.iter().all(|v| ok(*v)) {
            return Err(bad(format!(
                "'range' must stay within 0..{}",
                s.to.max().unwrap_or_default()
            )));
        }
        [s.lo, s.hi] = r;
    }
    Ok(())
}

fn unbind(comp: &mut Composition, sel: &Selection, body: &J) -> Result<J, ApiError> {
    let address = need(body, "address")?;
    let signal = text(body, "signal")?.map(|n| find(&comp.signals, n)).transpose()?;
    if super::links::unlink(&mut comp.signal_links, address, signal) > 0 {
        return Ok(json!({ "unlinked": true }));
    }
    let signals = comp.signals.clone();
    if let Some(inputs) = control::with_color(comp, sel, address, |p| {
        p.unbind_input(signal);
        (color_inputs_json(&signals, p.inputs.as_deref()), true)
    }) {
        return Ok(json!({ "inputs": inputs }));
    }
    control::with_range(comp, sel, address, |p| {
        // The last input going puts back the value from before the inputs;
        // then an FFT track's (or everything's) External FFT animation stops
        // and puts back the value from before it, which is older.
        p.unbind_input(signal);
        if p.followed_track()
            .is_some_and(|t| signal.is_none_or(|s| s == super::fft_id(t)))
        {
            p.set_source(crate::drive::Source::Basic);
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
    fn senders() {
        let mut c = Composition::new("T", 2, 1);
        ok(&mut c, "add", json!({ "type": "value", "name": "Fader" }));
        let r = ok(
            &mut c,
            "send",
            json!({ "signal": "fader", "to": "midi", "message": "note", "channel": 10, "number": 36, "range": [0, 100] }),
        );
        assert_eq!(r["sender"], 1);
        ok(
            &mut c,
            "send",
            json!({ "address": "/composition/layers/1/master", "to": "dmx", "ip": "10.0.0.9", "channel": 7 }),
        );
        let v = senders_view(&c);
        assert_eq!(
            (&v[0]["signal"], &v[0]["message"], &v[0]["channel"]),
            (&json!("Fader"), &json!("note"), &json!(10))
        );
        assert_eq!(v[1]["address"], "/composition/layers/1/master");
        assert_eq!(v[1]["range"], json!([0.0, 255.0]));
        // Saved with the composition.
        let j = serde_json::to_string(&c).unwrap();
        assert_eq!(serde_json::from_str::<Composition>(&j).unwrap().senders, c.senders);
        // 16 bit scales the range along; another kind starts fresh.
        ok(&mut c, "set_sender", json!({ "sender": 2, "fine": true }));
        assert_eq!(c.senders[1].hi, 65535.0);
        ok(
            &mut c,
            "set_sender",
            json!({ "sender": 2, "to": "osc", "osc_address": "/light", "host": "10.0.0.9:9000", "argument": "int" }),
        );
        assert_eq!(senders_view(&c)[1]["argument"], "int");
        assert_eq!((c.senders[1].to.name(), c.senders[1].hi), ("OSC", 1.0));
        let before = c.clone();
        for (path, body) in [
            ("send", json!({ "to": "osc", "osc_address": "/a" })),
            ("send", json!({ "signal": "fader", "to": "osc" })),
            (
                "send",
                json!({ "signal": "fader", "to": "osc", "osc_address": "/a", "host": "example.com:1" }),
            ),
            ("send", json!({ "signal": "fader", "to": "midi", "channel": 17 })),
            ("send", json!({ "signal": "fader", "to": "midi", "range": [0, 200] })),
            ("send", json!({ "signal": "fader", "to": "dmx", "ip": "" })),
            (
                "send",
                json!({ "address": "/composition/layers/1/bypassed", "to": "midi" }),
            ),
            ("set_sender", json!({ "sender": 3 })),
            ("unsend", json!({ "sender": 0 })),
        ] {
            err(&mut c, path, body);
        }
        assert_eq!(c, before, "refused edits change nothing");
        ok(&mut c, "unsend", json!({ "sender": 1 }));
        assert_eq!(c.senders.len(), 1);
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
    fn value_limits() {
        let mut c = Composition::new("t", 1, 1);
        let add = json!({ "type": "value", "min": 10, "max": 20, "value": 12 });
        ok(&mut c, "add", add);
        c.signals.step(&SignalCtx::default());
        let v = &view(&c.signals)[0];
        assert_eq!(
            (&v["min"], &v["max"], &v["out"]),
            (&json!(10.0), &json!(20.0), &json!(12.0))
        );
        // OSC / MIDI sweep the whole range.
        let half = crate::control::Value::Float(0.5);
        control::apply(&mut c, &Selection::default(), "/composition/signals/value1", &half);
        assert_eq!(view(&c.signals)[0]["value"], 15.0);
        ok(&mut c, "set", json!({ "name": "value 1", "max": 14 }));
        assert_eq!(view(&c.signals)[0]["value"], 14.0, "kept inside");
        assert_eq!(err(&mut c, "set", json!({ "name": "value 1", "min": 14 })).0, 400);
        ok(&mut c, "add", json!({ "type": "lfo" }));
        assert_eq!(err(&mut c, "set", json!({ "name": "lfo 1", "min": 0 })).0, 400);
        let back: Composition = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(view(&back.signals)[0]["max"], 14.0);
    }

    #[test]
    fn toggle_groups() {
        let mut c = Composition::new("t", 1, 1);
        ok(&mut c, "add", json!({ "type": "panel" }));
        let add = json!({ "type": "control", "panel": "panel 1", "kind": "multi select", "toggles": 3,
            "labels": ["Red", "", "Blue"], "values": [true, false, true] });
        assert_eq!(ok(&mut c, "add", add)["name"], "Select 1");
        let get = |c: &Composition| view(&c.signals)[0]["controls"][0].clone();
        assert_eq!(get(&c)["labels"], json!(["Red", "2", "Blue"]));
        assert_eq!(get(&c)["values"], json!([false, false, true]), "one at most");
        assert_eq!(get(&c)["signals"][2]["name"], "Select 1 t3");
        ok(&mut c, "set", json!({ "name": "select 1", "layers": true }));
        c.signals.sync_layers(Some(0), &["Layer 1"]);
        assert_eq!(get(&c)["labels"], json!(["Layer 1", null, null]));
        assert_eq!(get(&c)["values"], json!([true, false, false]));
        for bad in [
            json!({ "sliders": 4 }),
            json!({ "labels": [1] }),
            json!({ "toggles": 99 }),
            json!({ "toggles": 1 }),
            json!({ "layers": 1 }),
        ] {
            let mut body = bad;
            body["name"] = "select 1".into();
            assert_eq!(err(&mut c, "set", body).0, 400);
        }
        let add = json!({ "type": "control", "panel": "panel 1", "kind": "multi toggle", "values": [1, 1] });
        ok(&mut c, "add", add);
        assert_eq!(
            view(&c.signals)[0]["controls"][1]["values"],
            json!([true, true, false, false])
        );
        assert_eq!(
            err(&mut c, "set", json!({ "name": "toggles 1", "layers": true })).0,
            400
        );
    }

    #[test]
    fn a_slider_stands_lies_or_follows_its_shape() {
        use crate::signal::panel::Orientation;
        let mut c = Composition::new("t", 1, 1);
        ok(&mut c, "add", json!({ "type": "panel" }));
        ok(
            &mut c,
            "add",
            json!({ "type": "control", "panel": "panel 1", "kind": "slider" }),
        );
        let saved = serde_json::to_string(&c).unwrap();
        assert!(
            !saved.contains("orientation"),
            "Auto isn't written: older versions read it as before"
        );
        let id = c.signals.id_by_name("slider 1").unwrap();
        let orientation = |c: &Composition| match &c.signals.control(id).unwrap().1.body {
            Body::Slider { orientation, .. } => *orientation,
            _ => unreachable!(),
        };
        assert_eq!(orientation(&c), Orientation::Auto);
        ok(&mut c, "set", json!({ "name": "slider 1", "orientation": "Vertical" }));
        let back: Composition = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(orientation(&back), Orientation::Vertical, "saved");
        assert_eq!(
            super::super::web::state(&back.signals, &[])[0]["controls"][0]["orientation"],
            "vertical"
        );
        ok(
            &mut c,
            "set",
            json!({ "name": "slider 1", "orientation": "horizontal" }),
        );
        assert_eq!(orientation(&c), Orientation::Horizontal);
        assert_eq!(
            err(&mut c, "set", json!({ "name": "slider 1", "orientation": "up" })).0,
            400
        );
        assert_eq!(
            orientation(&c),
            Orientation::Horizontal,
            "a refused request changes nothing"
        );
        ok(
            &mut c,
            "add",
            json!({ "type": "control", "panel": "panel 1", "kind": "toggle" }),
        );
        assert_eq!(
            err(&mut c, "set", json!({ "name": "toggle 1", "orientation": "vertical" })).0,
            400
        );
        // Auto goes by the shape; the others don't.
        assert!(Orientation::Auto.vertical(1.0, 2.0) && !Orientation::Auto.vertical(2.0, 1.0));
        assert!(Orientation::Vertical.vertical(2.0, 1.0));
        assert!(!Orientation::Horizontal.vertical(1.0, 2.0));
    }

    #[test]
    fn multi_sliders_lie_or_stand() {
        let mut c = Composition::new("t", 1, 1);
        ok(&mut c, "add", json!({ "type": "panel" }));
        let add = json!({ "type": "control", "panel": "panel 1", "kind": "multi slider" });
        ok(&mut c, "add", add);
        let saved = serde_json::to_string(&c).unwrap();
        assert!(!saved.contains("horizontal"), "older versions read it as before");
        ok(&mut c, "set", json!({ "name": "multi 1", "horizontal": true }));
        let back: Composition = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        let id = back.signals.id_by_name("multi 1 s1").unwrap();
        let body = &back.signals.control(id).unwrap().1.body;
        assert!(matches!(body, Body::Multi { horizontal: true, .. }));
        assert_eq!(err(&mut c, "set", json!({ "name": "multi 1", "horizontal": 1 })).0, 400);
    }

    #[test]
    fn panels() {
        let mut c = Composition::new("T", 1, 1);
        let r = ok(&mut c, "add", json!({ "type": "panel", "cols": 8, "rows": 4 }));
        assert_eq!(r["name"], "Panel 1");
        ok(
            &mut c,
            "add",
            json!({ "type": "control", "panel": "panel 1", "name": "Speed", "value": 0.25, "at": [0, 0] }),
        );
        ok(
            &mut c,
            "add",
            json!({ "type": "control", "panel": "panel 1", "kind": "xy pad", "x": 0.2, "y": 0.9 }),
        );
        ok(
            &mut c,
            "add",
            json!({ "type": "control", "panel": "panel 1", "kind": "colour", "colour": "#00ff00" }),
        );
        let wrong = json!({ "type": "control", "panel": "panel 1", "kind": "colour", "colour": "red" });
        let before = view(&c.signals);
        assert!(err(&mut c, "add", wrong).1.contains("is not a colour"));
        assert_eq!(view(&c.signals), before, "nothing half made is left");
        ok(
            &mut c,
            "set",
            json!({ "name": "speed", "expression": "$VAL * 2", "rename": "Rate" }),
        );
        c.signals.step(&SignalCtx::default());
        let v = &view(&c.signals)[0];
        assert_eq!(v["type"], "panel");
        assert!(v.get("out").is_none());
        assert_eq!(v["controls"][0]["name"], "Rate");
        assert_eq!(v["controls"][0]["address"], "/composition/signals/panel1/rate");
        assert_eq!(v["controls"][0]["signals"][0]["out"], 0.5);
        assert_eq!(v["controls"][1]["signals"][1]["name"], "Pad 1 y");
        // Refused requests change nothing.
        let before = c.clone();
        err(&mut c, "set", json!({ "name": "rate", "x": 0.5 }));
        err(&mut c, "set", json!({ "name": "rate", "kind": "button" }));
        err(&mut c, "set", json!({ "name": "rate", "at": [7, 0] }));
        err(&mut c, "set", json!({ "name": "rate", "expression": "nope * 2" }));
        err(&mut c, "set", json!({ "name": "rate", "rename": "pad 1 x" }));
        err(&mut c, "add", json!({ "type": "control", "panel": "rate" }));
        err(
            &mut c,
            "add",
            json!({ "type": "control", "panel": "panel 1", "value": "x" }),
        );
        assert_eq!(c, before);
        // Binding: single values, a pad's axes, colours to colours.
        let master = "/composition/layers/1/master";
        ok(&mut c, "bind", json!({ "address": master, "signal": "pad 1 y" }));
        let e = err(&mut c, "bind", json!({ "address": master, "signal": "pad 1" }));
        assert!(e.1.contains("Pad 1 x"), "{e:?}");
        err(&mut c, "bind", json!({ "address": master, "signal": "panel 1" }));
        // Export, import: a second panel with names of its own.
        let f = ok(&mut c, "export", json!({ "name": "panel 1" }))["panel"].clone();
        assert_eq!(ok(&mut c, "import", json!({ "panel": f }))["name"], "Panel 2");
        assert_eq!(view(&c.signals)[1]["controls"][1]["name"], "Pad 2");
        err(&mut c, "import", json!({ "panel": { "lavmfx_panel": 1 } }));
        err(&mut c, "export", json!({ "name": "rate" }));
        ok(&mut c, "remove", json!({ "name": "pad 2" }));
        assert_eq!(view(&c.signals)[1]["controls"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn lists_are_swept() {
        use super::super::links::LinkMode;
        let mut c = Composition::new("T", 1, 1);
        let sel = Selection::default();
        ok(&mut c, "add", json!({ "type": "lfo", "name": "wob" }));
        for a in [
            "/composition/signals/wob/wave",
            "/composition/timecode/fps",
            "/composition/cuelist/2/curve",
            "/composition/timeline/tracks/1/layer",
            "/composition/layers/1/video/opacity/drive/mode",
            "/lavmfx/previews/1/source",
        ] {
            assert_eq!(drop_mode(&mut c, &sel, a), LinkMode::Follow, "{a}");
        }
        let a = "/composition/layers/1/video/opacity/drive/pause";
        assert_eq!(drop_mode(&mut c, &sel, a), LinkMode::Press, "a button");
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
        for wrong in ["red", "#12345", "#gg0000", ""] {
            let e = err(&mut c, "set", json!({ "name": "tint", "values": [wrong] }));
            assert!(e.0 == 400 && e.1.contains("is not a colour"), "{wrong}: {e:?}");
        }
        assert_eq!(err(&mut c, "set", json!({ "name": "tint", "horizontal": true })).0, 400);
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
    fn a_drop_connects_any_control() {
        use super::super::links::LinkMode;
        let mut c = Composition::new("T", 2, 1);
        c.add_bin("Bin 1");
        ok(&mut c, "add", json!({ "type": "value", "name": "Gate" }));
        let gate = c.signals.id_by_name("gate").unwrap();
        let s = Selection::default();
        connect(&mut c, &s, "/composition/layers/2/master", gate).unwrap();
        assert!(c.layers[1].master.has_inputs());
        assert!(c.signal_links.is_empty(), "a range is bound, not linked");
        for (a, mode) in [
            ("/composition/layers/1/bypassed", LinkMode::Switch),
            ("/composition/layers/1/clear", LinkMode::Press),
            ("/composition/layers/1/clips/1/connect", LinkMode::Press),
            ("/composition/columns/1/connect", LinkMode::Press),
            ("/composition/layers/1/crossfadergroup", LinkMode::Follow),
            ("/composition/timeline/loop", LinkMode::Press),
            ("/composition/bins/1/clip", LinkMode::Follow),
        ] {
            connect(&mut c, &s, a, gate).unwrap();
            let l = c.signal_links.last().unwrap();
            assert_eq!((l.address.as_str(), l.mode), (a, mode));
        }
        assert!(connect(&mut c, &s, "/composition/layers/1/name", gate).is_err());
        let id = control::param_id(&mut c, &s, "/composition/layers/1/bypassed");
        assert_eq!(id, Some(c.layers[0].bypassed.id));
        assert_eq!(control::param_id(&mut c, &s, "/composition/layers/1/clear"), None);
    }

    /// A button or toggle steps a list (a bin's layer) one option per press;
    /// a slider still sweeps it.
    #[test]
    fn on_off_controls_step_lists() {
        use super::super::links::LinkMode;
        use super::super::panel::Kind;
        let mut c = Composition::new("T", 3, 1);
        c.add_bin("Bin 1");
        ok(&mut c, "add", json!({ "type": "panel", "name": "P" }));
        let p = c.signals.id_by_name("p").unwrap();
        let signal = |c: &mut Composition, kind| {
            let id = c.signals.add_control(&mut c.ids, p, kind).unwrap();
            c.signals.control(id).unwrap().1.body.part_id(0).unwrap()
        };
        let (toggle, button, slider) = (
            signal(&mut c, Kind::Toggle),
            signal(&mut c, Kind::Button),
            signal(&mut c, Kind::Slider),
        );
        let s = Selection::default();
        let at = "/composition/bins/1/layer";
        for (id, mode) in [
            (toggle, LinkMode::Press),
            (button, LinkMode::Press),
            (slider, LinkMode::Follow),
        ] {
            connect(&mut c, &s, at, id).unwrap();
            let l = c.signal_links.iter().find(|l| l.signal == id).unwrap();
            assert_eq!((l.address.as_str(), l.mode), (at, mode));
        }
        // A toggle on a switch still switches it.
        connect(&mut c, &s, "/composition/layers/1/bypassed", toggle).unwrap();
        assert_eq!(c.signal_links.last().unwrap().mode, LinkMode::Switch);
    }

    #[test]
    fn fft_tracks_drive_parameters() {
        let mut c = Composition::new("T", 1, 1);
        let at = "/composition/layers/1/master";
        assert_eq!(view(&c.signals)[0]["name"], "FFT Low");
        let r = ok(&mut c, "bind", json!({ "address": at, "signal": "FFT Mid" }));
        assert_eq!(r["follows"], "FFT Mid");
        assert_eq!(c.layers[0].master.followed_track(), Some(crate::fft::TrackId::Mid));
        ok(&mut c, "unbind", json!({ "address": at, "signal": "FFT Low" }));
        assert!(c.layers[0].master.is_driven(), "it follows another one");
        ok(&mut c, "unbind", json!({ "address": at, "signal": "FFT Mid" }));
        assert!(!c.layers[0].master.is_driven());
        let low = c.signals.id_by_name("fft low").unwrap();
        connect(&mut c, &Selection::default(), at, low).unwrap();
        assert!(c.layers[0].master.is_driven() && !c.layers[0].master.has_inputs());
        connect(&mut c, &Selection::default(), "/composition/columns/1/connect", low).unwrap();
        assert_eq!(c.signal_links.len(), 1, "a button is pressed by it");
        for (path, body) in [
            ("remove", json!({ "name": "FFT Low" })),
            ("set", json!({ "name": "FFT Low", "rename": "Bass" })),
            ("bind", json!({ "address": at, "signal": "FFT Low", "combine": "Add" })),
        ] {
            assert_eq!(err(&mut c, path, body).0, 400);
        }
    }

    #[test]
    fn math_signals() {
        let mut c = Composition::new("T", 1, 1);
        ok(&mut c, "add", json!({ "type": "value", "name": "A", "value": 0.25 }));
        let steps = json!([{ "op": "multiply", "by": 2 }, { "op": "Add", "by": "a", "on": false }, { "op": "invert" }]);
        ok(
            &mut c,
            "add",
            json!({ "type": "math", "name": "M", "from": "a", "math": steps }),
        );
        c.signals.step(&SignalCtx::default());
        let all = view(&c.signals);
        let m = all.as_array().unwrap().iter().find(|v| v["name"] == "M").unwrap();
        assert_eq!(
            (&m["type"], &m["from"], &m["out"]),
            (&json!("math"), &json!("A"), &json!(0.5))
        );
        assert_eq!(
            m["math"][0],
            json!({ "op": "multiply", "by": 2.0, "on": true, "result": 0.5 })
        );
        assert_eq!(m["math"][1]["by"], "A");
        ok(&mut c, "set", json!({ "name": "M", "math": [] }));
        let before = c.signals.clone();
        for body in [
            json!({ "name": "M", "from": "M" }),
            json!({ "name": "M", "math": [{ "op": "add", "by": "nope" }] }),
            json!({ "name": "M", "math": [{ "op": "cube" }] }),
            json!({ "name": "A", "math": [] }),
        ] {
            err(&mut c, "set", body);
        }
        assert_eq!(c.signals, before, "refused: nothing changed");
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

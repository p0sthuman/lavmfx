//! LAVMFX-specific REST endpoints under `/api/v1/lavmfx/…`, used by the MCP
//! server (`lavmfx-mcp`) and open to any other client. The Arena-shaped
//! `/api/v1/composition/…` endpoints stay as they are (see `remote.rs`).
//!
//! | Method | Path | Body | Answer |
//! |---|---|---|---|
//! | GET  | `overview` | | layers, filled clips, playing clips, columns, decks, tempo, selection |
//! | GET  | `params` | | every param address of the active deck |
//! | GET  | `effects` | | effect names (built-in, ISF, FFGL) |
//! | GET  | `sources` | | source names (built-in, ISF) |
//! | POST | `read` | `{"addresses": […]}` | each param's JSON in its own units, or null |
//! | POST | `control` | `{"address", "value"?, "normalized"?}` | `{"outcome"}` |
//! | POST | `effects/add` | `{"target", "effect", "position"?}` | `{"index", "address"}` |
//! | POST | `effects/remove` | `{"target", "index"}` | 204 |
//! | POST | `clips/load` | `{"layer", "column", "file" \| "source", "play"?}` | 204 |
//! | POST | `undo`, `redo` | | 204 |
//!
//! Layers, columns and effect indices are 1-based, as in control addresses.
//! Every change goes through the undo history like a change made in the UI.

use std::path::Path;
use std::time::Instant;

use lavmfx_core::control::{self, Outcome, Value};
use lavmfx_io::web::HttpRequest;
use serde_json::{Value as J, json};

use super::LavmfxApp;

fn bad(r: HttpRequest, msg: impl Into<String>) {
    r.respond(400, "text/plain", msg.into().into_bytes());
}

fn not_found(r: HttpRequest, msg: impl Into<String>) {
    r.respond(404, "text/plain", msg.into().into_bytes());
}

fn done(r: HttpRequest) {
    r.respond(204, "text/plain", Vec::new());
}

/// A 1-based index field of the request body, as 0-based.
fn index(body: &J, key: &str) -> Option<usize> {
    body.get(key)?.as_u64().filter(|&n| n > 0).map(|n| n as usize - 1)
}

/// JSON body value → control value. Numbers are in the param's own units
/// unless `normalized` (then 0..1 over min..max, as OSC sends them); no
/// value is a button press.
fn control_value(v: Option<&J>, normalized: bool) -> Option<Value> {
    Some(match v {
        None | Some(J::Null) => Value::Trigger,
        Some(J::Bool(b)) => Value::Bool(*b),
        Some(J::Number(n)) if normalized => Value::Float(n.as_f64()?),
        Some(J::Number(n)) => Value::Str(n.to_string()),
        Some(J::String(s)) => Value::Str(s.clone()),
        Some(_) => return None,
    })
}

fn outcome_name(o: &Outcome) -> &'static str {
    match o {
        Outcome::Action(_) => "action",
        Outcome::Changed => "changed",
        Outcome::Ignored => "ignored",
        Outcome::Unknown => "unknown",
    }
}

impl LavmfxApp {
    /// `path` is what follows `/api/v1/lavmfx`.
    pub(super) fn agent_api(&mut self, r: HttpRequest, path: &str) {
        let body: J = if r.body.trim().is_empty() {
            J::Null
        } else {
            match serde_json::from_str(&r.body) {
                Ok(b) => b,
                Err(_) => return bad(r, "body is not JSON"),
            }
        };
        match (r.method.as_str(), path.trim_matches('/')) {
            ("GET", "overview") => {
                let v = self.overview();
                r.json(&v)
            }
            ("GET", "params") => {
                let mut v: Vec<String> = control::param_addresses(&self.comp).into_values().collect();
                v.sort();
                r.json(&v)
            }
            ("GET", "effects") => r.json(&effect_names()),
            ("GET", "sources") => r.json(&source_names()),
            ("POST", "read") => {
                let Some(list) = body.get("addresses").and_then(J::as_array) else {
                    return bad(r, "expected {\"addresses\": [...]}");
                };
                let sel = self.control_selection();
                let out: Vec<J> = list
                    .iter()
                    .map(|a| {
                        a.as_str()
                            .and_then(|a| control::param_json(&mut self.comp, &sel, a))
                            .unwrap_or(J::Null)
                    })
                    .collect();
                r.json(&out)
            }
            ("POST", "control") => {
                let Some(addr) = body.get("address").and_then(J::as_str) else {
                    return bad(r, "expected {\"address\": \"/composition/...\"}");
                };
                let normalized = body.get("normalized").and_then(J::as_bool).unwrap_or(false);
                let Some(v) = control_value(body.get("value"), normalized) else {
                    return bad(r, "value must be a number, string, boolean or null");
                };
                let out = self.control(addr, v);
                match out {
                    Outcome::Unknown => not_found(r, format!("unknown address {addr}")),
                    o => r.json(&json!({ "outcome": outcome_name(&o) })),
                }
            }
            ("POST", "effects/add") => self.api_add_effect(r, &body),
            ("POST", "effects/remove") => {
                let sel = self.control_selection();
                let Some(t) = body
                    .get("target")
                    .and_then(J::as_str)
                    .and_then(|a| control::fx_target(a, &sel))
                else {
                    return bad(
                        r,
                        "target must be /composition, a layer, a clip or a layer group address",
                    );
                };
                let Some(i) = index(&body, "index") else {
                    return bad(r, "index must be a 1-based effect position");
                };
                if self.comp.remove_effect(t, i) {
                    self.changed();
                    done(r)
                } else {
                    not_found(r, "no such effect (the Transform effect can't be removed)")
                }
            }
            ("POST", "clips/load") => self.api_load_clip(r, &body),
            ("POST", "undo") => {
                self.undo(false);
                done(r)
            }
            ("POST", "redo") => {
                self.undo(true);
                done(r)
            }
            _ => not_found(r, "unknown lavmfx endpoint"),
        }
    }

    /// Record an undo step for a change made here.
    fn changed(&mut self) {
        self.history_poke = Some(Instant::now());
    }

    fn overview(&self) -> J {
        let deck = self.comp.active_deck();
        let layers: Vec<J> = self
            .comp
            .layers
            .iter()
            .enumerate()
            .map(|(li, l)| {
                let playing = self
                    .playing
                    .get(li)
                    .and_then(Option::as_ref)
                    .filter(|p| p.slot.deck == deck)
                    .map(|p| p.slot.col + 1);
                let clips: Vec<J> = l
                    .clips
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| !c.is_empty())
                    .map(|(ci, c)| json!({ "column": ci + 1, "name": c.name.value }))
                    .collect();
                json!({
                    "layer": li + 1,
                    "name": l.name.value,
                    "playing_column": playing,
                    "bypassed": l.bypassed.value,
                    "clips": clips,
                })
            })
            .collect();
        let columns: Vec<&str> = self.comp.columns.iter().map(|c| c.name.value.as_str()).collect();
        let decks: Vec<&str> = self.comp.decks.iter().map(|d| d.name.value.as_str()).collect();
        let groups: Vec<&str> = self.comp.layergroups.iter().map(|g| g.name.value.as_str()).collect();
        let sel = self.control_selection();
        json!({
            "composition": self.comp.name.value,
            "file": self.path.as_ref().map(|p| p.display().to_string()),
            "resolution": self.comp.resolution(),
            "bpm": self.clock.bpm,
            "active_deck": deck + 1,
            "decks": decks,
            "columns": columns,
            "layergroups": groups,
            "selected_layer": sel.layer.map(|l| l + 1),
            "selected_clip": sel.clip.map(|(l, c)| json!({ "layer": l + 1, "column": c + 1 })),
            "layers": layers,
        })
    }

    fn api_add_effect(&mut self, r: HttpRequest, body: &J) {
        let sel = self.control_selection();
        let Some(addr) = body.get("target").and_then(J::as_str) else {
            return bad(
                r,
                "expected {\"target\": \"/composition/layers/1\", \"effect\": \"Blur\"}",
            );
        };
        let Some(t) = control::fx_target(addr, &sel) else {
            return bad(
                r,
                "target must be /composition, a layer, a clip or a layer group address",
            );
        };
        let Some(name) = body.get("effect").and_then(J::as_str) else {
            return bad(r, "effect name missing (GET /api/v1/lavmfx/effects lists them)");
        };
        // Insert after the built-in Transform effect, never before it.
        let first = self
            .comp
            .effects(t)
            .and_then(|c| c.first())
            .is_some_and(|e| e.is_transform()) as usize;
        let at = index(body, "position").map(|p| p.max(first));
        let Some(id) = self.comp.add_effect(t, name, at) else {
            return not_found(r, format!("no effect named {name:?} for {addr}"));
        };
        self.changed();
        let pos = self
            .comp
            .effects(t)
            .and_then(|c| c.iter().position(|e| e.id == id))
            .unwrap_or_default();
        let address = control::effect_address(&self.comp, t, pos);
        r.json(&json!({ "index": pos + 1, "address": address }))
    }

    fn api_load_clip(&mut self, r: HttpRequest, body: &J) {
        let (Some(li), Some(ci)) = (index(body, "layer"), index(body, "column")) else {
            return bad(r, "layer and column (1-based) are required");
        };
        if li >= self.comp.layers.len() {
            return not_found(r, format!("there are {} layers", self.comp.layers.len()));
        }
        while ci >= self.comp.columns.len() {
            self.comp.add_column();
        }
        self.ensure_layers();
        if !self.comp.layers[li].clips[ci].is_empty() {
            self.eject(li, ci);
        }
        let ok = if let Some(f) = body.get("file").and_then(J::as_str) {
            let p = Path::new(f);
            if !p.is_file() {
                return not_found(r, format!("no such file: {f}"));
            }
            self.put_file(p, (li, ci))
        } else if let Some(s) = body.get("source").and_then(J::as_str) {
            self.comp.layers[li].clips[ci].load_source(&mut self.comp.ids, s)
        } else {
            return bad(
                r,
                "give \"file\" (a media file path) or \"source\" (GET /api/v1/lavmfx/sources)",
            );
        };
        if !ok {
            let why = if self.status.is_empty() {
                "can't load that"
            } else {
                &self.status
            };
            return bad(r, why.to_owned());
        }
        self.changed();
        if body.get("play").and_then(J::as_bool).unwrap_or(false) {
            self.select_only((li, ci));
            self.trigger(li, ci);
        }
        done(r)
    }
}

fn effect_names() -> J {
    use lavmfx_core::{effects, ffgl, isf};
    let builtin: Vec<J> = effects::catalog()
        .iter()
        .map(|e| json!({ "name": e.name, "display_name": e.display_name, "renders": effects::shader_kind(&e.name).is_some() }))
        .collect();
    let isf: Vec<J> = isf::shaders()
        .into_iter()
        .filter(|s| s.kind == isf::IsfKind::Effect)
        .map(|s| json!({ "name": s.name(), "display_name": s.title, "renders": s.runs() }))
        .collect();
    let ffgl: Vec<J> = ffgl::plugins()
        .into_iter()
        .filter(|p| p.kind == ffgl::FfglKind::Effect)
        .map(|p| json!({ "name": p.name(), "display_name": p.title, "renders": p.runs() }))
        .collect();
    json!({ "builtin": builtin, "isf": isf, "ffgl": ffgl })
}

fn source_names() -> J {
    use lavmfx_core::{isf, sources};
    let builtin: Vec<&str> = sources::catalog().iter().map(|s| s.name.as_str()).collect();
    let isf: Vec<J> = isf::shaders()
        .into_iter()
        .filter(|s| s.kind == isf::IsfKind::Source)
        .map(|s| json!({ "name": s.name(), "display_name": s.title, "renders": s.runs() }))
        .collect();
    json!({ "builtin": builtin, "isf": isf })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_values() {
        assert_eq!(control_value(None, false), Some(Value::Trigger));
        assert_eq!(control_value(Some(&json!(120)), false), Some(Value::Str("120".into())));
        assert_eq!(control_value(Some(&json!(0.5)), true), Some(Value::Float(0.5)));
        assert_eq!(control_value(Some(&json!(true)), false), Some(Value::Bool(true)));
        assert_eq!(
            control_value(Some(&json!("Add")), false),
            Some(Value::Str("Add".into()))
        );
        assert_eq!(control_value(Some(&json!([1])), false), None);
    }

    #[test]
    fn one_based_index() {
        let b = json!({ "layer": 2, "column": 0 });
        assert_eq!(index(&b, "layer"), Some(1));
        assert_eq!(index(&b, "column"), None);
        assert_eq!(index(&b, "missing"), None);
    }
}

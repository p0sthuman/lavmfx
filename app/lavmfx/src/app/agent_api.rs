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
//! | POST | `control` | `{"address", "value"?, "normalized"?}` | `{"outcome"}`: `changed`, `action`, or `ignored` (it had that value already; a button's release); 400 for a value it can't use, 404 for a cue, layer or column that isn't there |
//! | POST | `effects/add` | `{"target", "effect", "position"?}` | `{"index", "address"}` |
//! | POST | `effects/remove` | `{"target", "index"}` | 204 |
//! | POST | `clips/load` | `{"layer", "column", "file" \| "source", "play"?}` | 204 |
//! | POST | `undo`, `redo` | | 204 |
//! | POST | `composition/open` | `{"file", "discard_unsaved"?}` | 204; 409 with unsaved changes |
//! | POST | `composition/save` | `{"file"?, "overwrite"?}` | `{"file"}` |
//! | POST | `composition/new` | `{"discard_unsaved"?}` | 204; 409 with unsaved changes |
//! | POST | `layers/add`, `columns/add` | `{"position"?}` | `{"layer"}` / `{"column"}` |
//! | POST | `layers/remove`, `columns/remove` | `{"layer"}` / `{"column"}` | 204 |
//! | GET  | `audio-effects` | | audio effect names |
//! | POST | `audio-effects/add` | `{"target", "effect", "position"?}` | `{"index", "address"}` |
//! | POST | `audio-effects/remove` | `{"target", "index"}` | 204 |
//! | GET  | `outputs` | | output mode, displays, screens and slices |
//! | POST | `outputs/set` | `{"mode"?, "display"?, "test_card"?, "screen"?, "slice"?, "enabled"?}` | the new state |
//! | POST | `snapshot` | `{"width"?}` | `{"width", "height", "png_base64"}` of the composition |
//! | GET  | `timeline` | | the show timeline (tracks, clips, marks, lanes), `playing`, `time` |
//! | POST | `timeline/play`, `timeline/stop` | | 204 |
//! | POST | `timeline/seek` | `{"time"}` | 204 |
//! | POST | `timeline/render` | | `{"rendering": true}`; progress in `GET timeline` › `rendering` |
//! | POST | `timeline/<edit>` | see `lavmfx_core::timeline_api` | `{"track"}`, `{"id"}`, … |
//! | GET  | `signals` | | the signal bus: name, type, value / formula, output, error, address |
//! | POST | `signals/<edit>` | see `lavmfx_core::signal::api` (add, remove, set, bind, unbind, export, import, send, set_sender, unsend) | `{"name"}`, `{"inputs"}`, `{"sender"}` |
//! | GET  | `senders` | | what's sent out: signal or parameter, destination, range |
//! | GET  | `bins` | | the Media Bins: settings, pages, clips per slot (`null` = an empty slot), playing |
//! | POST | `bins/add_files` | `{"bin", "page"?, "files"}` | `{"page", "slots", "skipped"}`; files that can't be read are skipped |
//! | POST | `bins/<edit>` | see `lavmfx_core::bin_api` (new, remove, set, add_page, remove_page, copy_clip, remove_clips, close_gaps) | `{"bin"}`, `{"page"}`, … |
//! | GET  | `mixers` | | the two-channel mixers: sides, fader, levels, curves, time |
//! | POST | `mixers/<edit>` | see `lavmfx_core::mixer` (add, set, remove) | `{"mixer"}` |
//!
//! Layers, columns and effect indices are 1-based, as in control addresses.
//! Every change to the composition goes through the undo history like a
//! change made in the UI. Outputs aren't part of the composition: they are
//! saved with the app's settings and aren't undone.

use std::path::Path;
use std::time::Instant;

use lavmfx_core::control::{self, Outcome, Value};
use lavmfx_io::web::HttpRequest;
use serde_json::{Value as J, json};

use super::LavmfxApp;
use super::structure::GridAction;
use crate::output::OutputMode;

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
                if let Value::Str(s) = &v {
                    let sel = self.control_selection();
                    if let Some(why) = control::refusal(&mut self.comp, &sel, addr, s) {
                        return bad(r, why);
                    }
                }
                let out = self.control(addr, v);
                match out {
                    Outcome::Unknown => not_found(r, format!("unknown address {addr}")),
                    Outcome::Action(a) if let Some(why) = self.action_refusal(&a) => not_found(r, why),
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
            ("POST", "composition/open") => self.api_open(r, &body),
            ("POST", "composition/save") => self.api_save(r, &body),
            ("POST", "composition/new") => {
                if self.refuse_unsaved(&body) {
                    return conflict(r);
                }
                self.new_composition();
                done(r)
            }
            ("POST", "layers/add") => {
                let at = index(&body, "position").unwrap_or(self.comp.layers.len());
                self.apply_grid(GridAction::InsertLayer(at.min(self.comp.layers.len())));
                self.changed();
                let at = at.min(self.comp.layers.len() - 1);
                r.json(&json!({ "layer": at + 1 }))
            }
            ("POST", "columns/add") => {
                let at = index(&body, "position").unwrap_or(self.comp.columns.len());
                let at = at.min(self.comp.columns.len());
                self.apply_grid(GridAction::InsertColumn(at));
                self.changed();
                r.json(&json!({ "column": at + 1 }))
            }
            ("POST", "layers/remove") => {
                let Some(li) = index(&body, "layer").filter(|&l| l < self.comp.layers.len()) else {
                    return not_found(r, format!("there are {} layers", self.comp.layers.len()));
                };
                if self.comp.layers.len() <= 1 {
                    return bad(r, "the last layer can't be removed");
                }
                self.apply_grid(GridAction::RemoveLayer(li));
                self.changed();
                done(r)
            }
            ("POST", "columns/remove") => {
                let Some(ci) = index(&body, "column").filter(|&c| c < self.comp.columns.len()) else {
                    return not_found(r, format!("there are {} columns", self.comp.columns.len()));
                };
                if self.comp.columns.len() <= 1 {
                    return bad(r, "the last column can't be removed");
                }
                self.apply_grid(GridAction::RemoveColumn(ci));
                self.changed();
                done(r)
            }
            ("GET", "audio-effects") => {
                let names: Vec<&str> = lavmfx_core::audiofx::AUDIO_EFFECTS.iter().map(|s| s.name).collect();
                r.json(&names)
            }
            ("POST", "audio-effects/add") => {
                let sel = self.control_selection();
                let Some(t) = body
                    .get("target")
                    .and_then(J::as_str)
                    .and_then(|a| control::fx_target(a, &sel))
                else {
                    return bad(r, TARGET_HELP);
                };
                let Some(name) = body.get("effect").and_then(J::as_str) else {
                    return bad(r, "effect name missing (GET /api/v1/lavmfx/audio-effects lists them)");
                };
                if self.comp.audio_effects(t).is_none() {
                    return not_found(r, "that target has no audio track (an empty or video-only clip?)");
                }
                let Some(i) = self.comp.add_audio_effect(t, name, index(&body, "position")) else {
                    return not_found(r, format!("no audio effect named {name:?}"));
                };
                self.changed();
                let address = control::audio_effect_address(&self.comp, t, i);
                r.json(&json!({ "index": i + 1, "address": address }))
            }
            ("POST", "audio-effects/remove") => {
                let sel = self.control_selection();
                let Some(t) = body
                    .get("target")
                    .and_then(J::as_str)
                    .and_then(|a| control::fx_target(a, &sel))
                else {
                    return bad(r, TARGET_HELP);
                };
                let Some(i) = index(&body, "index") else {
                    return bad(r, "index must be a 1-based effect position");
                };
                if self.comp.remove_audio_effect(t, i) {
                    self.changed();
                    done(r)
                } else {
                    not_found(r, "no such audio effect")
                }
            }
            ("GET", "outputs") => {
                let v = self.outputs_json();
                r.json(&v)
            }
            ("POST", "outputs/set") => self.api_set_outputs(r, &body),
            ("POST", "snapshot") => self.api_snapshot(r, &body),
            ("GET", "timeline") => {
                let mut v = lavmfx_core::timeline_api::view(&self.comp);
                v["playing"] = json!(self.tl_run.playing());
                v["time"] = json!(self.tl_run.transport.time);
                v["rendering"] = self.show_render.as_ref().map_or(J::Null, |s| json!(s.progress()));
                r.json(&v)
            }
            ("POST", "timeline/render") => {
                if self.show_rendering() {
                    return bad(r, "the show is already rendering");
                }
                self.start_show_render();
                match &self.show_render {
                    Some(_) => r.json(&json!({ "rendering": true })),
                    None => bad(r, self.status.clone()),
                }
            }
            ("POST", "timeline/play") => {
                if self.comp.timeline.is_empty() {
                    return bad(r, "the timeline is empty");
                }
                self.timeline_play();
                done(r)
            }
            ("POST", "timeline/stop") => {
                self.timeline_stop();
                done(r)
            }
            ("POST", "timeline/seek") => match body.get("time").and_then(J::as_f64).filter(|t| t.is_finite()) {
                Some(t) => {
                    self.timeline_seek(t.max(0.0));
                    done(r)
                }
                None => bad(r, "'time' (show seconds) is needed"),
            },
            ("POST", p) if p.starts_with("timeline/") => {
                match lavmfx_core::timeline_api::edit(&mut self.comp, &p["timeline/".len()..], &body) {
                    Ok(v) => {
                        self.changed();
                        r.json(&v)
                    }
                    Err((code, msg)) => r.respond(code, "text/plain", msg.into_bytes()),
                }
            }
            ("GET", "signals") => r.json(&lavmfx_core::signal::api::view(&self.comp.signals)),
            ("GET", "senders") => r.json(&lavmfx_core::signal::api::senders_view(&self.comp)),
            ("POST", p) if p.starts_with("signals/") => {
                let sel = self.control_selection();
                match lavmfx_core::signal::api::edit(&mut self.comp, &sel, &p["signals/".len()..], &body) {
                    Ok(v) => {
                        self.changed();
                        r.json(&v)
                    }
                    Err((code, msg)) => r.respond(code, "text/plain", msg.into_bytes()),
                }
            }
            ("GET", "bins") => {
                let playing = self.bin_clips_playing();
                r.json(&lavmfx_core::bin_api::view(
                    &self.comp,
                    self.bin_selected_layer(),
                    &playing,
                ))
            }
            ("POST", "bins/add_files") => self.api_bin_files(r, &body),
            ("POST", p) if p.starts_with("bins/") => {
                let selected = self.bin_selected_layer();
                match lavmfx_core::bin_api::edit(&mut self.comp, selected, &p["bins/".len()..], &body) {
                    Ok(v) => {
                        self.changed();
                        r.json(&v)
                    }
                    Err((code, msg)) => r.respond(code, "text/plain", msg.into_bytes()),
                }
            }
            ("GET", "mixers") => r.json(&lavmfx_core::mixer::view(&self.comp)),
            ("POST", p) if p.starts_with("mixers/") => {
                match lavmfx_core::mixer::edit(&mut self.comp, &p["mixers/".len()..], &body) {
                    Ok(v) => {
                        self.changed();
                        r.json(&v)
                    }
                    Err((code, msg)) => r.respond(code, "text/plain", msg.into_bytes()),
                }
            }
            _ => not_found(r, "unknown lavmfx endpoint"),
        }
    }

    /// `bins/add_files`: media files added at the end of a bin page.
    fn api_bin_files(&mut self, r: HttpRequest, body: &J) {
        use lavmfx_core::bin_api;
        let (bi, page) = match bin_api::bin_index(&self.comp, body)
            .and_then(|bi| Ok((bi, bin_api::page_index(&self.comp.bins[bi], body)?)))
        {
            Ok(x) => x,
            Err((code, msg)) => return r.respond(code, "text/plain", msg.into_bytes()),
        };
        let Some(files) = body
            .get("files")
            .and_then(J::as_array)
            .and_then(|f| f.iter().map(J::as_str).collect::<Option<Vec<_>>>())
        else {
            return bad(r, "'files' (a list of media file paths) is needed");
        };
        let bin_id = self.comp.bins[bi].id;
        let mut slots = Vec::new();
        let mut skipped = Vec::new();
        for f in files {
            let p = Path::new(f);
            let added = p.is_file().then(|| self.add_file_to_bin(bin_id, page, p)).flatten();
            match added.and_then(|id| self.comp.bins[bi].find(id)) {
                Some((_, slot)) => slots.push(slot + 1),
                None => skipped.push(f),
            }
        }
        if !slots.is_empty() {
            self.changed();
        }
        r.json(&json!({ "page": page + 1, "slots": slots, "skipped": skipped }))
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
            "performance": performance(),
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
            if !self.comp.layers[li].clips[ci].load_source(&mut self.comp.ids, s) {
                return bad(
                    r,
                    format!("no source named {s} (GET /api/v1/lavmfx/sources lists them)"),
                );
            }
            true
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

const TARGET_HELP: &str = "target must be /composition, a layer, a clip or a layer group address";

fn conflict(r: HttpRequest) {
    r.respond(
        409,
        "text/plain",
        b"the composition has unsaved changes: save it first, or pass discard_unsaved: true".to_vec(),
    );
}

impl LavmfxApp {
    /// True when the composition has unsaved changes and the request didn't
    /// say to drop them.
    fn refuse_unsaved(&mut self, body: &J) -> bool {
        !body.get("discard_unsaved").and_then(J::as_bool).unwrap_or(false) && self.is_modified()
    }

    fn api_open(&mut self, r: HttpRequest, body: &J) {
        let Some(f) = body.get("file").and_then(J::as_str) else {
            return bad(r, "file (a .lavmfx or .avc path) is required");
        };
        let p = Path::new(f);
        if !p.is_file() {
            return not_found(r, format!("no such file: {f}"));
        }
        if self.refuse_unsaved(body) {
            return conflict(r);
        }
        self.load(p);
        if self.status.starts_with("Open failed") {
            return bad(r, self.status.clone());
        }
        r.json(&json!({ "status": self.status }))
    }

    fn api_save(&mut self, r: HttpRequest, body: &J) {
        let old = self.path.clone();
        if let Some(f) = body.get("file").and_then(J::as_str) {
            let mut p = std::path::PathBuf::from(f);
            if !p.is_absolute() {
                return bad(r, "file must be an absolute path");
            }
            if p.extension().is_none_or(|e| e != lavmfx_project::EXTENSION) {
                p.set_extension(lavmfx_project::EXTENSION);
            }
            let overwrite = body.get("overwrite").and_then(J::as_bool).unwrap_or(false);
            if p.exists() && old.as_ref() != Some(&p) && !overwrite {
                return r.respond(
                    409,
                    "text/plain",
                    format!("{} exists: pass overwrite: true to replace it", p.display()).into_bytes(),
                );
            }
            self.path = Some(p);
        }
        if self.save() {
            let file = self.path.as_ref().map(|p| p.display().to_string());
            r.json(&json!({ "file": file }))
        } else {
            self.path = old;
            bad(r, self.status.clone())
        }
    }

    fn outputs_json(&self) -> J {
        let o = &self.outputs;
        let mode = match o.mode {
            OutputMode::Disabled => json!({ "mode": "disabled" }),
            OutputMode::Fullscreen(d) => json!({ "mode": "fullscreen", "display": d + 1 }),
            OutputMode::Windowed(d) => json!({ "mode": "windowed", "display": d + 1 }),
            OutputMode::Advanced => json!({ "mode": "advanced" }),
        };
        let displays: Vec<J> = o
            .monitors
            .iter()
            .enumerate()
            .map(|(i, m)| json!({ "display": i + 1, "name": m.name, "size": [m.size.0, m.size.1] }))
            .collect();
        let screens: Vec<J> = o
            .setup
            .screens
            .iter()
            .enumerate()
            .map(|(i, sc)| {
                let device = match &sc.device {
                    lavmfx_core::output::Device::Virtual => json!("virtual"),
                    lavmfx_core::output::Device::Window => json!("window"),
                    lavmfx_core::output::Device::Display { index, name } => {
                        json!({ "display": index + 1, "name": name })
                    }
                };
                let slices: Vec<J> = sc
                    .slices
                    .iter()
                    .enumerate()
                    .map(|(j, sl)| json!({ "slice": j + 1, "name": sl.name, "enabled": sl.enabled }))
                    .collect();
                json!({
                    "screen": i + 1,
                    "name": sc.name,
                    "enabled": sc.enabled,
                    "device": device,
                    "size": [sc.width, sc.height],
                    "slices": slices,
                })
            })
            .collect();
        let mut v = mode;
        v["test_card"] = json!(o.test_card);
        v["displays"] = json!(displays);
        v["screens"] = json!(screens);
        v
    }

    fn api_set_outputs(&mut self, r: HttpRequest, body: &J) {
        let display = index(body, "display");
        if let Some(m) = body.get("mode").and_then(J::as_str) {
            let n = self.outputs.monitors.len();
            let need = |d: Option<usize>| d.filter(|&d| d < n.max(1));
            let mode = match m {
                "disabled" => OutputMode::Disabled,
                "advanced" => OutputMode::Advanced,
                "fullscreen" | "windowed" => {
                    let Some(d) = need(display.or(Some(0))) else {
                        return bad(r, format!("display must be 1..{n}"));
                    };
                    if m == "fullscreen" {
                        OutputMode::Fullscreen(d)
                    } else {
                        OutputMode::Windowed(d)
                    }
                }
                _ => return bad(r, "mode must be disabled, fullscreen, windowed or advanced"),
            };
            self.outputs.set_mode(mode);
        }
        if let Some(t) = body.get("test_card").and_then(J::as_bool) {
            self.outputs.test_card = t;
        }
        if let Some(si) = index(body, "screen") {
            let Some(enabled) = body.get("enabled").and_then(J::as_bool) else {
                return bad(r, "give enabled: true / false with screen (and slice)");
            };
            let Some(sc) = self.outputs.setup.screens.get_mut(si) else {
                return not_found(r, "no such screen");
            };
            match index(body, "slice") {
                Some(j) => match sc.slices.get_mut(j) {
                    Some(sl) => sl.enabled = enabled,
                    None => return not_found(r, "no such slice"),
                },
                None => sc.enabled = enabled,
            }
            self.outputs.touch();
        }
        let v = self.outputs_json();
        r.json(&v)
    }

    fn api_snapshot(&mut self, r: HttpRequest, body: &J) {
        let tex = self.compositor.texture();
        let (w, h) = (tex.width(), tex.height());
        let px = lavmfx_render::read_texture(&self.gpu.device, &self.gpu.queue, tex);
        let max_w = body.get("width").and_then(J::as_u64).unwrap_or(512).clamp(16, 3840) as u32;
        let (px, w, h) = downscale(&px, w, h, max_w);
        match lavmfx_media::record::encode_png(w, h, &px) {
            Ok(png) => r.json(&json!({ "width": w, "height": h, "png_base64": base64(&png) })),
            Err(e) => r.respond(500, "text/plain", e.into_bytes()),
        }
    }
}

/// Shrink RGBA pixels to at most `max_w` wide (box filter, aspect kept).
fn downscale(px: &[u8], w: u32, h: u32, max_w: u32) -> (Vec<u8>, u32, u32) {
    if w <= max_w || w == 0 || h == 0 {
        return (px.to_vec(), w, h);
    }
    let nw = max_w;
    let nh = ((h as u64 * nw as u64) / w as u64).max(1) as u32;
    let mut out = vec![0u8; nw as usize * nh as usize * 4];
    for y in 0..nh {
        let (y0, y1) = (y * h / nh, ((y + 1) * h / nh).max(y * h / nh + 1));
        for x in 0..nw {
            let (x0, x1) = (x * w / nw, ((x + 1) * w / nw).max(x * w / nw + 1));
            let mut acc = [0u32; 4];
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let i = (sy as usize * w as usize + sx as usize) * 4;
                    for (a, v) in acc.iter_mut().zip(&px[i..i + 4]) {
                        *a += *v as u32;
                    }
                }
            }
            let n = (y1 - y0) * (x1 - x0);
            let o = (y as usize * nw as usize + x as usize) * 4;
            for (c, a) in out[o..o + 4].iter_mut().zip(acc) {
                *c = (a / n) as u8;
            }
        }
    }
    (out, nw, nh)
}

/// Standard base64 with padding.
fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            if i <= c.len() {
                out.push(T[(n >> shift & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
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

/// Hitches since the app started: steps of the UI frame (which also draws
/// the outputs) slower than `hitch_ms`, and the slowest one.
fn performance() -> J {
    let h = super::prof::hitches();
    json!({
        "hitch_ms": super::prof::HITCH_MS,
        "hitches": h.count,
        "worst_step": h.worst.map(|w| w.0),
        "worst_ms": h.worst.map(|w| (w.1 * 10.0).round() / 10.0),
    })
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
    fn base64_matches_rfc4648() {
        for (i, o) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(i.as_bytes()), o);
        }
    }

    #[test]
    fn downscale_averages() {
        // 4×2: left half black, right half white → 2×1: black, white.
        let mut px = Vec::new();
        for _ in 0..2 {
            for x in 0..4 {
                let v = if x < 2 { 0 } else { 255 };
                px.extend([v, v, v, 255]);
            }
        }
        let (out, w, h) = downscale(&px, 4, 2, 2);
        assert_eq!((w, h), (2, 1));
        assert_eq!(out, [0, 0, 0, 255, 255, 255, 255, 255]);
        let (same, w, h) = downscale(&px, 4, 2, 8);
        assert_eq!((w, h, same.len()), (4, 2, 32));
    }

    #[test]
    fn one_based_index() {
        let b = json!({ "layer": 2, "column": 0 });
        assert_eq!(index(&b, "layer"), Some(1));
        assert_eq!(index(&b, "column"), None);
        assert_eq!(index(&b, "missing"), None);
    }
}

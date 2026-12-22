//! REST view and edits of the Media Bins (`/api/v1/lavmfx/bins/…`), used by
//! the MCP server. Bins are named by number (1-based) or name, pages and
//! slots by number (1-based). A removed clip leaves an empty slot (a gap) so
//! the slots after it keep their numbers, which is what control addresses
//! (`/composition/bins/<b>/clips/<slot>/connect`) point at.
//!
//! | Path | Body | Answer |
//! |---|---|---|
//! | `new` | `{"name"?}` | `{"bin"}` |
//! | `remove` | `{"bin"}` | `{}` (the last bin stays) |
//! | `set` | `{"bin", "name"?, "voice"?, "trigger"?, "layers"?, "auto_eject"?, "preload"?, "click_previews"?, "autopilot"?, "page"?}` | `{}` |
//! | `add_page` | `{"bin", "name"?}` | `{"page"}` |
//! | `remove_page` | `{"bin", "page"}` | `{}` (the last page stays) |
//! | `copy_clip` | `{"bin", "page"?, "layer", "column"}` (a grid clip of the active deck) | `{"page", "slot"}` |
//! | `remove_clips` | `{"bin", "page"?, "slots"}` | `{"removed"}` |
//! | `close_gaps` | `{"bin", "page"?}` | `{"closed"}` |
//!
//! Adding files needs the app (it reads them first): `add_files` is served
//! by the app itself.

use serde_json::{Value as J, json};

use crate::Id;
use crate::bin::{MediaBin, Voice};
use crate::control::norm;
use crate::defaults::CLIP_BEAT_SNAP;
use crate::model::Composition;

/// (HTTP status, message) of a refused request.
pub type ApiError = (u16, String);

fn bad(msg: impl Into<String>) -> ApiError {
    (400, msg.into())
}

fn missing(msg: impl Into<String>) -> ApiError {
    (404, msg.into())
}

/// A positive whole number at `key`, if given.
fn number(body: &J, key: &str) -> Result<Option<usize>, ApiError> {
    match body.get(key) {
        None | Some(J::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .filter(|&n| n >= 1)
            .map(|n| Some(n as usize))
            .ok_or_else(|| bad(format!("'{key}' must be a number from 1"))),
    }
}

fn text<'a>(body: &'a J, key: &str) -> Result<Option<&'a str>, ApiError> {
    match body.get(key) {
        None | Some(J::Null) => Ok(None),
        Some(v) => v.as_str().map(Some).ok_or_else(|| bad(format!("'{key}' must be text"))),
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

/// The bin `body.bin` names (a number from 1, or a name): its index.
pub fn bin_index(comp: &Composition, body: &J) -> Result<usize, ApiError> {
    let i = match body.get("bin") {
        Some(J::String(name)) => comp.bins.iter().position(|b| norm(&b.name) == norm(name)),
        Some(v) => v
            .as_u64()
            .and_then(|n| (n as usize).checked_sub(1))
            .filter(|&i| i < comp.bins.len()),
        None => return Err(bad("'bin' (number or name) is needed")),
    };
    i.ok_or_else(|| missing(format!("no bin {}", body["bin"])))
}

/// `body.page` (from 1) as an index of bin `b`, else the page it shows.
pub fn page_index(b: &MediaBin, body: &J) -> Result<usize, ApiError> {
    match number(body, "page")? {
        Some(p) if p <= b.pages.len() => Ok(p - 1),
        Some(p) => Err(missing(format!("bin {} has no page {p}", b.name))),
        None => Ok(b.page),
    }
}

/// A trigger option by name: the Clip Beat Snap options, "Immediately"
/// ("None") or "Composition" ("Composition Determined").
fn trigger_option(s: &str) -> Option<&'static str> {
    match norm(s).as_str() {
        "immediately" => Some("None"),
        "composition" => Some(CLIP_BEAT_SNAP[0]),
        n => CLIP_BEAT_SNAP.iter().copied().find(|o| norm(o) == n),
    }
}

/// Every bin with its settings and pages; `selected`: the selected layer; `playing`: bin clips playing now.
/// A page's `clips` has one entry per slot, `null` for a gap.
pub fn view(comp: &Composition, selected: Option<Id>, playing: &[Id]) -> J {
    let layer_no = |id: &Id| comp.layers.iter().position(|l| l.id == *id).map(|i| i + 1);
    let bins: Vec<J> = comp
        .bins
        .iter()
        .enumerate()
        .map(|(bi, b)| {
            let pages: Vec<J> = b
                .pages
                .iter()
                .enumerate()
                .map(|(pi, p)| {
                    let clips: Vec<J> = p
                        .clips
                        .iter()
                        .enumerate()
                        .map(|(ci, c)| {
                            if c.is_empty() {
                                return J::Null;
                            }
                            json!({
                                "slot": ci + 1,
                                "name": c.name.value,
                                "file": c.video_path(),
                                "missing": c.is_missing(),
                                "playing": playing.contains(&c.id),
                            })
                        })
                        .collect();
                    json!({ "page": pi + 1, "name": p.name, "folder": p.folder, "clips": clips })
                })
                .collect();
            json!({
                "bin": bi + 1,
                "name": b.name,
                "address": format!("/composition/bins/{}", bi + 1),
                "page": b.page + 1,
                "voice": b.voice.name(),
                "trigger": match b.quantise.as_str() {
                    "None" => "Immediately",
                    q if q == CLIP_BEAT_SNAP[0] => "Composition",
                    q => q,
                },
                "layers": b.targets.iter().filter_map(layer_no).collect::<Vec<_>>(),
                "auto_eject": b.auto_eject,
                "preload": b.preload,
                "click_previews": b.click_previews,
                "autopilot": comp.bin_autopilot(b, selected).name(),
                "pages": pages,
            })
        })
        .collect();
    json!({ "bins": bins })
}

/// Apply edit `what` (see the module table; `selected`: the selected layer,
/// where bins play that aren't fixed to one). Refused requests change nothing.
pub fn edit(comp: &mut Composition, selected: Option<Id>, what: &str, body: &J) -> Result<J, ApiError> {
    if what == "new" {
        let id = comp.add_bin(text(body, "name")?.unwrap_or(""));
        let i = comp.bins.iter().position(|b| b.id == id).unwrap_or(0);
        return Ok(json!({ "bin": i + 1 }));
    }
    let bi = bin_index(comp, body)?;
    match what {
        "remove" => {
            if comp.bins.len() < 2 {
                return Err(bad("the last bin stays"));
            }
            comp.bins.remove(bi);
            Ok(json!({}))
        }
        "set" => set(comp, selected, bi, body).map(|_| json!({})),
        "add_page" => {
            let id = comp.bins[bi].id;
            let p = comp.add_bin_page(id, text(body, "name")?.unwrap_or("")).unwrap_or(0);
            Ok(json!({ "page": p + 1 }))
        }
        "remove_page" => {
            let b = &mut comp.bins[bi];
            let p = number(body, "page")?.ok_or_else(|| bad("'page' is needed"))?;
            if p > b.pages.len() {
                return Err(missing(format!("bin {} has no page {p}", b.name)));
            }
            if !b.remove_page(p - 1) {
                return Err(bad("the last page stays"));
            }
            Ok(json!({}))
        }
        "copy_clip" => {
            let p = page_index(&comp.bins[bi], body)?;
            let (l, c) = match (number(body, "layer")?, number(body, "column")?) {
                (Some(l), Some(c)) => (l - 1, c - 1),
                _ => return Err(bad("'layer' and 'column' are needed")),
            };
            let clip = comp
                .layers
                .get(l)
                .and_then(|x| x.clips.get(c))
                .filter(|c| !c.is_empty())
                .cloned()
                .ok_or_else(|| missing(format!("no clip at layer {}, column {}", l + 1, c + 1)))?;
            let id = comp.bins[bi].id;
            let (p, slot) = comp
                .insert_bin_copy(id, p, usize::MAX, &clip)
                .ok_or_else(|| bad("can't add the clip"))?;
            Ok(json!({ "page": p + 1, "slot": slot + 1 }))
        }
        "remove_clips" => {
            let p = page_index(&comp.bins[bi], body)?;
            let slots: Vec<usize> = body
                .get("slots")
                .and_then(J::as_array)
                .ok_or_else(|| bad("'slots' (a list of slot numbers) is needed"))?
                .iter()
                .map(|v| v.as_u64().filter(|&n| n >= 1).map(|n| n as usize - 1))
                .collect::<Option<_>>()
                .ok_or_else(|| bad("'slots' must be numbers from 1"))?;
            let page = &comp.bins[bi].pages[p];
            let ids: Vec<Id> = slots.iter().filter_map(|&s| page.clips.get(s)).map(|c| c.id).collect();
            let n = comp.bins[bi].remove_leaving_gaps(&mut comp.ids, p, &ids);
            Ok(json!({ "removed": n }))
        }
        "close_gaps" => {
            let p = page_index(&comp.bins[bi], body)?;
            Ok(json!({ "closed": comp.bins[bi].close_all_gaps(p) }))
        }
        _ => Err(missing(format!(
            "unknown bin edit '{what}' (new, remove, set, add_page, remove_page, add_files, copy_clip, \
             remove_clips, close_gaps)"
        ))),
    }
}

/// `set`: checks everything first, then changes.
fn set(comp: &mut Composition, selected: Option<Id>, bi: usize, body: &J) -> Result<(), ApiError> {
    let name = text(body, "name")?.map(str::trim).filter(|n| !n.is_empty());
    let voice = match text(body, "voice")? {
        Some(v) => {
            Some(Voice::from_name(v).ok_or_else(|| bad(format!("no voice '{v}' (Selected, Mono, Cycle, Poly)")))?)
        }
        None => None,
    };
    let trigger = match text(body, "trigger")? {
        Some(t) => Some(trigger_option(t).ok_or_else(|| {
            bad(format!(
                "no trigger '{t}' (Immediately, Composition, {})",
                CLIP_BEAT_SNAP[2..].join(", ")
            ))
        })?),
        None => None,
    };
    let layers = match body.get("layers") {
        None | Some(J::Null) => None,
        Some(v) => {
            let list = v
                .as_array()
                .ok_or_else(|| bad("'layers' must be a list of layer numbers"))?;
            let mut ids = Vec::new();
            for n in list {
                let id = n
                    .as_u64()
                    .and_then(|n| (n as usize).checked_sub(1))
                    .and_then(|i| comp.layers.get(i))
                    .map(|l| l.id)
                    .ok_or_else(|| missing(format!("no layer {n}")))?;
                ids.push(id);
            }
            Some(ids)
        }
    };
    let page = match number(body, "page")? {
        Some(p) if p <= comp.bins[bi].pages.len() => Some(p - 1),
        Some(p) => return Err(missing(format!("no page {p}"))),
        None => None,
    };
    let (eject, preload) = (flag(body, "auto_eject")?, flag(body, "preload")?);
    let click_previews = flag(body, "click_previews")?;
    let autopilot = match text(body, "autopilot")? {
        Some(a) => Some(
            crate::bin::BinAutoPilot::from_name(a)
                .ok_or_else(|| bad(format!("no autopilot '{a}' (Off, Next, Previous, Random)")))?,
        ),
        None => None,
    };
    let b = &mut comp.bins[bi];
    if let Some(n) = name {
        b.name = n.to_string();
    }
    if let Some(v) = voice {
        b.voice = v;
    }
    if let Some(t) = trigger {
        b.set_quantise(t);
    }
    if let Some(l) = layers {
        b.set_targets(&l);
    }
    if let Some(p) = page {
        b.set_page(p);
    }
    if let Some(e) = eject {
        b.auto_eject = e;
    }
    if let Some(p) = preload {
        b.preload = p;
    }
    if let Some(c) = click_previews {
        b.click_previews = c;
    }
    if let Some(a) = autopilot {
        let id = b.id;
        comp.set_bin_autopilot(id, selected, a);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comp() -> Composition {
        let mut c = Composition::new("T", 2, 2);
        c.layers[0].clips[0].load_source(&mut c.ids, "Solid Color");
        c.add_bin("");
        c
    }

    #[test]
    fn edits_and_view() {
        let mut c = comp();
        assert_eq!(
            edit(&mut c, None, "new", &json!({ "name": "Loops" })).unwrap(),
            json!({ "bin": 2 })
        );
        let b = json!({ "bin": "loops" });
        assert_eq!(
            edit(&mut c, None, "add_page", &json!({ "bin": 2, "name": "B" })).unwrap()["page"],
            2
        );
        for _ in 0..3 {
            edit(&mut c, None, "copy_clip", &json!({ "bin": 2, "layer": 1, "column": 1 })).unwrap();
        }
        assert_eq!(
            edit(&mut c, None, "copy_clip", &json!({ "bin": 2, "layer": 2, "column": 1 }))
                .unwrap_err()
                .0,
            404,
            "an empty slot"
        );
        assert_eq!(
            edit(&mut c, None, "remove_clips", &json!({ "bin": 2, "slots": [2] })).unwrap()["removed"],
            1
        );
        edit(
            &mut c,
            None,
            "set",
            &json!({ "bin": 2, "voice": "poly", "trigger": "Immediately", "layers": [2, 1], "page": 2, "autopilot": "random", "click_previews": true }),
        )
        .unwrap();
        let v = view(&c, None, &[c.bins[1].pages[0].clips[0].id]);
        let bin = &v["bins"][1];
        assert_eq!(bin["name"], "Loops");
        assert_eq!(bin["voice"], "Poly");
        assert_eq!(bin["autopilot"], "Random");
        assert!(c.layers.iter().all(|l| l.autopilot_step().is_some()), "its layers'");
        assert_eq!(bin["trigger"], "Immediately");
        assert_eq!(bin["layers"], json!([2, 1]));
        assert_eq!(bin["page"], 2);
        assert_eq!(bin["click_previews"], true);
        let clips = &bin["pages"][0]["clips"];
        assert_eq!(clips[0]["playing"], true);
        assert!(clips[1].is_null(), "a gap keeps slot 3 as slot 3");
        assert_eq!(clips[2]["slot"], 3);
        assert_eq!(
            edit(&mut c, None, "close_gaps", &json!({ "bin": 2, "page": 1 })).unwrap()["closed"],
            1
        );
        // Refused requests change nothing.
        let before = serde_json::to_value(&c).unwrap();
        for (what, body) in [
            ("set", json!({ "bin": 2, "name": "X", "voice": "loud" })),
            ("set", json!({ "bin": 2, "name": "X", "layers": [9] })),
            ("set", json!({ "bin": 2, "trigger": "sometimes" })),
            ("remove_page", json!({ "bin": 2, "page": 3 })),
            ("remove_clips", json!({ "bin": 2, "slots": [0] })),
            ("zap", b.clone()),
            ("add_page", json!({ "bin": 7 })),
            ("add_page", json!({})),
        ] {
            assert!(edit(&mut c, None, what, &body).is_err(), "{what} {body}");
        }
        assert_eq!(serde_json::to_value(&c).unwrap(), before);
        assert!(edit(&mut c, None, "remove", &b).is_ok());
        assert_eq!(
            edit(&mut c, None, "remove", &json!({ "bin": 1 })).unwrap_err().1,
            "the last bin stays"
        );
    }
}

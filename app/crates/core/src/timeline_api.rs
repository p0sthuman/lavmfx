//! REST edits of the show timeline (`/api/v1/lavmfx/timeline/…`): request
//! bodies (JSON) to [`crate::timeline`] edits. Tracks, layers, columns and
//! parameter cues count from 1 here, as in control addresses; clips, marks
//! and lanes are named by their ids. Transport (play / stop / seek) is the
//! app's, not handled here.

use serde_json::{Value as J, json};

use crate::model::Composition;
use crate::showcues::{CueValue, Curve};
use crate::timeline::{Region, TimeSource, TlClip, TlSource};

/// (HTTP status, message) of a refused request.
pub type ApiError = (u16, String);

fn bad(msg: impl Into<String>) -> ApiError {
    (400, msg.into())
}

fn missing(msg: impl Into<String>) -> ApiError {
    (404, msg.into())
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

/// A 1-based number → 0-based index.
fn index(body: &J, key: &str) -> Result<Option<usize>, ApiError> {
    match body.get(key) {
        None | Some(J::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .filter(|&n| n > 0)
            .map(|n| Some(n as usize - 1))
            .ok_or_else(|| bad(format!("'{key}' must be a whole number from 1"))),
    }
}

fn id(body: &J, key: &str) -> Result<u64, ApiError> {
    body.get(key)
        .and_then(J::as_u64)
        .ok_or_else(|| bad(format!("'{key}' (an id) is needed")))
}

fn track_of(comp: &Composition, body: &J) -> Result<usize, ApiError> {
    let t = index(body, "track")?.ok_or_else(|| bad("'track' (1-based) is needed"))?;
    if t >= comp.timeline.tracks.len() {
        return Err(missing(format!("no track {}", t + 1)));
    }
    Ok(t)
}

fn lane_of(comp: &Composition, body: &J) -> Result<usize, ApiError> {
    let l = index(body, "lane")?.ok_or_else(|| bad("'lane' (1-based) is needed"))?;
    if l >= comp.timeline.lanes.len() {
        return Err(missing(format!("no lane {}", l + 1)));
    }
    Ok(l)
}

/// Layer id of a 1-based `layer` (None: not given; Some(None): null = no layer).
fn layer_of(comp: &Composition, body: &J) -> Result<Option<Option<crate::Id>>, ApiError> {
    match body.get("layer") {
        None => Ok(None),
        Some(J::Null) => Ok(Some(None)),
        Some(_) => {
            let l = index(body, "layer")?.unwrap_or_default();
            let layer = comp
                .layers
                .get(l)
                .ok_or_else(|| missing(format!("no layer {}", l + 1)))?;
            Ok(Some(Some(layer.id)))
        }
    }
}

/// The source of a new clip: `file`, `source` (generator name) or `grid`
/// (`{"layer": n, "column": n}` of the active deck).
fn source_of(comp: &Composition, body: &J) -> Result<(TlSource, f64), ApiError> {
    let given = ["file", "source", "grid"]
        .iter()
        .filter(|k| body.get(**k).is_some())
        .count();
    if given != 1 {
        return Err(bad("give one of 'file', 'source' or 'grid'"));
    }
    if let Some(f) = text(body, "file")? {
        return Ok((TlSource::File(f.to_owned()), 10.0));
    }
    if let Some(s) = text(body, "source")? {
        return Ok((TlSource::Generator(s.to_owned()), 10.0));
    }
    let g = &body["grid"];
    let (l, c) = (index(g, "layer")?, index(g, "column")?);
    let (Some(l), Some(c)) = (l, c) else {
        return Err(bad("'grid' needs 'layer' and 'column' (1-based)"));
    };
    let clip = comp
        .layers
        .get(l)
        .and_then(|x| x.clips.get(c))
        .filter(|x| x.video_path().is_some() || x.source().is_some())
        .ok_or_else(|| missing(format!("no clip at layer {} column {}", l + 1, c + 1)))?;
    let secs = clip.file_seconds();
    let len = if clip.source().is_some() || secs <= 0.0 {
        10.0
    } else {
        secs
    };
    Ok((TlSource::Grid(clip.id), len))
}

/// Clip fields from a body onto `c` (only those given).
fn clip_fields(c: &mut TlClip, body: &J) -> Result<(), ApiError> {
    if let Some(v) = num(body, "start")? {
        c.start = v.max(0.0);
    }
    if let Some(v) = num(body, "length")? {
        c.length = v.max(crate::timeline::MIN_CLIP_SECS);
    }
    if let Some(v) = num(body, "in_point")? {
        c.in_point = v.max(0.0);
    }
    if let Some(v) = num(body, "speed")? {
        c.speed = v.clamp(crate::timeline::MIN_SPEED, crate::timeline::MAX_SPEED);
    }
    if let Some(v) = num(body, "fade_in")? {
        c.fade_in = v.max(0.0);
    }
    if let Some(v) = num(body, "fade_out")? {
        c.fade_out = v.max(0.0);
    }
    if let Some(v) = text(body, "name")? {
        c.name = v.to_owned();
    }
    Ok(())
}

fn curve_of(body: &J) -> Result<Curve, ApiError> {
    match text(body, "curve")? {
        None => Ok(Curve::Linear),
        Some(n) => Curve::ALL
            .iter()
            .find(|(_, name)| name.eq_ignore_ascii_case(n) || name.replace(' ', "").eq_ignore_ascii_case(n))
            .map(|(c, _)| *c)
            .ok_or_else(|| bad("'curve' is Linear, Smooth, Ease In or Ease Out")),
    }
}

/// A key value: number = range position 0..1 (or, for `int: true`, a
/// choice index), true / false, or text.
fn key_value(body: &J) -> Result<CueValue, ApiError> {
    match body.get("value") {
        Some(J::Bool(b)) => Ok(CueValue::Bool(*b)),
        Some(J::String(s)) => Ok(CueValue::Text(s.clone())),
        Some(J::Number(n)) if body.get("int").and_then(J::as_bool) == Some(true) => n
            .as_i64()
            .map(CueValue::Int)
            .ok_or_else(|| bad("'value' must be a whole number with 'int'")),
        Some(J::Number(n)) => Ok(CueValue::Float(n.as_f64().unwrap_or(0.0).clamp(0.0, 1.0))),
        _ => Err(bad(
            "'value' is needed: 0..1 for range parameters, true / false, or text",
        )),
    }
}

/// The timeline as the API shows it: the saved model plus 1-based layer
/// numbers on tracks and cue numbers / names on marks.
pub fn view(comp: &Composition) -> J {
    let mut v = serde_json::to_value(&comp.timeline).unwrap_or_default();
    // Every field, even the ones the file leaves out when empty.
    for k in ["tracks", "marks", "lanes"] {
        if v.get(k).is_none() {
            v[k] = json!([]);
        }
    }
    if v.get("region").is_none() {
        v["region"] = J::Null;
    }
    let layer_no = |id: Option<crate::Id>| {
        id.and_then(|id| comp.layers.iter().position(|l| l.id == id))
            .map_or(J::Null, |i| json!(i + 1))
    };
    if let Some(tracks) = v.get_mut("tracks").and_then(J::as_array_mut) {
        for (t, tr) in tracks.iter_mut().zip(&comp.timeline.tracks) {
            t["layer"] = layer_no(tr.layer);
        }
    }
    if let Some(marks) = v.get_mut("marks").and_then(J::as_array_mut) {
        for (j, m) in marks.iter_mut().zip(&comp.timeline.marks) {
            match comp.cuelist.index_of(m.cue) {
                Some(i) => {
                    j["cue"] = json!(i + 1);
                    j["cue_name"] = json!(comp.cuelist.cues[i].name);
                }
                None => j["cue"] = J::Null,
            }
        }
    }
    v["end"] = json!(comp.timeline.end());
    v
}

/// Apply one edit (`path` below `timeline/`); the answer's JSON.
pub fn edit(comp: &mut Composition, path: &str, body: &J) -> Result<J, ApiError> {
    match path {
        "set" => {
            let tl = &mut comp.timeline;
            if let Some(s) = text(body, "source")? {
                tl.source = match s.to_ascii_lowercase().as_str() {
                    "internal" => TimeSource::Internal,
                    "smpte" => TimeSource::Smpte,
                    "beats" | "link" => TimeSource::Beats,
                    _ => return Err(bad("'source' is internal, smpte or beats")),
                };
            }
            if let Some(o) = num(body, "offset")? {
                tl.offset = o;
            }
            if let Some(l) = flag(body, "looping")? {
                tl.looping = l;
            }
            match body.get("region") {
                None => {}
                Some(J::Null) => tl.region = None,
                Some(r) => {
                    let (Some(a), Some(b)) = (num(r, "start")?, num(r, "end")?) else {
                        return Err(bad("'region' needs 'start' and 'end'"));
                    };
                    if b - a < crate::timeline::MIN_CLIP_SECS || a < 0.0 {
                        return Err(bad("'region' must start at 0 or later and end after its start"));
                    }
                    tl.region = Some(Region { start: a, end: b });
                }
            }
            Ok(json!({ "ok": true }))
        }
        "tracks/add" => {
            let layer = layer_of(comp, body)?.flatten();
            let t = comp.timeline.add_track(layer);
            if let Some(n) = text(body, "name")? {
                comp.timeline.tracks[t].name = n.to_owned();
            }
            Ok(json!({ "track": t + 1 }))
        }
        "tracks/set" => {
            let t = track_of(comp, body)?;
            let layer = layer_of(comp, body)?;
            let tr = &mut comp.timeline.tracks[t];
            if let Some(l) = layer {
                tr.layer = l;
            }
            if let Some(n) = text(body, "name")? {
                tr.name = n.to_owned();
            }
            if let Some(m) = flag(body, "mute")? {
                tr.mute = m;
            }
            Ok(json!({ "ok": true }))
        }
        "tracks/remove" => {
            let t = track_of(comp, body)?;
            comp.timeline.tracks.remove(t);
            Ok(json!({ "ok": true }))
        }
        "clips/add" => {
            let t = track_of(comp, body)?;
            let (source, length) = source_of(comp, body)?;
            let mut c = TlClip {
                source,
                length,
                ..TlClip::default()
            };
            clip_fields(&mut c, body)?;
            let (_, cid) = comp.timeline.add_clip(t, c).ok_or_else(|| missing("no such track"))?;
            Ok(json!({ "id": cid }))
        }
        "clips/set" => {
            let cid = id(body, "id")?;
            let (t, c) = comp
                .timeline
                .find_clip(cid)
                .ok_or_else(|| missing(format!("no clip {cid}")))?;
            let mut clip = comp.timeline.tracks[t].clips[c].clone();
            clip_fields(&mut clip, body)?;
            let to = match index(body, "track")? {
                Some(to) if to >= comp.timeline.tracks.len() => return Err(missing(format!("no track {}", to + 1))),
                Some(to) => to,
                None => t,
            };
            comp.timeline.tracks[t].clips[c] = TlClip {
                start: comp.timeline.tracks[t].clips[c].start,
                ..clip.clone()
            };
            comp.timeline.move_to_track(cid, to, clip.start);
            Ok(json!({ "ok": true }))
        }
        "clips/remove" => {
            let cid = id(body, "id")?;
            comp.timeline
                .remove_clip(cid)
                .ok_or_else(|| missing(format!("no clip {cid}")))?;
            Ok(json!({ "ok": true }))
        }
        "clips/split" => {
            let cid = id(body, "id")?;
            let at = num(body, "time")?.ok_or_else(|| bad("'time' (show seconds) is needed"))?;
            let (t, c) = comp
                .timeline
                .find_clip(cid)
                .ok_or_else(|| missing(format!("no clip {cid}")))?;
            let r = comp
                .timeline
                .split(t, c, at)
                .ok_or_else(|| bad("'time' is outside the clip or too close to its edges"))?;
            Ok(json!({ "id": comp.timeline.tracks[t].clips[r].id }))
        }
        "marks/add" => {
            let at = num(body, "time")?.ok_or_else(|| bad("'time' (show seconds) is needed"))?;
            let n = index(body, "cue")?.ok_or_else(|| bad("'cue' (1-based parameter cue) is needed"))?;
            let cue = comp
                .cuelist
                .cues
                .get(n)
                .ok_or_else(|| missing(format!("no parameter cue {}", n + 1)))?
                .id;
            Ok(json!({ "id": comp.timeline.add_mark(at, cue) }))
        }
        "marks/remove" => {
            let mid = id(body, "id")?;
            if !comp.timeline.remove_mark(mid) {
                return Err(missing(format!("no mark {mid}")));
            }
            Ok(json!({ "ok": true }))
        }
        "lanes/add" => {
            let a = text(body, "address")?.ok_or_else(|| bad("'address' is needed"))?;
            if !a.starts_with("/composition") {
                return Err(bad("'address' must start with /composition"));
            }
            Ok(json!({ "lane": comp.timeline.add_lane(a) + 1 }))
        }
        "lanes/set" => {
            let l = lane_of(comp, body)?;
            if let Some(m) = flag(body, "mute")? {
                comp.timeline.lanes[l].mute = m;
            }
            Ok(json!({ "ok": true }))
        }
        "lanes/remove" => {
            let l = lane_of(comp, body)?;
            comp.timeline.lanes.remove(l);
            Ok(json!({ "ok": true }))
        }
        "lanes/keys/add" => {
            let l = lane_of(comp, body)?;
            let at = num(body, "time")?.ok_or_else(|| bad("'time' (show seconds) is needed"))?;
            let v = key_value(body)?;
            let curve = curve_of(body)?;
            let k = comp.timeline.lanes[l].add_key(at, v, curve);
            Ok(json!({ "key": k + 1 }))
        }
        "lanes/keys/remove" => {
            let l = lane_of(comp, body)?;
            let at = num(body, "time")?.ok_or_else(|| bad("'time' of the key is needed"))?;
            let keys = &mut comp.timeline.lanes[l].keys;
            let n = keys.len();
            keys.retain(|k| (k.time - at).abs() >= crate::timeline::SAME_KEY_SECS);
            if keys.len() == n {
                return Err(missing(format!("no key at {at} s")));
            }
            Ok(json!({ "ok": true }))
        }
        _ => Err(missing("unknown timeline endpoint")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comp() -> Composition {
        let mut c = Composition::new("T", 2, 2);
        c.cuelist.add(Vec::new());
        c
    }

    fn ok(c: &mut Composition, path: &str, body: J) -> J {
        edit(c, path, &body).unwrap_or_else(|e| panic!("{path} {body}: {e:?}"))
    }

    #[test]
    fn build_a_show() {
        let mut c = comp();
        assert_eq!(
            ok(&mut c, "tracks/add", json!({ "layer": 2, "name": "Main" }))["track"],
            1
        );
        let a = ok(
            &mut c,
            "clips/add",
            json!({ "track": 1, "file": "/v/a.mp4", "start": 2, "length": 5, "fade_in": 1 }),
        )["id"]
            .as_u64()
            .unwrap();
        let g = ok(
            &mut c,
            "clips/add",
            json!({ "track": 1, "source": "Gradient", "start": 6 }),
        )["id"]
            .as_u64()
            .unwrap();
        ok(&mut c, "clips/set", json!({ "id": g, "length": 3, "speed": 2 }));
        let m = ok(&mut c, "marks/add", json!({ "time": 4, "cue": 1 }))["id"]
            .as_u64()
            .unwrap();
        assert_eq!(
            ok(&mut c, "lanes/add", json!({ "address": "/composition/master" }))["lane"],
            1
        );
        ok(&mut c, "lanes/keys/add", json!({ "lane": 1, "time": 0, "value": 1.0 }));
        ok(
            &mut c,
            "lanes/keys/add",
            json!({ "lane": 1, "time": 8, "value": 0.25, "curve": "ease in" }),
        );
        ok(
            &mut c,
            "set",
            json!({ "source": "smpte", "offset": 3600, "looping": true, "region": { "start": 2, "end": 9 } }),
        );

        let tl = &c.timeline;
        assert_eq!(tl.tracks[0].name, "Main");
        assert_eq!(tl.tracks[0].layer, Some(c.layers[1].id));
        let ca = tl.clip(a).unwrap();
        assert_eq!((ca.start, ca.length, ca.fade_in), (2.0, 5.0, 1.0));
        assert_eq!(tl.clip(g).map(|x| (x.length, x.speed)), Some((3.0, 2.0)));
        assert_eq!(tl.lanes[0].keys[1].curve, Curve::EaseIn);
        assert_eq!(tl.source, TimeSource::Smpte);
        assert!(tl.looping && tl.region == Some(Region { start: 2.0, end: 9.0 }));

        let v = view(&c);
        assert_eq!(v["tracks"][0]["layer"], 2, "1-based layer numbers");
        assert_eq!(v["marks"][0]["cue"], 1);
        assert_eq!(v["marks"][0]["cue_name"], "Cue 1");
        assert_eq!(v["end"], 9.0);
        assert!(v.get("staged").is_none());
        let empty = view(&comp());
        assert!(empty["lanes"].is_array() && empty["marks"].is_array() && empty["region"].is_null());

        // Split, move to another track, remove.
        let r = ok(&mut c, "clips/split", json!({ "id": a, "time": 4 }))["id"]
            .as_u64()
            .unwrap();
        ok(&mut c, "tracks/add", json!({}));
        ok(&mut c, "clips/set", json!({ "id": r, "track": 2, "start": 20 }));
        assert_eq!(c.timeline.find_clip(r), Some((1, 0)));
        assert_eq!(c.timeline.clip(r).unwrap().start, 20.0);
        ok(&mut c, "clips/remove", json!({ "id": r }));
        ok(&mut c, "marks/remove", json!({ "id": m }));
        ok(&mut c, "lanes/keys/remove", json!({ "lane": 1, "time": 8 }));
        assert_eq!(c.timeline.lanes[0].keys.len(), 1);
        ok(&mut c, "tracks/set", json!({ "track": 1, "layer": null, "mute": true }));
        assert_eq!(c.timeline.tracks[0].layer, None);
        ok(&mut c, "tracks/remove", json!({ "track": 2 }));
        assert_eq!(c.timeline.tracks.len(), 1);
    }

    #[test]
    fn grid_clips_and_key_kinds() {
        let mut c = comp();
        c.layers[0].clips[1].load_source(&mut c.ids, "Gradient");
        ok(&mut c, "tracks/add", json!({ "layer": 1 }));
        let gid = ok(
            &mut c,
            "clips/add",
            json!({ "track": 1, "grid": { "layer": 1, "column": 2 } }),
        )["id"]
            .as_u64()
            .unwrap();
        assert_eq!(
            c.timeline.clip(gid).map(|x| x.source.clone()),
            Some(TlSource::Grid(c.layers[0].clips[1].id))
        );
        ok(
            &mut c,
            "lanes/add",
            json!({ "address": "/composition/layers/1/bypassed" }),
        );
        ok(&mut c, "lanes/keys/add", json!({ "lane": 1, "time": 1, "value": true }));
        ok(
            &mut c,
            "lanes/keys/add",
            json!({ "lane": 1, "time": 2, "value": 3, "int": true }),
        );
        ok(&mut c, "lanes/keys/add", json!({ "lane": 1, "time": 3, "value": "x" }));
        let vals: Vec<_> = c.timeline.lanes[0].keys.iter().map(|k| k.value.clone()).collect();
        assert_eq!(
            vals,
            [CueValue::Bool(true), CueValue::Int(3), CueValue::Text("x".into())]
        );
    }

    #[test]
    fn refusals() {
        let mut c = comp();
        let err = |c: &mut Composition, p: &str, b: J| edit(c, p, &b).unwrap_err().0;
        assert_eq!(
            err(&mut c, "clips/add", json!({ "track": 1, "file": "a" })),
            404,
            "no track yet"
        );
        ok(&mut c, "tracks/add", json!({}));
        assert_eq!(err(&mut c, "clips/add", json!({ "track": 1 })), 400, "no source");
        assert_eq!(
            err(&mut c, "clips/add", json!({ "track": 1, "file": "a", "source": "b" })),
            400
        );
        assert_eq!(
            err(
                &mut c,
                "clips/add",
                json!({ "track": 1, "grid": { "layer": 1, "column": 1 } })
            ),
            404,
            "empty slot"
        );
        assert_eq!(err(&mut c, "clips/add", json!({ "track": 0, "file": "a" })), 400);
        assert_eq!(err(&mut c, "clips/set", json!({ "id": 99 })), 404);
        assert_eq!(err(&mut c, "tracks/add", json!({ "layer": 9 })), 404);
        assert_eq!(err(&mut c, "marks/add", json!({ "time": 1, "cue": 5 })), 404);
        assert_eq!(err(&mut c, "lanes/add", json!({ "address": "master" })), 400);
        assert_eq!(err(&mut c, "set", json!({ "source": "radio" })), 400);
        assert_eq!(err(&mut c, "set", json!({ "region": { "start": 5, "end": 2 } })), 400);
        assert_eq!(
            err(&mut c, "clips/add", json!({ "track": 1, "file": "a", "start": "soon" })),
            400
        );
        assert_eq!(err(&mut c, "nope", json!({})), 404);
    }
}

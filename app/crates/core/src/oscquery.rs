//! OSC Query: the composition's OSC addresses as a JSON tree, so OSC
//! controllers can discover what there is to control (served by the
//! webserver at `/`; see the OSC Query proposal for the format).
//!
//! Each node has `FULL_PATH` and either `CONTENTS` (children by name) or the
//! method attributes: `TYPE` (OSC type tags), `VALUE`, `RANGE`, `ACCESS`
//! (1 read, 2 write, 3 both) and `DESCRIPTION`. Values are given the way
//! OSC sets them here: range parameters as 0..1 over their range, choices by
//! index (see [`crate::control`]).

use serde_json::{Map, Value as J, json};

use crate::control::{self, norm};
use crate::model::Composition;

const READ_WRITE: u8 = 3;
const WRITE: u8 = 2;

/// The whole tree (active deck).
pub fn tree(comp: &Composition) -> J {
    let mut root = container("/");
    let mut c = comp.clone();
    c.decks.clear();
    if let Ok(v) = serde_json::to_value(&c) {
        control::walk_params(&v, "/composition".to_owned(), &mut |path, p| {
            if let Some(leaf) = param_node(&path, p) {
                insert(&mut root, &path, leaf);
            }
        });
    }
    let action = |root: &mut J, path: String, what: &str| {
        let leaf = json!({
            "FULL_PATH": path,
            "TYPE": "i",
            "ACCESS": WRITE,
            "RANGE": [{"MIN": 0, "MAX": 1}],
            "DESCRIPTION": what,
        });
        insert(root, &path, leaf);
    };
    for (seg, what) in [
        ("connectprevcolumn", "Launch the previous column"),
        ("connectnextcolumn", "Launch the next column"),
        ("disconnectall", "Stop every layer"),
        ("selectprevdeck", "Previous deck"),
        ("selectnextdeck", "Next deck"),
        ("tempocontroller/tempotap", "Tap tempo"),
        ("tempocontroller/resync", "Resync the beat"),
        ("cuelist/go", "Recall the next parameter cue"),
        ("cuelist/back", "Recall the previous parameter cue"),
        ("timeline/play", "Play the timeline"),
        ("timeline/stop", "Stop the timeline"),
        ("timeline/toggle", "Play / stop the timeline"),
        ("timeline/restart", "Timeline back to the start"),
        ("timeline/loop", "Timeline loop region on / off"),
    ] {
        action(&mut root, format!("/composition/{seg}"), what);
    }
    for (i, cue) in comp.cuelist.cues.iter().enumerate() {
        let what = format!("Recall parameter cue {}", cue.name);
        action(&mut root, format!("/composition/cuelist/{}/go", i + 1), &what);
    }
    for ci in 1..=comp.columns.len() {
        action(
            &mut root,
            format!("/composition/columns/{ci}/connect"),
            "Launch this column",
        );
    }
    for (li, layer) in comp.layers.iter().enumerate() {
        let l = li + 1;
        for (seg, what) in [
            ("select", "Select this layer"),
            ("clear", "Stop this layer"),
            ("connectprevclip", "Play the previous clip"),
            ("connectnextclip", "Play the next clip"),
        ] {
            action(&mut root, format!("/composition/layers/{l}/{seg}"), what);
        }
        // Only slots with something in them (a big grid has thousands of empty ones).
        for (ci, _) in layer.clips.iter().enumerate().filter(|(_, c)| !c.is_empty()) {
            let base = format!("/composition/layers/{l}/clips/{}", ci + 1);
            action(
                &mut root,
                format!("{base}/connect"),
                "Play this clip (1 = press, 0 = release)",
            );
            action(&mut root, format!("{base}/select"), "Select this clip");
        }
    }
    root
}

/// The node at `path` ("/" = the root), if there is one.
pub fn node<'a>(root: &'a J, path: &str) -> Option<&'a J> {
    let mut n = root;
    for seg in path.split('/').filter(|s| !s.is_empty()) {
        n = n.get("CONTENTS")?.get(norm(seg).as_str())?;
    }
    Some(n)
}

/// `?HOST_INFO`: who answers and where OSC goes (same host as the query).
pub fn host_info(name: &str, osc_port: u16) -> J {
    json!({
        "NAME": name,
        "OSC_PORT": osc_port,
        "OSC_TRANSPORT": "UDP",
        "EXTENSIONS": {
            "ACCESS": true,
            "VALUE": true,
            "RANGE": true,
            "DESCRIPTION": true,
            "TYPE": true,
            "FULL_PATH": true,
            "CONTENTS": true,
        },
    })
}

/// `?ATTRIBUTE` of a node: `{"ATTRIBUTE": …}`, None when it has none.
pub fn attribute(node: &J, attr: &str) -> Option<J> {
    let key = attr.to_ascii_uppercase();
    let v = node.get(&key)?;
    let mut m = Map::new();
    m.insert(key, v.clone());
    Some(J::Object(m))
}

fn container(path: &str) -> J {
    json!({"FULL_PATH": path, "ACCESS": 0, "CONTENTS": {}})
}

/// Put `leaf` at `path`, making the containers on the way.
fn insert(root: &mut J, path: &str, leaf: J) {
    let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let mut n = root;
    let mut full = String::new();
    for (i, seg) in segs.iter().enumerate() {
        full.push('/');
        full.push_str(seg);
        if n.get("CONTENTS").is_none()
            && let Some(m) = n.as_object_mut()
        {
            m.insert("CONTENTS".into(), json!({}));
        }
        let Some(contents) = n.get_mut("CONTENTS").and_then(J::as_object_mut) else {
            return;
        };
        if i + 1 == segs.len() {
            match contents.get_mut(*seg) {
                // A container already there (children came first): keep them.
                Some(J::Object(existing)) => {
                    if let J::Object(l) = leaf {
                        for (k, v) in l {
                            existing.entry(k).or_insert(v);
                        }
                    }
                }
                _ => {
                    contents.insert((*seg).to_owned(), leaf);
                }
            }
            return;
        }
        n = contents.entry((*seg).to_owned()).or_insert_with(|| container(&full));
    }
}

fn param_node(path: &str, p: &J) -> Option<J> {
    let num = |k: &str| p.get(k).and_then(J::as_f64);
    let s = |k: &str| p.get(k).and_then(J::as_str).unwrap_or_default().to_owned();
    let mut n = json!({"FULL_PATH": path, "ACCESS": READ_WRITE});
    let m = n.as_object_mut()?;
    match p.get("valuetype")?.as_str()? {
        "ParamRange" => {
            let (lo, hi, v) = (num("min")?, num("max")?, num("value")?);
            let norm = if hi > lo {
                ((v - lo) / (hi - lo)).clamp(0.0, 1.0)
            } else {
                0.0
            };
            m.insert("TYPE".into(), "f".into());
            m.insert("VALUE".into(), json!([norm]));
            m.insert("RANGE".into(), json!([{"MIN": 0.0, "MAX": 1.0}]));
            m.insert(
                "DESCRIPTION".into(),
                format!("0..1 = {} .. {}", short(lo), short(hi)).into(),
            );
        }
        "ParamNumber" => {
            m.insert("TYPE".into(), "i".into());
            m.insert("VALUE".into(), json!([num("value")? as i64]));
        }
        "ParamChoice" => {
            let opts: Vec<&str> = p.get("options")?.as_array()?.iter().filter_map(J::as_str).collect();
            m.insert("TYPE".into(), "i".into());
            m.insert("VALUE".into(), json!([p.get("index")?.as_i64()?]));
            m.insert("RANGE".into(), json!([{"MIN": 0, "MAX": opts.len().saturating_sub(1)}]));
            m.insert("DESCRIPTION".into(), format!("by index: {}", opts.join(", ")).into());
        }
        "ParamBoolean" => {
            let v = p.get("value")?.as_bool()?;
            m.insert("TYPE".into(), if v { "T" } else { "F" }.into());
            m.insert("VALUE".into(), json!([v]));
        }
        "ParamString" | "ParamText" | "ParamColor" => {
            m.insert("TYPE".into(), "s".into());
            m.insert("VALUE".into(), json!([s("value")]));
        }
        "ParamEvent" => {
            m.insert("TYPE".into(), "i".into());
            m.insert("ACCESS".into(), WRITE.into());
            m.insert("RANGE".into(), json!([{"MIN": 0, "MAX": 1}]));
        }
        _ => return None,
    }
    Some(n)
}

/// 100.0 → "100", 0.25 → "0.25".
fn short(x: f64) -> String {
    let s = format!("{x:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comp() -> Composition {
        let mut c = Composition::new("t", 2, 2);
        let ids = &mut c.ids;
        c.layers[0].clips[1].load_source(ids, "Solid Color");
        c
    }

    #[test]
    fn tree_shape_for_a_small_composition() {
        let c = comp();
        let t = tree(&c);
        assert_eq!(t["FULL_PATH"], "/");
        let layers = node(&t, "/composition/layers").expect("layers container");
        assert_eq!(layers["FULL_PATH"], "/composition/layers");
        assert_eq!(layers["CONTENTS"].as_object().unwrap().len(), 2);
        // A range parameter: 0..1 as OSC sets it.
        let op = node(&t, "/composition/layers/1/video/opacity").expect("opacity");
        assert_eq!(op["TYPE"], "f");
        assert_eq!(op["ACCESS"], 3);
        assert_eq!(op["RANGE"], json!([{"MIN": 0.0, "MAX": 1.0}]));
        assert_eq!(op["VALUE"], json!([1.0]));
        assert!(op.get("CONTENTS").is_none());
        // A choice: by index.
        let blend = node(&t, "/composition/layers/1/video/mixer/blendmode").expect("blend mode");
        assert_eq!(blend["TYPE"], "i");
        assert!(blend["DESCRIPTION"].as_str().unwrap().starts_with("by index: "));
        // Actions: columns, layers, and only filled clip slots.
        assert_eq!(node(&t, "/composition/columns/2/connect").unwrap()["ACCESS"], 2);
        assert!(node(&t, "/composition/layers/2/clear").is_some());
        assert!(node(&t, "/composition/layers/1/clips/2/connect").is_some());
        assert!(
            node(&t, "/composition/layers/1/clips/1/connect").is_none(),
            "empty slot"
        );
        // The tempo: a parameter next to the tap / resync actions in one container.
        let tc = node(&t, "/composition/tempocontroller").unwrap();
        assert!(tc["CONTENTS"].get("tempo").is_some());
        assert!(tc["CONTENTS"].get("tempotap").is_some());
        // Every node's FULL_PATH is its place in the tree.
        fn check(n: &J, path: &str) {
            assert_eq!(n["FULL_PATH"], path);
            if let Some(m) = n.get("CONTENTS").and_then(J::as_object) {
                for (k, v) in m {
                    let p = if path == "/" {
                        format!("/{k}")
                    } else {
                        format!("{path}/{k}")
                    };
                    check(v, &p);
                }
            }
        }
        check(&t, "/");
    }

    #[test]
    fn addresses_in_the_tree_work_over_osc() {
        let mut c = comp();
        let t = tree(&c);
        let sel = control::Selection::default();
        // Every parameter leaf can be read back through the control layer.
        let mut leaves = Vec::new();
        fn collect(n: &J, out: &mut Vec<(String, u64)>) {
            match n.get("CONTENTS").and_then(J::as_object) {
                Some(m) => m.values().for_each(|v| collect(v, out)),
                None => out.push((
                    n["FULL_PATH"].as_str().unwrap().to_owned(),
                    n["ACCESS"].as_u64().unwrap(),
                )),
            }
        }
        collect(&t, &mut leaves);
        assert!(leaves.len() > 50, "{} leaves", leaves.len());
        for (path, access) in leaves.iter().filter(|(_, a)| *a == 3) {
            assert!(
                control::read(&mut c, &sel, path).is_some(),
                "{path} (access {access}) reads"
            );
        }
        // Writing 0.5 to opacity over OSC: the tree shows it.
        control::apply(
            &mut c,
            &sel,
            "/composition/layers/1/video/opacity",
            &control::Value::Float(0.5),
        );
        let t = tree(&c);
        let op = node(&t, "/composition/layers/1/video/opacity").unwrap();
        assert_eq!(attribute(op, "value"), Some(json!({"VALUE": [0.5]})));
        assert_eq!(attribute(op, "unit"), None);
        assert!(node(&t, "/nowhere").is_none());
        assert_eq!(node(&t, "/").unwrap()["FULL_PATH"], "/");
    }

    #[test]
    fn host_info_names_the_osc_port() {
        let h = host_info("LAVMFX", 7000);
        assert_eq!(h["OSC_PORT"], 7000);
        assert_eq!(h["OSC_TRANSPORT"], "UDP");
        assert_eq!(h["EXTENSIONS"]["VALUE"], true);
        assert_eq!(short(100.0), "100");
        assert_eq!(short(0.25), "0.25");
    }
}

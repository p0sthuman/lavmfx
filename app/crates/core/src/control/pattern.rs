//! OSC 1.0 address patterns: `*`, `?`, `[a-z]`, `[!…]` and `{a,b}` in an
//! incoming address, as in `/composition/layers/*/video/opacity` or
//! `/composition/layers/{1,3}/clips/[1-4]/connect`.
//!
//! [`expand`] turns a pattern into the concrete addresses it names, which
//! then go through [`super::apply`] one by one. Wildcards never cross a `/`.
//! Segments compare as plain ones do ([`super::norm`]: case, spaces and `_`
//! ignored), and the levels plain addresses may skip (`params`, `effect` …)
//! may be skipped here too. List items (layers, clips, effects …) match by
//! their number or by their name, and come out by number.
//!
//! Layer, clip, column, deck and group numbers expand from the list lengths
//! without serialising anything; only a wildcard below them (an effect or
//! param name) walks that owner's JSON once.

use serde_json::Value as J;

use super::{SKIPPABLE, Selection, is_param_json, norm, owner_light_json};
use crate::model::Composition;

/// Whether `address` uses pattern syntax (and so goes through [`expand`]).
pub fn is_pattern(address: &str) -> bool {
    address.contains(['*', '?', '[', '{'])
}

/// A pattern segment normalised the way [`norm`] normalises a plain one,
/// keeping the wildcard syntax: `Layer_[1-3]*` → `layer[1-3]*`.
fn norm_pattern(s: &str) -> String {
    let mut out = String::new();
    let (mut bracket, mut brace, mut bracket_start) = (false, false, false);
    for c in s.chars() {
        let start = bracket_start;
        bracket_start = false;
        match c {
            '*' | '?' if !bracket && !brace => out.push(c),
            '[' if !bracket && !brace => {
                bracket = true;
                bracket_start = true;
                out.push(c);
            }
            ']' if bracket => {
                bracket = false;
                out.push(c);
            }
            '!' if start => out.push(c),
            '-' if bracket => out.push(c),
            '{' if !bracket && !brace => {
                brace = true;
                out.push(c);
            }
            '}' if brace => {
                brace = false;
                out.push(c);
            }
            ',' if brace => out.push(c),
            c if c.is_ascii_alphanumeric() => out.push(c.to_ascii_lowercase()),
            _ => {}
        }
    }
    out
}

/// Whether the normalised segment `s` matches the normalised pattern `p`.
/// A malformed pattern (an unclosed `[` or `{`) matches nothing.
pub fn matches(p: &str, s: &str) -> bool {
    glob(p.as_bytes(), s.as_bytes())
}

fn glob(p: &[u8], s: &[u8]) -> bool {
    match p.first() {
        None => s.is_empty(),
        Some(b'*') => (0..=s.len()).any(|i| glob(&p[1..], &s[i..])),
        Some(b'?') => !s.is_empty() && glob(&p[1..], &s[1..]),
        Some(b'[') => {
            let Some(end) = p.iter().position(|&c| c == b']') else {
                return false;
            };
            let Some(&c) = s.first() else {
                return false;
            };
            let mut set = &p[1..end];
            let negate = set.first() == Some(&b'!');
            if negate {
                set = &set[1..];
            }
            let mut hit = false;
            let mut i = 0;
            while i < set.len() {
                if i + 2 < set.len() && set[i + 1] == b'-' {
                    hit |= (set[i]..=set[i + 2]).contains(&c);
                    i += 3;
                } else {
                    hit |= set[i] == c;
                    i += 1;
                }
            }
            hit != negate && glob(&p[end + 1..], &s[1..])
        }
        Some(b'{') => {
            let Some(end) = p.iter().position(|&c| c == b'}') else {
                return false;
            };
            p[1..end]
                .split(|&c| c == b',')
                .any(|alt| s.starts_with(alt) && glob(&p[end + 1..], &s[alt.len()..]))
        }
        Some(&c) => s.first() == Some(&c) && glob(&p[1..], &s[1..]),
    }
}

/// Commands below each kind of owner (see [`super::action`]), for patterns
/// such as `/composition/layers/*/clips/1/connect`.
const COMP_ACTIONS: &[&[&str]] = &[
    &["connectprevcolumn"],
    &["connectnextcolumn"],
    &["disconnectall"],
    &["column"],
    &["group"],
    &["selectprevgroup"],
    &["selectnextgroup"],
    &["newgroup"],
    &["selectprevdeck"],
    &["selectnextdeck"],
    &["tempocontroller", "tempotap"],
    &["tempocontroller", "resync"],
    &["tempocontroller", "tempominus"],
    &["tempocontroller", "tempoplus"],
    &["tempocontroller", "tempohalve"],
    &["tempocontroller", "tempodouble"],
    &["tempocontroller", "tempopull"],
    &["tempocontroller", "tempopush"],
    &["tempocontroller", "autotempo"],
    &["tempocontroller", "pause"],
    &["tempocontroller", "link"],
    &["record"],
];
const LAYER_ACTIONS: &[&[&str]] = &[
    &["select"],
    &["newgroup"],
    &["ungroup"],
    &["moveup"],
    &["movedown"],
    &["clear"],
    &["connectprevclip"],
    &["connectnextclip"],
    &["clip"],
];
const CLIP_ACTIONS: &[&[&str]] = &[&["connect"], &["select"], &["clear"]];
const COLUMN_ACTIONS: &[&[&str]] = &[&["connect"]];
const DECK_ACTIONS: &[&[&str]] = &[&["select"]];
const GROUP_ACTIONS: &[&[&str]] = &[
    &["select"],
    &["ungroup"],
    &["delete"],
    &["newlayer"],
    &["addlayer"],
    &["moveup"],
    &["movedown"],
];

/// The concrete addresses (`/composition/…`, numbers for list items) that the
/// pattern `address` names in `comp`, each once, in composition order.
/// `selectedlayer` / `selectedclip` stand for the selection as usual.
pub fn expand(comp: &mut Composition, sel: &Selection, address: &str) -> Vec<String> {
    let Some(segs) = pattern_segments(address, sel) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    composition_level(comp, &segs, &mut found);
    let mut seen = std::collections::HashSet::new();
    found
        .into_iter()
        .map(|s| format!("/composition/{}", s.join("/")))
        .filter(|a| seen.insert(a.clone()))
        .collect()
}

/// Normalised pattern segments after `/composition`, selection substituted.
fn pattern_segments(address: &str, sel: &Selection) -> Option<Vec<String>> {
    let mut it = address.split('/').filter(|s| !s.is_empty()).map(norm_pattern);
    if !matches(&it.next()?, "composition") {
        return None;
    }
    let mut out = Vec::new();
    for s in it {
        match s.as_str() {
            "selectedlayer" => out.extend(["layers".into(), (sel.layer? + 1).to_string()]),
            "selectedgroup" => out.extend(["layergroups".into(), (sel.group? + 1).to_string()]),
            "selectedclip" => {
                let (l, c) = sel.clip?;
                out.extend([
                    "layers".into(),
                    (l + 1).to_string(),
                    "clips".into(),
                    (c + 1).to_string(),
                ]);
            }
            _ => out.push(s),
        }
    }
    Some(out)
}

fn composition_level(comp: &mut Composition, segs: &[String], out: &mut Vec<Vec<String>>) {
    let Some((head, rest)) = segs.split_first() else {
        return;
    };
    let lists = [
        ("layers", comp.layers.len()),
        ("columns", comp.columns.len()),
        ("decks", comp.decks.len()),
        ("layergroups", comp.layergroups.len()),
    ];
    for (name, len) in lists {
        let named = matches(head, name) || (name == "layergroups" && matches(head, "groups"));
        let Some((idx, below)) = rest.split_first().filter(|_| named) else {
            continue;
        };
        for n in (1..=len).filter(|n| matches(idx, &n.to_string())) {
            let owner = vec![name.to_owned(), n.to_string()];
            let actions = match name {
                "layers" => LAYER_ACTIONS,
                "columns" => COLUMN_ACTIONS,
                "decks" => DECK_ACTIONS,
                "layergroups" => GROUP_ACTIONS,
                _ => &[],
            };
            if name == "layers"
                && let Some((clips, [cidx, tail @ ..])) = below.split_first()
                && matches(clips, "clips")
            {
                let count = comp.layers[n - 1].clips.len();
                for c in (1..=count).filter(|c| matches(cidx, &c.to_string())) {
                    let owner = [owner.clone(), vec!["clips".into(), c.to_string()]].concat();
                    owned(comp, &owner, tail, CLIP_ACTIONS, out);
                }
                // A literal `clips` can't also be a layer param: done.
                if !is_pattern(clips) {
                    continue;
                }
            }
            owned(comp, &owner, below, actions, out);
        }
    }
    // The mixers' commands (their params are found by the walk below).
    if matches(head, "mixers")
        && let [m, cmd] = rest
        && segs.iter().any(|s| is_pattern(s))
    {
        for (i, x) in comp.mixers.iter().enumerate() {
            let n = (i + 1).to_string();
            if matches(m, &n) || matches(m, &norm(&x.name)) {
                for (c, _) in crate::mixer::COMMANDS.iter().filter(|(c, _)| matches(cmd, c)) {
                    out.push(vec!["mixers".into(), n.clone(), (*c).to_owned()]);
                }
            }
        }
    }
    // The composition's own params and commands, unless the head already
    // named one of the lists literally.
    let literal_list =
        !is_pattern(head) && ["layers", "columns", "decks", "layergroups", "groups"].contains(&head.as_str());
    if !literal_list {
        owned(comp, &[], segs, COMP_ACTIONS, out);
    }
}

/// Addresses for `tail` below `owner` (no lists left to expand): commands of
/// that owner, and its params found by walking its JSON when `tail` has
/// wildcards. A tail without wildcards is passed on as is.
fn owned(comp: &mut Composition, owner: &[String], tail: &[String], actions: &[&[&str]], out: &mut Vec<Vec<String>>) {
    if tail.is_empty() {
        return;
    }
    let with = |t: Vec<String>| [owner.to_vec(), t].concat();
    if !tail.iter().any(|s| is_pattern(s)) {
        out.push(with(tail.to_vec()));
        return;
    }
    for a in actions {
        if a.len() == tail.len() && a.iter().zip(tail).all(|(a, p)| matches(p, a)) {
            out.push(with(a.iter().map(|s| (*s).to_owned()).collect()));
        }
    }
    let refs: Vec<&str> = owner.iter().map(String::as_str).collect();
    let Some(json) = owner_light_json(comp, &refs) else {
        return;
    };
    let mut found = Vec::new();
    walk(&json, tail, &mut Vec::new(), &mut found);
    out.extend(found.into_iter().map(with));
}

/// Every param under `v` whose path matches `segs` (the same rules as
/// [`super::locate`], each segment a pattern).
fn walk(v: &J, segs: &[String], path: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
    let Some((seg, rest)) = segs.split_first() else {
        if is_param_json(v) {
            out.push(path.clone());
        }
        return;
    };
    match v {
        J::Object(m) if !is_param_json(v) => {
            for (k, child) in m {
                if k == "drive" || k == "view" {
                    continue;
                }
                let k = norm(k);
                if matches(seg, &k) {
                    path.push(k);
                    walk(child, rest, path, out);
                    path.pop();
                }
            }
            for k in SKIPPABLE {
                if let Some(child) = m.get(*k).filter(|c| c.is_object()) {
                    path.push((*k).to_owned());
                    walk(child, segs, path, out);
                    path.pop();
                }
            }
        }
        J::Array(a) => {
            for (i, e) in a.iter().enumerate() {
                let n = (i + 1).to_string();
                let named = ["name", "display_name"].iter().any(|k| {
                    e.get(*k)
                        .and_then(J::as_str)
                        .is_some_and(|name| matches(seg, &norm(name)))
                });
                if matches(seg, &n) || named {
                    path.push(n);
                    walk(e, rest, path, out);
                    path.pop();
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::{Action, Outcome, Value, apply, read};

    fn m(p: &str, s: &str) -> bool {
        matches(&norm_pattern(p), s)
    }

    #[test]
    fn osc_pattern_cases() {
        assert!(m("*", "layers") && m("*", ""));
        assert!(m("lay*", "layers") && m("*ers", "layers") && m("l*r*s", "layers"));
        assert!(!m("lay*x", "layers"));
        assert!(m("?", "3") && !m("?", "12") && m("1?", "12"));
        assert!(m("[1-4]", "3") && !m("[1-4]", "5") && !m("[1-4]", "12"));
        assert!(m("[!1-4]", "5") && !m("[!1-4]", "2"));
        assert!(m("[135]", "5") && !m("[135]", "4"));
        assert!(m("{1,3}", "3") && !m("{1,3}", "2") && m("{op,mas}*", "master"));
        assert!(m("{video,audio}", "audio"));
        // Unclosed brackets match nothing.
        assert!(!m("[1-4", "1") && !m("{1,3", "1"));
        // Segments normalise like plain ones: case, `_`, spaces.
        assert!(m("Position_[XY]", "positionx") && m("Video Opacity*", "videoopacity"));
        assert!(is_pattern("/composition/layers/*/video/opacity"));
        assert!(!is_pattern("/composition/layers/1/video/opacity"));
    }

    fn sel() -> Selection {
        Selection {
            layer: Some(1),
            clip: Some((0, 2)),
            group: None,
        }
    }

    #[test]
    fn layer_wildcards_fan_out() {
        let mut c = Composition::new("T", 4, 3);
        let s = sel();
        let all = expand(&mut c, &s, "/composition/layers/*/video/opacity");
        assert_eq!(
            all,
            (1..=4)
                .map(|n| format!("/composition/layers/{n}/video/opacity"))
                .collect::<Vec<_>>()
        );
        for a in &all {
            assert_eq!(apply(&mut c, &s, a, &Value::Float(0.25)), Outcome::Changed, "{a}");
        }
        for n in 1..=4 {
            let a = format!("/composition/layers/{n}/video/opacity");
            assert_eq!(read(&mut c, &s, &a), Some(Value::Float(0.25)), "{a}");
        }
        let some = expand(&mut c, &s, "/composition/layers/{1,3}/video/opacity");
        assert_eq!(
            some,
            [
                "/composition/layers/1/video/opacity",
                "/composition/layers/3/video/opacity"
            ]
        );
        let range = expand(&mut c, &s, "/composition/layers/[!2-3]/master");
        assert_eq!(range, ["/composition/layers/1/master", "/composition/layers/4/master"]);
        // Past the end, or no such list: nothing.
        assert!(expand(&mut c, &s, "/composition/layers/[5-9]/master").is_empty());
        assert!(expand(&mut c, &s, "/other/layers/*/master").is_empty());
    }

    #[test]
    fn clip_and_column_commands() {
        let mut c = Composition::new("T", 3, 4);
        let s = sel();
        let clips = expand(&mut c, &s, "/composition/layers/*/clips/2/connect");
        assert_eq!(clips.len(), 3);
        let actions: Vec<Outcome> = clips.iter().map(|a| apply(&mut c, &s, a, &Value::Trigger)).collect();
        for (l, out) in actions.iter().enumerate() {
            assert_eq!(
                *out,
                Outcome::Action(Action::ConnectClip {
                    layer: l,
                    column: 1,
                    on: true
                })
            );
        }
        let cols = expand(&mut c, &s, "/composition/columns/?/connect");
        assert_eq!(cols.len(), 4);
        // A wildcard command name below a layer.
        let next = expand(&mut c, &s, "/composition/layers/2/connect*clip");
        assert_eq!(
            next,
            [
                "/composition/layers/2/connectprevclip",
                "/composition/layers/2/connectnextclip"
            ]
        );
        let tempo = expand(&mut c, &s, "/composition/tempocontroller/{tempotap,resync}");
        assert_eq!(
            tempo,
            [
                "/composition/tempocontroller/tempotap",
                "/composition/tempocontroller/resync"
            ]
        );
        // The selection still works inside a pattern.
        let sl = expand(&mut c, &s, "/composition/selectedlayer/clips/*/select");
        assert_eq!(sl.len(), 4);
        assert!(sl[0].starts_with("/composition/layers/2/clips/1/"));
    }

    #[test]
    fn param_name_wildcards_walk_the_owner() {
        let mut c = Composition::new("T", 2, 2);
        let s = sel();
        for l in 0..2 {
            let fx = &mut c.layers[l].video.as_mut().unwrap().track.effects;
            crate::effects::ensure_transform(fx, &mut c.ids);
        }
        // Skipped `params` level, wildcard in the param name, both layers.
        let xy = expand(&mut c, &s, "/composition/layers/*/video/effects/transform/position[xy]");
        assert_eq!(xy.len(), 4, "{xy:?}");
        for a in &xy {
            assert_eq!(apply(&mut c, &s, a, &Value::Float(1.0)), Outcome::Changed, "{a}");
            assert_eq!(read(&mut c, &s, a), Some(Value::Float(1.0)), "{a}");
        }
        // Effects match by name, and come out by number.
        let by_name = expand(&mut c, &s, "/composition/layers/1/video/effects/trans*/positionx");
        assert_eq!(by_name.len(), 1, "{by_name:?}");
        assert_eq!(read(&mut c, &s, &by_name[0]), Some(Value::Float(1.0)));
        // Composition params.
        let comp = expand(&mut c, &s, "/composition/{master,speed}");
        assert_eq!(comp, ["/composition/master", "/composition/speed"]);
    }
}

//! Control panels for the web page the app serves (`/panels`): what the page
//! draws ([`state`]) and what a finger on it does ([`touch`]).
//!
//! The page may be open on another device of the network, so a touch can
//! only reach the values of panel controls, by their signal id. Nothing else
//! in the composition can be read or set through it.

use serde_json::{Value as J, json};

use super::panel::Body;
use super::{NodeKind, Signals};
use crate::effects::{format_color, parse_color};
use crate::id::Id;

/// Every panel: grid, controls, and per value its id and where it stands.
/// `held` = event parameters down now (buttons).
pub fn state(s: &Signals, held: &[Id]) -> J {
    let panels = s.nodes.iter().filter_map(|n| match &n.kind {
        NodeKind::Panel(p) => Some((n, p)),
        _ => None,
    });
    panels
        .map(|(n, p)| {
            let controls: Vec<J> = p
                .controls
                .iter()
                .map(|c| {
                    let values: Vec<J> = match &c.body {
                        Body::Slider { value, .. } => vec![value.normalized().into()],
                        Body::Button { press } => vec![held.contains(&press.id).into()],
                        Body::Toggle { value } => vec![value.value.into()],
                        Body::Pad { x, y } => vec![x.normalized().into(), y.normalized().into()],
                        Body::Colour { colour } => {
                            // The page's colour field knows no alpha.
                            let mut c = format_color(parse_color(&colour.value));
                            c.truncate(7);
                            vec![c.into()]
                        }
                        Body::Multi { sliders, .. } => sliders.iter().map(|p| p.normalized().into()).collect(),
                        Body::Toggles { toggles, .. } => toggles.iter().map(|t| t.value.into()).collect(),
                    };
                    // Groups of toggles: what is on them (null: no such layer).
                    let labels: Vec<Option<String>> = match &c.body {
                        Body::Toggles { toggles, .. } => (0..toggles.len()).map(|k| c.label(k)).collect(),
                        _ => Vec::new(),
                    };
                    let ids: Vec<Id> = c.signals().map(|(id, _)| id).collect();
                    json!({
                        "name": c.name,
                        "kind": c.body.kind().name(),
                        "horizontal": matches!(c.body, Body::Multi { horizontal: true, .. }),
                        // A slider: "auto" (by its shape), "vertical" or "horizontal".
                        "orientation": match &c.body {
                            Body::Slider { orientation, .. } => orientation.name(),
                            _ => "auto",
                        },
                        "labels": labels,
                        "layers": c.is_layers(),
                        "cells": [c.cells.x, c.cells.y, c.cells.w, c.cells.h],
                        "ids": ids,
                        "values": values,
                    })
                })
                .collect();
            json!({ "id": n.id, "name": n.name, "cols": p.cols, "rows": p.rows, "controls": controls })
        })
        .collect::<Vec<_>>()
        .into()
}

/// What a touch did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Touch {
    /// A value was set.
    Set,
    /// A button went down (true) or up: pass it to [`crate::trigger::hold`].
    Hold(Id, bool),
}

/// Set the control value with signal id `id`: a number 0..1, true / false,
/// or `"#rrggbb"` for a colour (its alpha stays). `None` when there's no
/// such control or it doesn't take `v`.
pub fn touch(s: &mut Signals, id: Id, v: &J) -> Option<Touch> {
    let c = s.control_mut(id)?;
    let num = || v.as_f64().filter(|x| x.is_finite());
    let on = || v.as_bool().or_else(|| num().map(|x| x >= 0.5));
    if let Body::Toggles { toggles, .. } = &c.body {
        let k = toggles.iter().position(|t| t.id == id)?;
        c.put(k, on()?);
        return Some(Touch::Set);
    }
    match &mut c.body {
        // `control_mut` also finds a control by its own id: not a value.
        Body::Button { press } if press.id == id => return Some(Touch::Hold(id, on()?)),
        Body::Toggle { value } if value.id == id => value.value = on()?,
        Body::Colour { colour } if colour.id == id => {
            let t = v.as_str()?;
            let hex = t.strip_prefix('#')?;
            if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            let mut c = parse_color(t);
            c[3] = parse_color(&colour.value)[3];
            colour.value = format_color(c);
        }
        b => {
            let x = num()?.clamp(0.0, 1.0);
            let p = b.ranges_mut().into_iter().find(|p| p.id == id)?;
            p.set(p.min + x * (p.max - p.min));
        }
    }
    Some(Touch::Set)
}

#[cfg(test)]
mod tests {
    use super::super::panel::Kind;
    use super::*;
    use crate::id::IdGen;

    fn panel() -> (Signals, IdGen) {
        let (mut s, mut ids) = (Signals::default(), IdGen::new());
        let p = s.add(&mut ids, NodeKind::Panel(Box::default()));
        for (k, _) in Kind::ALL {
            s.add_control(&mut ids, p, k).unwrap();
        }
        (s, ids)
    }

    #[test]
    fn touches_come_back_in_the_state() {
        let (mut s, _) = panel();
        let id = |s: &Signals, n: &str| s.id_by_name(n).unwrap();
        for (n, v) in [
            ("slider 1", json!(0.25)),
            ("toggle 1", json!(true)),
            ("pad 1 y", json!(2.0)),
            ("colour 1", json!("#00ff80")),
            ("multi 1 s8", json!(0.75)),
            ("toggles 1 t1", json!(true)),
            ("toggles 1 t3", json!(true)),
            ("select 1 t1", json!(true)),
            ("select 1 t3", json!(true)),
        ] {
            let i = id(&s, n);
            assert_eq!(touch(&mut s, i, &v), Some(Touch::Set), "{n}");
        }
        let b = id(&s, "button 1");
        assert_eq!(touch(&mut s, b, &json!(1)), Some(Touch::Hold(b, true)));
        assert_eq!(touch(&mut s, b, &json!(false)), Some(Touch::Hold(b, false)));
        let st = state(&s, &[b]);
        let c = &st[0]["controls"];
        assert_eq!(
            (st[0]["cols"].as_u64(), st[0]["name"].as_str()),
            (Some(8), Some("Panel 1"))
        );
        let of = |k: &str| c.as_array().unwrap().iter().find(|c| c["kind"] == k).unwrap()["values"].clone();
        assert_eq!(of("Slider"), json!([0.25]));
        assert_eq!(of("Button"), json!([true]));
        assert_eq!(of("Toggle"), json!([true]));
        assert_eq!(of("XY Pad"), json!([0.5, 1.0]));
        assert_eq!(of("Colour"), json!(["#00ff80"]));
        assert_eq!(of("Multi Slider")[7], json!(0.75));
        assert_eq!(of("Multi Toggle"), json!([true, false, true, false]));
        assert_eq!(of("Multi Select"), json!([false, false, true, false]));
    }

    #[test]
    fn only_control_values_can_be_touched() {
        let (mut s, mut ids) = panel();
        let v = s.add_value(&mut ids, 0.1);
        let inner = match &s.node(v).unwrap().kind {
            NodeKind::Value { value } => value.id,
            _ => unreachable!(),
        };
        let panel_id = s.nodes[0].id;
        let pad = s.id_by_name("pad 1").unwrap();
        let slider_control = s.panel(panel_id).unwrap().controls[0].id;
        let before = s.clone();
        for id in [v, inner, panel_id, pad, slider_control, -1, 999_999] {
            assert_eq!(touch(&mut s, id, &json!(0.9)), None, "{id}");
        }
        let (slider, col) = (s.id_by_name("slider 1").unwrap(), s.id_by_name("colour 1").unwrap());
        assert_eq!(touch(&mut s, slider, &json!("0.5")), None);
        assert_eq!(touch(&mut s, slider, &json!(null)), None);
        for bad in ["red", "#ff", "#gggggg", "#ff00ff00"] {
            assert_eq!(touch(&mut s, col, &json!(bad)), None, "{bad}");
        }
        assert_eq!(s, before);
    }
}

//! OSC Query client side: another app's address tree (JSON, see the OSC
//! Query proposal) read into parameters, and control-panel controls that
//! move them through [`Sender`]s. [`crate::oscquery`] is the server side.

use std::net::Ipv4Addr;

use serde_json::Value as J;

use crate::effects::parse_color;
use crate::id::Id;
use crate::model::Composition;
use crate::signal::panel::{Body, Kind, Panel};
use crate::signal::send::{From, OscArg, Sender, To, pack_colour};
use crate::signal::{NodeKind, valid_name};

/// Most parameters read from one tree.
const MAX_PARAMS: usize = 20_000;
/// Longest name a control gets from an address.
const MAX_NAME: usize = 32;

/// Where an app takes OSC (`?HOST_INFO`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteHost {
    pub name: String,
    /// `ip:port` for the senders.
    pub osc: String,
}

/// How a parameter can be moved from here.
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteControl {
    pub kind: Kind,
    pub arg: OscArg,
    pub lo: f64,
    pub hi: f64,
    /// Its value when the tree was read, 0..1 over the range (0 if unknown).
    pub value: f64,
    /// A colour's value, `#rrggbbaa`.
    pub colour: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RemoteParam {
    pub address: String,
    pub description: String,
    /// `Err`: why no control can be made for it.
    pub control: Result<RemoteControl, &'static str>,
}

/// A level of the address tree.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RemoteNode {
    /// Last part of the address.
    pub name: String,
    pub path: String,
    /// The parameter at this very address (index into [`RemoteTree::params`]).
    pub param: Option<usize>,
    pub children: Vec<RemoteNode>,
}

impl RemoteNode {
    /// The parameters here and below, in order.
    pub fn below(&self) -> Vec<usize> {
        let mut out: Vec<usize> = self.param.into_iter().collect();
        for c in &self.children {
            out.extend(c.below());
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct RemoteTree {
    pub root: RemoteNode,
    pub params: Vec<RemoteParam>,
    /// The tree was longer than what is read.
    pub cut: bool,
}

/// Read `?HOST_INFO`. What's missing: OSC goes to the address and port the
/// tree came from (`ip`, `port`).
pub fn parse_host_info(info: &J, ip: Ipv4Addr, port: u16) -> Result<RemoteHost, String> {
    let text = |k: &str| info.get(k).and_then(J::as_str).map(str::trim);
    if text("OSC_TRANSPORT").is_some_and(|t| t.eq_ignore_ascii_case("TCP")) {
        return Err("It takes OSC over TCP only; LAVMFX sends UDP".into());
    }
    let own = text("OSC_IP")
        .and_then(|t| t.parse::<Ipv4Addr>().ok())
        // "Any address", or its own loopback seen from another computer: not where it is.
        .filter(|a| !a.is_unspecified() && (!a.is_loopback() || ip.is_loopback()));
    let osc_port = info.get("OSC_PORT").and_then(J::as_u64);
    let osc_port = osc_port.and_then(|p| u16::try_from(p).ok()).filter(|p| *p > 0);
    Ok(RemoteHost {
        name: text("NAME").filter(|n| !n.is_empty()).unwrap_or("OSC app").to_owned(),
        osc: format!("{}:{}", own.unwrap_or(ip), osc_port.unwrap_or(port)),
    })
}

/// Read the whole tree.
pub fn parse_tree(tree: &J) -> Result<RemoteTree, String> {
    if tree.get("CONTENTS").is_none() && tree.get("TYPE").is_none() {
        return Err("The answer isn't an OSC Query tree".into());
    }
    let mut out = RemoteTree::default();
    let mut root = read_node(tree, String::new(), "", &mut out);
    // Folders without a parameter anywhere below aren't worth a row.
    prune(&mut root);
    out.root = root;
    Ok(out)
}

fn prune(n: &mut RemoteNode) {
    n.children.iter_mut().for_each(prune);
    n.children.retain(|c| c.param.is_some() || !c.children.is_empty());
}

fn read_node(j: &J, path: String, name: &str, out: &mut RemoteTree) -> RemoteNode {
    let mut n = RemoteNode {
        name: name.to_owned(),
        ..Default::default()
    };
    if let Some(ty) = j.get("TYPE").and_then(J::as_str)
        && sendable(&path)
    {
        if out.params.len() < MAX_PARAMS {
            n.param = Some(out.params.len());
            out.params.push(RemoteParam {
                address: path.clone(),
                description: j.get("DESCRIPTION").and_then(J::as_str).unwrap_or_default().to_owned(),
                control: control(j, ty),
            });
        } else {
            out.cut = true;
        }
    }
    if let Some(m) = j.get("CONTENTS").and_then(J::as_object) {
        let mut keys: Vec<&String> = m.keys().filter(|k| !k.is_empty()).collect();
        // Numbered children (layers, clips) in counting order.
        if keys.iter().all(|k| k.parse::<u64>().is_ok()) {
            keys.sort_by_key(|k| k.parse::<u64>().unwrap_or(0));
        }
        for k in keys {
            let child = read_node(&m[k], format!("{path}/{k}"), k, out);
            n.children.push(child);
        }
    }
    n.path = path;
    n
}

/// An address a message can go to: no pattern characters, spaces or controls.
fn sendable(a: &str) -> bool {
    a.starts_with('/') && !a.contains(|c: char| c.is_whitespace() || c.is_control() || "#*,?[]{}".contains(c))
}

fn control(j: &J, ty: &str) -> Result<RemoteControl, &'static str> {
    let access = j.get("ACCESS").and_then(J::as_u64).unwrap_or(3);
    if access & 2 == 0 {
        return Err("Read only");
    }
    let value = j.get("VALUE").map(|v| v.get(0).unwrap_or(v));
    let number = value.and_then(J::as_f64);
    let new = |kind, arg, value: f64| RemoteControl {
        kind,
        arg,
        lo: 0.0,
        hi: 1.0,
        value,
        colour: None,
    };
    let colour = || {
        let hex = value.and_then(J::as_str)?.strip_prefix('#')?;
        let ok = matches!(hex.len(), 6 | 8) && hex.chars().all(|c| c.is_ascii_hexdigit());
        ok.then(|| crate::effects::format_color(parse_color(hex)))
    };
    match ty {
        "T" | "F" => {
            let on = value.and_then(J::as_bool).unwrap_or(ty == "T");
            Ok(new(Kind::Toggle, OscArg::Bool, f64::from(u8::from(on))))
        }
        "N" | "I" => Ok(new(Kind::Button, OscArg::Impulse, 0.0)),
        "r" => Ok(RemoteControl {
            colour: Some(colour().unwrap_or_else(|| "#ffffffff".into())),
            ..new(Kind::Colour, OscArg::Colour, 0.0)
        }),
        "s" => match colour() {
            Some(c) => Ok(RemoteControl {
                colour: Some(c),
                ..new(Kind::Colour, OscArg::ColourText, 0.0)
            }),
            None => Err("A text"),
        },
        "f" | "d" | "i" | "h" => {
            let whole = matches!(ty, "i" | "h");
            let arg = if whole { OscArg::Int } else { OscArg::Float };
            let (lo, hi) = range(j).unwrap_or_else(|| {
                // No range given: 0..1 (whole numbers 0..127), wider if the value is outside.
                let v = number.unwrap_or(0.0);
                (v.min(0.0), v.max(if whole { 127.0 } else { 1.0 }))
            });
            let at = |v: f64| ((v - lo) / (hi - lo)).clamp(0.0, 1.0);
            let value = number.map_or(0.0, at);
            let kind = match (whole && (lo, hi) == (0.0, 1.0), access) {
                (true, 2) => return Ok(new(Kind::Button, arg, 0.0)),
                (true, _) => Kind::Toggle,
                _ => Kind::Slider,
            };
            Ok(RemoteControl {
                lo,
                hi,
                ..new(kind, arg, value)
            })
        }
        "" => Err("No type given"),
        t if t.chars().count() > 1 => Err("Takes several values at once"),
        _ => Err("A type LAVMFX can't send"),
    }
}

/// `RANGE` of the first value: MIN and MAX, or the span of the listed VALS.
fn range(j: &J) -> Option<(f64, f64)> {
    let r = j.get("RANGE")?;
    let r = r.get(0).unwrap_or(r);
    let get = |k: &str| r.get(k).and_then(J::as_f64).filter(|v| v.is_finite());
    let (lo, hi) = match (get("MIN"), get("MAX")) {
        (Some(lo), Some(hi)) => (lo, hi),
        _ => {
            let vals = r.get("VALS")?.as_array()?.iter().filter_map(J::as_f64);
            vals.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(v), b.max(v)))
        }
    };
    (hi > lo && (hi - lo).is_finite()).then_some((lo, hi))
}

/// Names for the control of `address`, best first: its last part, then with
/// the parts before it.
fn names(address: &str) -> Vec<String> {
    let parts: Vec<String> = address
        .split('/')
        .map(|p| {
            let p: String = p
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { ' ' })
                .collect();
            p.split_whitespace().collect::<Vec<_>>().join(" ")
        })
        .filter(|p| !p.is_empty())
        .collect();
    let mut out: Vec<String> = Vec::new();
    for n in 1..=parts.len() {
        let name = parts[parts.len() - n..].join(" ");
        // A bare number says nothing.
        let number = name.chars().all(|c| c.is_ascii_digit() || c == ' ');
        if name.len() <= MAX_NAME && !number && valid_name(&name) {
            out.push(name);
        }
    }
    out
}

/// A control made for another app's parameter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Added {
    pub control: Id,
    pub sender: Id,
    /// What the sender reads now: the value the other app has already.
    pub source: f64,
}

impl Composition {
    /// An empty control panel called `name`, or like it when that's taken.
    pub fn add_remote_panel(&mut self, name: &str) -> Id {
        let id = self
            .signals
            .add(&mut self.ids, NodeKind::Panel(Box::<Panel>::default()));
        for n in names(name) {
            if self.signals.rename(id, &n).is_ok() || self.signals.rename(id, &self.signals.free_name(&n)).is_ok() {
                break;
            }
        }
        id
    }

    /// A signal here is sent to `address` at `host` already.
    pub fn sends_to(&self, address: &str, host: &str) -> bool {
        self.senders.iter().any(|s| {
            goes_to(s, address, host)
                && match s.from {
                    From::Signal { id } => self.signals.output(id).is_some(),
                    From::Param { .. } => true,
                }
        })
    }

    /// Put a control for `p` on panel `panel`, with the sender that moves it
    /// at `host` (`ip:port`). The control starts at the parameter's value.
    pub fn add_remote_control(&mut self, panel: Id, p: &RemoteParam, host: &str) -> Result<Added, String> {
        let c = p.control.as_ref().map_err(|e| format!("{}: {e}", p.address))?;
        let id = self
            .signals
            .add_control(&mut self.ids, panel, c.kind)
            .ok_or("No room left on that panel")?;
        for n in names(&p.address) {
            if self.signals.rename(id, &n).is_ok() {
                break;
            }
        }
        let mut source = c.value;
        let from = self.signals.control_mut(id).and_then(|k| {
            match &mut k.body {
                Body::Slider { value, .. } => value.set(c.value),
                Body::Toggle { value } => value.value = c.value >= 0.5,
                Body::Colour { colour } => {
                    if let Some(v) = &c.colour {
                        colour.value = v.clone();
                    }
                    source = pack_colour(parse_color(&colour.value));
                }
                _ => source = 0.0,
            }
            k.body.part_id(0)
        });
        let from = from.ok_or("The control couldn't be made")?;
        // Left over from a control removed earlier.
        let signals = &self.signals;
        self.senders.retain(|s| {
            !(goes_to(s, &p.address, host) && matches!(s.from, From::Signal { id } if signals.output(id).is_none()))
        });
        let to = To::Osc {
            address: p.address.clone(),
            host: host.to_owned(),
            arg: c.arg,
        };
        let mut s = Sender::new(self.ids.alloc(), From::Signal { id: from }, to);
        (s.lo, s.hi) = (c.lo, c.hi);
        let sender = s.id;
        self.senders.push(s);
        Ok(Added {
            control: id,
            sender,
            source,
        })
    }
}

fn goes_to(s: &Sender, address: &str, host: &str) -> bool {
    matches!(&s.to, To::Osc { address: a, host: h, .. } if a == address && h == host)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn leaf(j: J) -> Result<RemoteControl, &'static str> {
        let ty = j["TYPE"].as_str().unwrap().to_owned();
        control(&j, &ty)
    }

    #[test]
    fn host_info() {
        let ip = Ipv4Addr::new(10, 0, 0, 7);
        let get = |j: J| parse_host_info(&j, ip, 8000).unwrap();
        let h = get(json!({ "NAME": "Synth", "OSC_PORT": 9000, "OSC_IP": "10.0.0.8", "OSC_TRANSPORT": "UDP" }));
        assert_eq!((h.name.as_str(), h.osc.as_str()), ("Synth", "10.0.0.8:9000"));
        assert_eq!(get(json!({})).osc, "10.0.0.7:8000", "missing: as the tree");
        for bad in ["0.0.0.0", "127.0.0.1", "studio.local"] {
            assert_eq!(get(json!({ "OSC_IP": bad, "OSC_PORT": 9 })).osc, "10.0.0.7:9", "{bad}");
        }
        assert!(parse_host_info(&json!({ "OSC_TRANSPORT": "TCP" }), ip, 1).is_err());
    }

    #[test]
    fn kinds_ranges_and_values() {
        let c = leaf(json!({ "TYPE": "f", "RANGE": [{ "MIN": -10, "MAX": 30 }], "VALUE": [0], "ACCESS": 3 })).unwrap();
        assert_eq!(
            (c.kind, c.arg, c.lo, c.hi, c.value),
            (Kind::Slider, OscArg::Float, -10.0, 30.0, 0.25)
        );
        let c = leaf(json!({ "TYPE": "f", "VALUE": [4.0] })).unwrap();
        assert_eq!((c.lo, c.hi, c.value), (0.0, 4.0, 1.0), "no range");
        let c = leaf(json!({ "TYPE": "i", "RANGE": [{ "VALS": [3, 5, 9] }], "VALUE": [9] })).unwrap();
        assert_eq!(
            (c.kind, c.arg, c.lo, c.hi, c.value),
            (Kind::Slider, OscArg::Int, 3.0, 9.0, 1.0)
        );
        let unit = json!([{ "MIN": 0, "MAX": 1 }]);
        assert_eq!(
            leaf(json!({ "TYPE": "i", "RANGE": unit, "ACCESS": 2 })).unwrap().kind,
            Kind::Button
        );
        assert_eq!(
            leaf(json!({ "TYPE": "i", "RANGE": unit, "VALUE": [1] })).unwrap().kind,
            Kind::Toggle
        );
        let c = leaf(json!({ "TYPE": "T", "VALUE": [true] })).unwrap();
        assert_eq!((c.kind, c.arg, c.value), (Kind::Toggle, OscArg::Bool, 1.0));
        assert_eq!(leaf(json!({ "TYPE": "F" })).unwrap().value, 0.0);
        assert_eq!(leaf(json!({ "TYPE": "I" })).unwrap().arg, OscArg::Impulse);
        let c = leaf(json!({ "TYPE": "r", "VALUE": ["#FF8000"] })).unwrap();
        assert_eq!((c.kind, c.colour.as_deref()), (Kind::Colour, Some("#ff8000ff")));
        assert_eq!(
            leaf(json!({ "TYPE": "s", "VALUE": ["#ff800080"] })).unwrap().arg,
            OscArg::ColourText
        );
        for j in [
            json!({ "TYPE": "f", "ACCESS": 1 }),
            json!({ "TYPE": "s", "VALUE": ["hello"] }),
            json!({ "TYPE": "ff" }),
            json!({ "TYPE": "[ff]" }),
            json!({ "TYPE": "b" }),
            json!({ "TYPE": "" }),
        ] {
            assert!(leaf(j.clone()).is_err(), "{j}");
        }
        // Nonsense ranges are ignored.
        let c = leaf(json!({ "TYPE": "f", "RANGE": [{ "MIN": 5, "MAX": 5 }], "VALUE": [null] })).unwrap();
        assert_eq!((c.lo, c.hi, c.value), (0.0, 1.0, 0.0));
        assert_eq!(leaf(json!({ "TYPE": "f", "RANGE": [null] })).unwrap().hi, 1.0);
    }

    #[test]
    fn trees() {
        let f = json!({ "TYPE": "f" });
        let t = parse_tree(&json!({ "CONTENTS": {
            "ch": { "CONTENTS": { "10": f, "2": f, "1": { "TYPE": "f", "CONTENTS": { "pan": f } } } },
            "empty": { "CONTENTS": {} },
            "bad name": f,
        }}))
        .unwrap();
        let addresses: Vec<&str> = t.params.iter().map(|p| p.address.as_str()).collect();
        assert_eq!(addresses, ["/ch/1", "/ch/1/pan", "/ch/2", "/ch/10"]);
        assert_eq!(t.root.children.len(), 1, "no empty folders");
        assert_eq!(t.root.children[0].below(), [0, 1, 2, 3]);
        assert_eq!(
            t.root.children[0].children[0].param,
            Some(0),
            "a value and a folder at once"
        );
        assert!(parse_tree(&json!({ "error": "no" })).is_err());
        assert!(parse_tree(&json!([1, 2])).is_err());
    }

    #[test]
    fn our_own_tree_reads_back() {
        let mut c = Composition::new("T", 2, 2);
        c.add_effect(crate::effects::FxTarget::Layer(0), "Tint", None);
        let t = parse_tree(&crate::oscquery::tree(&c)).unwrap();
        let get = |a: &str| {
            t.params
                .iter()
                .find(|p| p.address == a)
                .unwrap()
                .control
                .as_ref()
                .unwrap()
        };
        assert_eq!(get("/composition/layers/1/master").kind, Kind::Slider);
        assert_eq!(get("/composition/layers/1/bypassed").kind, Kind::Toggle);
        assert_eq!(get("/composition/columns/1/connect").kind, Kind::Button);
        assert!(
            t.params
                .iter()
                .any(|p| matches!(&p.control, Ok(c) if c.arg == OscArg::ColourText))
        );
    }

    #[test]
    fn controls_are_made_with_their_senders() {
        let mut c = Composition::new("T", 1, 1);
        let t = parse_tree(&json!({ "CONTENTS": {
            "mix": { "CONTENTS": {
                "cut-off": { "TYPE": "f", "RANGE": [{ "MIN": 0, "MAX": 200 }], "VALUE": [50] },
                "tint": { "TYPE": "r", "VALUE": ["#ff0000ff"] },
                "name": { "TYPE": "s", "VALUE": ["x"] },
            }},
            "fx": { "CONTENTS": { "cut-off": { "TYPE": "f" }, "1": { "TYPE": "T", "VALUE": [true] } } },
        }}))
        .unwrap();
        let at = |a: &str| t.params.iter().find(|p| p.address == a).unwrap();
        let panel = c.add_remote_panel("Synth (beta)");
        assert_eq!(c.signals.name_of(panel).as_deref(), Some("Synth beta"));
        let host = "10.0.0.7:9000";
        let a = c.add_remote_control(panel, at("/mix/cut-off"), host).unwrap();
        assert_eq!(a.source, 0.25);
        assert_eq!(c.signals.name_of(a.control).as_deref(), Some("cut off"));
        let s = &c.senders[0];
        assert_eq!((s.value(a.source), s.value(1.0)), (50.0, 200.0));
        assert!(c.sends_to("/mix/cut-off", host) && !c.sends_to("/mix/cut-off", "10.0.0.8:9000"));
        // The name is taken: more of the address. A number alone is no name.
        let b = c.add_remote_control(panel, at("/fx/cut-off"), host).unwrap();
        assert_eq!(c.signals.name_of(b.control).as_deref(), Some("fx cut off"));
        let d = c.add_remote_control(panel, at("/fx/1"), host).unwrap();
        assert_eq!((c.signals.name_of(d.control).as_deref(), d.source), (Some("fx 1"), 1.0));
        let e = c.add_remote_control(panel, at("/mix/tint"), host).unwrap();
        assert_eq!(e.source, pack_colour([1.0, 0.0, 0.0, 1.0]));
        assert!(c.add_remote_control(panel, at("/mix/name"), host).is_err());
        assert_eq!(c.senders.len(), 4);
        // Removed and made again: no second sender for the address.
        assert!(c.signals.remove(a.control));
        assert!(!c.sends_to("/mix/cut-off", host));
        c.add_remote_control(panel, at("/mix/cut-off"), host).unwrap();
        assert_eq!(c.senders.len(), 4);
        let j = serde_json::to_string(&c).unwrap();
        assert_eq!(serde_json::from_str::<Composition>(&j).unwrap().senders, c.senders);
        assert!(
            c.add_remote_control(12345, at("/mix/tint"), host).is_err(),
            "no such panel"
        );
    }
}

//! Two-channel mixers: each fades between two layers or groups, A and B,
//! wherever they sit in the stack and next to the composition's crossfader
//! (which works by the A / B tags on layers).
//!
//! The fader runs from 0 (all A) to 1 (all B); each side has its own curve.
//! **Cut** and **Fade** go to the other side, at once or over the mixer's
//! time; with **Auto-fade** on, launching a clip on one side fades to it.
//! A side's level multiplies its layer's (or group's) video and audio, like
//! the crossfader; a layer in several mixers takes every level.
//!
//! The fader is a performance control, like the tempo: it's saved, but
//! moving it isn't an undo step, and undoing something else leaves it alone
//! ([`keep_faders`]).
//!
//! REST edits (`/api/v1/lavmfx/mixers/…`, used by the MCP server); mixers
//! are named by number (1-based) or name:
//!
//! | Path | Body | Answer |
//! |---|---|---|
//! | `add` | `{"name"?, settings?}` | `{"mixer"}`, its number |
//! | `set` | `{"mixer", "rename"?, settings?}` | `{"mixer"}` |
//! | `remove` | `{"mixer"}` | `{}` |
//!
//! Settings: `a`, `b` (`{"layer": n}`, `{"group": n}` or `null`), `curve_a`,
//! `curve_b` (names in [`CURVES`]), `time` (seconds), `auto_fade`, `fader`
//! (0..1).

use serde::{Deserialize, Serialize};
use serde_json::{Value as J, json};

use crate::Id;
use crate::control::{norm, skip_runtime};
use crate::id::IdGen;
use crate::model::{Composition, Layer};
use crate::param::{BoolParam, ChoiceParam, DisplayUnits, ParameterView, RangeParam};

/// How a side's level follows the fader, `t` being its share (0 = the fader
/// is all the way over on the other side).
pub const CURVES: &[&str] = &["Linear", "Gentle", "Fast", "Late", "Cut", "Hold"];

/// What each of [`CURVES`] does, for the UI.
pub const CURVE_HELP: &[&str] = &[
    "An even fade",
    "Equal power: a little brighter / louder in the middle than Linear",
    "Full from the middle on: both sides are full in the middle, so opaque layers don't dip",
    "Off until the middle, then up",
    "On or off, changes in the middle",
    "Full until the fader is all the way over, then off (for the lower layer under one that fades in)",
];

/// Longest fade, seconds.
pub const MAX_TIME: f64 = 60.0;

/// Level 0..1 of curve `curve` for a side whose share of the fader is `t`.
/// `b`: the B side, which has the middle of a Cut.
pub fn curve_gain(curve: usize, t: f64, b: bool) -> f64 {
    let t = t.clamp(0.0, 1.0);
    let on = |x: bool| if x { 1.0 } else { 0.0 };
    match curve {
        1 => (t * std::f64::consts::FRAC_PI_2).sin(),
        2 => (2.0 * t).min(1.0),
        3 => (2.0 * t - 1.0).max(0.0),
        4 => on(if b { t >= 0.5 } else { t > 0.5 }),
        5 => on(t > 1e-9),
        _ => t,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MixSide {
    A,
    B,
}

impl MixSide {
    pub fn other(self) -> Self {
        match self {
            MixSide::A => MixSide::B,
            MixSide::B => MixSide::A,
        }
    }

    /// Where the fader is when only this side shows.
    fn position(self) -> f64 {
        match self {
            MixSide::A => 0.0,
            MixSide::B => 1.0,
        }
    }
}

/// A running fade.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Fade {
    /// 0 or 1.
    to: f64,
    /// The fader as the fade left it: anything else moving it ends the fade.
    last: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Mixer {
    pub id: Id,
    /// Also its address segment: `/composition/mixers/<name>/fader`.
    pub name: String,
    /// Layer or group id on each side. One that's gone counts as empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub a: Option<Id>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub b: Option<Id>,
    /// 0 = A … 1 = B.
    pub fader: RangeParam,
    pub curve_a: ChoiceParam,
    pub curve_b: ChoiceParam,
    /// Seconds a fade takes from one end to the other.
    pub time: RangeParam,
    /// Launching a clip on a side fades to it.
    pub autofade: BoolParam,
    #[serde(default, skip_serializing_if = "skip_runtime")]
    fade: Option<Fade>,
}

impl Mixer {
    pub fn new(ids: &mut IdGen, name: String) -> Self {
        Self {
            id: ids.alloc(),
            name,
            a: None,
            b: None,
            fader: RangeParam::new(ids.alloc(), 0.0, 1.0, 0.0).with_view(ParameterView::units(DisplayUnits::Percent)),
            curve_a: ChoiceParam::new(ids.alloc(), CURVES, 0),
            curve_b: ChoiceParam::new(ids.alloc(), CURVES, 0),
            time: RangeParam::new(ids.alloc(), 0.0, MAX_TIME, 1.0)
                .with_view(ParameterView::units(DisplayUnits::Seconds)),
            autofade: BoolParam::new(ids.alloc(), false),
            fade: None,
        }
    }

    pub fn side(&self, s: MixSide) -> Option<Id> {
        match s {
            MixSide::A => self.a,
            MixSide::B => self.b,
        }
    }

    /// Put layer or group `id` on side `s`. One that's on the other side
    /// already changes places with what was here.
    pub fn set_side(&mut self, s: MixSide, id: Option<Id>) {
        let (here, there) = match s {
            MixSide::A => (&mut self.a, &mut self.b),
            MixSide::B => (&mut self.b, &mut self.a),
        };
        if id.is_some() && *there == id {
            *there = *here;
        }
        *here = id;
    }

    /// Level of side `s` now.
    pub fn gain(&self, s: MixSide) -> f64 {
        let x = self.fader.value;
        match s {
            MixSide::A => curve_gain(self.curve_a.index as usize, 1.0 - x, false),
            MixSide::B => curve_gain(self.curve_b.index as usize, x, true),
        }
    }

    /// Where a fade is going, while one runs.
    pub fn fading_to(&self) -> Option<MixSide> {
        self.fade.map(|f| if f.to > 0.5 { MixSide::B } else { MixSide::A })
    }

    /// The side it's on, or on its way to.
    pub fn heading(&self) -> MixSide {
        self.fading_to().unwrap_or(if self.fader.value >= 0.5 {
            MixSide::B
        } else {
            MixSide::A
        })
    }

    /// Go to side `s` at once.
    pub fn cut_to(&mut self, s: MixSide) {
        self.fade = None;
        self.fader.set(s.position());
    }

    /// Fade to side `s` from wherever the fader is.
    pub fn fade_to(&mut self, s: MixSide) {
        if self.time.value <= 0.0 {
            return self.cut_to(s);
        }
        let to = s.position();
        self.fade = (self.fader.value != to).then_some(Fade {
            to,
            last: self.fader.value,
        });
    }

    /// Move a running fade `dt` seconds on.
    pub fn step(&mut self, dt: f64) {
        let Some(f) = &mut self.fade else { return };
        // A hand, a controller or a signal took the fader.
        if (self.fader.value - f.last).abs() > 1e-9 {
            self.fade = None;
            return;
        }
        let d = if self.time.value > 0.0 {
            dt.max(0.0) / self.time.value
        } else {
            1.0
        };
        let x = f.last;
        let x = if f.to > x { (x + d).min(f.to) } else { (x - d).max(f.to) };
        self.fader.set(x);
        f.last = self.fader.value;
        if x == f.to {
            self.fade = None;
        }
    }

    /// The side layer `l` plays on: itself, or its group.
    fn side_of(&self, l: &Layer) -> Option<MixSide> {
        let on = |id: Id| {
            if self.a == Some(id) {
                Some(MixSide::A)
            } else if self.b == Some(id) {
                Some(MixSide::B)
            } else {
                None
            }
        };
        on(l.id).or_else(|| l.group.and_then(on))
    }
}

/// `/composition/mixers/<m>/<command>`, presses.
pub(crate) const COMMANDS: &[(&str, &str)] = &[
    ("cut", "Cut to the other side"),
    ("fade", "Fade to the other side"),
    ("cuta", "Cut to A"),
    ("cutb", "Cut to B"),
    ("fadea", "Fade to A"),
    ("fadeb", "Fade to B"),
];

/// Run one of [`COMMANDS`]; false for any other word.
pub(crate) fn command(m: &mut Mixer, cmd: &str) -> bool {
    match cmd {
        "cut" => m.cut_to(m.heading().other()),
        "fade" => m.fade_to(m.heading().other()),
        "cuta" => m.cut_to(MixSide::A),
        "cutb" => m.cut_to(MixSide::B),
        "fadea" => m.fade_to(MixSide::A),
        "fadeb" => m.fade_to(MixSide::B),
        _ => return false,
    }
    true
}

/// Position of the mixer an address segment names: its number from 1, or
/// its name.
pub(crate) fn find(mixers: &[Mixer], seg: &str) -> Option<usize> {
    match seg.parse::<usize>() {
        Ok(n) => n.checked_sub(1).filter(|&i| i < mixers.len()),
        Err(_) => mixers.iter().position(|m| norm(&m.name) == norm(seg)),
    }
}

/// The address of mixer `i`, as the parameters' own addresses name it: by
/// name, or by number when the name repeats or is a number.
pub fn address(mixers: &[Mixer], i: usize) -> String {
    let n = norm(&mixers[i].name);
    let by_name =
        !n.is_empty() && n.parse::<usize>().is_err() && mixers.iter().filter(|m| norm(&m.name) == n).count() == 1;
    let seg = if by_name { n } else { (i + 1).to_string() };
    format!("/composition/mixers/{seg}")
}

/// Fades a launch starts, one per mixer at most.
pub type LaunchFades = Vec<(Id, MixSide)>;

/// Before `new` takes the place of `old` (undo / redo): the faders and their
/// fades stay as they are now.
pub fn keep_faders(new: &mut Composition, old: &Composition) {
    for m in &mut new.mixers {
        if let Some(o) = old.mixers.iter().find(|o| o.id == m.id) {
            m.fader.value = o.fader.value;
            m.fade = o.fade;
        }
    }
}

impl Composition {
    /// Add a mixer named "Mixer n"; its id.
    pub fn add_mixer(&mut self) -> Id {
        let name = (1..)
            .map(|n| format!("Mixer {n}"))
            .find(|n| !self.mixers.iter().any(|m| norm(&m.name) == norm(n)))
            .unwrap_or_default();
        let m = Mixer::new(&mut self.ids, name);
        let id = m.id;
        self.mixers.push(m);
        id
    }

    /// Rename mixer `i`. The name is its address, so it needs a letter or
    /// digit and can't be another mixer's.
    pub fn rename_mixer(&mut self, i: usize, name: &str) -> Result<(), String> {
        let name = name.trim();
        let n = norm(name);
        if n.is_empty() {
            return Err("A mixer's name needs a letter or a digit".into());
        }
        if n.parse::<usize>().is_ok() {
            return Err("A mixer's name can't be just a number".into());
        }
        if self
            .mixers
            .iter()
            .enumerate()
            .any(|(k, m)| k != i && norm(&m.name) == n)
        {
            return Err(format!("There's a mixer called {name} already"));
        }
        if let Some(m) = self.mixers.get_mut(i) {
            m.name = name.to_owned();
        }
        Ok(())
    }

    /// The mixers' level for the layer or group `id` (not its group's).
    pub fn mixer_gain(&self, id: Id) -> f32 {
        self.mixers
            .iter()
            .map(|m| {
                if m.a == Some(id) {
                    m.gain(MixSide::A)
                } else if m.b == Some(id) {
                    m.gain(MixSide::B)
                } else {
                    1.0
                }
            })
            .product::<f64>() as f32
    }

    /// Move the running fades on, once a frame.
    pub fn step_mixers(&mut self, dt: f64) {
        for m in &mut self.mixers {
            m.step(dt);
        }
    }

    /// The auto-fades a launch on layers `layers` (indices) starts. A launch
    /// on both sides of a mixer at once (a column) leaves it alone.
    pub fn launch_fades(&self, layers: &[usize]) -> LaunchFades {
        self.mixers
            .iter()
            .filter(|m| m.autofade.value)
            .filter_map(|m| {
                let mut sides = layers
                    .iter()
                    .filter_map(|&l| self.layers.get(l))
                    .filter_map(|l| m.side_of(l));
                let first = sides.next()?;
                sides.all(|s| s == first).then_some((m.id, first))
            })
            .collect()
    }

    pub fn start_fades(&mut self, fades: &LaunchFades) {
        for (id, side) in fades {
            if let Some(m) = self.mixers.iter_mut().find(|m| m.id == *id) {
                m.fade_to(*side);
            }
        }
    }

    /// Name of the layer or group `id`, if it's there.
    pub fn mix_source_name(&self, id: Id) -> Option<&str> {
        let layer = self.layers.iter().find(|l| l.id == id).map(|l| &l.name);
        let group = || self.layergroups.iter().find(|g| g.id == id).map(|g| &g.name);
        layer.or_else(group).map(|n| n.value.as_str())
    }
}

// ------------------------------------------------------------------- REST

/// (HTTP status, message) of a refused request.
pub type ApiError = (u16, String);

fn bad(msg: impl Into<String>) -> ApiError {
    (400, msg.into())
}

/// Every mixer with its settings.
pub fn view(comp: &Composition) -> J {
    let source = |id: Option<Id>| {
        let Some(id) = id else { return J::Null };
        if let Some(i) = comp.layers.iter().position(|l| l.id == id) {
            json!({ "layer": i + 1, "name": comp.layers[i].name.value })
        } else if let Some(i) = comp.layergroups.iter().position(|g| g.id == id) {
            json!({ "group": i + 1, "name": comp.layergroups[i].name.value })
        } else {
            J::Null
        }
    };
    let one = |(i, m): (usize, &Mixer)| {
        json!({
            "mixer": i + 1,
            "name": m.name,
            "address": address(&comp.mixers, i),
            "a": source(m.a),
            "b": source(m.b),
            "fader": m.fader.value,
            "level_a": m.gain(MixSide::A),
            "level_b": m.gain(MixSide::B),
            "fading_to": m.fading_to().map(|s| if s == MixSide::A { "a" } else { "b" }),
            "curve_a": m.curve_a.value,
            "curve_b": m.curve_b.value,
            "time": m.time.value,
            "auto_fade": m.autofade.value,
        })
    };
    json!({ "mixers": comp.mixers.iter().enumerate().map(one).collect::<Vec<_>>() })
}

fn index_of(comp: &Composition, body: &J) -> Result<usize, ApiError> {
    let seg = match body.get("mixer") {
        Some(J::String(s)) => s.clone(),
        Some(J::Number(n)) => n.to_string(),
        _ => return Err(bad("'mixer' (number or name) is needed")),
    };
    find(&comp.mixers, &seg).ok_or_else(|| (404, format!("no mixer {seg}")))
}

/// A side's `{"layer": n}` / `{"group": n}` as an id; `null` empties it.
fn source_id(comp: &Composition, key: &str, v: &J) -> Result<Option<Id>, ApiError> {
    if v.is_null() {
        return Ok(None);
    }
    let at = |k: &str| {
        v.get(k)
            .and_then(J::as_u64)
            .and_then(|n| usize::try_from(n).ok())
            .and_then(|n| n.checked_sub(1))
    };
    let found = match (at("layer"), at("group")) {
        (Some(l), None) => comp.layers.get(l).map(|l| l.id),
        (None, Some(g)) => comp.layergroups.get(g).map(|g| g.id),
        _ => {
            return Err(bad(format!(
                "'{key}' must be {{\"layer\": n}}, {{\"group\": n}} or null"
            )));
        }
    };
    found
        .map(Some)
        .ok_or_else(|| (404, format!("'{key}': no such layer or group")))
}

fn settings(comp: &Composition, m: &mut Mixer, body: &J) -> Result<(), ApiError> {
    for (key, side) in [("a", MixSide::A), ("b", MixSide::B)] {
        if let Some(v) = body.get(key) {
            m.set_side(side, source_id(comp, key, v)?);
        }
    }
    // The same on both sides: `set_side` would leave one of them empty.
    if let (Some(a), Some(b)) = (body.get("a"), body.get("b"))
        && let (Some(a), Some(b)) = (source_id(comp, "a", a)?, source_id(comp, "b", b)?)
        && a == b
    {
        return Err(bad("'a' and 'b' must be different layers or groups"));
    }
    for (key, p) in [("curve_a", &mut m.curve_a), ("curve_b", &mut m.curve_b)] {
        let Some(v) = body.get(key) else { continue };
        let i = v
            .as_str()
            .and_then(|s| CURVES.iter().position(|c| norm(c) == norm(s)))
            .ok_or_else(|| bad(format!("'{key}' must be one of {}", CURVES.join(", "))))?;
        p.select(i);
    }
    for (key, p) in [("time", &mut m.time), ("fader", &mut m.fader)] {
        let Some(v) = body.get(key) else { continue };
        let x = v
            .as_f64()
            .filter(|x| (p.min..=p.max).contains(x))
            .ok_or_else(|| bad(format!("'{key}' must be a number {}..{}", p.min, p.max)))?;
        p.set(x);
    }
    if let Some(v) = body.get("auto_fade") {
        m.autofade.value = v.as_bool().ok_or_else(|| bad("'auto_fade' must be true or false"))?;
    }
    Ok(())
}

/// A REST edit (see the module's table). A refused one changes nothing.
pub fn edit(comp: &mut Composition, path: &str, body: &J) -> Result<J, ApiError> {
    let text = |key: &str| match body.get(key) {
        None | Some(J::Null) => Ok(None),
        Some(v) => v.as_str().map(Some).ok_or_else(|| bad(format!("'{key}' must be text"))),
    };
    let (i, name, added) = match path {
        "add" => {
            let name = text("name")?;
            comp.add_mixer();
            (comp.mixers.len() - 1, name, true)
        }
        "set" => (index_of(comp, body)?, text("rename")?, false),
        "remove" => {
            let i = index_of(comp, body)?;
            comp.mixers.remove(i);
            return Ok(json!({}));
        }
        _ => return Err((404, format!("unknown mixers edit '{path}'"))),
    };
    let before = comp.mixers[i].clone();
    let mut m = before.clone();
    let done = settings(comp, &mut m, body).and_then(|()| {
        comp.mixers[i] = m;
        name.map_or(Ok(()), |n| comp.rename_mixer(i, n).map_err(bad))
    });
    if let Err(e) = done {
        if added {
            comp.mixers.pop();
        } else {
            comp.mixers[i] = before;
        }
        return Err(e);
    }
    Ok(json!({ "mixer": i + 1 }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::{self, Outcome, Selection, Value};
    use crate::history::History;

    /// Four layers; mixer 1 fades layer 1 (A) to layer 3 (B).
    fn comp() -> Composition {
        let mut c = Composition::new("T", 4, 2);
        c.add_mixer();
        (c.mixers[0].a, c.mixers[0].b) = (Some(c.layers[0].id), Some(c.layers[2].id));
        c
    }

    fn levels(c: &Composition) -> Vec<f32> {
        c.layer_mix().iter().map(|m| m.opacity).collect()
    }

    fn press(c: &mut Composition, address: &str) -> Outcome {
        control::apply(c, &Selection::default(), address, &Value::Trigger)
    }

    #[test]
    fn curves() {
        for (i, name) in CURVES.iter().enumerate() {
            assert_eq!(curve_gain(i, 0.0, false), 0.0, "{name} off");
            assert_eq!(curve_gain(i, 1.0, true), 1.0, "{name} on");
            let mut last = 0.0;
            for k in 0..=20 {
                let g = curve_gain(i, k as f64 / 20.0, true);
                assert!((0.0..=1.0).contains(&g) && g >= last, "{name} rises");
                last = g;
            }
        }
        let mid = |i| (curve_gain(i, 0.5, false), curve_gain(i, 0.5, true));
        assert_eq!(mid(0), (0.5, 0.5));
        assert_eq!(mid(2), (1.0, 1.0));
        assert_eq!(mid(3), (0.0, 0.0));
        assert_eq!(mid(4), (0.0, 1.0), "never both, never neither");
        assert_eq!(mid(5), (1.0, 1.0));
        assert_eq!(CURVES.len(), CURVE_HELP.len());
    }

    #[test]
    fn fades_two_layers_and_leaves_the_rest() {
        let mut c = comp();
        assert_eq!(levels(&c), [1.0, 1.0, 0.0, 1.0]);
        c.mixers[0].fader.set(0.25);
        assert_eq!(levels(&c), [0.75, 1.0, 0.25, 1.0]);
        // Audio goes along.
        let a: Vec<f32> = c.audio_mix().iter().map(|m| m.gain).collect();
        assert_eq!(a, [0.75, 1.0, 0.25, 1.0]);
        // A second mixer on the same layer multiplies.
        c.add_mixer();
        c.mixers[1].b = c.mixers[0].a;
        c.mixers[1].fader.set(0.5);
        assert_eq!(levels(&c)[0], 0.375);
        assert_eq!(c.mixers[1].name, "Mixer 2");
        // A side whose layer is gone is empty.
        c.layers.remove(2);
        assert_eq!(levels(&c), [0.375, 1.0, 1.0]);
    }

    #[test]
    fn groups_on_a_side() {
        let mut c = comp();
        c.new_group(&[1, 2], "G");
        let g = c.layergroups[0].id;
        c.mixers[0].b = Some(g);
        c.mixers[0].fader.set(0.25);
        assert_eq!(c.group_mix()[0].opacity, 0.25);
        assert_eq!(c.group_audio_mix()[0].gain, 0.25);
        let grouped = c.layers.iter().position(|l| l.group == Some(g)).unwrap();
        assert_eq!(
            c.layer_mix()[grouped].opacity,
            1.0,
            "the group's level, not its layers'"
        );
        assert_eq!(c.audio_mix()[grouped].layer, 0.25);
        // A launch on a layer of the group is one on B.
        c.mixers[0].autofade.value = true;
        assert_eq!(c.launch_fades(&[grouped]), [(c.mixers[0].id, MixSide::B)]);
    }

    #[test]
    fn sides_swap() {
        let mut c = comp();
        let (a, b) = (c.mixers[0].a, c.mixers[0].b);
        c.mixers[0].set_side(MixSide::A, b);
        assert_eq!((c.mixers[0].a, c.mixers[0].b), (b, a));
        c.mixers[0].set_side(MixSide::B, None);
        assert_eq!((c.mixers[0].a, c.mixers[0].b), (b, None));
    }

    #[test]
    fn fade_runs_over_its_time() {
        let mut c = comp();
        c.mixers[0].time.set(2.0);
        c.mixers[0].fade_to(MixSide::B);
        c.step_mixers(0.5);
        assert_eq!(c.mixers[0].fader.value, 0.25);
        assert_eq!(c.mixers[0].fading_to(), Some(MixSide::B));
        // Back from the middle: only the way it came.
        c.mixers[0].fade_to(MixSide::A);
        c.step_mixers(0.5);
        assert_eq!((c.mixers[0].fader.value, c.mixers[0].fading_to()), (0.0, None));
        // Taking the fader ends a fade.
        c.mixers[0].fade_to(MixSide::B);
        c.step_mixers(0.5);
        c.mixers[0].fader.set(0.6);
        c.step_mixers(0.5);
        assert_eq!((c.mixers[0].fader.value, c.mixers[0].fading_to()), (0.6, None));
        // No time: a cut.
        c.mixers[0].time.set(0.0);
        c.mixers[0].fade_to(MixSide::B);
        assert_eq!((c.mixers[0].fader.value, c.mixers[0].fading_to()), (1.0, None));
    }

    #[test]
    fn addresses() {
        let mut c = comp();
        assert_eq!(address(&c.mixers, 0), "/composition/mixers/mixer1");
        assert_eq!(press(&mut c, "/composition/mixers/1/cut"), Outcome::Changed);
        assert_eq!(c.mixers[0].fader.value, 1.0);
        press(&mut c, "/composition/mixers/mixer1/fade");
        assert_eq!(c.mixers[0].fading_to(), Some(MixSide::A));
        c.step_mixers(0.25);
        // Writing another parameter keeps the fade going.
        let sel = Selection::default();
        control::apply(&mut c, &sel, "/composition/master", &Value::Float(0.5));
        assert_eq!(c.mixers[0].fading_to(), Some(MixSide::A));
        press(&mut c, "/composition/mixers/1/fade");
        assert_eq!(c.mixers[0].fading_to(), Some(MixSide::B), "Fade again turns it round");
        let off = control::apply(&mut c, &sel, "/composition/mixers/1/cuta", &Value::Bool(false));
        assert_eq!(off, Outcome::Ignored, "a release");
        press(&mut c, "/composition/mixers/1/cuta");
        assert_eq!((c.mixers[0].fader.value, c.mixers[0].fading_to()), (0.0, None));
        let a = "/composition/mixers/mixer1/fader";
        assert_eq!(control::apply(&mut c, &sel, a, &Value::Float(0.5)), Outcome::Changed);
        assert_eq!(control::read(&mut c, &sel, a), Some(Value::Float(0.5)));
        let ids = control::param_addresses(&c);
        assert_eq!(ids.get(&c.mixers[0].fader.id).map(String::as_str), Some(a));
        assert_eq!(press(&mut c, "/composition/mixers/mixer1/autofade"), Outcome::Changed);
        assert!(c.mixers[0].autofade.value);
        assert_eq!(press(&mut c, "/composition/mixers/2/cut"), Outcome::Unknown);
        assert_eq!(press(&mut c, "/composition/mixers/1/zap"), Outcome::Unknown);
        c.add_mixer();
        assert_eq!(
            control::expand(&mut c, &sel, "/composition/mixers/*/fadeb"),
            ["/composition/mixers/1/fadeb", "/composition/mixers/2/fadeb"]
        );
    }

    #[test]
    fn auto_fade_on_launch() {
        let mut c = comp();
        assert!(c.launch_fades(&[2]).is_empty(), "off");
        c.mixers[0].autofade.value = true;
        let id = c.mixers[0].id;
        assert_eq!(c.launch_fades(&[2]), [(id, MixSide::B)]);
        assert_eq!(c.launch_fades(&[0, 1]), [(id, MixSide::A)]);
        assert!(c.launch_fades(&[1, 3]).is_empty());
        assert!(c.launch_fades(&[0, 1, 2]).is_empty(), "a column on both sides");
        let f = c.launch_fades(&[2]);
        c.start_fades(&f);
        assert_eq!(c.mixers[0].fading_to(), Some(MixSide::B));
        c.mixers[0].cut_to(MixSide::B);
        c.start_fades(&f);
        assert_eq!(c.mixers[0].fading_to(), None, "it's there already");
    }

    #[test]
    fn saved_and_undone_but_not_the_fader() {
        let mut c = comp();
        let mut h = History::default();
        h.reset(&c);
        c.mixers[0].fade_to(MixSide::B);
        c.step_mixers(0.3);
        assert!(!h.commit(&c), "a moving fader isn't an edit");
        c.mixers[0].time.set(3.0);
        assert!(h.commit(&c), "its settings are");
        let mut back = h.undo(&c).unwrap();
        assert_eq!(back.mixers[0].fader.value, 0.0);
        keep_faders(&mut back, &c);
        assert_eq!(back.mixers[0].time.value, 1.0);
        assert_eq!(back.mixers[0].fader.value, c.mixers[0].fader.value);
        assert_eq!(back.mixers[0].fading_to(), Some(MixSide::B));
        // Files: the fader is saved, a running fade isn't; none written without mixers.
        let j = serde_json::to_string(&c).unwrap();
        let loaded: Composition = serde_json::from_str(&j).unwrap();
        assert_eq!(loaded.mixers[0].fader.value, c.mixers[0].fader.value);
        assert_eq!(loaded.mixers[0].fading_to(), None);
        let none = serde_json::to_string(&Composition::new("T", 1, 1)).unwrap();
        assert!(!none.contains("mixers"));
        // A parameter cue records the fader like any other value.
        let before = crate::showcues::edit_values(&c);
        c.mixers[0].cut_to(MixSide::A);
        let after = crate::showcues::edit_values(&c);
        assert_eq!(
            crate::showcues::changed(&before, &after),
            ["/composition/mixers/mixer1/fader"]
        );
    }

    #[test]
    fn fader_follows_signals() {
        let mut c = comp();
        let s = c.signals.add_value(&mut c.ids, 0.25);
        let a = "/composition/mixers/1/fader";
        crate::signal::api::connect(&mut c, &Selection::default(), a, s).unwrap();
        let frame = c.signals.step(&Default::default());
        c.drive(&crate::drive::DriveFrame {
            signals: Some(&frame),
            ..Default::default()
        });
        assert_eq!(c.mixers[0].fader.value, 0.25);
        // A button takes over until the signal moves again.
        press(&mut c, "/composition/mixers/1/cutb");
        c.drive(&crate::drive::DriveFrame {
            signals: Some(&frame),
            ..Default::default()
        });
        assert_eq!(c.mixers[0].fader.value, 1.0);
    }

    #[test]
    fn rest_edits() {
        let mut c = comp();
        let r = edit(
            &mut c,
            "add",
            &json!({ "name": "Drums", "a": { "layer": 2 }, "b": { "layer": 4 }, "curve_b": "hold", "time": 0.5, "auto_fade": true }),
        );
        assert_eq!(r, Ok(json!({ "mixer": 2 })));
        let v = view(&c);
        let m = &v["mixers"][1];
        assert_eq!(m["address"], "/composition/mixers/drums");
        assert_eq!((&m["b"]["layer"], &m["curve_b"]), (&json!(4), &json!("Hold")));
        let before = c.clone();
        for (path, body, code) in [
            ("add", json!({ "a": { "layer": 9 } }), 404),
            ("add", json!({ "name": "mixer 1" }), 400),
            ("add", json!({ "a": { "layer": 1 }, "b": { "layer": 1 } }), 400),
            (
                "set",
                json!({ "mixer": "drums", "a": { "layer": 3 }, "b": { "layer": 3 } }),
                400,
            ),
            ("set", json!({ "mixer": "drums", "time": 2, "rename": "7" }), 400),
            ("set", json!({ "mixer": "drums", "a": { "layer": 1 }, "fader": 2 }), 400),
            ("set", json!({ "mixer": 3 }), 404),
            ("set", json!({}), 400),
            ("zap", json!({}), 404),
        ] {
            assert_eq!(edit(&mut c, path, &body).map_err(|e| e.0), Err(code), "{path} {body}");
            assert_eq!(c.mixers, before.mixers, "nothing changed: {path} {body}");
        }
        edit(&mut c, "set", &json!({ "mixer": "drums", "b": null, "rename": "Bass" })).unwrap();
        assert_eq!((c.mixers[1].b, c.mixers[1].name.as_str()), (None, "Bass"));
        edit(&mut c, "remove", &json!({ "mixer": 2 })).unwrap();
        assert_eq!(c.mixers.len(), 1);
    }
}

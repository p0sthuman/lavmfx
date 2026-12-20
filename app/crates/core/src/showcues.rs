//! Parameter cues (shown as "Parameter Cues"; called show cues in the code):
//! stored looks. A cue holds values for control
//! addresses; recalling it fades the composition there over its transition
//! time along a curve. Range parameters glide (in their 0..1 position);
//! switches, choices and text change at the start.
//!
//! (Not to be confused with a clip's cue points, [`crate::cues`].)
//!
//! The fade changes the composition through [`control::apply`] like any
//! controller, so it becomes one undo step once it has finished.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::control::{self, Selection, Value};
use crate::model::Composition;

/// A stored value (what [`control::read`] gives, minus the momentary kinds).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CueValue {
    Bool(bool),
    Int(i64),
    /// Range parameters: their 0..1 position.
    Float(f64),
    Text(String),
}

impl CueValue {
    pub fn from_value(v: Value) -> Option<Self> {
        Some(match v {
            Value::Bool(b) => CueValue::Bool(b),
            Value::Int(i) => CueValue::Int(i),
            Value::Float(f) => CueValue::Float(f),
            Value::Str(s) => CueValue::Text(s),
            Value::Trigger | Value::Step(_) => return None,
        })
    }

    pub fn to_value(&self) -> Value {
        match self {
            CueValue::Bool(b) => Value::Bool(*b),
            CueValue::Int(i) => Value::Int(*i),
            CueValue::Float(f) => Value::Float(*f),
            CueValue::Text(s) => Value::Str(s.clone()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CueEntry {
    pub address: String,
    pub value: CueValue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Curve {
    #[default]
    Linear,
    /// Slow start and end.
    Smooth,
    EaseIn,
    EaseOut,
}

impl Curve {
    pub const ALL: [(Curve, &str); 4] = [
        (Curve::Linear, "Linear"),
        (Curve::Smooth, "Smooth"),
        (Curve::EaseIn, "Ease In"),
        (Curve::EaseOut, "Ease Out"),
    ];

    /// Progress 0..1 → eased 0..1.
    pub fn eval(self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Curve::Linear => t,
            Curve::Smooth => t * t * (3.0 - 2.0 * t),
            Curve::EaseIn => t * t,
            Curve::EaseOut => 1.0 - (1.0 - t) * (1.0 - t),
        }
    }

    pub fn name(self) -> &'static str {
        Curve::ALL.iter().find(|(c, _)| *c == self).map_or("", |(_, n)| n)
    }
}

/// Longest transition.
pub const MAX_FADE_SECS: f64 = 600.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShowCue {
    pub id: u64,
    pub name: String,
    pub values: Vec<CueEntry>,
    /// Seconds to fade in (0 = cut).
    pub fade: f64,
    pub curve: Curve,
}

impl Default for ShowCue {
    fn default() -> Self {
        Self {
            id: 0,
            name: "Cue".into(),
            values: Vec::new(),
            fade: 2.0,
            curve: Curve::Smooth,
        }
    }
}

impl ShowCue {
    /// Store `value` for `address` (replacing what the cue had for it).
    pub fn set(&mut self, address: &str, value: CueValue) {
        match self.values.iter_mut().find(|e| e.address == address) {
            Some(e) => e.value = value,
            None => self.values.push(CueEntry {
                address: address.to_owned(),
                value,
            }),
        }
    }

    pub fn remove(&mut self, address: &str) -> bool {
        let n = self.values.len();
        self.values.retain(|e| e.address != address);
        self.values.len() != n
    }
}

/// The composition's cue list.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CueList {
    pub cues: Vec<ShowCue>,
    /// Id source for cues (kept apart from the composition's object ids).
    pub next_id: u64,
    /// How Auto steps through the cues (whether it runs isn't saved).
    pub auto: AutoPlay,
}

/// Auto: recall the next cue by itself every few bars.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoPlay {
    /// A random other cue each time, not the next in the list.
    pub random: bool,
    /// The cue before instead of the next (when not `random`).
    pub reverse: bool,
    /// Bars between recalls (4 beats each).
    pub bars: u32,
}

impl Default for AutoPlay {
    fn default() -> Self {
        Self {
            random: false,
            reverse: false,
            bars: 4,
        }
    }
}

/// Auto's next recall after the beat jumped back to `beats`: the next
/// multiple of `every` beats counted from bar 1, so after a resync the cues
/// fall every `every` beats from the new bar 1 again.
pub fn auto_realign(beats: f64, every: f64) -> f64 {
    let every = every.max(1.0);
    ((beats.max(0.0) / every).floor() + 1.0) * every
}

/// The cue Auto recalls next among `n`: in order after `current` (wrapping;
/// the first when none was recalled), backward with `reverse` (wrapping to
/// the last; the last first), or with `random` any other one, picked by `seed`.
pub fn auto_next(n: usize, current: Option<usize>, a: AutoPlay, seed: u64) -> Option<usize> {
    if n == 0 {
        return None;
    }
    if !a.random || n == 1 {
        let current = current.filter(|&c| c < n);
        return Some(if a.reverse {
            current.map_or(n - 1, |c| (c + n - 1) % n)
        } else {
            current.map_or(0, |c| (c + 1) % n)
        });
    }
    // xorshift64* of the seed, then a pick among the others.
    let mut x = seed ^ 0x9E37_79B9_7F4A_7C15;
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    let r = (x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as usize;
    Some(match current.filter(|&c| c < n) {
        Some(c) => (c + 1 + r % (n - 1)) % n,
        None => r % n,
    })
}

impl CueList {
    pub fn is_empty(&self) -> bool {
        self.cues.is_empty()
    }

    /// Add a cue named "Cue n" with `values`; its index.
    pub fn add(&mut self, values: Vec<CueEntry>) -> usize {
        self.next_id = self.next_id.max(self.cues.iter().map(|c| c.id).max().unwrap_or(0)) + 1;
        let n = (1..)
            .find(|n| !self.cues.iter().any(|c| c.name == format!("Cue {n}")))
            .unwrap_or(1);
        self.cues.push(ShowCue {
            id: self.next_id,
            name: format!("Cue {n}"),
            values,
            ..Default::default()
        });
        self.cues.len() - 1
    }

    pub fn index_of(&self, id: u64) -> Option<usize> {
        self.cues.iter().position(|c| c.id == id)
    }
}

/// Current values of `addresses` (those that can be read and stored). An
/// effect with any parameter among them also gets its bypass stored, so
/// recalling the cue turns the effect back on (or off) as it was, even when
/// it was bypassed by hand since.
pub fn capture(comp: &mut Composition, sel: &Selection, addresses: &[String]) -> Vec<CueEntry> {
    let addresses = with_effect_bypass(addresses);
    // One read per owner, not per address (a base look reads thousands).
    control::read_many(comp, sel, &addresses)
        .into_iter()
        .zip(&addresses)
        .filter_map(|(v, a)| {
            Some(CueEntry {
                address: a.clone(),
                value: CueValue::from_value(v?)?,
            })
        })
        .collect()
}

/// `addresses` plus the bypass of every effect they reach into (once each).
fn with_effect_bypass(addresses: &[String]) -> Vec<String> {
    let mut out = addresses.to_vec();
    let mut seen: std::collections::HashSet<&str> = addresses.iter().map(String::as_str).collect();
    let extra: Vec<String> = addresses.iter().filter_map(|a| effect_bypass_address(a)).collect();
    for b in &extra {
        if seen.insert(b.as_str()) {
            out.push(b.clone());
        }
    }
    out
}

/// The bypass address of the effect a parameter address belongs to:
/// `…/video/effects/blur/params/blur` → `…/video/effects/blur/bypassed`
/// (audio effects too). `None` outside effects.
fn effect_bypass_address(address: &str) -> Option<String> {
    const EFFECTS: &str = "/effects/";
    let i = address.rfind(EFFECTS)? + EFFECTS.len();
    let effect = &address[i..];
    let end = effect.find('/')?;
    (effect[end..] != *"/bypassed").then(|| format!("{}{}/bypassed", &address[..i], &effect[..end]))
}

/// Value types a cue stores (names and other text, and events, aren't looks).
fn recordable(p: &serde_json::Value) -> bool {
    matches!(
        p.get("valuetype").and_then(serde_json::Value::as_str),
        Some("ParamRange" | "ParamBoolean" | "ParamChoice" | "ParamNumber" | "ParamColor")
    )
}

/// The render size of the composition, a group, layer or clip: canvas setup,
/// not part of a look (a fade would resize every render texture each frame).
/// Effect params named width / height are still looks.
fn canvas_size(address: &str) -> bool {
    address.ends_with("/video/width") || address.ends_with("/video/height")
}

/// Parameter values as edits see them (no animated values, play positions,
/// selection: see [`crate::history::undo_json`]), by control address.
/// Only the value itself counts (`value` / `index`).
pub fn edit_values(comp: &Composition) -> HashMap<String, serde_json::Value> {
    let mut v = crate::history::undo_json(comp);
    if let Some(m) = v.as_object_mut() {
        m.remove("decks");
        m.remove("cuelist");
        m.remove("timeline");
        m.remove("bins");
    }
    let mut out = HashMap::new();
    control::walk_params(&v, "/composition".to_owned(), &mut |path, p| {
        if recordable(p) && !canvas_size(&path) {
            let key = serde_json::json!([p.get("value"), p.get("index")]);
            out.insert(path, key);
        }
    });
    out
}

/// Addresses whose value differs between two [`edit_values`] (new ones too).
pub fn changed(before: &HashMap<String, serde_json::Value>, after: &HashMap<String, serde_json::Value>) -> Vec<String> {
    let mut out: Vec<String> = after
        .iter()
        .filter(|(a, v)| before.get(*a) != Some(*v))
        .map(|(a, _)| a.clone())
        .collect();
    out.sort();
    out
}

/// Everything that makes the look: composition, groups, layers and their
/// effects, not each clip slot's own settings (a big grid has thousands).
pub fn base_look(comp: &mut Composition, sel: &Selection) -> Vec<CueEntry> {
    let addresses = base_look_addresses(comp);
    capture(comp, sel, &addresses)
}

/// The addresses [`base_look`] stores, sorted (the slow part: it reads every
/// value, so the app runs it on a worker).
pub fn base_look_addresses(comp: &Composition) -> Vec<String> {
    let mut addresses: Vec<String> = edit_values(comp)
        .into_keys()
        .filter(|a| !a.contains("/clips/"))
        .collect();
    addresses.sort();
    addresses
}

/// A running recall.
#[derive(Debug, Clone)]
pub struct Fade {
    pub cue_id: u64,
    /// Range parameters: (address, from, to), all 0..1.
    glides: Vec<(String, f64, f64)>,
    elapsed: f64,
    secs: f64,
    curve: Curve,
}

impl Fade {
    /// Start recalling `cue`: switches / choices / text are set now, range
    /// parameters glide from where they are. A cut (fade 0) sets all at once.
    pub fn start(comp: &mut Composition, sel: &Selection, cue: &ShowCue) -> Fade {
        let mut glides = Vec::new();
        let mut now = Vec::new();
        let secs = cue.fade.clamp(0.0, MAX_FADE_SECS);
        let addresses: Vec<String> = cue.values.iter().map(|e| e.address.clone()).collect();
        let current = control::read_many(comp, sel, &addresses);
        for (e, cur) in cue.values.iter().zip(current) {
            match (&e.value, cur) {
                (CueValue::Float(to), Some(Value::Float(from))) if secs > 0.0 => {
                    // Already there: nothing to glide (most of a base look).
                    if (from - to).abs() > 1e-9 {
                        glides.push((e.address.clone(), from, *to));
                    }
                }
                (CueValue::Float(to), Some(Value::Float(from))) if (from - to).abs() <= 1e-9 => {}
                _ => now.push((e.address.clone(), e.value.to_value())),
            }
        }
        control::apply_many(comp, sel, &now);
        Fade {
            cue_id: cue.id,
            glides,
            elapsed: 0.0,
            secs,
            curve: cue.curve,
        }
    }

    /// Move on by `dt` seconds; true when the fade is over.
    pub fn step(&mut self, comp: &mut Composition, sel: &Selection, dt: f64) -> bool {
        self.elapsed += dt.max(0.0);
        let t = if self.secs > 0.0 { self.elapsed / self.secs } else { 1.0 };
        let k = self.curve.eval(t);
        let values: Vec<(String, Value)> = self
            .glides
            .iter()
            .map(|(a, from, to)| (a.clone(), Value::Float(from + (to - from) * k)))
            .collect();
        control::apply_many(comp, sel, &values);
        t >= 1.0
    }

    /// 0..1 of the way.
    pub fn progress(&self) -> f64 {
        if self.secs > 0.0 {
            (self.elapsed / self.secs).min(1.0)
        } else {
            1.0
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn auto_realigns_after_resync() {
        // 8 bars = 32 beats: just after a resync the next recall is at bar 9.
        assert_eq!(auto_realign(0.0, 32.0), 32.0);
        assert_eq!(auto_realign(0.4, 32.0), 32.0);
        assert_eq!(auto_realign(40.0, 32.0), 64.0);
        assert_eq!(auto_realign(-3.0, 32.0), 32.0);
    }

    use super::*;

    #[test]
    fn render_sizes_are_not_looks() {
        assert!(canvas_size("/composition/video/width"));
        assert!(canvas_size("/composition/layers/2/video/height"));
        assert!(!canvas_size(
            "/composition/layers/6/video/effects/stripper/params/maxwidth"
        ));
        let mut c = comp();
        let addrs = base_look_addresses(&c);
        assert!(!addrs.iter().any(|a| canvas_size(a)));
        assert!(addrs.iter().any(|a| a == OPACITY), "looks still in");
        let _ = base_look(&mut c, &crate::control::Selection::default());
    }

    #[test]
    fn auto_in_order_wraps() {
        let a = AutoPlay::default();
        assert_eq!(auto_next(3, None, a, 0), Some(0));
        assert_eq!(auto_next(3, Some(0), a, 0), Some(1));
        assert_eq!(auto_next(3, Some(2), a, 0), Some(0));
        assert_eq!(auto_next(0, None, a, 0), None);
    }

    #[test]
    fn auto_reverse_wraps_to_the_last() {
        let a = AutoPlay {
            reverse: true,
            ..Default::default()
        };
        assert_eq!(auto_next(3, None, a, 0), Some(2), "starts at the last");
        assert_eq!(auto_next(3, Some(2), a, 0), Some(1));
        assert_eq!(auto_next(3, Some(0), a, 0), Some(2));
        assert_eq!(auto_next(1, Some(0), a, 0), Some(0));
    }

    #[test]
    fn auto_random_never_repeats_and_reaches_every_other_cue() {
        let mut seen = [false; 4];
        let a = AutoPlay {
            random: true,
            ..Default::default()
        };
        for seed in 0..200 {
            let i = auto_next(4, Some(1), a, seed).unwrap();
            assert_ne!(i, 1, "not the cue already showing");
            seen[i] = true;
        }
        assert_eq!(seen, [true, false, true, true]);
        assert_eq!(auto_next(1, Some(0), a, 5), Some(0), "one cue: that one");
    }

    #[test]
    fn auto_settings_load_from_old_files() {
        let l: CueList = serde_json::from_str(r#"{"cues": [], "next_id": 3}"#).unwrap();
        assert_eq!(l.auto, AutoPlay::default());
        assert_eq!(l.auto.bars, 4);
    }

    const OPACITY: &str = "/composition/layers/1/video/opacity";
    const BYPASS: &str = "/composition/layers/2/bypassed";
    const MASTER: &str = "/composition/master";

    fn comp() -> Composition {
        Composition::new("t", 2, 2)
    }

    fn read(c: &mut Composition, a: &str) -> Value {
        control::read(c, &Selection::default(), a).unwrap()
    }

    #[test]
    fn curves() {
        for (c, _) in Curve::ALL {
            assert_eq!(c.eval(0.0), 0.0);
            assert_eq!(c.eval(1.0), 1.0);
            assert_eq!(c.eval(2.0), 1.0, "clamped");
        }
        assert_eq!(Curve::Smooth.eval(0.5), 0.5);
        assert!(Curve::EaseIn.eval(0.5) < 0.5 && Curve::EaseOut.eval(0.5) > 0.5);
        assert_eq!(Curve::EaseOut.name(), "Ease Out");
    }

    #[test]
    fn capture_and_recall_with_a_fade() {
        let sel = Selection::default();
        let mut c = comp();
        // The look: opacity at 20 %, layer 2 bypassed.
        control::apply(&mut c, &sel, OPACITY, &Value::Float(0.2));
        control::apply(&mut c, &sel, BYPASS, &Value::Bool(true));
        let look = capture(&mut c, &sel, &[OPACITY.into(), BYPASS.into(), "/nowhere".into()]);
        assert_eq!(look.len(), 2, "unknown addresses are left out");
        let mut list = CueList::default();
        let i = list.add(look);
        list.cues[i].fade = 2.0;
        list.cues[i].curve = Curve::Linear;
        // Back to the start, then recall.
        control::apply(&mut c, &sel, OPACITY, &Value::Float(1.0));
        control::apply(&mut c, &sel, BYPASS, &Value::Bool(false));
        let mut f = Fade::start(&mut c, &sel, &list.cues[i]);
        assert_eq!(read(&mut c, BYPASS), Value::Bool(true), "switches change at the start");
        assert_eq!(read(&mut c, OPACITY), Value::Float(1.0), "ranges not yet");
        assert!(!f.step(&mut c, &sel, 1.0));
        let Value::Float(half) = read(&mut c, OPACITY) else {
            panic!()
        };
        assert!((half - 0.6).abs() < 1e-9, "halfway: {half}");
        assert_eq!(f.progress(), 0.5);
        assert!(f.step(&mut c, &sel, 1.5), "done");
        let Value::Float(end) = read(&mut c, OPACITY) else {
            panic!()
        };
        assert!((end - 0.2).abs() < 1e-9);
    }

    #[test]
    fn a_cut_sets_everything_at_once() {
        let sel = Selection::default();
        let mut c = comp();
        let mut cue = ShowCue {
            fade: 0.0,
            ..Default::default()
        };
        cue.set(MASTER, CueValue::Float(0.5));
        cue.set(MASTER, CueValue::Float(0.25));
        assert_eq!(cue.values.len(), 1, "set replaces");
        let mut f = Fade::start(&mut c, &sel, &cue);
        assert_eq!(read(&mut c, MASTER), Value::Float(0.25));
        assert!(f.step(&mut c, &sel, 0.0));
        assert!(cue.remove(MASTER));
        assert!(!cue.remove(MASTER));
    }

    #[test]
    fn edits_are_found_and_base_look() {
        let sel = Selection::default();
        let mut c = comp();
        let ids = &mut c.ids;
        c.layers[0].clips[0].load_source(ids, "Solid Color");
        let before = edit_values(&c);
        assert!(before.contains_key(OPACITY));
        assert!(!before.keys().any(|a| a.ends_with("/name")), "names aren't looks");
        control::apply(&mut c, &sel, OPACITY, &Value::Float(0.3));
        control::apply(&mut c, &sel, BYPASS, &Value::Bool(true));
        assert_eq!(
            changed(&before, &edit_values(&c)),
            [OPACITY, BYPASS],
            "sorted by address"
        );
        assert!(changed(&edit_values(&c), &edit_values(&c)).is_empty());
        let look = base_look(&mut c, &sel);
        assert!(
            look.iter()
                .any(|e| e.address == OPACITY && e.value == CueValue::Float(0.3))
        );
        assert!(look.iter().all(|e| !e.address.contains("/clips/")), "no clip slots");
        assert!(look.len() > 20, "{} values", look.len());
    }

    #[test]
    fn names_ids_and_saving() {
        let mut list = CueList::default();
        list.add(Vec::new());
        list.add(Vec::new());
        assert_eq!(list.cues[1].name, "Cue 2");
        list.cues.remove(0);
        let i = list.add(Vec::new());
        assert_eq!(list.cues[i].name, "Cue 1", "a freed name is reused");
        assert_eq!(list.cues[i].id, 3, "ids are never reused");
        assert_eq!(list.index_of(3), Some(1));
        list.cues[0].set(BYPASS, CueValue::Bool(true));
        list.cues[0].set(MASTER, CueValue::Float(0.5));
        list.cues[0].set("/composition/name", CueValue::Text("x".into()));
        let mut c = comp();
        c.cuelist = list.clone();
        let back: Composition = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(back.cuelist, list);
        let empty = serde_json::to_string(&comp()).unwrap();
        assert!(!empty.contains("cuelist"), "not saved when empty");
    }

    #[test]
    fn effect_bypass_address_of_params() {
        let a = |s: &str| effect_bypass_address(s);
        assert_eq!(
            a("/composition/layers/1/video/effects/blur/params/blur").as_deref(),
            Some("/composition/layers/1/video/effects/blur/bypassed")
        );
        assert_eq!(
            a("/composition/layers/2/clips/3/audio/effects/lowpass/params/cutoff").as_deref(),
            Some("/composition/layers/2/clips/3/audio/effects/lowpass/bypassed")
        );
        assert_eq!(a("/composition/layers/1/video/effects/blur/bypassed"), None);
        assert_eq!(a("/composition/layers/1/video/opacity"), None);
    }

    #[test]
    fn cues_bring_back_effects_bypassed_by_hand() {
        use crate::effects::FxTarget;
        let mut c = comp();
        c.add_effect(FxTarget::Layer(0), "Blur", None).unwrap();
        let sel = Selection::default();
        let amount = "/composition/layers/1/video/effects/blur/params/blur";
        // REC: only the blur amount was edited.
        let look = capture(&mut c, &sel, &[amount.into()]);
        assert!(
            look.iter()
                .any(|e| e.address.ends_with("/blur/bypassed") && e.value == CueValue::Bool(false)),
            "the effect's bypass goes with its values: {look:?}"
        );
        let i = c.cuelist.add(look);
        let cue = c.cuelist.cues[i].clone();
        // Live: the effect is bypassed by hand.
        let blur = |c: &mut Composition| c.effects_mut(FxTarget::Layer(0)).unwrap().last_mut().unwrap().clone();
        c.effects_mut(FxTarget::Layer(0))
            .unwrap()
            .last_mut()
            .unwrap()
            .bypassed
            .as_mut()
            .unwrap()
            .value = true;
        assert!(blur(&mut c).is_bypassed());
        // Recalling the cue turns it back on.
        Fade::start(&mut c, &sel, &cue);
        assert!(!blur(&mut c).is_bypassed());
        // A cue without effect values leaves effects alone.
        let look = capture(&mut c, &sel, &["/composition/layers/1/video/opacity".into()]);
        assert!(!look.iter().any(|e| e.address.contains("/effects/")));
    }
}

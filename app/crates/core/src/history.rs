//! Composition undo / redo by snapshots.
//!
//! Every edit path (panels, keyboard, OSC, MIDI, REST) changes the
//! composition directly, so instead of wrapping each one in a command the app
//! calls [`History::commit`] once an interaction has settled: if the
//! composition differs from the last committed state, that state becomes an
//! undo step. The comparison ignores what changes without an edit: animated
//! values, play positions, the active deck, tempo, ids, and the effect /
//! dashboard defaults panels create on first display.
//!
//! A step shares every clip that didn't change with the step before it: clips
//! are nearly all of a composition, and 100 full copies of a big show took 5 GB.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::Value as J;

use crate::Id;
use crate::drive::ensure_links;
use crate::effects::FxTarget;
use crate::model::{Clip, Composition};

/// Steps kept.
pub const LIMIT: usize = 100;

/// One state of the composition, its clips shared with other steps.
pub struct Step {
    /// The composition with its clip lists emptied.
    rest: Composition,
    /// The clip lists, in the order of [`clip_lists`].
    clips: Vec<Vec<Arc<Clip>>>,
    /// [`undo_key`] of the whole composition.
    key: u64,
}

/// Every clip list: the layers', the inactive decks' and the Media Bins'.
fn clip_lists(c: &mut Composition) -> impl Iterator<Item = &mut Vec<Clip>> {
    let layers = c.layers.iter_mut().map(|l| &mut l.clips);
    let decks = c.decks.iter_mut().filter_map(|d| d.stash.as_mut());
    let bins = c.bins.iter_mut().flat_map(|b| &mut b.pages);
    layers
        .chain(decks.flat_map(|s| &mut s.clips))
        .chain(bins.map(|p| &mut p.clips))
}

impl Step {
    /// `c` as a step, sharing the clips that are the same in `prev`. Takes a
    /// while for a big composition (see [`undo_key`]): made on a worker thread.
    pub fn new(c: Composition, prev: Option<&Step>) -> Self {
        let key = undo_key(&c);
        Self::keyed(c, prev, key)
    }

    fn keyed(mut c: Composition, prev: Option<&Step>, key: u64) -> Self {
        let old: HashMap<Id, &Arc<Clip>> = prev
            .iter()
            .flat_map(|p| p.clips.iter().flatten())
            .map(|k| (k.id, k))
            .collect();
        let clips = clip_lists(&mut c)
            .map(|list| {
                let share = |k: Clip| match old.get(&k.id) {
                    Some(o) if ***o == k => Arc::clone(o),
                    _ => Arc::new(k),
                };
                // Into a list of its own: collecting straight from the old one
                // would keep its memory (6.8 KB per clip) for the pointers.
                let mut shared = Vec::with_capacity(list.len());
                shared.extend(std::mem::take(list).into_iter().map(share));
                shared
            })
            .collect();
        Self { rest: c, clips, key }
    }

    /// The whole composition again.
    fn composition(&self) -> Composition {
        let mut c = self.rest.clone();
        for (list, clips) in clip_lists(&mut c).zip(&self.clips) {
            *list = clips.iter().map(|k| Clip::clone(k)).collect();
        }
        c
    }
}

#[derive(Default)]
pub struct History {
    undo: Vec<Arc<Step>>,
    redo: Vec<Arc<Step>>,
    /// Last committed state.
    base: Option<Arc<Step>>,
}

impl History {
    /// Forget all steps; `c` is the new starting point (load / new).
    pub fn reset(&mut self, c: &Composition) {
        self.undo.clear();
        self.redo.clear();
        self.base = Some(Arc::new(Step::new(c.clone(), None)));
    }

    /// Last committed state, for making the next [`Step`] elsewhere.
    pub fn base(&self) -> Option<Arc<Step>> {
        self.base.clone()
    }

    /// Record a step if `c` differs from the last committed state.
    pub fn commit(&mut self, c: &Composition) -> bool {
        self.commit_step(Step::new(c.clone(), self.base.as_deref()))
    }

    /// [`commit`](Self::commit) with the step made elsewhere (its key takes
    /// ~0.2 s for a 10 000-slot composition: the app makes it on a worker thread).
    pub fn commit_step(&mut self, step: Step) -> bool {
        if self.base.as_ref().is_some_and(|b| b.key == step.key) {
            return false;
        }
        let first = self.base.is_none();
        if let Some(b) = self.base.replace(Arc::new(step)) {
            self.undo.push(b);
            if self.undo.len() > LIMIT {
                self.undo.remove(0);
            }
            self.redo.clear();
        }
        !first
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// The state before the last step (call [`commit`](Self::commit) first).
    pub fn undo(&mut self, cur: &Composition) -> Option<Composition> {
        let prev = self.undo.pop()?;
        let now = self.current(cur);
        self.redo.push(now);
        let c = prev.composition();
        self.base = Some(prev);
        Some(c)
    }

    pub fn redo(&mut self, cur: &Composition) -> Option<Composition> {
        let next = self.redo.pop()?;
        let now = self.current(cur);
        self.undo.push(now);
        let c = next.composition();
        self.base = Some(next);
        Some(c)
    }

    /// `cur`, just committed, as a step: it may differ from the base in what
    /// isn't an edit (play positions…), but has the same key.
    fn current(&self, cur: &Composition) -> Arc<Step> {
        let base = self.base.as_deref();
        let key = base.map_or_else(|| undo_key(cur), |b| b.key);
        Arc::new(Step::keyed(cur.clone(), base, key))
    }
}

/// What [`History`] compares: a hash of [`undo_json`] (a hash, not the JSON:
/// freeing a 10 000-slot composition's JSON on the UI thread took ~40 ms).
pub fn undo_key(c: &Composition) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    undo_json(c).to_string().hash(&mut h);
    h.finish()
}

/// The composition with lazily created defaults filled in on every deck, as
/// JSON without volatile fields.
pub fn undo_json(c: &Composition) -> J {
    let mut c = c.clone();
    for d in 0..c.decks.len() {
        c.select_deck(d);
        fill_defaults(&mut c);
    }
    c.select_deck(0);
    let mut v = serde_json::to_value(&c).unwrap_or_default();
    strip(&mut v);
    // The page a Media Bin shows is a view change, like the selection.
    if let Some(bins) = v.get_mut("bins").and_then(J::as_array_mut) {
        for b in bins.iter_mut().filter_map(J::as_object_mut) {
            b.remove("page");
        }
    }
    // A mixer's fader is played, not edited (see `crate::mixer`).
    if let Some(mixers) = v.get_mut("mixers").and_then(J::as_array_mut) {
        for f in mixers.iter_mut().filter_map(|m| m.get_mut("fader")?.as_object_mut()) {
            f.remove("value");
        }
    }
    v
}

fn fill_defaults(c: &mut Composition) {
    let _ = c.effects_mut(FxTarget::Composition);
    for g in 0..c.layergroups.len() {
        let _ = c.effects_mut(FxTarget::Group(g));
    }
    for l in 0..c.layers.len() {
        let _ = c.effects_mut(FxTarget::Layer(l));
        for k in 0..c.layers[l].clips.len() {
            let _ = c.effects_mut(FxTarget::Clip(l, k));
        }
    }
    let ids = &mut c.ids;
    ensure_links(&mut c.dashboard, ids);
    for g in &mut c.layergroups {
        ensure_links(&mut g.dashboard, ids);
    }
    for l in &mut c.layers {
        ensure_links(&mut l.dashboard, ids);
        l.autopilot_mut(ids);
        for k in &mut l.clips {
            ensure_links(&mut k.dashboard, ids);
            if !k.is_empty() {
                k.autopilot_mut(ids); // created when the Clip panel shows it
            }
            if let Some(t) = &mut k.transport {
                t.ensure_crossfade(ids);
                t.ensure_random(ids); // created when it plays or its panel shows
            }
        }
    }
}

fn strip(v: &mut J) {
    match v {
        J::Object(m) => {
            // `screen_name` / `slice_name`: Slice Chase's cache for finding
            // slices again (relinking it isn't an edit). `collapsed`: an
            // effect folded in its panel, `view_state` the panels' look (view
            // changes, not edits).
            for k in [
                "id",
                "ids",
                "selected",
                "tempo_controller",
                "screen_name",
                "slice_name",
                "collapsed",
                "view_state",
            ] {
                m.remove(k);
            }
            // Animated values move without an edit: a drive, or enabled
            // bound signals.
            let driven = m
                .get("drive")
                .and_then(|d| d.get("source"))
                .is_some_and(|s| s.as_str() != Some("Basic"))
                || m.get("inputs")
                    .and_then(|i| i.get("bindings"))
                    .and_then(J::as_array)
                    .is_some_and(|b| b.iter().any(|b| b.get("enabled") != Some(&J::Bool(false))));
            if driven {
                m.remove("value");
            }
            // The own value under bound inputs moves with a hand on the
            // slider, like the value it stands in for.
            if let Some(i) = m.get_mut("inputs").and_then(J::as_object_mut) {
                i.remove("own");
            }
            // Toggles that stand for the layers show the selection.
            if m.get("control").and_then(J::as_str) == Some("Toggles")
                && m.get("layers") == Some(&J::Bool(true))
                && let Some(toggles) = m.get_mut("toggles").and_then(J::as_array_mut)
            {
                for t in toggles.iter_mut().filter_map(J::as_object_mut) {
                    t.remove("value");
                }
            }
            if let Some(t) = m.get_mut("transport").and_then(J::as_object_mut) {
                t.remove("position");
            }
            m.values_mut().for_each(strip);
        }
        J::Array(a) => a.iter_mut().for_each(strip),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drive::Source;

    #[test]
    fn play_mode_settings_appear_without_a_step() {
        let mut c = Composition::new("T", 1, 1);
        let mut t = crate::Transport::Timeline(crate::TransportTimeline::new(&mut c.ids, 4.0));
        if let crate::Transport::Timeline(t) = &mut t {
            t.controls.playmode.select_value("Random");
        }
        c.layers[0].clips[0].transport = Some(t);
        let mut h = History::default();
        h.reset(&c);
        let t = c.layers[0].clips[0].transport.as_mut().unwrap();
        t.ensure_random(&mut c.ids);
        assert!(!h.commit(&c));
        let t = c.layers[0].clips[0].transport.as_mut().unwrap();
        t.random_mut().distance.as_mut().unwrap().set(0.3);
        assert!(h.commit(&c), "changing one is an edit");
    }

    #[test]
    fn steps_share_unchanged_clips_and_come_back_whole() {
        let mut c = Composition::new("T", 3, 4);
        c.add_deck("B");
        c.select_deck(1);
        c.add_bin("Bin");
        let clip = Clip::empty(&mut c.ids);
        c.bins[0].pages[0].clips.push(clip);
        let mut h = History::default();
        h.reset(&c);
        let before = c.clone();
        c.layers[1].clips[2].name.value = "changed".into();
        assert!(h.commit(&c));
        let (old, new) = (h.undo[0].clone(), h.base().unwrap());
        let pairs = || old.clips.iter().flatten().zip(new.clips.iter().flatten());
        assert!(pairs().count() > 13, "layers, the other deck and the bin");
        assert_eq!(pairs().filter(|(a, b)| !Arc::ptr_eq(a, b)).count(), 1);
        assert!(new.clips.iter().all(|l| l.capacity() <= l.len()), "no memory kept");
        // Nothing is lost on the way back and forth.
        let edited = c.clone();
        let c = h.undo(&c).unwrap();
        assert!(c == before);
        assert!(h.redo(&c).unwrap() == edited);
    }

    #[test]
    fn steps_only_for_edits() {
        let mut c = Composition::new("T", 2, 3);
        let mut h = History::default();
        h.reset(&c);
        // Lazy defaults (panel shown), tempo, deck switch, animated value: no step.
        let _ = c.effects_mut(FxTarget::Layer(0));
        ensure_links(&mut c.layers[1].dashboard, &mut c.ids);
        c.tempo_controller.tempo.value = 130.0;
        c.layers[0].master.set_source(Source::Timeline);
        assert!(h.commit(&c), "starting an animation is an edit");
        c.layers[0].master.value = 0.3;
        assert!(!h.commit(&c), "the animated value isn't");
        c.add_deck("B");
        assert!(h.commit(&c));
        c.select_deck(1);
        assert!(!h.commit(&c), "switching decks isn't an edit");
        // Edit, undo, redo.
        c.layers[1].bypassed.value = true;
        assert!(h.commit(&c));
        let before = h.undo(&c).unwrap();
        assert!(!before.layers[1].bypassed.value);
        let after = h.redo(&before).unwrap();
        assert!(after.layers[1].bypassed.value);
        assert!(h.can_undo() && !h.can_redo());
    }

    #[test]
    fn effect_fold_is_saved_but_not_an_edit() {
        let mut c = Composition::new("T", 1, 1);
        c.add_effect(FxTarget::Layer(0), "Blur", None).unwrap();
        let mut h = History::default();
        h.reset(&c);
        let fx = |c: &mut Composition| c.effects_mut(FxTarget::Layer(0)).unwrap().last_mut().unwrap().collapsed;
        assert!(!fx(&mut c));
        c.effects_mut(FxTarget::Layer(0)).unwrap().last_mut().unwrap().collapsed = true;
        assert!(!h.commit(&c), "folding an effect isn't an undo step");
        // Saved and loaded with the composition.
        let mut back: Composition = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert!(fx(&mut back));
        // Open effects don't write the field (older files and REST stay as they were).
        let open = serde_json::to_string(&Composition::new("T", 1, 1)).unwrap();
        assert!(!open.contains("collapsed"));
    }

    #[test]
    fn view_state_is_saved_but_not_an_edit() {
        let mut c = Composition::new("T", 1, 1);
        let mut h = History::default();
        h.reset(&c);
        let key = undo_key(&c);
        c.view_state.set_fold("Layer/\"Video\"", false, true);
        c.view_state
            .orders
            .insert("Layer".into(), vec!["Video".into(), "Layer".into()]);
        c.view_state.selected_layer = Some(c.layers[0].id);
        assert!(!h.commit(&c), "folding a panel section isn't an undo step");
        assert_eq!(undo_key(&c), key, "nor an unsaved change");
        let back: Composition = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(back.view_state, c.view_state, "saved and loaded");
        let rest = crate::control::owner_json(&c, &crate::control::Selection::default(), "/composition").unwrap();
        assert!(rest.get("view_state").is_none(), "not in the REST shape");
        assert!(
            !serde_json::to_string(&Composition::new("T", 1, 1))
                .unwrap()
                .contains("view_state")
        );
    }
}

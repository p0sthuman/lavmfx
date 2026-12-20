//! Playing Media Bin clips ([`lavmfx_core::bin`]): a launch picks a layer by
//! the bin's voice mode, waits for the bin's quantise boundary, and plays a
//! staged copy of the clip there through the normal playback path (deck
//! [`STAGE_DECK`], under the clip's own id). Bins that preload keep the
//! files of their shown page open, so a launch starts at once. Bins with
//! auto-eject take a clip off its layer once it has played through.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use lavmfx_core::Id;
use lavmfx_core::bin;
use lavmfx_core::timeline::{self, STAGE_DECK};

use super::LavmfxApp;
use super::live::{next_snap, snap_beats};
use crate::playback::{Opening, Playback, Slot};

/// A file opened ahead for a bin clip: still opening, or open.
enum Ahead {
    Opening(Opening),
    Ready(lavmfx_media::Player),
}

#[derive(Default)]
pub struct BinRun {
    /// Launches waiting for their quantise boundary: (beat, bin id, clip id,
    /// layer id when the launch names one).
    queue: Vec<(f64, Id, Id, Option<Id>)>,
    /// Per bin clip id: when it was last launched (a counter; Poly frees the
    /// layer whose clip started longest ago).
    launched: HashMap<Id, u64>,
    stamp: u64,
    /// Files opened ahead, by bin clip id.
    ahead: HashMap<Id, Ahead>,
    /// Clips whose file failed to open ahead: not tried again while they
    /// stay on a preloading page.
    failed: HashSet<Id>,
}

impl BinRun {
    /// Forget everything (another composition).
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

impl LavmfxApp {
    /// The bin clip playing (or opening) on layer `li`, if any.
    fn bin_clip_on(&self, li: usize) -> Option<Id> {
        let opening = self.opening.get(li).and_then(Option::as_ref).map(|o| o.slot);
        opening
            .or_else(|| self.playing.get(li).and_then(Option::as_ref).map(|p| p.slot))
            .filter(|s| s.deck == STAGE_DECK && !timeline::is_timeline_staged(s.clip))
            .map(|s| s.clip)
    }

    /// Launch clip `clip` of bin `bin_id`: on the bin's quantise boundary,
    /// or now. The voice mode picks the layer.
    pub(crate) fn trigger_bin(&mut self, bin_id: Id, clip: Id) {
        self.queue_bin(bin_id, clip, None);
    }

    /// Launch a bin clip on layer `li`, whatever the bin's voice mode.
    pub(crate) fn trigger_bin_on(&mut self, bin_id: Id, clip: Id, li: usize) {
        let layer = self.comp.layers.get(li).map(|l| l.id);
        if layer.is_some() {
            self.queue_bin(bin_id, clip, layer);
        }
    }

    fn queue_bin(&mut self, bin_id: Id, clip: Id, layer: Option<Id>) {
        let Some(b) = self.comp.bin(bin_id) else { return };
        if b.find(clip).is_none() {
            return;
        }
        let snap = snap_beats(b.snap_option(&self.comp.clipbeatsnap.value));
        let now = self.clock.beats();
        let at = next_snap(now, snap);
        if snap <= 0.0 || self.clock.paused() || at <= now {
            self.trigger_bin_now(bin_id, clip, layer);
            return;
        }
        // A press for a named layer, or from a bin that plays one clip at a
        // time (Mono / Selected), replaces what waits there; Cycle and Poly
        // queue every press.
        match layer {
            Some(l) => self.bin_run.queue.retain(|q| q.3 != Some(l)),
            None if matches!(b.voice, bin::Voice::Mono | bin::Voice::Selected) => {
                self.bin_run.queue.retain(|q| q.1 != bin_id || q.3.is_some())
            }
            None => {}
        }
        self.bin_run.queue.push((at, bin_id, clip, layer));
    }

    /// Clips of bin `bin_id` waiting for their quantise boundary.
    pub(crate) fn bin_waiting(&self, bin_id: Id) -> Vec<Id> {
        self.bin_run
            .queue
            .iter()
            .filter(|q| q.1 == bin_id)
            .map(|q| q.2)
            .collect()
    }

    /// Ids of the bin clips on layers now.
    pub(crate) fn bin_clips_playing(&self) -> Vec<Id> {
        (0..self.playing.len()).filter_map(|li| self.bin_clip_on(li)).collect()
    }

    /// Launch a bin clip now: pick its layer (or take `layer`), stage it,
    /// start it.
    pub(crate) fn trigger_bin_now(&mut self, bin_id: Id, clip: Id, layer: Option<Id>) {
        let layers: Vec<Id> = self.comp.layers.iter().map(|l| l.id).collect();
        let selected = self
            .selected_layer
            .or(self.focus_layer())
            .and_then(|i| layers.get(i).copied());
        let on_layer: HashMap<Id, Option<u64>> = (0..layers.len())
            .map(|li| {
                let started = self
                    .bin_clip_on(li)
                    .map(|c| self.bin_run.launched.get(&c).copied().unwrap_or(0));
                (layers[li], started)
            })
            .collect();
        let Some(b) = self.comp.bin_mut(bin_id) else { return };
        let picked = match layer {
            Some(l) => Some(l),
            None => b.pick_layer(&layers, selected, |l| on_layer.get(&l).copied().flatten()),
        };
        let Some(layer) = picked else {
            self.status = format!("{}: no layer to play on", b.name);
            return;
        };
        let Some(li) = layers.iter().position(|&l| l == layer) else {
            return;
        };
        let Some(col) = bin::stage(&mut self.comp, clip) else {
            return;
        };
        let slot = Slot {
            deck: STAGE_DECK,
            layer: li,
            col,
            clip,
        };
        self.bin_run.stamp += 1;
        self.bin_run.launched.insert(clip, self.bin_run.stamp);
        self.ensure_layers();
        let staged = &self.comp.timeline.staged[col];
        if staged.source().is_some() {
            self.start_without_file(li, slot);
            return;
        }
        let Some(path) = staged.video_path().map(PathBuf::from) else {
            return;
        };
        if staged.is_missing() || !path.exists() {
            self.status = format!("Missing file: {}", path.display());
            return;
        }
        // Launching the clip that plays on the layer restarts it.
        if let Some(pb) = &mut self.playing[li]
            && pb.slot == slot
        {
            pb.scrub_to(0.0);
            pb.played = 0.0;
            self.opening[li] = None;
            return;
        }
        if let Some(Ahead::Ready(player)) = self.bin_run.ahead.remove(&clip) {
            let info = player.info().clone();
            self.fill_staged(slot, &info);
            self.opening[li] = None;
            let old = self.playing[li].take();
            self.transition_out(li, old);
            let mut pb = Playback::new(player, slot, 0.0);
            pb.crossfade_on = true;
            pb.native_bc = self.native_bc;
            self.playing[li] = Some(pb);
            self.status = format!("Layer {}: {}", li + 1, self.comp.timeline.staged[col].name.value);
            return;
        }
        let path = self.timeline_open_path(path);
        self.opening[li] = Some(Opening::spawn(path, slot, 0.0, self.native_bc));
    }

    /// Add a media file to page `page` of bin `bin_id` (at the end); the new
    /// clip's id. Folders aren't taken yet (folder-synced pages come later).
    pub(crate) fn add_file_to_bin(&mut self, bin_id: Id, page: usize, path: &Path) -> Option<Id> {
        let info = match super::probe_media(path) {
            Ok(i) => i,
            Err(e) => {
                self.status = e;
                return None;
            }
        };
        let mut clip = lavmfx_core::Clip::empty(&mut self.comp.ids);
        super::load_media(&mut clip, &mut self.comp.ids, &self.prefs, self.clock.bpm, path, &info);
        let id = clip.id;
        self.comp.bin_mut(bin_id)?.insert(page, usize::MAX, clip)?;
        Some(id)
    }

    /// Debug hook (`LAVMFX_SCREENSHOT_BIN=<media files>`, separated like
    /// PATH): a bin with those files and a Gradient source on page 1, a
    /// second page, Cycle voice on Layer 1, preload on, its panel open, the
    /// first file launched. `LAVMFX_SCREENSHOT_BIN_LIST=1` shows the list.
    pub(super) fn debug_bin_hook(&mut self) {
        let Some(files) = std::env::var_os("LAVMFX_SCREENSHOT_BIN") else {
            return;
        };
        if self.comp.layers.is_empty() {
            self.comp.add_layer();
            self.ensure_layers();
        }
        let id = self.comp.add_bin("");
        let added: Vec<Id> = std::env::split_paths(&files)
            .filter_map(|f| self.add_file_to_bin(id, 0, &f))
            .collect();
        let mut g = lavmfx_core::Clip::empty(&mut self.comp.ids);
        if g.load_source(&mut self.comp.ids, "Gradient")
            && let Some(b) = self.comp.bin_mut(id)
        {
            b.insert(0, usize::MAX, g);
        }
        self.comp.add_bin_page(id, "Loops");
        let layer = self.comp.layers.first().map(|l| l.id);
        if let Some(b) = self.comp.bin_mut(id) {
            b.voice = bin::Voice::Cycle;
            b.set_targets(&layer.into_iter().collect::<Vec<_>>());
            b.preload = true;
        }
        super::dock::open_bin_tab(&mut self.dock, (self.comp.bins.len() - 1) as u8);
        if std::env::var_os("LAVMFX_SCREENSHOT_BIN_LIST").is_some() {
            self.bin_views.entry(self.comp.bins.len() - 1).or_default().list = true;
        }
        log::info!("LAVMFX_SCREENSHOT_BIN: bin {id} with {} file(s)", added.len());
        if let Some(&clip) = added.first() {
            self.trigger_bin(id, clip);
        }
    }

    /// Once a frame, before playback: due launches, auto-eject, preload.
    pub(super) fn tick_bins(&mut self) {
        if self.comp.bins.is_empty() && self.bin_run.ahead.is_empty() && self.bin_run.queue.is_empty() {
            return;
        }
        // Due launches.
        let now = self.clock.beats();
        let paused = self.clock.paused();
        let (due, wait): (Vec<_>, Vec<_>) = std::mem::take(&mut self.bin_run.queue)
            .into_iter()
            .partition(|(at, ..)| *at <= now || paused);
        self.bin_run.queue = wait;
        for (_, b, c, l) in due {
            self.trigger_bin_now(b, c, l);
        }
        // Auto-eject: a clip that has played through leaves its layer.
        for li in 0..self.playing.len() {
            let Some(pb) = self.playing[li].as_ref() else { continue };
            let s = pb.slot;
            if s.deck != STAGE_DECK || timeline::is_timeline_staged(s.clip) {
                continue;
            }
            let eject = self
                .comp
                .find_bin_clip(s.clip)
                .is_some_and(|(b, _)| self.comp.bins[b].auto_eject);
            let dur = pb.duration();
            if eject && dur > 0.0 && pb.played >= dur {
                log::debug!("bin: clip {} played through, ejected from layer {}", s.clip, li + 1);
                self.stop_layer(li);
            }
        }
        self.tick_bin_preload();
        if !self.tl_run.playing() {
            self.unstage_unused();
        }
    }

    /// Keep the shown pages' files open ahead (bins with preload on).
    fn tick_bin_preload(&mut self) {
        let want: Vec<(Id, String)> = self.comp.bins.iter().flat_map(|b| b.preload_files()).collect();
        self.bin_run.ahead.retain(|id, _| want.iter().any(|(w, _)| w == id));
        self.bin_run.failed.retain(|id| want.iter().any(|(w, _)| w == id));
        for (id, path) in want {
            if self.bin_run.ahead.contains_key(&id) || self.bin_run.failed.contains(&id) || self.bin_clip_playing(id) {
                continue;
            }
            let path = self.timeline_open_path(PathBuf::from(path));
            // The slot is filled in at launch; the player only needs the file.
            let slot = Slot {
                deck: STAGE_DECK,
                layer: 0,
                col: 0,
                clip: id,
            };
            self.bin_run
                .ahead
                .insert(id, Ahead::Opening(Opening::spawn(path, slot, 0.0, self.native_bc)));
        }
        let mut failed = Vec::new();
        for (id, a) in self.bin_run.ahead.iter_mut() {
            if let Ahead::Opening(o) = a
                && let Some(r) = o.poll()
            {
                match r {
                    Ok(p) => *a = Ahead::Ready(p),
                    Err(e) => {
                        log::warn!("bin: opening clip {id} ahead failed: {e}");
                        failed.push(*id);
                    }
                }
            }
        }
        for id in failed {
            self.bin_run.ahead.remove(&id);
            self.bin_run.failed.insert(id);
        }
    }

    /// Whether bin clip `id` is on a layer now (its preloaded player was used).
    fn bin_clip_playing(&self, id: Id) -> bool {
        self.bin_clips_playing().contains(&id)
    }
}

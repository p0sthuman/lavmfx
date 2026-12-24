//! Playing Media Bin clips ([`lavmfx_core::bin`]): a launch picks a layer by
//! the bin's voice mode, waits for the bin's quantise boundary, and plays a
//! staged copy of the clip there through the normal playback path (deck
//! [`STAGE_DECK`], under the clip's own id). Bins that preload keep the
//! files of their shown page open, so a launch starts at once. Bins with
//! auto-eject take a clip off its layer once it has played through.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use lavmfx_core::Id;
use lavmfx_core::bin;
use lavmfx_core::timeline::{self, STAGE_DECK};

use super::LavmfxApp;
use super::live::{next_snap, snap_beats};
use crate::playback::{Opening, Playback, Slot};

/// A file opened ahead for a bin clip: still opening, or open.
enum Ahead {
    Opening(Opening),
    Ready(Box<lavmfx_media::Player>),
}

/// A launch waiting for its quantise boundary: (beat, bin id, clip id, layer
/// id when the launch names one, who launched it).
type Waiting = (f64, Id, Id, Option<Id>, By);

/// Who launched a bin clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum By {
    Hand,
    Autopilot,
    /// Autopilot of a layer set to On beat: the next detected beat, at the
    /// latest at the beat it waits for.
    AutopilotOnBeat,
}

#[derive(Default)]
pub struct BinRun {
    queue: Vec<Waiting>,
    /// Per bin clip id: when it was last launched (a counter; Poly frees the
    /// layer whose clip started longest ago).
    launched: HashMap<Id, u64>,
    stamp: u64,
    /// Per bin: the clip it launched last (< > ? step from it).
    last: HashMap<Id, Id>,
    /// Files opened ahead, by bin clip id.
    ahead: HashMap<Id, Ahead>,
    /// Clips whose file failed to open ahead: not tried again while they
    /// stay on a preloading page.
    failed: HashSet<Id>,
    /// Folder pages: scans running (by page id) and when each last ran.
    scans: HashMap<Id, mpsc::Receiver<FolderScan>>,
    scanned: HashMap<Id, Instant>,
    /// Folders that can't be read, reported once (by page id).
    folder_errors: HashSet<Id>,
    /// "Follow a folder…" dialog: (bin, page id, its answer).
    folder_pick: Option<(Id, Id, mpsc::Receiver<Option<PathBuf>>)>,
}

/// How often a followed folder is read again.
const RESCAN: Duration = Duration::from_secs(2);

/// A scan of a page's folder: its media files, and the new ones probed.
struct FolderScan {
    files: Vec<String>,
    probed: Vec<(String, lavmfx_media::MediaInfo)>,
    error: Option<String>,
}

/// Read `dir` and probe the media files not in `known` (on a worker thread).
fn scan_folder(dir: PathBuf, known: HashSet<String>) -> mpsc::Receiver<FolderScan> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let r = match lavmfx_core::folder::scan(&dir, lavmfx_media::is_media_file) {
            Ok(items) => {
                let files: Vec<String> = items.iter().map(|i| i.path.to_string_lossy().into_owned()).collect();
                let probed = files
                    .iter()
                    .filter(|f| !known.contains(*f))
                    .filter_map(|f| Some((f.clone(), super::probe_media(std::path::Path::new(f)).ok()?)))
                    .collect();
                FolderScan {
                    files,
                    probed,
                    error: None,
                }
            }
            Err(e) => FolderScan {
                files: Vec::new(),
                probed: Vec::new(),
                error: Some(format!("{}: {e}", dir.display())),
            },
        };
        let _ = tx.send(r);
    });
    rx
}

impl BinRun {
    /// Forget everything (another composition).
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

impl LavmfxApp {
    /// The bin clip playing (or opening) on layer `li`, if any.
    pub(super) fn bin_clip_on(&self, li: usize) -> Option<Id> {
        let opening = self.opening.get(li).and_then(Option::as_ref).map(|o| o.slot);
        opening
            .or_else(|| self.playing.get(li).and_then(Option::as_ref).map(|p| p.slot))
            .filter(|s| s.deck == STAGE_DECK && !timeline::is_timeline_staged(s.clip))
            .map(|s| s.clip)
    }

    /// The layer bin clip `clip` plays on: the selected one if it's among them.
    pub(super) fn bin_clip_layer(&self, clip: Id) -> Option<usize> {
        self.selected_layer
            .into_iter()
            .chain(0..self.playing.len())
            .find(|&l| l < self.comp.layers.len() && self.bin_clip_on(l) == Some(clip))
    }

    /// The selected layer, else the selected clip's: where bins play that
    /// aren't fixed to a layer.
    pub(super) fn launch_layer(&self) -> Option<usize> {
        self.selected_layer.or(self.focus_layer())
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
        if b.find(clip)
            .and_then(|s| b.clip(s))
            .is_none_or(lavmfx_core::Clip::is_empty)
        {
            return;
        }
        let snap = snap_beats(b.snap_option(&self.comp.clipbeatsnap.value));
        let now = self.clock.beats();
        let at = next_snap(now, snap);
        if snap <= 0.0 || self.clock.paused() || at <= now {
            self.trigger_bin_now(bin_id, clip, layer, true);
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
        self.bin_run.queue.push((at, bin_id, clip, layer, By::Hand));
    }

    /// Launch the clip `step` places from the bin's last launched one on its
    /// shown page (gaps skipped, wrapping): < and >.
    /// The clip launched.
    pub(crate) fn bin_step(&mut self, bin_id: Id, step: isize) -> Option<Id> {
        let last = self.bin_run.last.get(&bin_id).copied();
        let c = self.comp.bin(bin_id)?.neighbour(last, step)?;
        self.trigger_bin(bin_id, c);
        Some(c)
    }

    /// A bin command from a control address (OSC, MIDI, keys, REST).
    pub(crate) fn bin_cmd(&mut self, bin_id: Id, cmd: lavmfx_core::control::BinCmd) {
        use lavmfx_core::control::BinCmd;
        let Some(b) = self.comp.bin(bin_id) else { return };
        match cmd {
            BinCmd::Connect { page, slot, fresh } => {
                let p = page.unwrap_or(b.page);
                let Some(c) = b.clip((p, slot)).filter(|c| !c.is_empty()).map(|c| c.id) else {
                    return;
                };
                // A fader sweeping over the slots: each clip once.
                if fresh && self.bin_run.last.get(&bin_id) == Some(&c) {
                    return;
                }
                self.trigger_bin(bin_id, c);
            }
            BinCmd::Step(step) => {
                self.bin_step(bin_id, step);
            }
            BinCmd::AutoPilot(a) => {
                let selected = self.bin_selected_layer();
                self.comp.set_bin_autopilot(bin_id, selected, a);
            }
            BinCmd::Clear => {
                self.bin_clear(bin_id);
            }
            BinCmd::Random => {
                self.bin_random(bin_id);
            }
            BinCmd::Page(p) => {
                if p < b.pages.len()
                    && let Some(b) = self.comp.bin_mut(bin_id)
                {
                    b.set_page(p);
                }
            }
            BinCmd::StepPage(d) => {
                if let Some(b) = self.comp.bin_mut(bin_id) {
                    b.step_page(d);
                }
            }
            cmd => {
                use lavmfx_core::bin::Voice;
                use lavmfx_core::control::TargetSet;
                let selected = self.bin_selected_layer();
                let Some(b) = self.comp.bin_mut(bin_id) else { return };
                match cmd {
                    BinCmd::Voice(v) => b.set_voice(v, selected),
                    BinCmd::Trigger(o) => {
                        b.set_quantise(o);
                    }
                    // One layer: the bin plays there (Selected would ignore it).
                    BinCmd::Targets(TargetSet::Only(l)) => {
                        b.targets = vec![l];
                        if b.voice == Voice::Selected {
                            b.voice = Voice::Mono;
                        }
                    }
                    BinCmd::Targets(TargetSet::Selected) => {
                        b.targets.clear();
                        b.voice = Voice::Selected;
                    }
                    BinCmd::Target { layer, on } => {
                        if on != b.targets.contains(&layer) {
                            b.toggle_target(layer);
                        }
                    }
                    BinCmd::AutoEject(on) => b.auto_eject = on,
                    BinCmd::Preload(on) => b.preload = on,
                    BinCmd::ClickPreviews(on) => b.click_previews = on,
                    _ => {}
                }
            }
        }
    }

    /// Launch a random clip of the bin's shown page, not the last one: ?.
    pub(crate) fn bin_random(&mut self, bin_id: Id) -> Option<Id> {
        let last = self.bin_run.last.get(&bin_id).copied();
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64);
        let c = self.comp.bin(bin_id)?.random(last, seed)?;
        self.trigger_bin(bin_id, c);
        Some(c)
    }

    /// The bin's ×: the grid layer's × on the layer the bin plays on (its
    /// layer menu; the selected one for a bin spread over several layers by
    /// OSC / REST). Whatever plays there stops, from the grid or any bin:
    /// a layer has one clip. Other layers play on. The bin's waiting
    /// launches go too, so none starts right after.
    pub(crate) fn bin_clear(&mut self, bin_id: Id) {
        self.bin_run.queue.retain(|q| q.1 != bin_id);
        let Some(b) = self.comp.bin(bin_id) else { return };
        let ids: Vec<Id> = self.comp.layers.iter().map(|l| l.id).collect();
        let selected = self.bin_selected_layer();
        let layer = match b.one_layer(&ids, selected) {
            Some((id, _)) => id,
            None => selected,
        };
        if let Some(li) = layer.and_then(|id| ids.iter().position(|l| *l == id)) {
            self.stop_layer(li);
        }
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

    /// Bin clip `clip` waits for its quantise boundary, in any bin.
    pub(super) fn bin_clip_waits(&self, clip: Id) -> bool {
        self.bin_run.queue.iter().any(|q| q.2 == clip)
    }

    /// Ids of the bin clips on layers now.
    pub(crate) fn bin_clips_playing(&self) -> Vec<Id> {
        (0..self.playing.len()).filter_map(|li| self.bin_clip_on(li)).collect()
    }

    /// Launch a bin clip now: pick its layer (or take `layer`), stage it,
    /// start it. `by_hand`: not by autopilot (mixers auto-fade to it).
    pub(crate) fn trigger_bin_now(&mut self, bin_id: Id, clip: Id, layer: Option<Id>, by_hand: bool) {
        let layers: Vec<Id> = self.comp.layers.iter().map(|l| l.id).collect();
        let selected = self.launch_layer().and_then(|i| layers.get(i).copied());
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
        self.bin_run.last.insert(bin_id, clip);
        self.ensure_layers();
        if by_hand {
            self.arm_fades(&[(li, clip)]);
        }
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
            && pb.folder.is_none()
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
            let mut pb = Playback::new(*player, slot, 0.0);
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
        // `LAVMFX_SCREENSHOT_BIN_LAYERS=1`: the bin's layer menu open, playing
        // on the selected layer; `=cycle`: Cycle over layers 1 and 3.
        match std::env::var("LAVMFX_SCREENSHOT_BIN_LAYERS").as_deref() {
            Ok("cycle") => {
                let ticked: Vec<Id> = (self.comp.layers.iter().step_by(2).take(2)).map(|l| l.id).collect();
                if let Some(b) = self.comp.bin_mut(id) {
                    b.set_targets(&ticked);
                }
            }
            Ok(_) => {
                if let Some(b) = self.comp.bin_mut(id) {
                    b.set_voice(bin::Voice::Selected, None);
                }
            }
            Err(_) => {}
        }
        // `LAVMFX_SCREENSHOT_BIN_AUTOPILOT=1`: autopilot Next.
        if std::env::var_os("LAVMFX_SCREENSHOT_BIN_AUTOPILOT").is_some() {
            self.comp.set_bin_autopilot(id, layer, bin::BinAutoPilot::Next);
        }
        // `LAVMFX_SCREENSHOT_BIN_FOLDER=<dir>`: a page following that folder, shown.
        if let Some(dir) = std::env::var_os("LAVMFX_SCREENSHOT_BIN_FOLDER")
            && let Some(i) = self.comp.add_bin_page(id, "")
            && let Some(pid) = self.comp.bin(id).map(|b| b.pages[i].id)
        {
            self.set_bin_folder(id, pid, Some(dir.to_string_lossy().into_owned()));
            if let Some(b) = self.comp.bin_mut(id) {
                b.set_page(i);
            }
        }
        self.edit_dock(move |d| super::dock::open_bin_tab(d, 0));
        let view = self.bin_views.entry(0).or_default();
        view.bin = self.comp.bins.len() - 1;
        view.list = std::env::var_os("LAVMFX_SCREENSHOT_BIN_LIST").is_some();
        log::info!("LAVMFX_SCREENSHOT_BIN: bin {id} with {} file(s)", added.len());
        // `LAVMFX_SCREENSHOT_BIN_SIGNAL=1`: a Value signal at 25 % bound to the
        // launched bin clip's opacity, the bin clip shown in the Clip panel.
        if std::env::var_os("LAVMFX_SCREENSHOT_BIN_SIGNAL").is_some()
            && let Some(&clip) = added.first()
        {
            let v = self.comp.signals.add_value(&mut self.comp.ids, 0.25);
            let bind = |c: &mut lavmfx_core::Clip| {
                if let Some(o) = c.video.as_mut().map(|x| &mut x.track.opacity) {
                    o.inputs.get_or_insert_with(Default::default).bind(v);
                }
            };
            if let Some((b, (p, i))) = self.comp.find_bin_clip(clip) {
                bind(&mut self.comp.bins[b].pages[p].clips[i]);
            }
            self.selected_clip = None;
            self.selected_bin_clip = Some(clip);
            self.edit_dock(move |d| super::dock::focus_tab(d, super::dock::Tab::Clip));
        }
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
        // Without FFT input no beat would come: change at once.
        let beat = self.beat_now || self.audio.beat_onsets().is_none();
        let (due, wait): (Vec<_>, Vec<_>) = std::mem::take(&mut self.bin_run.queue)
            .into_iter()
            .partition(|(at, .., by)| *at <= now || paused || (beat && *by == By::AutopilotOnBeat));
        self.bin_run.queue = wait;
        for (_, b, c, l, by) in due {
            self.trigger_bin_now(b, c, l, by == By::Hand);
        }
        // Auto-eject: a clip that has played through leaves its layer.
        for li in 0..self.playing.len() {
            let Some(pb) = self.playing[li].as_ref() else { continue };
            let s = pb.slot;
            if s.deck != STAGE_DECK || timeline::is_timeline_staged(s.clip) {
                continue;
            }
            // Autopilot playing on from this clip wins over auto-eject.
            let eject = self.comp.find_bin_clip(s.clip).is_some_and(|(b, slot)| {
                self.comp.bins[b].auto_eject
                    && self.comp.bins[b]
                        .clip(slot)
                        .is_none_or(|c| self.bin_autopilot_step(li, c).is_none())
            });
            let dur = pb.pass_secs();
            if eject && dur > 0.0 && pb.played >= dur {
                log::debug!("bin: clip {} played through, ejected from layer {}", s.clip, li + 1);
                self.stop_layer(li);
            }
        }
        self.tick_bin_preload();
        self.tick_bin_folders();
        if !self.tl_run.playing() {
            self.unstage_unused();
        }
    }

    /// Autopilot for bin clips: a clip that has played its Loops makes way
    /// for the next / previous / a random clip of its page, on the same
    /// layer, on the next bar (On beat: on the next detected beat). The
    /// layer's Autopilot decides; the clip's own Action overrides it.
    pub(super) fn tick_bin_autopilot(&mut self) {
        let bpm = self.clock.bpm;
        for li in 0..self.playing.len() {
            let Some(pb) = &self.playing[li] else { continue };
            let s = pb.slot;
            if s.deck != STAGE_DECK
                || timeline::is_timeline_staged(s.clip)
                || self.opening.get(li).is_some_and(Option::is_some)
            {
                continue;
            }
            let Some(layer) = self.comp.layers.get(li) else {
                continue;
            };
            let (lid, on_beat) = (layer.id, layer.autopilot_on_beat());
            if self.bin_run.queue.iter().any(|q| q.3 == Some(lid)) {
                continue;
            }
            let Some((bi, slot)) = self.comp.find_bin_clip(s.clip) else {
                continue;
            };
            let bin = &self.comp.bins[bi];
            let Some(clip) = bin.clip(slot) else { continue };
            let Some(step) = self.bin_autopilot_step(li, clip) else {
                continue;
            };
            if !super::live::autopilot_done(pb, clip, bpm) {
                continue;
            }
            let seed = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos() as u64);
            let next = bin.autopilot_pick(s.clip, step, seed);
            let bin_id = bin.id;
            // Count again from here: a clip that fails to open isn't retried every frame.
            if let Some(pb) = &mut self.playing[li] {
                pb.played = 0.0;
            }
            let Some(next) = next else { continue };
            log::debug!("bin autopilot: layer {} → clip {next}", li + 1);
            let now = self.clock.beats();
            let at = next_snap(now, snap_beats("1 Bar"));
            if on_beat && self.audio.beat_onsets().is_some() {
                let latest = at + super::live::BEAT_WAIT_BEATS;
                let w = (latest, bin_id, next, Some(lid), By::AutopilotOnBeat);
                self.bin_run.queue.push(w);
            } else if self.clock.paused() || at <= now {
                self.trigger_bin_now(bin_id, next, Some(lid), false);
            } else {
                self.bin_run.queue.push((at, bin_id, next, Some(lid), By::Autopilot));
            }
        }
    }

    /// The autopilot step for bin clip `clip` on layer `li`: the clip's
    /// Action, else the layer's Autopilot.
    fn bin_autopilot_step(&self, li: usize, clip: &lavmfx_core::Clip) -> Option<lavmfx_core::autopilot::Step> {
        lavmfx_core::autopilot::after(self.comp.layers.get(li)?, clip)
    }

    /// Id of the layer bins play on that aren't fixed to one.
    pub(super) fn bin_selected_layer(&self) -> Option<Id> {
        self.launch_layer().and_then(|l| self.comp.layers.get(l)).map(|l| l.id)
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
                    Ok(p) => *a = Ahead::Ready(Box::new(p)),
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

    /// Ask for a folder for page `page` of bin `bin` to follow.
    pub(crate) fn pick_bin_folder(&mut self, bin: Id, page: Id) {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(rfd::FileDialog::new().set_title("Folder for this page").pick_folder());
        });
        self.bin_run.folder_pick = Some((bin, page, rx));
    }

    /// Set the folder page `page` of bin `bin` follows (None: stop). A page
    /// still named "Page n" takes the folder's name.
    pub(crate) fn set_bin_folder(&mut self, bin: Id, page: Id, folder: Option<String>) {
        let Some(p) = self
            .comp
            .bin_mut(bin)
            .and_then(|b| b.pages.iter_mut().find(|p| p.id == page))
        else {
            return;
        };
        if let Some(f) = &folder
            && p.name.starts_with("Page ")
        {
            p.name = bin::folder_page_name(f);
        }
        p.folder = folder;
        self.bin_run.scanned.remove(&page);
        self.bin_run.folder_errors.remove(&page);
    }

    /// Folder pages: read their folders now and then (on a worker) and
    /// bring the pages in step.
    fn tick_bin_folders(&mut self) {
        if let Some((bin, page, rx)) = &self.bin_run.folder_pick {
            match rx.try_recv() {
                Ok(dir) => {
                    let (bin, page) = (*bin, *page);
                    self.bin_run.folder_pick = None;
                    if let Some(d) = dir {
                        self.set_bin_folder(bin, page, Some(d.to_string_lossy().into_owned()));
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => self.bin_run.folder_pick = None,
            }
        }
        // Start scans that are due.
        let now = Instant::now();
        let due: Vec<(Id, String, HashSet<String>)> = self
            .comp
            .bins
            .iter()
            .flat_map(|b| b.pages.iter())
            .filter_map(|p| Some((p, p.folder.clone()?)))
            .filter(|(p, _)| {
                !self.bin_run.scans.contains_key(&p.id)
                    && self
                        .bin_run
                        .scanned
                        .get(&p.id)
                        .is_none_or(|t| now.duration_since(*t) >= RESCAN)
            })
            .map(|(p, dir)| {
                let known = p
                    .clips
                    .iter()
                    .filter_map(|c| c.video_path().map(str::to_owned))
                    .collect();
                (p.id, dir, known)
            })
            .collect();
        for (page, dir, known) in due {
            self.bin_run.scanned.insert(page, now);
            self.bin_run.scans.insert(page, scan_folder(PathBuf::from(dir), known));
        }
        // Finished scans.
        let done: Vec<(Id, FolderScan)> = self
            .bin_run
            .scans
            .iter()
            .filter_map(|(id, rx)| rx.try_recv().ok().map(|r| (*id, r)))
            .collect();
        for (page_id, scan) in done {
            self.bin_run.scans.remove(&page_id);
            self.apply_folder_scan(page_id, scan);
        }
    }

    fn apply_folder_scan(&mut self, page_id: Id, scan: FolderScan) {
        let Some((b, p)) = self
            .comp
            .bins
            .iter()
            .enumerate()
            .find_map(|(b, bin)| bin.pages.iter().position(|p| p.id == page_id).map(|p| (b, p)))
        else {
            return;
        };
        if let Some(e) = scan.error {
            // A folder that's gone (an unplugged drive…): the clips stay.
            if self.bin_run.folder_errors.insert(page_id) {
                self.status = format!("Can't read the page's folder {e}");
            }
            return;
        }
        self.bin_run.folder_errors.remove(&page_id);
        let plan = self.comp.bins[b].pages[p].sync_plan(&scan.files);
        if plan.is_empty() {
            return;
        }
        let mut new = Vec::new();
        for f in &plan.add {
            let Some((_, info)) = scan.probed.iter().find(|(x, _)| x == f) else {
                continue; // couldn't be read: tried again next scan
            };
            let mut clip = lavmfx_core::Clip::empty(&mut self.comp.ids);
            super::load_media(
                &mut clip,
                &mut self.comp.ids,
                &self.prefs,
                self.clock.bpm,
                Path::new(f),
                info,
            );
            new.push(clip);
        }
        let (added, removed) = (new.len(), plan.remove.len());
        if added + removed == 0 {
            return;
        }
        let page = &mut self.comp.bins[b].pages[p];
        page.apply_sync(&plan.remove, new);
        log::info!(
            "bin page {}: {added} added, {removed} removed from its folder",
            page.name
        );
    }

    /// Whether bin clip `id` is on a layer now (its preloaded player was used).
    fn bin_clip_playing(&self, id: Id) -> bool {
        self.bin_clips_playing().contains(&id)
    }
}

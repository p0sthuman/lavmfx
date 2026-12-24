//! Media Bin: clips kept on pages apart from the clip grid, played on layers
//! the bin targets.
//!
//! A [`MediaBin`] holds pages of ordinary [`Clip`]s (with their own effects
//! and settings, as in the grid) that aren't tied to a layer row. Triggering
//! a bin clip plays it on one of the bin's target layers; the [`Voice`] mode
//! picks which ([`MediaBin::pick_layer`]). A composition can have several
//! bins ([`Composition::bins`]), each shown in its own dock panel.
//!
//! This module is the model and its edits only. Playback (staged clips,
//! quantised launch, preload) lives in the app. Every edit here is a plain
//! change to the composition, so the snapshot history undoes it like any
//! other edit.

use std::cmp::Ordering;

use serde::{Deserialize, Serialize};

use crate::defaults::CLIP_BEAT_SNAP;
use crate::id::{Id, IdGen};
use crate::model::{Clip, Composition};

/// Which target layer a triggered clip plays on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Voice {
    /// The selected layer, whatever the targets are.
    #[default]
    Selected,
    /// Always the first target: each launch replaces the last.
    Mono,
    /// The targets in turn, one per launch.
    Cycle,
    /// A target that isn't playing a bin clip; when all are, the one that
    /// started longest ago.
    Poly,
}

impl Voice {
    pub const ALL: [Voice; 4] = [Voice::Selected, Voice::Mono, Voice::Cycle, Voice::Poly];

    pub fn name(self) -> &'static str {
        match self {
            Voice::Selected => "Selected",
            Voice::Mono => "Mono",
            Voice::Cycle => "Cycle",
            Voice::Poly => "Poly",
        }
    }

    /// What the UI calls it (the OSC / saved name stays [`Voice::name`]).
    pub fn label(self) -> &'static str {
        match self {
            Voice::Selected => "Selected layer",
            Voice::Mono => "One layer",
            Voice::Cycle => "Take turns",
            Voice::Poly => "Free layer first",
        }
    }

    /// By name, case ignored.
    pub fn from_name(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.name().eq_ignore_ascii_case(s.trim()))
    }
}

/// A layer's autopilot as a Media Bin shows it: which clip of the same page
/// plays when a bin clip on that layer has played its Loops. It's the layer's
/// own setting ([`Composition::bin_autopilot`]), not one of the bin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum BinAutoPilot {
    #[default]
    Off,
    Next,
    Previous,
    Random,
}

impl BinAutoPilot {
    pub const ALL: [BinAutoPilot; 4] = [
        BinAutoPilot::Off,
        BinAutoPilot::Next,
        BinAutoPilot::Previous,
        BinAutoPilot::Random,
    ];

    pub fn name(self) -> &'static str {
        match self {
            BinAutoPilot::Off => "Off",
            BinAutoPilot::Next => "Next",
            BinAutoPilot::Previous => "Previous",
            BinAutoPilot::Random => "Random",
        }
    }

    /// By name, case ignored ("Play Next Clip" too).
    pub fn from_name(s: &str) -> Option<Self> {
        let s = s.trim().to_ascii_lowercase();
        let s = s.strip_prefix("play ").unwrap_or(&s);
        let s = s.strip_suffix(" clip").unwrap_or(s);
        Self::ALL.into_iter().find(|v| v.name().eq_ignore_ascii_case(s))
    }

    /// As shown for a layer's autopilot step.
    pub fn of_step(step: Option<crate::autopilot::Step>) -> Self {
        use crate::autopilot::Step;
        match step {
            None => BinAutoPilot::Off,
            Some(Step::Next) => BinAutoPilot::Next,
            Some(Step::Previous) => BinAutoPilot::Previous,
            Some(_) => BinAutoPilot::Random,
        }
    }

    /// The autopilot step, `None` when off.
    pub fn step(self) -> Option<crate::autopilot::Step> {
        use crate::autopilot::Step;
        match self {
            BinAutoPilot::Off => None,
            BinAutoPilot::Next => Some(Step::Next),
            BinAutoPilot::Previous => Some(Step::Previous),
            BinAutoPilot::Random => Some(Step::Random),
        }
    }
}

/// How a page's clips can be sorted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    /// By name, numbers compared by value (`2` before `10`).
    Name,
    /// By file path (generators last).
    Path,
    /// Shortest first (clips without a length last).
    Duration,
}

/// One page of a bin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BinPage {
    pub id: Id,
    pub name: String,
    #[serde(default)]
    pub clips: Vec<Clip>,
    /// A folder the page follows: its media files become the page's clips
    /// as they come and go ([`BinPage::sync_plan`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
}

/// How a folder-following page changes after a scan.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FolderSync {
    /// Clips whose file left the folder (indices, ascending).
    pub remove: Vec<usize>,
    /// Files new in the folder, in the scan's order.
    pub add: Vec<String>,
}

impl FolderSync {
    pub fn is_empty(&self) -> bool {
        self.remove.is_empty() && self.add.is_empty()
    }
}

impl BinPage {
    pub fn new(ids: &mut IdGen, name: &str) -> Self {
        Self {
            id: ids.alloc(),
            name: name.to_string(),
            clips: Vec::new(),
            folder: None,
        }
    }

    /// What a scan of the followed folder (`files`: its media files) changes:
    /// clips of files that left it go, files new to the page come. Clips
    /// from elsewhere (dragged in) stay; so do the settings of the rest.
    pub fn sync_plan(&self, files: &[String]) -> FolderSync {
        let Some(dir) = &self.folder else {
            return FolderSync::default();
        };
        let dir = std::path::Path::new(dir);
        let paths: Vec<Option<&str>> = self.clips.iter().map(Clip::video_path).collect();
        let remove = paths
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                p.is_some_and(|p| std::path::Path::new(p).parent() == Some(dir) && !files.iter().any(|f| f == p))
            })
            .map(|(i, _)| i)
            .collect();
        let add = files
            .iter()
            .filter(|f| !paths.contains(&Some(f.as_str())))
            .cloned()
            .collect();
        FolderSync { remove, add }
    }

    /// Apply a [`sync_plan`](Self::sync_plan): drop `remove`, append `new`.
    pub fn apply_sync(&mut self, remove: &[usize], new: Vec<Clip>) {
        for &i in remove.iter().rev() {
            if i < self.clips.len() {
                self.clips.remove(i);
            }
        }
        self.clips.extend(new);
    }
}

/// A page name for a folder: its last part.
pub fn folder_page_name(dir: &str) -> String {
    let p = std::path::Path::new(dir);
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| dir.to_string())
}

/// A bin: pages of clips, the layers it plays on and how.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaBin {
    pub id: Id,
    pub name: String,
    /// Never empty after [`MediaBin::new`] (an empty list loads as one page).
    pub pages: Vec<BinPage>,
    /// Index of the page shown and triggered from.
    pub page: usize,
    /// Layers the bin plays on, by layer id, in order.
    pub targets: Vec<Id>,
    pub voice: Voice,
    /// Take a clip off its layer when it plays to its end (instead of
    /// looping or holding the last frame as its own setting says).
    pub auto_eject: bool,
    /// Launches wait for this beat boundary: a [`CLIP_BEAT_SNAP`] option;
    /// "Composition Determined" follows the composition's Beat Snap.
    pub quantise: String,
    /// Open the files of the shown page ahead, so a launch starts at once.
    pub preload: bool,
    /// A click on a clip previews it (Preview Monitor) instead of playing
    /// it; Alt-click does the other.
    pub click_previews: bool,
    /// Files from when a bin had an autopilot of its own: moved to its
    /// layers on load ([`Composition::repair_bins`]) and not written again.
    #[serde(rename = "autopilot", skip_serializing)]
    pub old_autopilot: BinAutoPilot,
    /// Next target for [`Voice::Cycle`] (runtime, not saved).
    #[serde(skip)]
    pub cycle: usize,
}

impl Default for MediaBin {
    fn default() -> Self {
        Self {
            id: 0,
            name: String::new(),
            pages: Vec::new(),
            page: 0,
            targets: Vec::new(),
            voice: Voice::default(),
            auto_eject: false,
            quantise: CLIP_BEAT_SNAP[0].to_string(),
            preload: false,
            click_previews: false,
            old_autopilot: BinAutoPilot::Off,
            cycle: 0,
        }
    }
}

/// A clip's place in a bin: (page index, clip index).
pub type Slot = (usize, usize);

impl MediaBin {
    /// An empty bin with one page.
    pub fn new(ids: &mut IdGen, name: &str) -> Self {
        Self {
            id: ids.alloc(),
            name: name.to_string(),
            pages: vec![BinPage::new(ids, "Page 1")],
            ..Default::default()
        }
    }

    /// Fix what an edited or hand-written file may have broken: at least one
    /// page, the page index in range, a known quantise option, no doubled
    /// targets.
    pub fn repair(&mut self, ids: &mut IdGen) {
        if self.pages.is_empty() {
            self.pages.push(BinPage::new(ids, "Page 1"));
        }
        self.page = self.page.min(self.pages.len() - 1);
        if !CLIP_BEAT_SNAP.contains(&self.quantise.as_str()) {
            self.quantise = CLIP_BEAT_SNAP[0].to_string();
        }
        let mut seen = Vec::new();
        self.targets.retain(|t| {
            let new = !seen.contains(t);
            seen.push(*t);
            new
        });
    }

    pub fn current(&self) -> Option<&BinPage> {
        self.pages.get(self.page)
    }

    /// Number of clips over all pages.
    pub fn clip_count(&self) -> usize {
        self.pages.iter().map(|p| p.clips.len()).sum()
    }

    pub fn clip(&self, (p, c): Slot) -> Option<&Clip> {
        self.pages.get(p)?.clips.get(c)
    }

    pub fn clip_mut(&mut self, (p, c): Slot) -> Option<&mut Clip> {
        self.pages.get_mut(p)?.clips.get_mut(c)
    }

    /// Where the clip with this id is.
    pub fn find(&self, id: Id) -> Option<Slot> {
        self.pages
            .iter()
            .enumerate()
            .find_map(|(p, page)| page.clips.iter().position(|c| c.id == id).map(|c| (p, c)))
    }

    // ---------------------------------------------------------------- pages

    /// Add a page after the last; its index. The name is "Page n" when empty.
    pub fn add_page(&mut self, ids: &mut IdGen, name: &str) -> usize {
        let name = if name.trim().is_empty() {
            self.free_page_name()
        } else {
            name.trim().to_string()
        };
        self.pages.push(BinPage::new(ids, &name));
        self.pages.len() - 1
    }

    /// "Page n" with the lowest n no page uses.
    fn free_page_name(&self) -> String {
        (1..)
            .map(|n| format!("Page {n}"))
            .find(|s| !self.pages.iter().any(|p| p.name == *s))
            .unwrap_or_default()
    }

    /// Remove a page and its clips. The last page stays (a bin always has
    /// one); false when refused or out of range.
    pub fn remove_page(&mut self, i: usize) -> bool {
        if i >= self.pages.len() || self.pages.len() == 1 {
            return false;
        }
        self.pages.remove(i);
        if self.page > i || self.page >= self.pages.len() {
            self.page = self.page.saturating_sub(1);
        }
        true
    }

    /// Rename a page; false for an empty name or a page out of range.
    pub fn rename_page(&mut self, i: usize, name: &str) -> bool {
        let name = name.trim();
        match self.pages.get_mut(i) {
            Some(p) if !name.is_empty() => {
                p.name = name.to_string();
                true
            }
            _ => false,
        }
    }

    /// Move page `from` to index `to`; the shown page stays the same page.
    pub fn move_page(&mut self, from: usize, to: usize) -> bool {
        let n = self.pages.len();
        if from >= n || to >= n {
            return false;
        }
        let shown = self.pages[self.page.min(n - 1)].id;
        let p = self.pages.remove(from);
        self.pages.insert(to, p);
        self.page = self.pages.iter().position(|p| p.id == shown).unwrap_or(0);
        true
    }

    /// Show page `i` (clamped).
    pub fn set_page(&mut self, i: usize) {
        self.page = i.min(self.pages.len().saturating_sub(1));
    }

    /// Step the shown page by `d`, wrapping around.
    pub fn step_page(&mut self, d: isize) {
        let n = self.pages.len() as isize;
        if n > 0 {
            self.page = (self.page as isize + d).rem_euclid(n) as usize;
        }
    }

    // ---------------------------------------------------------------- clips

    /// Put a copy of `clip` (fresh ids) on page `page` at `at` (clamped to
    /// the end); its slot. Empty slots aren't added.
    pub fn insert_copy(&mut self, ids: &mut IdGen, page: usize, at: usize, clip: &Clip) -> Option<Slot> {
        if clip.is_empty() {
            return None;
        }
        let dup = clip.duplicate(ids);
        self.insert(page, at, dup)
    }

    /// Put `clip` itself (ids kept: it must already be unique in the
    /// composition) on page `page` at `at` (clamped); its slot. On a gap
    /// (an empty slot left by [`remove_leaving_gaps`](Self::remove_leaving_gaps))
    /// it fills the gap, so the clips after it keep their places.
    pub fn insert(&mut self, page: usize, at: usize, mut clip: Clip) -> Option<Slot> {
        let p = self.pages.get_mut(page)?;
        clip.selected = None;
        clip.connected = None;
        let at = at.min(p.clips.len());
        match p.clips.get_mut(at) {
            Some(gap) if gap.is_empty() => *gap = clip,
            _ => p.clips.insert(at, clip),
        }
        Some((page, at))
    }

    /// Take clips off a page, leaving gaps (empty slots), so every other
    /// clip keeps its place: a controller mapped to a slot keeps its clip.
    /// How many.
    pub fn remove_leaving_gaps(&mut self, ids: &mut IdGen, page: usize, which: &[Id]) -> usize {
        let Some(p) = self.pages.get_mut(page) else { return 0 };
        let mut n = 0;
        for c in p.clips.iter_mut().filter(|c| which.contains(&c.id) && !c.is_empty()) {
            *c = Clip::empty(ids);
            n += 1;
        }
        n
    }

    /// Take the clip at `slot` off its page, leaving a gap in its place.
    pub fn take_leaving_gap(&mut self, ids: &mut IdGen, slot: Slot) -> Option<Clip> {
        let c = self
            .pages
            .get_mut(slot.0)?
            .clips
            .get_mut(slot.1)
            .filter(|c| !c.is_empty())?;
        Some(std::mem::replace(c, Clip::empty(ids)))
    }

    /// Close the gap at `i` (the clips after it move up); false if it's no gap.
    pub fn close_gap(&mut self, page: usize, i: usize) -> bool {
        match self.pages.get_mut(page) {
            Some(p) if p.clips.get(i).is_some_and(Clip::is_empty) => {
                p.clips.remove(i);
                true
            }
            _ => false,
        }
    }

    /// Close every gap on a page; how many.
    pub fn close_all_gaps(&mut self, page: usize) -> usize {
        let Some(p) = self.pages.get_mut(page) else { return 0 };
        let n = p.clips.len();
        p.clips.retain(|c| !c.is_empty());
        n - p.clips.len()
    }

    /// Copy clips of a page (fresh ids), each right after its original;
    /// the copies' ids.
    pub fn duplicate(&mut self, ids: &mut IdGen, page: usize, which: &[Id]) -> Vec<Id> {
        let Some(p) = self.pages.get_mut(page) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut i = 0;
        while i < p.clips.len() {
            if which.contains(&p.clips[i].id) && !p.clips[i].is_empty() {
                let dup = p.clips[i].duplicate(ids);
                out.push(dup.id);
                p.clips.insert(i + 1, dup);
                i += 1;
            }
            i += 1;
        }
        out
    }

    /// The clip `step` places from `from` on the shown page (wrapping,
    /// gaps skipped); from no clip (or one not on the page), the first
    /// (`step` > 0) or last clip.
    pub fn neighbour(&self, from: Option<Id>, step: isize) -> Option<Id> {
        let filled: Vec<Id> = self
            .current()?
            .clips
            .iter()
            .filter(|c| !c.is_empty())
            .map(|c| c.id)
            .collect();
        let n = filled.len() as isize;
        if n == 0 {
            return None;
        }
        let i = match from.and_then(|f| filled.iter().position(|&c| c == f)) {
            Some(i) => (i as isize + step).rem_euclid(n),
            None if step < 0 => n - 1,
            None => 0,
        };
        Some(filled[i as usize])
    }

    /// What autopilot plays after `from` on its own page: the next /
    /// previous filled clip (wrapping), a random other one, the first or
    /// the last. `None` when the clip isn't in the bin.
    pub fn autopilot_pick(&self, from: Id, step: crate::autopilot::Step, seed: u64) -> Option<Id> {
        let (page, _) = self.find(from)?;
        let filled: Vec<usize> = self.pages[page]
            .clips
            .iter()
            .enumerate()
            .filter(|(_, c)| !c.is_empty() && !c.is_missing())
            .map(|(i, _)| i)
            .collect();
        let cur = self.find(from)?.1;
        let i = crate::autopilot::pick(&filled, cur, step, seed)?;
        Some(self.pages[page].clips[i].id)
    }

    /// A random clip of the shown page other than `from` (when there are
    /// others); `seed` picks it.
    pub fn random(&self, from: Option<Id>, seed: u64) -> Option<Id> {
        let filled: Vec<Id> = self
            .current()?
            .clips
            .iter()
            .filter(|c| !c.is_empty() && Some(c.id) != from)
            .map(|c| c.id)
            .collect();
        if filled.is_empty() {
            return from.filter(|f| self.find(*f).is_some_and(|(p, _)| p == self.page));
        }
        // splitmix64: an even spread from a counter or the clock.
        let mut z = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        Some(filled[(z % filled.len() as u64) as usize])
    }

    /// Take a clip out of the bin.
    pub fn remove(&mut self, slot: Slot) -> Option<Clip> {
        let p = self.pages.get_mut(slot.0)?;
        (slot.1 < p.clips.len()).then(|| p.clips.remove(slot.1))
    }

    /// Move a clip to `to` (another page too). On the same page, `to.1`
    /// is the index after the move. Its new slot.
    pub fn move_clip(&mut self, from: Slot, to: Slot) -> Option<Slot> {
        if to.0 >= self.pages.len() || self.clip(from).is_none() {
            return None;
        }
        // Onto a gap: the clip and the gap trade places, so no other clip moves.
        if from != to && self.clip(to).is_some_and(Clip::is_empty) {
            let gap = self.pages[to.0].clips[to.1].clone();
            let clip = std::mem::replace(&mut self.pages[from.0].clips[from.1], gap);
            self.pages[to.0].clips[to.1] = clip;
            return Some(to);
        }
        let clip = self.remove(from)?;
        self.insert(to.0, to.1, clip)
    }

    /// Sort a page's clips (stable).
    pub fn sort_page(&mut self, page: usize, key: SortKey, descending: bool) -> bool {
        let Some(p) = self.pages.get_mut(page) else {
            return false;
        };
        p.clips.sort_by(|a, b| {
            let o = compare(a, b, key);
            if descending { o.reverse() } else { o }
        });
        true
    }

    /// Indices of a page's clips whose name or file path contains every
    /// word of `query` (case ignored); all of them, gaps too, for an empty
    /// query.
    pub fn search(&self, page: usize, query: &str) -> Vec<usize> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        let Some(p) = self.pages.get(page) else {
            return Vec::new();
        };
        p.clips
            .iter()
            .enumerate()
            .filter(|(_, c)| words.is_empty() || !c.is_empty())
            .filter(|(_, c)| {
                let hay = format!("{} {}", c.name.value, c.video_path().unwrap_or_default()).to_lowercase();
                words.iter().all(|w| hay.contains(w.as_str()))
            })
            .map(|(i, _)| i)
            .collect()
    }

    // -------------------------------------------------------------- targets

    /// Set the target layers (doubles dropped, order kept).
    pub fn set_targets(&mut self, targets: &[Id]) {
        self.targets.clear();
        for t in targets {
            if !self.targets.contains(t) {
                self.targets.push(*t);
            }
        }
        self.cycle = 0;
    }

    /// Play on one layer: `fixed`: always on `layer`; else on the selected
    /// layer (the panel selects `layer`, as a click in the clip grid does).
    pub fn use_layer(&mut self, layer: Id, fixed: bool) {
        if fixed {
            self.set_targets(&[layer]);
            self.voice = Voice::Mono;
        } else {
            self.targets.clear();
            self.voice = Voice::Selected;
        }
    }

    /// Play the way `voice` says. From Selected, One layer pins the bin
    /// where it plays now (`selected`); One layer, Cycle and Poly start
    /// from there too when no target is set, so the bin never ends up with
    /// nowhere to play. One layer keeps one target.
    pub fn set_voice(&mut self, voice: Voice, selected: Option<Id>) {
        let was = self.voice;
        self.voice = voice;
        match voice {
            Voice::Selected => {}
            Voice::Mono if was == Voice::Selected && selected.is_some() => self.set_targets(&[selected.unwrap()]),
            _ if self.targets.is_empty() => self.targets.extend(selected),
            Voice::Mono => self.targets.truncate(1),
            Voice::Cycle | Voice::Poly => {}
        }
        self.cycle = 0;
    }

    /// The one layer it plays on and whether it's fixed there; `None` while
    /// launches spread over several (set over OSC, REST or an older version).
    pub fn one_layer(&self, layers: &[Id], selected: Option<Id>) -> Option<(Option<Id>, bool)> {
        let mut live = self.targets.iter().copied().filter(|t| layers.contains(t));
        let first = live.next();
        match self.voice {
            Voice::Selected => Some((selected, false)),
            _ if first.is_none() => Some((selected, false)),
            Voice::Cycle | Voice::Poly if live.next().is_some() => None,
            _ => Some((first, true)),
        }
    }

    /// Add or remove one target layer.
    pub fn toggle_target(&mut self, layer: Id) {
        match self.targets.iter().position(|t| *t == layer) {
            Some(i) => {
                self.targets.remove(i);
            }
            None => self.targets.push(layer),
        }
    }

    /// Set the quantise option; false (nothing changed) for an unknown one.
    pub fn set_quantise(&mut self, option: &str) -> bool {
        match CLIP_BEAT_SNAP.iter().find(|o| o.eq_ignore_ascii_case(option.trim())) {
            Some(o) => {
                self.quantise = o.to_string();
                true
            }
            None => false,
        }
    }

    /// The layer the next launch plays on.
    ///
    /// `layers` are the composition's layer ids (targets of deleted layers
    /// are skipped), `selected` the selected layer, `started` when a layer's
    /// current bin clip was launched (`None`: no bin clip on it). Advances
    /// the Cycle position. `None` when there's nowhere to play.
    pub fn pick_layer(
        &mut self,
        layers: &[Id],
        selected: Option<Id>,
        started: impl Fn(Id) -> Option<u64>,
    ) -> Option<Id> {
        let live: Vec<Id> = self.targets.iter().copied().filter(|t| layers.contains(t)).collect();
        match self.voice {
            Voice::Selected => selected.filter(|s| layers.contains(s)),
            _ if live.is_empty() => selected.filter(|s| layers.contains(s)),
            Voice::Mono => live.first().copied(),
            Voice::Cycle => {
                let t = live[self.cycle % live.len()];
                self.cycle = (self.cycle + 1) % live.len();
                Some(t)
            }
            Voice::Poly => live
                .iter()
                .copied()
                .find(|t| started(*t).is_none())
                .or_else(|| live.iter().copied().min_by_key(|t| started(*t).unwrap_or(0))),
        }
    }
}

/// Names compared with numbers by value: "clip 2" before "clip 10".
fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut s = String::new();
                    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
                        s.push(c);
                        it.next();
                    }
                    s
                };
                let (na, nb) = (take(&mut a), take(&mut b));
                let (ta, tb) = (na.trim_start_matches('0'), nb.trim_start_matches('0'));
                let o = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(x), Some(y)) => {
                let o = x.to_lowercase().cmp(y.to_lowercase());
                if o != Ordering::Equal {
                    return o;
                }
                a.next();
                b.next();
            }
        }
    }
}

fn duration_ms(c: &Clip) -> Option<f64> {
    let v = c.video.as_ref()?.fileinfo.as_ref()?.duration_ms;
    (v > 0.0).then_some(v)
}

fn compare(a: &Clip, b: &Clip, key: SortKey) -> Ordering {
    // `None` (no path / no length) sorts after every value.
    fn some_first<T>(a: Option<T>, b: Option<T>, f: impl Fn(T, T) -> Ordering) -> Ordering {
        match (a, b) {
            (Some(x), Some(y)) => f(x, y),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        }
    }
    // Gaps go last.
    match (a.is_empty(), b.is_empty()) {
        (true, false) => return Ordering::Greater,
        (false, true) => return Ordering::Less,
        (true, true) => return Ordering::Equal,
        _ => {}
    }
    match key {
        SortKey::Name => natural_cmp(&a.name.value, &b.name.value),
        SortKey::Path => some_first(a.video_path(), b.video_path(), natural_cmp),
        SortKey::Duration => some_first(duration_ms(a), duration_ms(b), |x, y| x.total_cmp(&y)),
    }
}

/// Whether the bins are none, or only the one the Media Bin panel makes
/// The slot of `row` (a layer's clips in the deck on view) holding the
/// same video file as `clip`, e.g. a bin clip that is also in the grid:
/// the grid shows it when its layer is picked. None for clips without a
/// file (sources, audio only).
pub fn same_file_slot(row: &[Clip], clip: &Clip) -> Option<usize> {
    let path = clip.video_path()?;
    row.iter().position(|c| c.video_path() == Some(path))
}

/// for a composition without bins, still as made (named "Bin 1", one empty
/// page, default settings). Such bins aren't saved, so opening the panel
/// doesn't change the composition (nor make an undo step).
pub fn untouched(bins: &Vec<MediaBin>) -> bool {
    match bins.as_slice() {
        [] => true,
        [b] => {
            let fresh = MediaBin {
                id: b.id,
                name: "Bin 1".into(),
                pages: vec![BinPage {
                    id: b.pages.first().map_or(0, |p| p.id),
                    name: "Page 1".into(),
                    clips: Vec::new(),
                    folder: None,
                }],
                cycle: b.cycle,
                ..Default::default()
            };
            *b == fresh
        }
        _ => false,
    }
}

/// Most files of the shown page opened ahead when a bin preloads (each is a
/// decoder thread holding its first frame).
pub const MAX_PRELOAD: usize = 8;

impl MediaBin {
    /// The Beat Snap option a launch from this bin waits for: the bin's
    /// quantise, or `composition` (the composition's Beat Snap) when it's
    /// "Composition Determined".
    pub fn snap_option<'a>(&'a self, composition: &'a str) -> &'a str {
        if self.quantise == CLIP_BEAT_SNAP[0] {
            composition
        } else {
            &self.quantise
        }
    }

    /// Ids and files of the clips to open ahead: the first
    /// [`MAX_PRELOAD`] file clips of the shown page (none when preload is
    /// off). Sources and generators need no opening.
    pub fn preload_files(&self) -> Vec<(Id, String)> {
        if !self.preload {
            return Vec::new();
        }
        let Some(p) = self.current() else {
            return Vec::new();
        };
        p.clips
            .iter()
            .filter(|c| c.source().is_none() && !c.is_missing())
            .filter_map(|c| Some((c.id, c.video_path()?.to_string())))
            .take(MAX_PRELOAD)
            .collect()
    }
}

/// Put a copy of bin clip `id` into the playback stage
/// ([`Timeline::staged`](crate::timeline::Timeline::staged), reached through
/// [`STAGE_DECK`](crate::timeline::STAGE_DECK)) under its own id, which is
/// positive, unlike the timeline's staged clips; its index there. `None`
/// when no bin has the clip.
pub fn stage(comp: &mut Composition, id: Id) -> Option<usize> {
    if let Some(i) = comp.timeline.staged_index(id) {
        return Some(i);
    }
    let (b, slot) = comp.find_bin_clip(id)?;
    let mut clip = comp.bins[b].clip(slot)?.clone();
    clip.selected = None;
    clip.connected = None;
    comp.timeline.staged.push(clip);
    Some(comp.timeline.staged.len() - 1)
}

impl Composition {
    pub fn bin(&self, id: Id) -> Option<&MediaBin> {
        self.bins.iter().find(|b| b.id == id)
    }

    pub fn bin_mut(&mut self, id: Id) -> Option<&mut MediaBin> {
        self.bins.iter_mut().find(|b| b.id == id)
    }

    /// Add an empty bin ("Bin n" when `name` is empty); its id.
    pub fn add_bin(&mut self, name: &str) -> Id {
        let name = if name.trim().is_empty() {
            (1..)
                .map(|n| format!("Bin {n}"))
                .find(|s| !self.bins.iter().any(|b| b.name == *s))
                .unwrap_or_default()
        } else {
            name.trim().to_string()
        };
        let bin = MediaBin::new(&mut self.ids, &name);
        let id = bin.id;
        self.bins.push(bin);
        id
    }

    pub fn remove_bin(&mut self, id: Id) -> bool {
        let n = self.bins.len();
        self.bins.retain(|b| b.id != id);
        self.bins.len() != n
    }

    /// Add a page to bin `id` ([`MediaBin::add_page`]); its index.
    pub fn add_bin_page(&mut self, id: Id, name: &str) -> Option<usize> {
        let b = self.bins.iter_mut().find(|b| b.id == id)?;
        Some(b.add_page(&mut self.ids, name))
    }

    /// Copy `clip` into bin `id` ([`MediaBin::insert_copy`]); its slot.
    pub fn insert_bin_copy(&mut self, id: Id, page: usize, at: usize, clip: &Clip) -> Option<Slot> {
        let b = self.bins.iter_mut().find(|b| b.id == id)?;
        b.insert_copy(&mut self.ids, page, at, clip)
    }

    /// Put a new clip of the source `name` (as [`Clip::load_source`] takes it)
    /// on page `page` of bin `id` at `at`; its slot.
    pub fn insert_bin_source(&mut self, id: Id, page: usize, at: usize, name: &str) -> Option<Slot> {
        let mut clip = Clip::empty(&mut self.ids);
        if !clip.load_source(&mut self.ids, name) {
            return None;
        }
        self.bin_mut(id)?.insert(page, at, clip)
    }

    /// A bin clip by id: (bin index, slot).
    pub fn find_bin_clip(&self, id: Id) -> Option<(usize, Slot)> {
        self.bins
            .iter()
            .enumerate()
            .find_map(|(b, bin)| bin.find(id).map(|s| (b, s)))
    }

    /// The layers bin `b` plays on: the selected one, the one it's fixed to,
    /// or all its targets when launches spread over several.
    pub fn bin_layers(&self, b: &MediaBin, selected: Option<Id>) -> Vec<Id> {
        let ids: Vec<Id> = self.layers.iter().map(|l| l.id).collect();
        match b.one_layer(&ids, selected) {
            Some((one, _)) => one.into_iter().filter(|l| ids.contains(l)).collect(),
            None => b.targets.iter().copied().filter(|t| ids.contains(t)).collect(),
        }
    }

    /// The autopilot bin `b` shows: that of the layer it plays on (the first
    /// one, of several).
    pub fn bin_autopilot(&self, b: &MediaBin, selected: Option<Id>) -> BinAutoPilot {
        let first = self.bin_layers(b, selected).first().copied();
        let layer = self.layers.iter().find(|l| Some(l.id) == first);
        BinAutoPilot::of_step(layer.and_then(crate::model::Layer::autopilot_step))
    }

    /// Set the autopilot of the layers bin `bin` plays on; false when there's
    /// none.
    pub fn set_bin_autopilot(&mut self, bin: Id, selected: Option<Id>, a: BinAutoPilot) -> bool {
        let Some(on) = self.bin(bin).map(|b| self.bin_layers(b, selected)) else {
            return false;
        };
        for l in self.layers.iter_mut().filter(|l| on.contains(&l.id)) {
            l.set_autopilot(&mut self.ids, a.step());
        }
        !on.is_empty()
    }

    /// Drop bin targets whose layer is gone, repair every bin and move an
    /// older file's bin autopilot to its layers (after a load).
    pub fn repair_bins(&mut self) {
        let layers: Vec<Id> = self.layers.iter().map(|l| l.id).collect();
        let mut ids = std::mem::take(&mut self.ids);
        for b in &mut self.bins {
            b.repair(&mut ids);
            b.targets.retain(|t| layers.contains(t));
        }
        self.ids = ids;
        let selected = self.view_state.selected_layer;
        for i in 0..self.bins.len() {
            let old = std::mem::take(&mut self.bins[i].old_autopilot);
            if old == BinAutoPilot::Off {
                continue;
            }
            // A layer with an autopilot of its own keeps it.
            let on = self.bin_layers(&self.bins[i], selected);
            for l in self.layers.iter_mut().filter(|l| on.contains(&l.id)) {
                if l.autopilot_step().is_none() {
                    l.set_autopilot(&mut self.ids, old.step());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn set_voice_starts_from_the_layer_it_plays_on() {
        let mut b = MediaBin::new(&mut IdGen::default(), "B");
        b.set_voice(Voice::Cycle, Some(7));
        assert_eq!(b.targets, [7], "nothing ticked: the current layer");
        b.toggle_target(8);
        b.set_voice(Voice::Poly, Some(9));
        assert_eq!(b.targets, [7, 8], "kept");
        b.set_voice(Voice::Mono, Some(9));
        assert_eq!(b.targets, [7], "one layer keeps one");
        b.set_voice(Voice::Selected, Some(9));
        assert_eq!((b.voice, b.targets.as_slice()), (Voice::Selected, &[7][..]));
        b.set_voice(Voice::Mono, Some(9));
        assert_eq!(b.targets, [9], "from Selected: pinned where it plays now");
    }

    use super::*;
    use crate::model::{FrameRate, VideoFileInfo};

    #[test]
    fn a_source_goes_into_a_bin_where_it_is_dropped() {
        let mut c = comp();
        let id = c.add_bin("B");
        let names = |c: &Composition| -> Vec<String> {
            let clips = &c.bin(id).unwrap().pages[0].clips;
            clips.iter().map(|x| x.name.value.clone()).collect()
        };
        assert_eq!(c.insert_bin_source(id, 0, usize::MAX, "Gradient"), Some((0, 0)));
        assert_eq!(c.insert_bin_source(id, 0, 0, "Checkered"), Some((0, 0)), "before it");
        assert_eq!(names(&c), ["Checkered", "Gradient"]);
        // Onto a gap: fills it, the others keep their slots.
        let first = c.bin(id).unwrap().pages[0].clips[0].id;
        let Composition { bins, ids, .. } = &mut c;
        bins.iter_mut()
            .find(|b| b.id == id)
            .unwrap()
            .remove_leaving_gaps(ids, 0, &[first]);
        assert_eq!(c.insert_bin_source(id, 0, 0, "Solid Color"), Some((0, 0)));
        assert_eq!(names(&c), ["Solid Color", "Gradient"]);
        assert_eq!(c.insert_bin_source(id, 0, 0, "No Such Source"), None);
        assert_eq!(names(&c).len(), 2);
    }

    #[test]
    fn a_bin_clip_finds_its_file_in_the_grid_row() {
        let mut c = comp();
        let row = vec![
            Clip::empty(&mut c.ids),
            file_clip(&mut c, "a", 1.0),
            file_clip(&mut c, "b", 1.0),
        ];
        assert_eq!(same_file_slot(&row, &file_clip(&mut c, "b", 1.0)), Some(2));
        assert_eq!(same_file_slot(&row, &file_clip(&mut c, "z", 1.0)), None);
        assert_eq!(
            same_file_slot(&row, &Clip::empty(&mut c.ids)),
            None,
            "no file, no match"
        );
        assert_eq!(same_file_slot(&[], &file_clip(&mut c, "a", 1.0)), None);
    }

    fn file_clip(c: &mut Composition, name: &str, ms: f64) -> Clip {
        let mut clip = Clip::empty(&mut c.ids);
        let info = VideoFileInfo {
            path: format!("/m/{name}.mov"),
            exists: true,
            duration: String::new(),
            duration_ms: ms,
            framerate: FrameRate { num: 30, denom: 1 },
            width: 1,
            height: 1,
        };
        clip.load_video(&mut c.ids, name, info);
        clip
    }

    fn names(b: &MediaBin, page: usize) -> Vec<String> {
        b.pages[page].clips.iter().map(|c| c.name.value.clone()).collect()
    }

    fn comp() -> Composition {
        Composition::new("Test", 3, 2)
    }

    #[test]
    fn new_bin_has_a_page_and_free_names() {
        let mut c = comp();
        let a = c.add_bin("");
        let b = c.add_bin("");
        assert_eq!(c.bin(a).unwrap().name, "Bin 1");
        assert_eq!(c.bin(b).unwrap().name, "Bin 2");
        assert_eq!(c.bin(a).unwrap().pages.len(), 1);
        assert!(c.remove_bin(a));
        assert!(!c.remove_bin(a));
        assert_eq!(c.add_bin(" "), c.bins[1].id);
        assert_eq!(c.bins[1].name, "Bin 1");
    }

    #[test]
    fn pages_add_remove_rename_move() {
        let mut c = comp();
        let mut b = MediaBin::new(&mut c.ids, "B");
        assert_eq!(b.add_page(&mut c.ids, ""), 1);
        assert_eq!(b.pages[1].name, "Page 2");
        b.add_page(&mut c.ids, "Loops");
        assert!(b.rename_page(0, " Intro "));
        assert!(!b.rename_page(0, "  "));
        assert!(!b.rename_page(9, "x"));
        assert_eq!(b.pages[0].name, "Intro");

        b.set_page(2);
        assert!(b.move_page(2, 0));
        assert_eq!(b.pages[0].name, "Loops");
        assert_eq!(b.page, 0, "the shown page follows its move");

        b.set_page(2);
        assert!(b.remove_page(0));
        assert_eq!(b.page, 1, "the shown page stays the same page");
        assert!(b.remove_page(1));
        assert_eq!(b.page, 0);
        assert!(!b.remove_page(0), "the last page stays");

        b.add_page(&mut c.ids, "");
        b.add_page(&mut c.ids, "");
        b.step_page(-1);
        assert_eq!(b.page, 2);
        b.step_page(1);
        assert_eq!(b.page, 0);
        b.set_page(99);
        assert_eq!(b.page, 2);
    }

    #[test]
    fn clips_insert_move_remove() {
        let mut c = comp();
        let mut b = MediaBin::new(&mut c.ids, "B");
        b.add_page(&mut c.ids, "");
        let a = file_clip(&mut c, "a", 1000.0);
        assert_eq!(b.insert_copy(&mut c.ids, 0, 9, &a), Some((0, 0)));
        assert_ne!(b.pages[0].clips[0].id, a.id, "a copy gets fresh ids");
        let x = file_clip(&mut c, "x", 1.0);
        b.insert(0, 0, x.clone());
        assert_eq!(names(&b, 0), ["x", "a"]);
        assert_eq!(b.find(x.id), Some((0, 0)));
        let empty = Clip::empty(&mut c.ids);
        assert!(b.insert_copy(&mut c.ids, 0, 0, &empty).is_none());
        assert!(b.insert(5, 0, x.clone()).is_none());

        assert_eq!(b.move_clip((0, 0), (0, 1)), Some((0, 1)));
        assert_eq!(names(&b, 0), ["a", "x"]);
        assert_eq!(b.move_clip((0, 1), (1, 0)), Some((1, 0)));
        assert_eq!(names(&b, 1), ["x"]);
        assert!(b.move_clip((0, 5), (1, 0)).is_none());
        assert!(b.move_clip((0, 0), (7, 0)).is_none());
        assert_eq!(b.clip_count(), 2, "failed moves lose nothing");

        assert_eq!(b.remove((1, 0)).map(|c| c.id), Some(x.id));
        assert!(b.remove((1, 0)).is_none());
    }

    #[test]
    fn sort_and_search() {
        let mut c = comp();
        let mut b = MediaBin::new(&mut c.ids, "B");
        for (n, ms) in [("clip 10", 3000.0), ("Clip 2", 1000.0), ("beach", 2000.0)] {
            let clip = file_clip(&mut c, n, ms);
            b.insert(0, usize::MAX, clip);
        }
        let mut g = Clip::empty(&mut c.ids);
        assert!(g.load_source(&mut c.ids, "Gradient"));
        b.insert(0, usize::MAX, g);

        b.sort_page(0, SortKey::Name, false);
        assert_eq!(names(&b, 0), ["beach", "Clip 2", "clip 10", "Gradient"]);
        b.sort_page(0, SortKey::Duration, false);
        assert_eq!(names(&b, 0), ["Clip 2", "beach", "clip 10", "Gradient"]);
        b.sort_page(0, SortKey::Name, true);
        assert_eq!(names(&b, 0), ["Gradient", "clip 10", "Clip 2", "beach"]);
        b.sort_page(0, SortKey::Path, false);
        assert_eq!(names(&b, 0).last().unwrap(), "Gradient", "no path sorts last");
        assert!(!b.sort_page(3, SortKey::Name, false));

        b.sort_page(0, SortKey::Name, false);
        assert_eq!(b.search(0, "CLIP"), [1, 2]);
        assert_eq!(b.search(0, "clip mov 1"), [2]);
        assert_eq!(b.search(0, "/m/beach"), [0]);
        assert_eq!(b.search(0, "  ").len(), 4);
        assert!(b.search(2, "").is_empty());
    }

    #[test]
    fn natural_order() {
        assert_eq!(natural_cmp("a2", "a10"), Ordering::Less);
        assert_eq!(natural_cmp("a010", "a10"), Ordering::Equal);
        assert_eq!(natural_cmp("B", "a"), Ordering::Greater);
        assert_eq!(natural_cmp("a", "a1"), Ordering::Less);
    }

    #[test]
    fn voice_modes_pick_layers() {
        let mut c = comp();
        let layers: Vec<Id> = c.layers.iter().map(|l| l.id).collect();
        let (l1, l2, l3) = (layers[0], layers[1], layers[2]);
        let mut b = MediaBin::new(&mut c.ids, "B");
        let idle = |_: Id| None;

        // Selected ignores the targets.
        b.set_targets(&[l1, l2]);
        assert_eq!(b.pick_layer(&layers, Some(l3), idle), Some(l3));
        assert_eq!(b.pick_layer(&layers, None, idle), None);

        b.voice = Voice::Mono;
        assert_eq!(b.pick_layer(&layers, Some(l3), idle), Some(l1));
        assert_eq!(b.pick_layer(&layers, Some(l3), idle), Some(l1));

        b.voice = Voice::Cycle;
        let picks: Vec<_> = (0..5).map(|_| b.pick_layer(&layers, None, idle).unwrap()).collect();
        assert_eq!(picks, [l1, l2, l1, l2, l1]);

        // Poly: a free target first, else the oldest launch.
        b.voice = Voice::Poly;
        b.set_targets(&[l1, l2, l3]);
        let busy = |t: Id| if t == l1 { Some(5) } else { None };
        assert_eq!(b.pick_layer(&layers, None, busy), Some(l2));
        let all = |t: Id| {
            Some(if t == l1 {
                9
            } else if t == l2 {
                3
            } else {
                7
            })
        };
        assert_eq!(b.pick_layer(&layers, None, all), Some(l2));

        // Deleted target layers are skipped; with none left, the selected layer.
        let only_l3 = [l3];
        assert_eq!(b.pick_layer(&only_l3, None, idle), Some(l3));
        b.set_targets(&[l1]);
        assert_eq!(b.pick_layer(&only_l3, Some(l3), idle), Some(l3));
    }

    #[test]
    fn targets_and_quantise() {
        let mut c = comp();
        let mut b = MediaBin::new(&mut c.ids, "B");
        b.set_targets(&[3, 1, 3]);
        assert_eq!(b.targets, [3, 1]);
        b.toggle_target(3);
        b.toggle_target(7);
        assert_eq!(b.targets, [1, 7]);
        assert_eq!(b.quantise, "Composition Determined");
        assert!(b.set_quantise("1 bar"));
        assert_eq!(b.quantise, "1 Bar");
        assert!(!b.set_quantise("3 bars"));
        assert_eq!(b.quantise, "1 Bar");
        assert_eq!(Voice::from_name(" poly"), Some(Voice::Poly));
        assert_eq!(Voice::from_name("stereo"), None);
    }

    #[test]
    fn a_bin_plays_on_one_layer() {
        let mut c = comp();
        let mut b = MediaBin::new(&mut c.ids, "B");
        let layers = [1, 2, 3];
        let idle = |_| None;
        assert_eq!(
            b.one_layer(&layers, Some(2)),
            Some((Some(2), false)),
            "the selected one"
        );
        b.use_layer(3, true);
        assert_eq!(b.one_layer(&layers, Some(2)), Some((Some(3), true)));
        assert_eq!(b.pick_layer(&layers, Some(2), idle), Some(3));
        // Its layer deleted: the selected one, as launches do.
        assert_eq!(b.one_layer(&[1, 2], Some(2)), Some((Some(2), false)));
        b.set_targets(&[1, 3]);
        b.voice = Voice::Cycle;
        assert_eq!(b.one_layer(&layers, Some(2)), None, "spread over two");
        b.use_layer(1, false);
        assert_eq!(b.one_layer(&layers, Some(1)), Some((Some(1), false)));
        assert_eq!(b.pick_layer(&layers, Some(1), idle), Some(1));
    }

    #[test]
    fn repair_after_load() {
        let mut c = comp();
        let l1 = c.layers[0].id;
        let id = c.add_bin("");
        let b = c.bin_mut(id).unwrap();
        b.pages.clear();
        b.page = 4;
        b.quantise = "Whenever".into();
        b.targets = vec![l1, 999, l1];
        c.repair_bins();
        let b = c.bin(id).unwrap();
        assert_eq!(b.pages.len(), 1);
        assert_eq!(b.page, 0);
        assert_eq!(b.quantise, "Composition Determined");
        assert_eq!(b.targets, [l1]);
    }

    #[test]
    fn saved_and_loaded() {
        let mut c = comp();
        let json = serde_json::to_string(&c).unwrap();
        assert!(!json.contains("\"bins\""), "no bins, nothing written");

        let id = c.add_bin("Loops");
        let clip = file_clip(&mut c, "a", 500.0);
        let b = c.bin_mut(id).unwrap();
        b.insert(0, 0, clip);
        b.voice = Voice::Cycle;
        b.auto_eject = true;
        b.cycle = 3;
        let json = serde_json::to_string(&c).unwrap();
        let back: Composition = serde_json::from_str(&json).unwrap();
        let mut expect = c.bins.clone();
        expect[0].cycle = 0;
        assert_eq!(back.bins, expect, "everything but the runtime Cycle position");
        assert_eq!(c.find_bin_clip(c.bins[0].pages[0].clips[0].id), Some((0, (0, 0))));

        // A file from before bins, and a bin written with fields missing.
        let mut v: serde_json::Value = serde_json::from_str(&json).unwrap();
        v["bins"] = serde_json::json!([{ "id": 5, "name": "Old" }]);
        let mut old: Composition = serde_json::from_value(v.clone()).unwrap();
        old.repair_bins();
        assert_eq!(old.bins[0].pages.len(), 1);
        assert_eq!(old.bins[0].voice, Voice::Selected);
        v.as_object_mut().unwrap().remove("bins");
        let old: Composition = serde_json::from_value(v).unwrap();
        assert!(old.bins.is_empty());
    }

    #[test]
    fn edits_undo_but_page_turns_dont() {
        use crate::history::History;
        let mut c = comp();
        let mut h = History::default();
        h.reset(&c);
        let id = c.add_bin("Loops");
        assert!(h.commit(&c), "adding a named bin is a step");
        let clip = file_clip(&mut c, "a", 500.0);
        assert_eq!(c.insert_bin_copy(id, 0, 0, &clip), Some((0, 0)));
        assert_eq!(c.add_bin_page(id, ""), Some(1));
        assert_eq!(c.add_bin_page(id + 1000, ""), None);
        assert!(h.commit(&c), "adding a clip and a page is a step");
        c.bin_mut(id).unwrap().set_page(1);
        assert!(!h.commit(&c), "showing another page isn't");
        c.bin_mut(id).unwrap().voice = Voice::Poly;
        assert!(h.commit(&c));

        let prev = h.undo(&c).unwrap();
        assert_eq!(prev.bin(id).unwrap().voice, Voice::Selected);
        let prev = h.undo(&prev).unwrap();
        assert_eq!(prev.bin(id).unwrap().clip_count(), 0);
        let prev = h.undo(&prev).unwrap();
        assert!(prev.bins.is_empty());
    }

    #[test]
    fn staged_for_playback() {
        use crate::timeline::{STAGE_DECK, restage};
        let mut c = comp();
        let id = c.add_bin("");
        let clip = file_clip(&mut c, "a", 500.0);
        let cid = clip.id;
        c.bin_mut(id).unwrap().insert(0, 0, clip);
        let col = stage(&mut c, cid).unwrap();
        assert_eq!(stage(&mut c, cid), Some(col), "staged once");
        assert_eq!(c.clip(STAGE_DECK, 0, col).unwrap().id, cid);
        assert!(stage(&mut c, cid + 1000).is_none());
        // Staged again after an undo dropped the stage.
        c.timeline.staged.clear();
        assert_eq!(restage(&mut c, cid), Some(0));
        assert_eq!(c.timeline.staged[0].name.value, "a");
    }

    #[test]
    fn quantise_and_preload() {
        let mut c = comp();
        let id = c.add_bin("");
        for n in 0..(MAX_PRELOAD + 2) {
            let clip = file_clip(&mut c, &format!("f{n}"), 500.0);
            c.bin_mut(id).unwrap().insert(0, usize::MAX, clip);
        }
        let mut g = Clip::empty(&mut c.ids);
        assert!(g.load_source(&mut c.ids, "Gradient"));
        c.bin_mut(id).unwrap().insert(0, 0, g);
        let b = c.bin_mut(id).unwrap();
        assert_eq!(b.snap_option("1 Bar"), "1 Bar");
        b.set_quantise("1/4 Bar");
        assert_eq!(b.snap_option("1 Bar"), "1/4 Bar");
        assert!(b.preload_files().is_empty(), "preload off");
        b.preload = true;
        let files = b.preload_files();
        assert_eq!(files.len(), MAX_PRELOAD);
        assert_eq!(files[0].1, "/m/f0.mov", "sources need no opening");
        b.add_page(&mut IdGen::new(), "");
        b.set_page(1);
        assert!(b.preload_files().is_empty(), "only the shown page");
    }

    #[test]
    fn an_untouched_bin_isnt_saved() {
        use crate::history::undo_key;
        let mut c = comp();
        let before = undo_key(&c);
        let id = c.add_bin("");
        assert!(untouched(&c.bins));
        assert_eq!(undo_key(&c), before, "no undo step, nothing unsaved");
        assert!(!serde_json::to_string(&c).unwrap().contains("\"bins\""));
        c.bin_mut(id).unwrap().voice = Voice::Poly;
        assert!(!untouched(&c.bins));
        assert!(serde_json::to_string(&c).unwrap().contains("\"bins\""));
        c.bin_mut(id).unwrap().voice = Voice::Selected;
        c.add_bin("");
        assert!(!untouched(&c.bins), "two bins are kept");
    }

    #[test]
    fn folder_pages_follow_their_files() {
        let mut c = comp();
        let mut page = BinPage::new(&mut c.ids, "m");
        let files = |names: &[&str]| names.iter().map(|n| format!("/m/{n}.mov")).collect::<Vec<_>>();
        assert!(page.sync_plan(&files(&["a"])).is_empty(), "no folder, no sync");
        page.folder = Some("/m".into());
        let plan = page.sync_plan(&files(&["a", "b"]));
        assert_eq!(plan.add, files(&["a", "b"]));
        let new = vec![file_clip(&mut c, "a", 1.0), file_clip(&mut c, "b", 1.0)];
        page.apply_sync(&plan.remove, new);
        // An effect-laden clip from elsewhere, and a hand-made order.
        let mut other = file_clip(&mut c, "x", 1.0);
        other.video.as_mut().unwrap().fileinfo.as_mut().unwrap().path = "/elsewhere/x.mov".into();
        page.clips.insert(0, other);
        page.clips.swap(1, 2);
        let a_id = page.clips[2].id;
        // "b" leaves, "c" comes.
        let plan = page.sync_plan(&files(&["a", "c"]));
        assert_eq!(plan.remove, [1]);
        assert_eq!(plan.add, files(&["c"]));
        page.apply_sync(&plan.remove, vec![file_clip(&mut c, "c", 1.0)]);
        let names: Vec<_> = page.clips.iter().map(|c| c.name.value.as_str()).collect();
        assert_eq!(names, ["x", "a", "c"]);
        assert_eq!(page.clips[1].id, a_id, "kept clips keep their settings");
        assert!(page.sync_plan(&files(&["a", "c"])).is_empty());
        assert_eq!(folder_page_name("/media/Loops"), "Loops");
        assert_eq!(folder_page_name("/"), "/");
        // Saved with the page; older pages load without one.
        let json = serde_json::to_string(&page).unwrap();
        let back: BinPage = serde_json::from_str(&json).unwrap();
        assert_eq!(back.folder.as_deref(), Some("/m"));
        let old: BinPage = serde_json::from_str(r#"{"id":1,"name":"p"}"#).unwrap();
        assert!(old.folder.is_none());
    }

    #[test]
    fn gaps_keep_places() {
        let mut c = comp();
        let mut b = MediaBin::new(&mut c.ids, "B");
        let ids: Vec<Id> = ["a", "b", "c", "d"]
            .iter()
            .map(|n| {
                let clip = file_clip(&mut c, n, 1.0);
                let id = clip.id;
                b.insert(0, usize::MAX, clip);
                id
            })
            .collect();
        assert_eq!(b.remove_leaving_gaps(&mut c.ids, 0, &[ids[1], ids[2]]), 2);
        assert_eq!(names(&b, 0), ["a", "", "", "d"], "d keeps index 3");
        assert_eq!(b.search(0, "").len(), 4, "gaps show");
        assert_eq!(b.search(0, "d"), [3], "a search skips gaps");
        // A clip dropped on a gap fills it.
        let x = file_clip(&mut c, "x", 1.0);
        assert_eq!(b.insert(0, 2, x), Some((0, 2)));
        assert_eq!(names(&b, 0), ["a", "", "x", "d"]);
        // Moved onto a gap: they trade places.
        assert_eq!(b.move_clip((0, 3), (0, 1)), Some((0, 1)));
        assert_eq!(names(&b, 0), ["a", "d", "x", ""]);
        b.move_clip((0, 1), (0, 3));
        assert_eq!(names(&b, 0), ["a", "", "x", "d"]);
        assert!(!b.close_gap(0, 0), "not a gap");
        assert!(b.close_gap(0, 1));
        assert_eq!(names(&b, 0), ["a", "x", "d"]);
        b.remove_leaving_gaps(&mut c.ids, 0, &[ids[0]]);
        b.sort_page(0, SortKey::Name, false);
        assert_eq!(names(&b, 0), ["d", "x", ""], "gaps sort last");
        assert_eq!(b.close_all_gaps(0), 1);
        assert_eq!(names(&b, 0), ["d", "x"]);
        let d = b.take_leaving_gap(&mut c.ids, (0, 0)).unwrap();
        assert_eq!(d.name.value, "d");
        assert_eq!(names(&b, 0), ["", "x"]);
        assert!(
            b.take_leaving_gap(&mut c.ids, (0, 0)).is_none(),
            "a gap has nothing to take"
        );
    }

    #[test]
    fn duplicate_next_previous_random() {
        let mut c = comp();
        let mut b = MediaBin::new(&mut c.ids, "B");
        for n in ["a", "b", "c"] {
            let clip = file_clip(&mut c, n, 1.0);
            b.insert(0, usize::MAX, clip);
        }
        let id = |b: &MediaBin, i: usize| b.pages[0].clips[i].id;
        let (a, bb) = (id(&b, 0), id(&b, 1));
        let dups = b.duplicate(&mut c.ids, 0, &[a, bb]);
        assert_eq!(names(&b, 0), ["a", "a", "b", "b", "c"]);
        assert_eq!(dups, [id(&b, 1), id(&b, 3)]);
        assert_ne!(dups[0], a);
        assert_eq!(b.remove_leaving_gaps(&mut c.ids, 0, &dups), 2);
        // Next / previous skip gaps and wrap; nothing played yet: first / last.
        let cc = id(&b, 4);
        assert_eq!(b.neighbour(None, 1), Some(a));
        assert_eq!(b.neighbour(None, -1), Some(cc));
        assert_eq!(b.neighbour(Some(a), 1), Some(bb));
        assert_eq!(b.neighbour(Some(cc), 1), Some(a));
        assert_eq!(b.neighbour(Some(a), -1), Some(cc));
        // Random never repeats the clip that played (when there's another).
        for seed in 0..50 {
            let r = b.random(Some(bb), seed).unwrap();
            assert!(r == a || r == cc);
        }
        assert!((0..50).any(|s| b.random(Some(bb), s) == Some(a)));
        assert!((0..50).any(|s| b.random(Some(bb), s) == Some(cc)));
        b.add_page(&mut c.ids, "");
        b.set_page(1);
        assert_eq!(b.neighbour(None, 1), None, "an empty page");
        assert_eq!(b.random(None, 1), None);
    }

    /// Autopilot stays on the playing clip's page, whichever page is shown.
    #[test]
    fn autopilot_picks_on_the_clips_own_page() {
        use crate::autopilot::Step;
        let mut c = comp();
        let mut b = MediaBin::new(&mut c.ids, "B");
        for n in ["a", "b", "c"] {
            let clip = file_clip(&mut c, n, 1.0);
            b.insert(0, usize::MAX, clip);
        }
        b.add_page(&mut c.ids, "");
        let other = file_clip(&mut c, "x", 1.0);
        b.insert(1, usize::MAX, other);
        b.set_page(1);
        let id = |i: usize| b.pages[0].clips[i].id;
        assert_eq!(b.autopilot_pick(id(0), Step::Next, 0), Some(id(1)));
        assert_eq!(b.autopilot_pick(id(2), Step::Next, 0), Some(id(0)));
        assert_eq!(b.autopilot_pick(id(0), Step::Previous, 0), Some(id(2)));
        assert_eq!(b.autopilot_pick(id(2), Step::First, 0), Some(id(0)));
        for seed in 0..20 {
            assert_ne!(b.autopilot_pick(id(1), Step::Random, seed), Some(id(1)));
        }
        assert_eq!(b.autopilot_pick(9999, Step::Next, 0), None);
        assert_eq!(BinAutoPilot::from_name("Play Next Clip"), Some(BinAutoPilot::Next));
    }

    /// A bin shows and sets the autopilot of the layer it plays on.
    #[test]
    fn autopilot_is_the_layers() {
        use crate::autopilot::Step;
        let mut c = comp();
        let l: Vec<Id> = c.layers.iter().map(|l| l.id).collect();
        let b = c.add_bin("B");
        let shown = |c: &Composition, sel| c.bin_autopilot(c.bin(b).unwrap(), sel);
        // Not fixed: the selected layer's.
        assert!(c.set_bin_autopilot(b, Some(l[1]), BinAutoPilot::Next));
        assert_eq!(c.layers[1].autopilot_step(), Some(Step::Next));
        assert_eq!(shown(&c, Some(l[1])), BinAutoPilot::Next);
        assert_eq!(shown(&c, Some(l[0])), BinAutoPilot::Off);
        assert!(!c.set_bin_autopilot(b, None, BinAutoPilot::Next), "no layer");
        // Changed on the layer: the bin shows it.
        let mut ids = std::mem::take(&mut c.ids);
        c.layers[1].set_autopilot(&mut ids, Some(Step::Random));
        c.ids = ids;
        assert_eq!(shown(&c, Some(l[1])), BinAutoPilot::Random);
        // Fixed to a layer: that one's, whatever is selected.
        c.bin_mut(b).unwrap().use_layer(l[1], true);
        assert_eq!(shown(&c, Some(l[0])), BinAutoPilot::Random);
        // Over several layers: all of them.
        c.bin_mut(b).unwrap().voice = Voice::Cycle;
        c.bin_mut(b).unwrap().set_targets(&[l[2], l[0]]);
        assert!(c.set_bin_autopilot(b, Some(l[1]), BinAutoPilot::Previous));
        let steps: Vec<_> = c.layers.iter().map(|l| l.autopilot_step()).collect();
        assert_eq!(steps, [Some(Step::Previous), Some(Step::Random), Some(Step::Previous)]);
    }

    /// Files from when bins had their own autopilot: it goes to the layer.
    #[test]
    fn old_bin_autopilot_moves_to_the_layer() {
        use crate::autopilot::Step;
        let mut c = comp();
        let l: Vec<Id> = c.layers.iter().map(|l| l.id).collect();
        c.view_state.selected_layer = Some(l[0]);
        let (a, b) = (c.add_bin("A"), c.add_bin("B"));
        c.bin_mut(b).unwrap().use_layer(l[2], true);
        let mut json = serde_json::to_value(&c).unwrap();
        for bin in json["bins"].as_array_mut().unwrap() {
            assert!(bin.get("autopilot").is_none(), "not written any more");
            if bin["id"] == a || bin["id"] == b {
                bin["autopilot"] = if bin["id"] == a { "Next" } else { "Random" }.into();
            }
        }
        let mut back: Composition = serde_json::from_value(json).unwrap();
        back.repair_bins();
        let steps: Vec<_> = back.layers.iter().map(|l| l.autopilot_step()).collect();
        assert_eq!(steps, [Some(Step::Next), None, Some(Step::Random)]);
        assert!(back.bins.iter().all(|b| b.old_autopilot == BinAutoPilot::Off));
    }

    #[test]
    fn media_manager_sees_bin_clips() {
        let mut c = comp();
        let id = c.add_bin("");
        let clip = file_clip(&mut c, "only-in-bin", 500.0);
        c.bin_mut(id).unwrap().insert(0, 0, clip);
        assert!(c.media_files().iter().any(|f| f.path.ends_with("only-in-bin.mov")));
    }
}

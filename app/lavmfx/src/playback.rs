//! Clip playback: one [`Playback`] per layer, opened off the UI thread.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Instant;

use lavmfx_core::Id;
use lavmfx_core::transport::{Direction, Motion, PlayMode, Playhead, TransportSettings, crossfade_len};
use lavmfx_media::{MediaInfo, OpenOptions, Player, VideoFrame};

/// Where a playing clip lives in the composition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slot {
    pub deck: usize,
    pub layer: usize,
    pub col: usize,
    pub clip: Id,
}

pub struct Playback {
    pub slot: Slot,
    /// The decoder; None for a source / effect clip (no file: only the playhead runs).
    pub player: Option<Player>,
    /// Length of a clip without a file.
    virtual_secs: f64,
    pub head: Playhead,
    /// Read from the clip's transport params every tick.
    pub settings: TransportSettings,
    /// Slider is being dragged: hold position.
    pub scrubbing: bool,
    /// SMPTE transport: clip time from the timecode (timecode − offset),
    /// set by the caller each tick; None = no timecode (hold).
    pub smpte_time: Option<f64>,
    /// Clip seconds played since the trigger, in any direction (autopilot:
    /// moves on after loops × duration).
    pub played: f64,
    /// SMPTE: the clip time `played` last counted from (None while no
    /// timecode comes in).
    smpte_seen: Option<f64>,
    shown: RateCounter,
    /// Live clip (NDI / shared video): what it reads, its receiver (None
    /// until connected; retried every 2 s) and the last frame number shown.
    pub live_src: Option<lavmfx_core::sources::ClipSource>,
    pub live: Option<Arc<lavmfx_media::live::Receiver>>,
    pub live_tried: Option<Instant>,
    live_seen: u64,
    /// Play mode Loop Crossfade may open a second decoder for the overlap
    /// (layer playback only; the Preview Monitor doesn't mix one in).
    pub crossfade_on: bool,
    /// Open options of that second decoder.
    pub native_bc: bool,
    overlap: Overlap,
    /// Folder clip: its playlist and the decoders of its items.
    pub folder: Option<FolderPlay>,
    /// In / out points the playhead runs between: (start, length) in file
    /// seconds, None = the whole file. With them [`Self::head`] counts from
    /// the start, and every wrap seeks (Loop Crossfade: swaps decoders).
    span: Option<(f64, f64)>,
}

/// Folder clip playback: the playing item is this `Playback`'s player; the
/// next one opens in the background near the item's end and takes over at
/// it. The folder is scanned again every [`RESCAN`] (watch folder).
/// What a folder-style clip plays: a folder's files, or a stack's list.
#[derive(Debug, Clone, PartialEq)]
pub enum FolderSrc {
    Dir(PathBuf),
    Files(Vec<PathBuf>),
}

impl FolderSrc {
    fn describe(&self) -> String {
        match self {
            FolderSrc::Dir(d) => d.display().to_string(),
            FolderSrc::Files(_) => "the stack".into(),
        }
    }
}

pub struct FolderPlay {
    src: FolderSrc,
    pub playlist: lavmfx_core::folder::Playlist,
    /// From the clip each tick ([`Playback::folder_settings`]).
    order: lavmfx_core::folder::Order,
    beats: f64,
    bpm: f64,
    /// Order the playlist is sorted in (re-sorted when the param changes).
    sorted: lavmfx_core::folder::Order,
    scan: Option<mpsc::Receiver<std::io::Result<Vec<lavmfx_core::folder::Item>>>>,
    last_scan: Option<Instant>,
    scanned: bool,
    /// The next item opening, or open and waiting for the current one to end.
    next: Option<Opening>,
    ready: Option<Player>,
    /// Items that failed to open in a row (stops a folder of broken files spinning).
    failures: usize,
    /// Time the current item has played: clip time (videos), composition time (images).
    clip_secs: f64,
    comp_secs: f64,
    /// Counts item changes (audio voices key on it).
    pub serial: u64,
    pub error: Option<String>,
    /// Show the next opened item at once, not at the current one's end
    /// (Next / Prev, or the playing file left the stack).
    cut: bool,
}

impl FolderPlay {
    /// Take a changed list. Pre-opened items may be stale, so they're dropped
    /// (the next one opens again from the new order). When the playing file
    /// is gone: a stack shows the file that followed it at once; a watch
    /// folder lets it finish (the decoder has it open) and continues there.
    fn take_list(
        &mut self,
        items: Vec<lavmfx_core::folder::Item>,
        playing: Option<&std::path::Path>,
        slot: Slot,
        native_bc: bool,
    ) {
        let kept = self.playlist.refresh_playing(items, self.order, playing);
        self.next = None;
        self.ready = None;
        self.sorted = self.order;
        if kept {
            return;
        }
        match self.src {
            FolderSrc::Files(_) => self.open_now(slot, native_bc),
            FolderSrc::Dir(_) => {
                self.playlist.step_back();
            }
        }
    }

    /// Open the playlist's current item and show it as soon as it's open.
    fn open_now(&mut self, slot: Slot, native_bc: bool) {
        self.ready = None;
        self.next = self
            .playlist
            .current()
            .map(|item| Opening::spawn(item.path.clone(), slot, 0.0, native_bc));
        self.cut = self.next.is_some();
    }
}

/// Watch folder: how often the folder is scanned again.
const RESCAN: std::time::Duration = std::time::Duration::from_secs(2);
/// Open the next item this long before the current one ends.
const PREOPEN: f64 = 0.75;

/// The files a folder clip plays: videos and images.
fn folder_media(p: &std::path::Path) -> bool {
    lavmfx_media::is_video_file(p) || lavmfx_media::is_image_file(p)
}

/// Loop Crossfade: a second decoder on the same file plays the clip's start
/// while the playhead is in the overlap at its end. Going forward it waits
/// seeked to the start of the next lap ([`Playback::lap_start`]),
/// so at the wrap it simply becomes the main decoder, no seek; the old one
/// takes its place and seeks to the lap after.
#[derive(Default)]
struct Overlap {
    opening: Option<Opening>,
    player: Option<Player>,
    /// Open failed: don't retry for this clip.
    failed: bool,
    /// Lap its decoder is seeked for (forward).
    ready_for: Option<i64>,
    /// Backward: frame index of its last seek.
    back_frame: Option<i64>,
    /// Its last frame, and whether the compositor has it yet.
    frame: Option<Arc<VideoFrame>>,
    fresh: bool,
    /// It showed a frame in this overlap (so the mix can start).
    shown: bool,
    /// Wraps that swapped decoders instead of seeking.
    swaps: u32,
}

/// Largest timecode step in one tick that still counts as playing (SMPTE
/// at 24 fps steps 0.04 s; a few dropped frames stay well under this).
const SMPTE_JUMP: f64 = 1.0;

pub enum Tick {
    Frame(Arc<VideoFrame>),
    Nothing,
    /// Play-once-and-clear finished.
    Ended,
}

impl Playback {
    pub fn new(player: Player, slot: Slot, start: f64) -> Self {
        let mut head = Playhead::at(0.0);
        head.jump(start, player.duration());
        let mut pb = Self {
            slot,
            player: Some(player),
            virtual_secs: 0.0,
            head,
            settings: TransportSettings::default(),
            scrubbing: false,
            smpte_time: None,
            played: 0.0,
            smpte_seen: None,
            shown: RateCounter::default(),
            live_src: None,
            live: None,
            live_tried: None,
            live_seen: 0,
            crossfade_on: false,
            native_bc: false,
            overlap: Overlap::default(),
            folder: None,
            span: None,
        };
        let u = pb.head.unwrapped(pb.duration());
        if u > 0.0
            && let Some(p) = &mut pb.player
        {
            p.seek(u);
        }
        pb
    }

    /// A source / effect clip: a playhead over `secs` without a decoder.
    pub fn without_file(slot: Slot, secs: f64, start: f64) -> Self {
        let mut head = Playhead::at(0.0);
        head.jump(start, secs);
        Self {
            slot,
            player: None,
            virtual_secs: secs.max(0.01),
            head,
            settings: TransportSettings::default(),
            scrubbing: false,
            smpte_time: None,
            played: 0.0,
            smpte_seen: None,
            shown: RateCounter::default(),
            live_src: None,
            live: None,
            live_tried: None,
            live_seen: 0,
            crossfade_on: false,
            native_bc: false,
            overlap: Overlap::default(),
            folder: None,
            span: None,
        }
    }

    /// Media info of the file (None: a source / effect clip).
    pub fn info(&self) -> Option<&MediaInfo> {
        self.player.as_ref().map(Player::info)
    }

    pub fn duration(&self) -> f64 {
        self.player.as_ref().map_or(self.virtual_secs, Player::duration)
    }

    /// Frame duration (sources run at 60 fps).
    fn frame_secs(&self) -> f64 {
        1.0 / self.info().map_or(60.0, |i| i.fps())
    }

    /// Position within the file, 0..duration.
    pub fn offset(&self) -> f64 {
        self.span.map_or(0.0, |(lo, _)| lo) + self.head.pos
    }

    /// The part of the file that plays, from the clip's in / out points:
    /// (start, length). None = the whole file (always for folder and live clips).
    fn region(&self) -> Option<(f64, f64)> {
        if self.folder.is_some() || self.live_src.is_some() {
            return None;
        }
        self.settings.trim.and_then(|t| t.span(self.duration()))
    }

    /// Start and length the playhead runs over now.
    fn head_range(&self) -> (f64, f64) {
        self.span.unwrap_or((0.0, self.duration()))
    }

    /// Decoder position of the playhead.
    fn file_at(&self) -> f64 {
        match self.span {
            Some((lo, _)) => lo + self.head.pos,
            None => self.head.unwrapped(self.duration()),
        }
    }

    /// Seconds one pass takes at speed 1: the part between the in / out
    /// points, or the whole file.
    pub fn pass_secs(&self) -> f64 {
        self.head_range().1
    }

    /// Decoder position of the start of lap `lap`. A trimmed clip's decoder
    /// goes back to the in point every lap instead of reading on.
    fn lap_start(&self, lap: i64) -> f64 {
        match self.span {
            Some((lo, _)) => lo,
            None => lap as f64 * self.duration(),
        }
    }

    /// The in / out points moved: keep the file position where it still
    /// plays. True when the decoder has to seek.
    fn follow_region(&mut self) -> bool {
        let now = self.region();
        if now == self.span {
            return false;
        }
        let file = self.offset();
        let (lo, len) = now.unwrap_or((0.0, self.duration()));
        let pos = (file - lo).clamp(0.0, len);
        let seek = (lo + pos - file).abs() > 1e-9 || self.head.lap != 0;
        self.span = now;
        self.head.pos = pos;
        self.head.lap = 0;
        // The overlap's decoder waits at the old start.
        self.overlap.ready_for = None;
        self.overlap.back_frame = None;
        self.overlap.shown = false;
        self.overlap.fresh = false;
        seek
    }

    /// Make this a folder clip's playback: scans `dir` and plays its files.
    pub fn start_folder(&mut self, dir: PathBuf) {
        self.start_list(FolderSrc::Dir(dir), lavmfx_core::folder::Order::Name);
    }

    /// Make this a stack clip's playback: plays `files` in turn.
    pub fn start_stack(&mut self, files: Vec<PathBuf>) {
        self.start_list(FolderSrc::Files(files), lavmfx_core::folder::Order::List);
    }

    /// A stack clip's list changed (added, removed, moved files): look again.
    pub fn set_stack_files(&mut self, files: &[String]) {
        if let Some(f) = &mut self.folder
            && let FolderSrc::Files(cur) = &mut f.src
            && (cur.len() != files.len() || cur.iter().zip(files).any(|(a, b)| a.as_os_str() != b.as_str()))
        {
            *cur = files.iter().map(PathBuf::from).collect();
            f.last_scan = None;
        }
    }

    fn start_list(&mut self, src: FolderSrc, order: lavmfx_core::folder::Order) {
        self.folder = Some(FolderPlay {
            src,
            playlist: Default::default(),
            order,
            beats: lavmfx_core::folder::DEFAULT_IMAGE_BEATS,
            bpm: 120.0,
            sorted: order,
            scan: None,
            last_scan: None,
            scanned: false,
            next: None,
            ready: None,
            failures: 0,
            clip_secs: 0.0,
            comp_secs: 0.0,
            serial: 0,
            error: None,
            cut: false,
        });
    }

    /// Folder clip settings, from its params and the tempo.
    pub fn folder_settings(&mut self, order: lavmfx_core::folder::Order, beats: f64, bpm: f64) {
        if let Some(f) = &mut self.folder {
            (f.order, f.beats, f.bpm) = (order, beats, bpm);
        }
    }

    /// The file a folder clip is showing.
    pub fn folder_file(&self) -> Option<PathBuf> {
        self.folder.as_ref()?;
        self.info().map(|i| i.path.clone())
    }

    /// Folder / stack clip: the next (`+1`) or previous (`-1`) file, now.
    pub fn folder_skip(&mut self, step: i32) {
        let (slot, native_bc) = (self.slot, self.native_bc);
        let playing = self.player.as_ref().map(|p| p.info().path.clone());
        let Some(f) = &mut self.folder else { return };
        if f.playlist.items.is_empty() {
            return;
        }
        // Count from the file showing (the playlist may have stepped ahead to
        // pre-open the next one).
        if let Some(i) = playing.and_then(|p| f.playlist.items.iter().position(|i| i.path == p)) {
            f.playlist.index = i;
        }
        let order = f.order;
        if step < 0 {
            f.playlist.step_back();
        } else {
            f.playlist.advance(order);
        }
        f.open_now(slot, native_bc);
    }

    /// Folder / stack clip: (position from 1, count) of the file showing.
    pub fn folder_position(&self) -> Option<(usize, usize)> {
        let f = self.folder.as_ref()?;
        let path = &self.player.as_ref()?.info().path;
        let i = f.playlist.items.iter().position(|i| &i.path == path)?;
        Some((i + 1, f.playlist.items.len()))
    }

    /// Passes through the folder so far, with the current one's share
    /// (autopilot: Loops counts passes for a folder clip).
    pub fn folder_passes(&self) -> Option<f64> {
        let f = self.folder.as_ref()?;
        let n = f.playlist.items.len().max(1) as f64;
        Some(f.playlist.pass as f64 + f.playlist.index as f64 / n)
    }

    /// Folder clip: scan, open the next item in time, swap at the item's end.
    fn tick_folder(&mut self, dt: f64) {
        use lavmfx_core::folder::{Order, Playlist, item_secs, items_of, scan};
        let paused = self.scrubbing || self.settings.direction == Direction::Pause;
        let speed = self.settings.speed.max(0.0);
        let native_bc = self.native_bc;
        let slot = self.slot;
        let Some(f) = &mut self.folder else { return };
        // Scan in the background (a network folder can be slow).
        if let Some(rx) = &f.scan {
            match rx.try_recv() {
                Ok(Ok(items)) => {
                    f.scan = None;
                    f.error = items
                        .is_empty()
                        .then(|| format!("No videos or images in {}", f.src.describe()));
                    // A stack in list order also follows a reordered list.
                    let reordered = f.order == Order::List
                        && !f
                            .playlist
                            .items
                            .iter()
                            .map(|i| &i.path)
                            .eq(items.iter().map(|i| &i.path));
                    if !f.scanned {
                        f.scanned = true;
                        f.playlist = Playlist::new(items, f.order);
                        f.sorted = f.order;
                    } else if !f.playlist.same_files(&items) || reordered {
                        let playing = self.player.as_ref().map(|p| p.info().path.clone());
                        f.take_list(items, playing.as_deref(), slot, native_bc);
                        if f.playlist.items.is_empty() {
                            // Nothing left to play.
                            self.player = None;
                        }
                    }
                }
                Ok(Err(e)) => {
                    f.scan = None;
                    f.error = Some(format!("{}: {e}", f.src.describe()));
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => f.scan = None,
            }
        } else if f.last_scan.is_none_or(|t| t.elapsed() >= RESCAN) {
            f.last_scan = Some(Instant::now());
            let (tx, rx) = mpsc::channel();
            let src = f.src.clone();
            std::thread::spawn(move || {
                let _ = tx.send(match &src {
                    FolderSrc::Dir(dir) => scan(dir, folder_media),
                    FolderSrc::Files(files) => Ok(items_of(files, folder_media)),
                });
            });
            f.scan = Some(rx);
        }
        if f.order != f.sorted && f.scanned {
            let items = f.playlist.items.clone();
            let playing = self.player.as_ref().map(|p| p.info().path.clone());
            f.take_list(items, playing.as_deref(), slot, native_bc);
            // Back to List: the next look restores the listed order.
            f.last_scan = None;
        }
        // The first item, once the scan is in.
        let first = self.player.is_none() && f.next.is_none() && f.ready.is_none();
        if first && let Some(item) = f.playlist.current() {
            f.next = Some(Opening::spawn(item.path.clone(), slot, 0.0, native_bc));
        }
        // An item opened: keep it until the current one ends (or show it now).
        if let Some(r) = f.next.as_ref().and_then(Opening::poll) {
            f.next = None;
            match r {
                Ok(p) => {
                    f.failures = 0;
                    f.ready = Some(p);
                }
                Err(e) => {
                    log::warn!("folder clip: {e}");
                    f.failures += 1;
                    if f.failures < f.playlist.items.len() {
                        let order = f.order;
                        if let Some(item) = f.playlist.advance(order) {
                            f.next = Some(Opening::spawn(item.path.clone(), slot, 0.0, native_bc));
                        }
                    }
                }
            }
        }
        if !paused {
            f.clip_secs += dt * speed;
            f.comp_secs += dt;
        }
        let (still, file_secs) = self
            .player
            .as_ref()
            .map_or((false, 0.0), |p| (p.info().is_still, p.duration()));
        let len = item_secs(still, file_secs, f.beats, f.bpm);
        let played = if still { f.comp_secs } else { f.clip_secs };
        let several = f.playlist.items.len() > 1;
        // Near the end: open the next item.
        if self.player.is_some() && several && f.next.is_none() && f.ready.is_none() && len - played <= PREOPEN {
            let order = f.order;
            if let Some(item) = f.playlist.advance(order) {
                f.next = Some(Opening::spawn(item.path.clone(), slot, 0.0, native_bc));
            }
        }
        // At the end (or nothing showing yet, or a cut): the next item takes over.
        if (self.player.is_none() || played >= len || f.cut)
            && let Some(p) = f.ready.take()
        {
            f.cut = false;
            f.clip_secs = 0.0;
            f.comp_secs = 0.0;
            f.serial += 1;
            self.player = Some(p);
            self.head = Playhead::at(0.0);
            self.overlap = Overlap::default();
        }
    }

    /// Advance by `dt` seconds of composition time.
    pub fn tick(&mut self, dt: f64) -> Tick {
        self.tick_folder(dt);
        if !self.scrubbing
            && let Some(p) = &mut self.player
        {
            p.scrub_end();
        }
        if self.follow_region() && !self.scrubbing {
            let at = self.file_at();
            if let Some(p) = &mut self.player {
                p.seek(at);
            }
        }
        let len = self.pass_secs();
        let settings = self.settings;
        // Random: wait for the last jump's frame before the next jump, or a
        // slow (long-GOP) decoder never finishes one.
        let waiting = self.settings.mode == PlayMode::Random && self.player.as_ref().is_some_and(Player::seek_pending);
        // Loop Crossfade: on the wrap tick, the overlap's last frame (if the
        // swapped-in decoder has nothing newer yet).
        let mut carry = None;
        if waiting && !self.scrubbing {
            self.head.wait_for_jump(dt, &settings);
        }
        if !self.scrubbing && !waiting {
            self.count_played(dt);
            let frame = self.frame_secs();
            let lap_before = self.head.lap;
            let motion = match (self.settings.smpte, self.smpte_time) {
                (None, _) => self.head.advance(dt, len, &settings, frame),
                (Some(_), Some(t)) => self.head.follow(t, len, &settings, frame),
                (Some(_), None) => Motion::Hold,
            };
            let swapped = self.swap_at_wrap(lap_before);
            if swapped {
                carry = self.overlap.frame.take();
            }
            let at = self.file_at();
            let wrapped = self.span.is_some() && self.head.lap != lap_before;
            match (motion, &mut self.player) {
                (Motion::Ended, _) => return Tick::Ended,
                // Past the out point: back to the in point (the decoder
                // would read on to the file's end).
                (Motion::Forward, Some(p)) if wrapped => p.seek(at),
                (Motion::Seek, _) if swapped => {}
                // Random jumps: drop frames of earlier jumps. Backward/bounce
                // steps: an older nearby frame beats showing nothing.
                (Motion::Seek, Some(p)) if self.settings.mode == PlayMode::Random => p.seek(at),
                (Motion::Seek, Some(p)) => p.seek_soft(at),
                _ => {}
            }
        }
        if self.live_src.is_some() {
            // Live: the newest frame, whatever the playhead does.
            let Some(r) = &self.live else { return Tick::Nothing };
            return match r.latest(&mut self.live_seen) {
                Some(f) => {
                    self.shown.tick();
                    Tick::Frame(f)
                }
                None => Tick::Nothing,
            };
        }
        self.tick_overlap();
        let at = self.file_at();
        let Some(player) = &mut self.player else {
            self.shown.tick();
            return Tick::Nothing;
        };
        match player.update(at) {
            Some(f) => {
                self.shown.tick();
                Tick::Frame(Arc::new(f))
            }
            None => carry.map_or(Tick::Nothing, Tick::Frame),
        }
    }

    /// The frame on screen is the one due at the playhead (see
    /// [`Player::caught_up`]); always true without a file or for live input.
    /// Offline rendering waits for this. The Loop Crossfade overlap's second
    /// decoder isn't waited for.
    pub fn caught_up(&mut self) -> bool {
        if self.live_src.is_some() || self.scrubbing {
            return true;
        }
        let at = self.file_at();
        self.player.as_mut().is_none_or(|p| p.caught_up(at))
    }

    /// Overlap length in use (0 unless Loop Crossfade with an overlap of at
    /// least a frame).
    pub fn overlap_secs(&self) -> f64 {
        let xf = crossfade_len(self.settings.crossfade, self.pass_secs());
        if self.settings.mode == PlayMode::LoopCrossfade && xf >= self.frame_secs() {
            xf
        } else {
            0.0
        }
    }

    /// Going forward through the file (SMPTE always counts as forward).
    fn forward(&self) -> bool {
        self.settings.smpte.is_some() || self.settings.direction == Direction::Forward
    }

    /// Loop Crossfade, while in the overlap: (file position of the clip's
    /// other end, its share 0..1). Audio mixes by this.
    pub fn overlap_head(&self) -> Option<(f64, f64)> {
        let (lo, len) = self.head_range();
        self.head
            .crossfade_head(len, &self.settings, self.frame_secs())
            .map(|(pos, m)| (lo + pos, m))
    }

    /// Video mix of the overlap: its share 0..1 once its decoder has a
    /// frame to show (None: show the clip alone).
    pub fn overlap_mix(&self) -> Option<f64> {
        if !self.crossfade_on || !self.overlap.shown || self.live_src.is_some() {
            return None;
        }
        self.overlap_head().map(|(_, m)| m)
    }

    /// A new frame of the overlap's decoder for the compositor.
    pub fn take_overlap_frame(&mut self) -> Option<Arc<VideoFrame>> {
        if !std::mem::take(&mut self.overlap.fresh) || self.overlap_mix().is_none() {
            return None;
        }
        self.overlap.frame.clone()
    }

    /// Forward wrap by one lap onto a decoder that was waiting there: swap.
    fn swap_at_wrap(&mut self, lap_before: i64) -> bool {
        let o = &mut self.overlap;
        let ready = self.head.lap == lap_before + 1 && o.ready_for == Some(self.head.lap) && o.shown;
        if !(ready && o.player.is_some() && self.crossfade_on && self.forward() && self.overlap_secs() > 0.0) {
            return false;
        }
        let o = &mut self.overlap;
        std::mem::swap(&mut self.player, &mut o.player);
        o.ready_for = None;
        o.shown = false;
        o.fresh = false;
        o.swaps += 1;
        true
    }

    /// Keep the overlap's decoder open, positioned and reading.
    fn tick_overlap(&mut self) {
        let still = self.info().is_some_and(|i| i.is_still);
        if !self.crossfade_on || self.overlap_secs() <= 0.0 || still || self.live_src.is_some() {
            if self.overlap.player.is_some() || self.overlap.opening.is_some() {
                self.overlap = Overlap::default(); // closes its decoder
            }
            return;
        }
        let Some(path) = self.info().map(|i| i.path.clone()) else {
            return;
        };
        let o = &mut self.overlap;
        if o.player.is_none() {
            if o.failed {
                return;
            }
            match o.opening.as_ref().map(Opening::poll) {
                None => o.opening = Some(Opening::spawn(path, self.slot, 0.0, self.native_bc)),
                Some(None) => {}
                Some(Some(Ok(p))) => {
                    o.opening = None;
                    o.player = Some(p);
                }
                Some(Some(Err(e))) => {
                    log::warn!("Loop Crossfade: second decoder: {e}");
                    o.opening = None;
                    o.failed = true;
                }
            }
            if o.player.is_none() {
                return;
            }
        }
        let frame = self.frame_secs();
        let forward = self.forward();
        let next_lap = self.head.lap + 1;
        let (lo, len) = self.head_range();
        let next_start = self.lap_start(next_lap);
        let head = self.head.crossfade_head(len, &self.settings, frame);
        let o = &mut self.overlap;
        let Some(p) = o.player.as_mut() else { return };
        if forward && o.ready_for != Some(next_lap) {
            p.seek(next_start);
            o.ready_for = Some(next_lap);
            o.shown = false;
        }
        let Some((pos, _)) = head else {
            // Left the overlap without a wrap (scrub, relocate): its decoder
            // has read ahead, so seek it again.
            if o.shown {
                o.shown = false;
                o.ready_for = None;
                o.back_frame = None;
            }
            return;
        };
        let at = if forward {
            o.back_frame = None;
            next_start + pos
        } else {
            // Backward through the start, the end plays backward too: one
            // seek per frame, as the main decoder does.
            o.ready_for = None;
            let f = (pos / frame).floor() as i64;
            if o.back_frame != Some(f) {
                p.seek_soft(lo + pos);
                o.back_frame = Some(f);
            }
            lo + pos
        };
        if let Some(f) = p.update(at) {
            o.frame = Some(Arc::new(f));
            o.fresh = true;
            o.shown = true;
        }
    }

    /// Advance [`Self::played`]: by composition time × speed, or under SMPTE
    /// by how far the timecode moved since the last tick (either way). A
    /// move over [`SMPTE_JUMP`] is a relocate, not play, and doesn't count.
    fn count_played(&mut self, dt: f64) {
        match (self.settings.smpte, self.smpte_time) {
            (None, _) => {
                self.smpte_seen = None;
                if self.settings.direction != lavmfx_core::transport::Direction::Pause {
                    self.played += dt * self.settings.speed.max(0.0);
                }
            }
            (Some(_), Some(t)) => {
                if let Some(d) = self
                    .smpte_seen
                    .map(|prev| (t - prev).abs())
                    .filter(|d| *d <= SMPTE_JUMP)
                {
                    self.played += d;
                }
                self.smpte_seen = Some(t);
            }
            (Some(_), None) => self.smpte_seen = None,
        }
    }

    /// Jump to `offset` seconds within the file.
    pub fn scrub_to(&mut self, offset: f64) {
        self.follow_region();
        let (lo, len) = self.head_range();
        self.head.jump(offset - lo, len);
        let at = self.file_at();
        if let Some(p) = &mut self.player {
            if self.scrubbing { p.scrub(at) } else { p.seek(at) }
        }
    }

    /// Step `n` frames (negative = back). The caller pauses the clip.
    pub fn step(&mut self, n: i32) {
        let fd = self.frame_secs();
        // Snap to the frame grid so repeated steps don't drift.
        let f = ((self.offset() / fd).round() + n as f64).max(0.0);
        let last = ((self.duration() / fd).ceil() - 1.0).max(0.0);
        self.scrub_to(f.min(last) * fd);
    }

    /// Connect a live clip's receiver (now, then every 2 s until it works).
    /// Some(error) the first time a try fails.
    pub fn connect_live(&mut self) -> Option<String> {
        let src = self.live_src.as_ref()?;
        if self.live.is_some() || self.live_tried.is_some_and(|t| t.elapsed().as_secs_f32() < 2.0) {
            return None;
        }
        let first = self.live_tried.is_none();
        self.live_tried = Some(Instant::now());
        let r = match src {
            lavmfx_core::sources::ClipSource::Ndi(n) => lavmfx_media::ndi::receiver(n),
            lavmfx_core::sources::ClipSource::Share(n) => lavmfx_media::share::receiver(n),
            lavmfx_core::sources::ClipSource::Capture(d) => lavmfx_media::capture::receiver(d),
            _ => return None,
        };
        match r {
            Ok(r) => {
                self.live = Some(r);
                None
            }
            Err(e) => first.then_some(e),
        }
    }

    /// Frames per second actually presented.
    pub fn shown_fps(&self) -> f32 {
        self.shown.rate
    }
}

/// A clip being opened on a worker thread (decoder + hw device setup can
/// take a while; the layer keeps playing its old clip meanwhile).
pub struct Opening {
    pub slot: Slot,
    pub start: f64,
    pub path: PathBuf,
    rx: mpsc::Receiver<lavmfx_media::Result<Player>>,
}

impl Opening {
    pub fn spawn(path: PathBuf, slot: Slot, start: f64, native_bc: bool) -> Self {
        let (tx, rx) = mpsc::channel();
        let p = path.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Player::open(
                &p,
                OpenOptions {
                    native_bc,
                    ..Default::default()
                },
            ));
        });
        Self { slot, start, path, rx }
    }

    /// `Some` once the open finished (or the worker died).
    pub fn poll(&self) -> Option<lavmfx_media::Result<Player>> {
        match self.rx.try_recv() {
            Ok(r) => Some(r),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Some(Err(lavmfx_media::MediaError::Decode("open worker exited".into())))
            }
        }
    }
}

#[derive(Default)]
struct RateCounter {
    since: Option<Instant>,
    n: u32,
    rate: f32,
}

impl RateCounter {
    fn tick(&mut self) {
        let now = Instant::now();
        let since = *self.since.get_or_insert(now);
        self.n += 1;
        let dt = now.duration_since(since).as_secs_f32();
        if dt >= 1.0 {
            self.rate = self.n as f32 / dt;
            self.n = 0;
            self.since = Some(now);
        }
    }
}

pub fn fmt_time(s: f64) -> String {
    let s = s.max(0.0);
    format!("{:02}:{:05.2}", (s / 60.0).floor() as u64, s % 60.0)
}

pub fn file_info(info: &MediaInfo) -> lavmfx_core::VideoFileInfo {
    lavmfx_core::VideoFileInfo {
        path: info.path.to_string_lossy().into_owned(),
        exists: true,
        duration: fmt_time(info.duration.as_secs_f64()),
        duration_ms: info.duration.as_secs_f64() * 1000.0,
        framerate: lavmfx_core::FrameRate {
            num: info.frame_rate.0,
            denom: info.frame_rate.1,
        },
        width: info.width as i32,
        height: info.height as i32,
    }
}

/// A clip leaving its layer during a transition (`None` = fading in from
/// nothing). It keeps playing until the transition ends.
pub struct Outgoing {
    pub pb: Option<Playback>,
    /// Composition seconds since the transition started.
    pub elapsed: f64,
    pub duration: f64,
}

impl Outgoing {
    pub fn progress(&self) -> f32 {
        (self.elapsed / self.duration.max(1e-6)).clamp(0.0, 1.0) as f32
    }
}

#[cfg(test)]
mod sim {
    //! Diagnostic: `LAVMFX_SIM_FILE=clip.mov cargo test -p lavmfx --release sim -- --ignored --nocapture`
    #[allow(unused_imports)]
    use super::Motion as _;
    use super::*;
    use lavmfx_core::transport::{Direction, PlayMode};

    /// First thing in a test that opens files, so it goes last: waits until
    /// its decoders are closed. The test program would hang now and then if
    /// it ended while one was still inside the GPU driver.
    struct Closed;

    impl Drop for Closed {
        fn drop(&mut self) {
            lavmfx_media::wait_closed(std::time::Duration::from_secs(10));
        }
    }

    #[test]
    #[ignore]
    fn transport_modes_on_real_file() {
        let Ok(path) = std::env::var("LAVMFX_SIM_FILE") else {
            return;
        };
        let opts = lavmfx_media::OpenOptions {
            hwaccel: lavmfx_media::HwAccel::None,
            native_bc: false,
        };
        let slot = Slot {
            deck: 0,
            layer: 0,
            col: 0,
            clip: 1,
        };
        for (mode, dir) in [
            (PlayMode::Loop, Direction::Forward),
            (PlayMode::Loop, Direction::Backward),
            (PlayMode::Bounce, Direction::Forward),
            (PlayMode::Random, Direction::Forward),
            (PlayMode::OnceHold, Direction::Forward),
            (PlayMode::OnceHold, Direction::Backward),
        ] {
            let player = Player::open(std::path::Path::new(&path), opts).unwrap();
            let mut pb = Playback::new(player, slot, 0.0);
            let dur = pb.duration();
            if dir == Direction::Backward {
                pb.scrub_to(dur * 0.5);
            }
            pb.settings = TransportSettings {
                mode,
                direction: dir,
                speed: 3.0,
                continue_away: false,
                smpte: None,
                ..Default::default()
            };
            let fd = 1.0 / pb.info().unwrap().fps();
            let t0 = std::time::Instant::now();
            let mut last = t0;
            let (mut frames, mut worst, mut far) = (0, 0.0f64, 0);
            let mut trace = Vec::new();
            while t0.elapsed().as_secs_f64() < 4.0 {
                let now = std::time::Instant::now();
                let dt = (now - last).as_secs_f64();
                last = now;
                if let Tick::Frame(f) = pb.tick(dt) {
                    frames += 1;
                    let err = (f.pts.as_secs_f64() - pb.offset()).abs();
                    let err = err.min(dur - err); // wrap
                    worst = worst.max(err);
                    if err > 3.0 * fd {
                        far += 1;
                    }
                    if trace.len() < 400 {
                        trace.push(format!("{:.2}/{:.2}", pb.offset(), f.pts.as_secs_f64()));
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(8));
            }
            eprintln!(
                "{mode:?} {dir:?}: {frames} frames, {far} more than 3 frames off, worst {:.2}s, end pos {:.2}/{dur:.2}",
                worst,
                pb.offset()
            );
            if far > 0 {
                eprintln!("  pos/pts: {}", trace.join(" "));
            }
        }
    }

    #[test]
    #[ignore]
    fn transport_switches_on_real_file() {
        let Ok(path) = std::env::var("LAVMFX_SIM_FILE") else {
            return;
        };
        let opts = lavmfx_media::OpenOptions {
            hwaccel: lavmfx_media::HwAccel::None,
            native_bc: false,
        };
        let slot = Slot {
            deck: 0,
            layer: 0,
            col: 0,
            clip: 1,
        };
        let player = Player::open(std::path::Path::new(&path), opts).unwrap();
        let mut pb = Playback::new(player, slot, 0.0);
        let dur = pb.duration();
        let fd = 1.0 / pb.info().unwrap().fps();
        let steps = [
            (PlayMode::Loop, Direction::Forward),
            (PlayMode::Loop, Direction::Backward),
            (PlayMode::Loop, Direction::Forward),
            (PlayMode::Bounce, Direction::Forward),
            (PlayMode::Bounce, Direction::Backward),
            (PlayMode::Loop, Direction::Pause),
            (PlayMode::Loop, Direction::Forward),
            (PlayMode::OnceHold, Direction::Forward),
            (PlayMode::OnceHold, Direction::Backward),
            (PlayMode::Loop, Direction::Forward),
        ];
        for (mode, dir) in steps {
            pb.settings = TransportSettings {
                mode,
                direction: dir,
                speed: 4.0,
                continue_away: false,
                smpte: None,
                ..Default::default()
            };
            let t0 = std::time::Instant::now();
            let mut last = t0;
            let (mut frames, mut far, mut worst) = (0, 0, 0.0f64);
            let start = pb.offset();
            while t0.elapsed().as_secs_f64() < 1.5 {
                let now = std::time::Instant::now();
                let dt = (now - last).as_secs_f64();
                last = now;
                if let Tick::Frame(f) = pb.tick(dt) {
                    frames += 1;
                    let e = (f.pts.as_secs_f64() - pb.offset()).abs();
                    let e = e.min(dur - e);
                    worst = worst.max(e);
                    if e > 3.0 * fd {
                        far += 1;
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(8));
            }
            eprintln!(
                "{mode:?} {dir:?}: pos {start:.2}->{:.2} lap {} rev {}: {frames} frames, {far} off, worst {worst:.2}s",
                pb.offset(),
                pb.head.lap,
                pb.head.reversed
            );
        }
    }

    /// A still image on its 4-beat BPM Sync transport (120 BPM: the 0.04 s
    /// file at speed 0.02) shows its frame once and counts one pass in 2 s.
    /// Skips when the ffmpeg CLI is missing.
    #[test]
    fn still_image_shows_once_and_lasts_a_bar() {
        let _closed = Closed;
        let path = std::env::temp_dir().join(format!("lavmfx-still-{}.jpg", std::process::id()));
        let made = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=64x48:duration=1",
            ])
            .args(["-frames:v", "1", "-update", "1"])
            .arg(&path)
            .status()
            .is_ok_and(|s| s.success());
        if !made {
            eprintln!("ffmpeg CLI missing; skipping");
            return;
        }
        let opts = lavmfx_media::OpenOptions {
            hwaccel: lavmfx_media::HwAccel::None,
            native_bc: false,
        };
        let player = Player::open(&path, opts).unwrap();
        let _ = std::fs::remove_file(&path);
        assert!(player.info().is_still);
        let slot = Slot {
            deck: 0,
            layer: 0,
            col: 0,
            clip: 1,
        };
        let mut pb = Playback::new(player, slot, 0.0);
        pb.settings.mode = PlayMode::Loop;
        pb.settings.speed = 0.04 / 2.0;
        let mut frames = 0;
        for _ in 0..150 {
            frames += usize::from(matches!(pb.tick(1.0 / 60.0), Tick::Frame(_)));
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(frames, 1);
        // 2.5 s in: one pass (4 beats) is done.
        let pass = lavmfx_core::autopilot::due_secs(1.0, pb.duration(), false, 120.0).unwrap();
        assert!(pb.played >= pass && pb.played < 2.0 * pass, "{} / {pass}", pb.played);
    }

    #[test]
    fn clip_without_file_runs_its_playhead() {
        let slot = Slot {
            deck: 0,
            layer: 0,
            col: 0,
            clip: 1,
        };
        let mut pb = Playback::without_file(slot, 5.0, 0.0);
        pb.settings.mode = PlayMode::Loop;
        assert!(pb.info().is_none());
        assert_eq!(pb.duration(), 5.0);
        assert!(matches!(pb.tick(1.5), Tick::Nothing));
        assert!((pb.offset() - 1.5).abs() < 1e-6);
        pb.tick(4.0); // loops
        assert!((pb.offset() - 0.5).abs() < 1e-6, "{}", pb.offset());
        pb.step(3);
        assert!((pb.offset() - (0.5 + 3.0 / 60.0)).abs() < 1e-3);
    }

    #[test]
    fn trimmed_clip_plays_between_in_and_out() {
        let _closed = Closed;
        use lavmfx_core::transport::Trim;
        let slot = Slot {
            deck: 0,
            layer: 0,
            col: 0,
            clip: 1,
        };
        let mut pb = Playback::without_file(slot, 10.0, 0.0);
        pb.settings.mode = PlayMode::Loop;
        pb.settings.trim = Some(Trim { start: 2.0, end: 4.0 });
        pb.tick(0.5); // starts at the in point
        assert!((pb.offset() - 2.5).abs() < 1e-6, "{}", pb.offset());
        pb.tick(2.0); // past the out point: back from the in point
        assert!((pb.offset() - 2.5).abs() < 1e-6, "{}", pb.offset());
        pb.scrub_to(9.0); // a jump outside stays inside
        assert!((pb.offset() - 4.0).abs() < 1e-6, "{}", pb.offset());
        // Moving the out point keeps the file position where it still plays.
        pb.scrub_to(3.0);
        pb.settings.trim = Some(Trim { start: 2.0, end: 8.0 });
        pb.tick(1.0);
        assert!((pb.offset() - 4.0).abs() < 1e-6, "{}", pb.offset());
        // Untrimmed again: the whole file.
        pb.settings.trim = None;
        pb.tick(5.0);
        assert!((pb.offset() - 9.0).abs() < 1e-6, "{}", pb.offset());
        pb.settings.mode = PlayMode::OnceClear;
        pb.settings.trim = Some(Trim { start: 1.0, end: 3.0 });
        pb.scrub_to(2.0);
        assert!(matches!(pb.tick(1.5), Tick::Ended));
    }

    #[test]
    fn smpte_clip_follows_timecode_not_wall_time() {
        let _closed = Closed;
        use lavmfx_core::transport::SmpteFollow;
        let slot = Slot {
            deck: 0,
            layer: 0,
            col: 0,
            clip: 1,
        };
        let mut pb = Playback::without_file(slot, 5.0, 0.0);
        pb.settings.smpte = Some(SmpteFollow {
            input: 0,
            offset: 100.0,
        });
        // No timecode: holds however much time passes.
        pb.tick(1.0);
        assert_eq!(pb.offset(), 0.0);
        pb.smpte_time = Some(2.25);
        pb.tick(10.0);
        assert!((pb.offset() - 2.25).abs() < 1e-9);
        pb.smpte_time = Some(7.5); // loops at 5 s
        pb.tick(0.0);
        assert!((pb.offset() - 2.5).abs() < 1e-9, "{}", pb.offset());
    }

    /// The autopilot's play counter follows the timecode under SMPTE: steps
    /// count (also backwards), wall time without timecode and jumps don't.
    #[test]
    fn smpte_clip_counts_played_from_timecode() {
        let _closed = Closed;
        use lavmfx_core::transport::SmpteFollow;
        let slot = Slot {
            deck: 0,
            layer: 0,
            col: 0,
            clip: 1,
        };
        // A real 5 s, 25 fps sample video, so the decoder runs as in the app.
        let path = std::env::temp_dir().join(format!("lavmfx-smpte-{}.mp4", std::process::id()));
        let made = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=64x48:rate=25:duration=5",
            ])
            .args(["-c:v", "mpeg4", "-g", "25"])
            .arg(&path)
            .status()
            .is_ok_and(|s| s.success());
        if !made {
            eprintln!("ffmpeg CLI missing; skipping");
            return;
        }
        let opts = lavmfx_media::OpenOptions {
            hwaccel: lavmfx_media::HwAccel::None,
            native_bc: false,
        };
        let player = Player::open(&path, opts).unwrap();
        let mut pb = Playback::new(player, slot, 0.0);
        assert!((pb.duration() - 5.0).abs() < 0.05, "{}", pb.duration());
        pb.settings.mode = PlayMode::Loop;
        pb.settings.smpte = Some(SmpteFollow { input: 0, offset: 0.0 });
        let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
        pb.tick(1.0); // no timecode yet
        assert_eq!(pb.played, 0.0);
        // 25 fps timecode for 2 s: 2 s played, whatever dt says; the picture follows.
        let mut frames = 0;
        for f in 0..=50 {
            pb.smpte_time = Some(10.0 + f as f64 * 0.04);
            frames += usize::from(matches!(pb.tick(0.5), Tick::Frame(_)));
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(close(pb.played, 2.0), "{}", pb.played);
        assert!(frames > 10, "{frames} frames shown while the timecode ran");
        // Timecode stops (dropout), resumes where it was: nothing counted meanwhile.
        pb.smpte_time = None;
        pb.tick(3.0);
        pb.smpte_time = Some(12.0);
        pb.tick(0.0);
        assert!(close(pb.played, 2.0), "{}", pb.played);
        // A relocate (jump of a minute) isn't play; stepping on from there is.
        pb.smpte_time = Some(72.0);
        pb.tick(0.04);
        assert!(close(pb.played, 2.0), "{}", pb.played);
        pb.smpte_time = Some(72.5);
        pb.tick(0.04);
        assert!(close(pb.played, 2.5), "{}", pb.played);
        // Rewinding slowly counts too ("in any direction").
        pb.smpte_time = Some(72.0);
        pb.tick(0.04);
        assert!(close(pb.played, 3.0), "{}", pb.played);
        // Enough for an autopilot pass of a 5 s clip, 1 loop, after 2 s more.
        let due = lavmfx_core::autopilot::due_secs(1.0, pb.duration(), false, 120.0).unwrap();
        for f in 1..=50 {
            pb.smpte_time = Some(72.0 + f as f64 * 0.04);
            pb.tick(0.0);
        }
        assert!(pb.played >= due, "{} / {due}", pb.played);
        let _ = std::fs::remove_file(&path);
    }

    /// Loop Crossfade on a real file: a second decoder plays the start over
    /// the last second, fading in, and takes over at the wrap without a seek.
    #[test]
    fn loop_crossfade_mixes_and_swaps_decoders() {
        let _closed = Closed;
        crossfade_plays("whole", None);
    }

    /// The same between in / out points: the start is the in point's.
    #[test]
    fn loop_crossfade_works_between_in_and_out_points() {
        let _closed = Closed;
        let trim = lavmfx_core::transport::Trim { start: 1.0, end: 5.0 };
        crossfade_plays("trimmed", Some(trim));
    }

    /// Plays 4 s with a 1 s overlap: a whole file, or 1 s – 5 s of a 6 s one.
    fn crossfade_plays(name: &str, trim: Option<lavmfx_core::transport::Trim>) {
        let lo = trim.map_or(0.0, |t| t.start);
        let source = if trim.is_some() {
            "testsrc2=size=64x48:rate=25:duration=6"
        } else {
            "testsrc2=size=64x48:rate=25:duration=4"
        };
        let slot = Slot {
            deck: 0,
            layer: 0,
            col: 0,
            clip: 1,
        };
        let path = std::env::temp_dir().join(format!("lavmfx-xfade-{name}-{}.mp4", std::process::id()));
        let made = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", source])
            .args(["-c:v", "mpeg4", "-g", "25"])
            .arg(&path)
            .status()
            .is_ok_and(|s| s.success());
        if !made {
            eprintln!("ffmpeg CLI missing; skipping");
            return;
        }
        let opts = lavmfx_media::OpenOptions {
            hwaccel: lavmfx_media::HwAccel::None,
            native_bc: false,
        };
        let player = Player::open(&path, opts).unwrap();
        let mut pb = Playback::new(player, slot, 0.0);
        pb.crossfade_on = true;
        pb.settings.mode = PlayMode::LoopCrossfade;
        pb.settings.crossfade = 1.0;
        pb.settings.trim = trim;
        pb.tick(0.0);
        assert!((pb.overlap_secs() - 1.0).abs() < 1e-9);
        // The second decoder opens in the background.
        let t0 = Instant::now();
        while pb.overlap.player.is_none() && t0.elapsed().as_secs() < 10 {
            pb.tick(0.0);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(pb.overlap.player.is_some(), "second decoder didn't open");
        pb.scrub_to(lo + 2.5);
        let mut mixes = Vec::new();
        let mut overlap_frames = 0;
        let mut after_wrap = None;
        for _ in 0..50 {
            // On a busy machine (the whole test suite at once) the second
            // decoder can be late with its first frame; the wrap only swaps
            // onto one that has shown. Hold the clock until it has (in the
            // app the fade would just start later).
            let t0 = Instant::now();
            while pb.overlap_head().is_some() && !pb.overlap.shown && t0.elapsed().as_secs() < 10 {
                pb.tick(0.0);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let lap = pb.head.lap;
            let tick = pb.tick(0.04);
            if let Some(m) = pb.overlap_mix() {
                mixes.push(m);
            }
            if let Some(f) = pb.take_overlap_frame() {
                // It shows the clip's start: the playhead's place in the overlap.
                // A decoder on a busy machine can lag a little; 0.5 s still
                // tells the start from the clip's end (3 s away).
                let into = pb.offset() - 3.0;
                let (at, _) = pb.overlap_head().expect("in the overlap");
                assert!((at - into).abs() < 1e-6, "sound at {at}, picture at {into}");
                assert!((f.pts.as_secs_f64() - into).abs() < 0.5, "{:?} vs {into}", f.pts);
                overlap_frames += 1;
            }
            if pb.head.lap > lap {
                assert_eq!(pb.overlap.swaps, 1, "the wrap swaps decoders");
            }
            if pb.head.lap == 1
                && after_wrap.is_none()
                && let Tick::Frame(f) = tick
            {
                after_wrap = Some(f.pts.as_secs_f64());
            }
            // Real time: a tick is 40 ms of the clip.
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        let _ = std::fs::remove_file(&path);
        assert!(overlap_frames > 5, "{overlap_frames} overlap frames");
        assert!(mixes.len() > 5 && mixes.windows(2).all(|w| w[1] >= w[0]), "{mixes:?}");
        assert!(*mixes.last().unwrap() > 0.7, "{mixes:?}");
        assert_eq!(pb.head.lap, 1);
        let into = pb.offset() - lo;
        assert!(into > 1.0 && into < 2.0, "{into}");
        // The picture goes on from 1 s in, not from the file's start.
        let pts = after_wrap.expect("frames after the wrap") - lo;
        assert!((0.9..1.5).contains(&pts), "first frame after the wrap at {pts}");
        // Leaving the mode closes the second decoder.
        pb.settings.mode = PlayMode::Loop;
        pb.tick(0.04);
        assert!(pb.overlap.player.is_none());
    }

    /// A folder clip plays its files in name order (videos to their end,
    /// images for their beats), wraps, and picks up a file added later.
    #[test]
    fn folder_clip_plays_files_in_turn() {
        let _closed = Closed;
        let dir = std::env::temp_dir().join(format!("lavmfx-folder-play-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let make = |name: &str, args: &[&str]| {
            std::process::Command::new("ffmpeg")
                .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
                .args(args)
                .arg(dir.join(name))
                .status()
                .is_ok_and(|s| s.success())
        };
        let ok = make("a1.mp4", &["testsrc2=size=64x48:rate=25:duration=1", "-c:v", "mpeg4"])
            && make("a2.mp4", &["smptebars=size=64x48:rate=25:duration=1", "-c:v", "mpeg4"])
            && make(
                "a10.png",
                &["testsrc2=size=64x48:duration=1", "-frames:v", "1", "-update", "1"],
            );
        if !ok {
            eprintln!("ffmpeg CLI missing; skipping");
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        std::fs::write(dir.join("notes.txt"), b"not media").unwrap();
        let slot = Slot {
            deck: 0,
            layer: 0,
            col: 0,
            clip: 1,
        };
        let mut pb = Playback::without_file(slot, 5.0, 0.0);
        pb.native_bc = false;
        pb.settings.mode = PlayMode::Loop;
        pb.start_folder(dir.clone());
        // An image stays 1 beat at 120 BPM: 0.5 s.
        pb.folder_settings(lavmfx_core::folder::Order::Name, 1.0, 120.0);
        let name = |pb: &Playback| {
            pb.folder_file()
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        };
        let mut seen: Vec<String> = Vec::new();
        let mut frames = 0;
        let t0 = Instant::now();
        while seen.len() < 4 && t0.elapsed().as_secs() < 20 {
            frames += usize::from(matches!(pb.tick(0.04), Tick::Frame(_)));
            if let Some(n) = name(&pb)
                && seen.last() != Some(&n)
            {
                seen.push(n);
            }
            // Real time: a file slow to open loses few of its 25 frames.
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        // Numbers in names by value: a1, a2, a10; then around again. No .txt.
        assert_eq!(seen, ["a1.mp4", "a2.mp4", "a10.png", "a1.mp4"]);
        assert!(frames > 20, "{frames} frames");
        assert!(pb.folder_passes().unwrap() >= 1.0);
        // Watch folder: a new file joins after the next scan.
        assert!(make(
            "a3.mp4",
            &["testsrc2=size=64x48:rate=25:duration=1", "-c:v", "mpeg4"]
        ));
        let t1 = Instant::now();
        while pb.folder.as_ref().unwrap().playlist.items.len() < 4 && t1.elapsed().as_secs() < 10 {
            pb.tick(0.04);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(pb.folder.as_ref().unwrap().playlist.items.len(), 4);
        assert!(pb.folder.as_ref().unwrap().error.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A stack clip plays its files as listed (not by name), skips what isn't
    /// media, and follows a reordered or shortened list.
    #[test]
    fn stack_clip_plays_its_list_in_order() {
        let _closed = Closed;
        let dir = std::env::temp_dir().join(format!("lavmfx-stack-play-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let make = |name: &str, src: &str| {
            std::process::Command::new("ffmpeg")
                .args(["-v", "error", "-y", "-f", "lavfi", "-i", src, "-c:v", "mpeg4"])
                .arg(dir.join(name))
                .status()
                .is_ok_and(|s| s.success())
        };
        if !(make("z.mp4", "testsrc2=size=64x48:rate=25:duration=0.6")
            && make("a.mp4", "smptebars=size=64x48:rate=25:duration=0.6"))
        {
            eprintln!("ffmpeg CLI missing; skipping");
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        std::fs::write(dir.join("notes.txt"), b"not media").unwrap();
        let s = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let slot = Slot {
            deck: 0,
            layer: 0,
            col: 0,
            clip: 1,
        };
        let mut pb = Playback::without_file(slot, 5.0, 0.0);
        pb.native_bc = false;
        pb.settings.mode = PlayMode::Loop;
        pb.start_stack(
            [s("z.mp4"), s("notes.txt"), s("a.mp4")]
                .iter()
                .map(PathBuf::from)
                .collect(),
        );
        pb.folder_settings(lavmfx_core::folder::Order::List, 1.0, 120.0);
        let order = |pb: &Playback| {
            pb.folder
                .as_ref()
                .unwrap()
                .playlist
                .items
                .iter()
                .map(|i| i.path.clone())
                .collect::<Vec<_>>()
        };
        let t0 = Instant::now();
        while order(&pb).len() < 2 && t0.elapsed().as_secs() < 10 {
            pb.tick(0.04);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(
            order(&pb),
            [dir.join("z.mp4"), dir.join("a.mp4")],
            "as listed, text left out"
        );
        assert!(pb.folder.as_ref().unwrap().error.is_none());
        // Reordered and shortened in the Clip panel: the playlist follows.
        pb.set_stack_files(&[s("a.mp4")]);
        let t1 = Instant::now();
        while order(&pb).len() != 1 && t1.elapsed().as_secs() < 10 {
            pb.tick(0.04);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(order(&pb), [dir.join("a.mp4")]);
        pb.set_stack_files(&[]);
        let t2 = Instant::now();
        while pb.folder.as_ref().unwrap().error.is_none() && t2.elapsed().as_secs() < 10 {
            pb.tick(0.04);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(
            pb.folder.as_ref().unwrap().error.as_deref(),
            Some("No videos or images in the stack")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Removing the playing file from a stack shows the file that followed
    /// it at once (not the removed one to its end, nor the one after);
    /// Next / Prev step through the list.
    #[test]
    fn stack_cuts_away_from_a_removed_file_and_skips() {
        let _closed = Closed;
        let dir = std::env::temp_dir().join(format!("lavmfx-stack-cut-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Long files: nothing moves on by itself during the test.
        let make = |name: &str| {
            std::process::Command::new("ffmpeg")
                .args([
                    "-v",
                    "error",
                    "-y",
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc2=size=64x48:rate=25:duration=20",
                ])
                .args(["-c:v", "mpeg4"])
                .arg(dir.join(name))
                .status()
                .is_ok_and(|s| s.success())
        };
        if !(make("a.mp4") && make("b.mp4") && make("c.mp4")) {
            eprintln!("ffmpeg CLI missing; skipping");
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        let s = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let slot = Slot {
            deck: 0,
            layer: 0,
            col: 0,
            clip: 1,
        };
        let mut pb = Playback::without_file(slot, 5.0, 0.0);
        pb.native_bc = false;
        pb.settings.mode = PlayMode::Loop;
        pb.start_stack(["a.mp4", "b.mp4", "c.mp4"].iter().map(|n| dir.join(n)).collect());
        pb.folder_settings(lavmfx_core::folder::Order::List, 1.0, 120.0);
        let wait_for = |pb: &mut Playback, name: &str| {
            let t0 = Instant::now();
            while pb.folder_file() != Some(dir.join(name)) && t0.elapsed().as_secs() < 10 {
                pb.tick(0.04);
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            pb.folder_file()
        };
        assert_eq!(wait_for(&mut pb, "a.mp4"), Some(dir.join("a.mp4")));
        assert_eq!(pb.folder_position(), Some((1, 3)));
        // "a" removed while it plays: "b" shows (soon), not "a" on, not "c".
        pb.set_stack_files(&[s("b.mp4"), s("c.mp4")]);
        assert_eq!(wait_for(&mut pb, "b.mp4"), Some(dir.join("b.mp4")));
        assert_eq!(pb.folder_position(), Some((1, 2)));
        pb.folder_skip(1);
        assert_eq!(wait_for(&mut pb, "c.mp4"), Some(dir.join("c.mp4")));
        pb.folder_skip(-1);
        assert_eq!(wait_for(&mut pb, "b.mp4"), Some(dir.join("b.mp4")));
        // Down to one file that isn't the playing one: it takes over (a lone
        // item never pre-opens, so this used to loop the removed file).
        pb.set_stack_files(&[s("c.mp4")]);
        assert_eq!(wait_for(&mut pb, "c.mp4"), Some(dir.join("c.mp4")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

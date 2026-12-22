//! Playing the show timeline ([`lavmfx_core::timeline`]): once a frame the
//! transport moves the playhead, each tracked layer gets the timeline clip
//! at the playhead (as a staged clip, played through the normal playback
//! path with its position driven like an SMPTE clip), fades scale the
//! layer's opacity and sound, and cue marks recall parameter cues.
//! Layers without a track are left alone: the grid keeps playing there.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

use lavmfx_core::Id;
use lavmfx_core::control::TimelineCmd;
use lavmfx_core::timeline::{self, STAGE_DECK, TimeSource, Transport};
use lavmfx_media::MediaInfo;

use super::LavmfxApp;
use crate::playback::{self, Opening, Outgoing, Playback, Slot};

#[derive(Default)]
pub struct TimelineRun {
    pub transport: Transport,
    last_tick: Option<Instant>,
    /// Per staged clip id: its file time and fade gain this frame.
    shown: HashMap<Id, (f64, f32)>,
    /// Per layer: the staged clip the timeline last started there. It isn't
    /// started again until the layer's timeline clip changes (or the
    /// playhead jumps), so a clip that ended, or a grid clip someone
    /// triggered on the layer, isn't fought over every frame.
    started: HashMap<usize, Id>,
    /// Per layer: the grid clip that played there before the timeline took
    /// the layer; it comes back when the timeline stops.
    displaced: HashMap<usize, Option<Slot>>,
    /// Per layer, while two clips overlap: the staged id of the earlier one
    /// (it plays on in the layer's outgoing slot, under the later one).
    under: HashMap<usize, Id>,
    /// Per layer: the next clip's file opening ahead of its start, and once
    /// open, its player waiting for the start.
    ahead: HashMap<usize, (Id, Opening)>,
    ready: HashMap<usize, (Id, lavmfx_media::Player)>,
    /// Animation lanes: the value last written per address (written again
    /// only when it changes, so a hand edit on a held value stays).
    written: HashMap<String, lavmfx_core::control::Value>,
}

impl TimelineRun {
    /// File time for a playing slot, when it's a timeline clip on screen.
    pub fn source_time(&self, s: Slot) -> Option<f64> {
        (s.deck == STAGE_DECK).then(|| self.shown.get(&s.clip).map(|v| v.0))?
    }

    /// Fade gain for a playing slot (1 for grid clips, and for a timeline
    /// clip leaving its layer in a transition).
    pub fn gain(&self, s: Slot) -> f32 {
        if s.deck != STAGE_DECK {
            return 1.0;
        }
        self.shown.get(&s.clip).map_or(1.0, |v| v.1)
    }

    pub fn playing(&self) -> bool {
        self.transport.playing
    }

    /// Whether `sid` is the clip under the top one on layer `li`.
    pub fn is_under(&self, li: usize, sid: Id) -> bool {
        self.under.get(&li) == Some(&sid)
    }

    /// Fade gain of a staged clip on screen.
    fn shown_gain(&self, s: Slot) -> Option<f32> {
        (s.deck == STAGE_DECK).then(|| self.shown.get(&s.clip).map(|v| v.1))?
    }
}

impl LavmfxApp {
    /// While two timeline clips overlap on layer `li` (the later one playing,
    /// the earlier one in the outgoing slot): (the later one's share of the
    /// mix, the mix's opacity); see [`timeline::overlap_mix`].
    pub(super) fn tl_overlap(&self, li: usize) -> Option<(f32, f32)> {
        let top = self.playing.get(li)?.as_ref()?.slot;
        let under = self.outgoing.get(li)?.as_ref()?.pb.as_ref()?.slot;
        if !self.tl_run.is_under(li, under.clip) {
            return None;
        }
        let (gt, gu) = (self.tl_run.shown_gain(top)?, self.tl_run.shown_gain(under)?);
        let (k, o) = timeline::overlap_mix(f64::from(gu), f64::from(gt));
        Some((k as f32, o as f32))
    }

    /// `old` leaving layer `li` when it's a timeline clip: kept under the
    /// new one while they overlap (`Some(true)`), else cut (`Some(false)`:
    /// the timeline's fades shape it, not the layer's transition). `None`
    /// for grid clips.
    pub(super) fn timeline_out(&mut self, li: usize, old: &mut Option<Playback>) -> Option<bool> {
        let o = old
            .as_ref()
            .filter(|o| o.slot.deck == STAGE_DECK && timeline::is_timeline_staged(o.slot.clip))?;
        log::debug!(
            "timeline: clip {} leaves layer {} ({})",
            o.slot.clip,
            li + 1,
            if self.tl_run.is_under(li, o.slot.clip) {
                "kept under"
            } else {
                "cut"
            }
        );
        if !self.tl_run.is_under(li, o.slot.clip) {
            if let Some(o) = old.take() {
                self.remember(&o);
            }
            return Some(false);
        }
        if let Some(pb) = self.outgoing[li].take().and_then(|o| o.pb) {
            self.remember(&pb);
        }
        self.compositor.begin_transition(&self.gpu.device, li);
        self.outgoing[li] = Some(Outgoing {
            pb: old.take(),
            elapsed: 0.0,
            duration: f64::INFINITY,
        });
        Some(true)
    }
}

impl LavmfxApp {
    pub(super) fn timeline_cmd(&mut self, c: TimelineCmd) {
        match c {
            TimelineCmd::Play => self.timeline_play(),
            TimelineCmd::Stop => self.timeline_stop(),
            TimelineCmd::Toggle if self.tl_run.playing() => self.timeline_stop(),
            TimelineCmd::Toggle => self.timeline_play(),
            TimelineCmd::Restart => {
                let tl = &self.comp.timeline;
                let at = match tl.region {
                    Some(r) if tl.looping => r.start,
                    _ => 0.0,
                };
                self.tl_run.transport.seek(at);
                self.tl_run.started.clear();
            }
            TimelineCmd::Loop => {
                let tl = &mut self.comp.timeline;
                tl.looping = !tl.looping;
                self.status = format!("Timeline loop {}", if tl.looping { "on" } else { "off" });
            }
        }
    }

    pub(super) fn timeline_play(&mut self) {
        if self.comp.timeline.is_empty() {
            self.status = "The timeline is empty".into();
            return;
        }
        self.tl_run.transport.play();
        self.tl_run.started.clear();
        self.tl_run.last_tick = None;
        self.status = "Timeline playing".into();
    }

    /// Stop the timeline: its layers stop, and the grid clips it pushed
    /// aside start again.
    pub(super) fn timeline_stop(&mut self) {
        if !self.tl_run.playing() {
            return;
        }
        self.tl_run.transport.stop();
        let displaced = std::mem::take(&mut self.tl_run.displaced);
        for (li, before) in displaced {
            if self
                .layer_slot(li)
                .is_some_and(|s| s.deck == STAGE_DECK && timeline::is_timeline_staged(s.clip))
            {
                self.stop_layer_now(li);
            }
            if let Some(s) = before
                && s.deck == self.comp.active_deck()
                && self.comp.clip(s.deck, li, s.col).is_some_and(|c| c.id == s.clip)
            {
                self.trigger_now(li, s.col);
            }
        }
        self.tl_run.started.clear();
        self.tl_run.shown.clear();
        self.tl_run.under.clear();
        self.tl_run.ahead.clear();
        self.tl_run.ready.clear();
        self.tl_run.written.clear();
        self.unstage_unused();
        self.status = "Timeline stopped".into();
    }

    /// The slot playing (or opening) on layer `li`.
    fn layer_slot(&self, li: usize) -> Option<Slot> {
        let opening = self.opening.get(li).and_then(Option::as_ref).map(|o| o.slot);
        opening.or_else(|| self.playing.get(li).and_then(Option::as_ref).map(|p| p.slot))
    }

    /// Once a frame, before playback.
    pub(super) fn tick_timeline(&mut self) {
        let now = Instant::now();
        let wall = self
            .tl_run
            .last_tick
            .map_or(0.0, |t| now.duration_since(t).as_secs_f64().min(0.25));
        self.tl_run.last_tick = Some(now);
        self.fix_staged_slots();
        let external = match self.comp.timeline.source {
            TimeSource::Internal => None,
            TimeSource::Smpte => self.smpte.now[0].map(|n| n.secs),
            TimeSource::Beats => {
                let bpm = self.clock.bpm;
                (bpm > 0.0).then(|| self.clock.beats() * 60.0 / bpm)
            }
        };
        let step = match &self.show_render {
            // Rendering: the show moves one frame at a time.
            Some(r) => self.tl_run.transport.step_to(r.time()),
            None => self
                .tl_run
                .transport
                .tick(&self.comp.timeline, wall * self.comp.speed.value, external),
        };
        let Some(step) = step else { return };
        if step.jumped {
            self.tl_run.written.clear();
            self.tl_run.started.clear();
            self.tl_run.ahead.clear();
            self.tl_run.ready.clear();
        }
        self.poll_ahead();
        // Cue marks.
        for (mark, cut) in timeline::marks_for(&self.comp.timeline, step) {
            if let Some(i) = self.comp.cuelist.index_of(mark.cue) {
                self.recall_cue_cut(i, cut);
            }
        }
        // Animation lanes.
        let fresh: Vec<(String, lavmfx_core::control::Value)> = self
            .comp
            .timeline
            .lane_values(step.to)
            .into_iter()
            .filter(|(a, v)| self.tl_run.written.get(a) != Some(v))
            .collect();
        if !fresh.is_empty() {
            let sel = self.control_selection();
            lavmfx_core::control::apply_many(&mut self.comp, &sel, &fresh);
            // Grid clips on screen play as staged copies: they get the values too.
            timeline::mirror_to_staged(&mut self.comp, &sel, &fresh);
            self.tl_run.written.extend(fresh);
        }
        // Layers.
        let ids: Vec<Id> = self.comp.layers.iter().map(|l| l.id).collect();
        let plan = self.comp.timeline.plan(step.to, |id| ids.iter().position(|&x| x == id));
        self.tl_run.shown.clear();
        self.tl_run.under.clear();
        self.ensure_layers();
        for p in plan {
            let li = p.layer;
            for s in [p.shown, p.under].into_iter().flatten() {
                let gain = s.gain.clamp(0.0, 1.0) as f32;
                self.tl_run
                    .shown
                    .insert(timeline::staged_id(s.clip), (s.source_time, gain));
            }
            if let Some(u) = p.under {
                self.tl_run.under.insert(li, timeline::staged_id(u.clip));
            }
            self.end_stale_under(li, p.shown.map(|s| timeline::staged_id(s.clip)));
            self.open_ahead(li, p.next, p.shown.map(|s| timeline::staged_id(s.clip)));
            let cur = self.layer_slot(li);
            let Some(shown) = p.shown else {
                // Nothing on the track here: the layer goes dark.
                if cur.is_some_and(|s| s.deck == STAGE_DECK) {
                    self.stop_layer(li);
                }
                self.tl_run.started.remove(&li);
                continue;
            };
            let sid = timeline::staged_id(shown.clip);
            if cur.is_some_and(|s| s.clip == sid) || self.tl_run.started.get(&li) == Some(&sid) {
                continue;
            }
            self.tl_run
                .displaced
                .entry(li)
                .or_insert_with(|| cur.filter(|s| s.deck != STAGE_DECK));
            self.tl_run.started.insert(li, sid);
            log::info!(
                "timeline {:.2} s: layer {} starts clip {} (under: {:?})",
                step.to,
                li + 1,
                shown.clip,
                p.under.map(|u| u.clip)
            );
            self.start_timeline_clip(li, shown.clip, shown.source_time);
        }
        self.unstage_unused();
    }

    /// The outgoing slot of layer `li` holds a timeline clip that is no
    /// longer under the top one: when it became the top clip again (the later
    /// one ended first) it goes back to playing, else it ends.
    fn end_stale_under(&mut self, li: usize, top: Option<Id>) {
        let Some(sid) = self
            .outgoing
            .get(li)
            .and_then(Option::as_ref)
            .and_then(|o| o.pb.as_ref())
            .map(|p| p.slot)
            .filter(|s| s.deck == STAGE_DECK)
            .map(|s| s.clip)
        else {
            return;
        };
        if self.tl_run.is_under(li, sid) {
            return;
        }
        let pb = self.outgoing[li].take().and_then(|o| o.pb);
        self.compositor.end_transition(li);
        if top == Some(sid) {
            self.opening[li] = None;
            self.playing[li] = pb;
            self.tl_run.started.insert(li, sid);
        }
    }

    /// Slot and file of timeline clip `id` (staging it); `Err(true)` for a
    /// clip without a file (a source: starts at once), `Err(false)` when it
    /// can't play.
    fn timeline_file(&mut self, li: usize, id: u64) -> Result<(Slot, PathBuf), bool> {
        let Some(col) = timeline::stage(&mut self.comp, id) else {
            self.status = "Timeline: a clip's grid clip or source is gone".into();
            return Err(false);
        };
        let slot = Slot {
            deck: STAGE_DECK,
            layer: li,
            col,
            clip: timeline::staged_id(id),
        };
        let staged = &self.comp.timeline.staged[col];
        if staged.source().is_some() {
            return Err(true);
        }
        let path = match (staged.video_path(), self.comp.timeline.clip(id).map(|c| &c.source)) {
            (Some(p), _) => PathBuf::from(p),
            (None, Some(timeline::TlSource::File(p))) if !p.is_empty() => PathBuf::from(p),
            _ => return Err(false),
        };
        if !path.exists() {
            self.status = format!("Timeline: missing file {}", path.display());
            return Err(false);
        }
        Ok((slot, path))
    }

    /// Put timeline clip `id` on layer `li`, at file time `at`: from its
    /// player opened ahead when there is one, else opened now.
    fn start_timeline_clip(&mut self, li: usize, id: u64, at: f64) {
        let sid = timeline::staged_id(id);
        let (slot, path) = match self.timeline_file(li, id) {
            Ok(v) => v,
            Err(true) => {
                let col = self.comp.timeline.staged_index(sid).unwrap_or_default();
                let slot = Slot {
                    deck: STAGE_DECK,
                    layer: li,
                    col,
                    clip: sid,
                };
                self.start_without_file(li, slot);
                return;
            }
            Err(false) => return,
        };
        self.tl_run.ahead.remove(&li);
        if let Some((_, player)) = self.tl_run.ready.remove(&li).filter(|(r, _)| *r == sid) {
            log::debug!("timeline: clip {id} starts from the player opened ahead");
            let info = player.info().clone();
            self.fill_staged(slot, &info);
            let mut old = self.playing[li].take();
            if self.timeline_out(li, &mut old).is_none() {
                self.transition_out(li, old);
            }
            self.opening[li] = None;
            let mut pb = Playback::new(player, slot, at.max(0.0));
            pb.native_bc = self.native_bc;
            self.playing[li] = Some(pb);
            return;
        }
        let path = self.timeline_open_path(path);
        self.opening[li] = Some(Opening::spawn(path, slot, at.max(0.0), self.native_bc));
    }

    /// Open the file of `next` (the clip that starts soon on layer `li`)
    /// ahead of time; drop what was opened for another clip (except for
    /// `shown`, which is about to use it).
    fn open_ahead(&mut self, li: usize, next: Option<timeline::Shown>, shown: Option<Id>) {
        let want = next.map(|n| timeline::staged_id(n.clip));
        let have = self
            .tl_run
            .ahead
            .get(&li)
            .map(|a| a.0)
            .or(self.tl_run.ready.get(&li).map(|r| r.0));
        if have.is_some() && have == want {
            return;
        }
        let waiting = have == shown && self.layer_slot(li).map(|s| s.clip) != shown;
        if have.is_some() && !waiting {
            self.tl_run.ahead.remove(&li);
            self.tl_run.ready.remove(&li);
        }
        let Some(n) = next else { return };
        if self.tl_run.ahead.contains_key(&li) || self.tl_run.ready.contains_key(&li) {
            return;
        }
        if let Ok((slot, path)) = self.timeline_file(li, n.clip) {
            let path = self.timeline_open_path(path);
            let o = Opening::spawn(path, slot, n.source_time.max(0.0), self.native_bc);
            self.tl_run.ahead.insert(li, (slot.clip, o));
        }
    }

    /// Players opened ahead that are ready.
    fn poll_ahead(&mut self) {
        let done: Vec<(usize, Id, lavmfx_media::Result<lavmfx_media::Player>)> = self
            .tl_run
            .ahead
            .iter()
            .filter_map(|(li, (sid, o))| o.poll().map(|r| (*li, *sid, r)))
            .collect();
        for (li, sid, r) in done {
            self.tl_run.ahead.remove(&li);
            match r {
                Ok(p) => {
                    self.tl_run.ready.insert(li, (sid, p));
                }
                Err(e) => log::warn!("timeline: opening ahead failed: {e}"),
            }
        }
    }

    /// A staged file clip gets its file info once the file is open.
    pub(super) fn fill_staged(&mut self, slot: Slot, info: &MediaInfo) {
        if slot.deck != STAGE_DECK {
            return;
        }
        let bpm = self.clock.bpm;
        let Some(i) = self.comp.timeline.staged_index(slot.clip) else {
            return;
        };
        let c = &mut self.comp.timeline.staged[i];
        if c.video.is_some() || c.audio.is_some() {
            return;
        }
        // A proxy is named after its original.
        let file = self.proxies.original(&info.path).unwrap_or(&info.path);
        let name = if c.name.value.is_empty() {
            file.file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default()
        } else {
            c.name.value.clone()
        };
        c.load_video(&mut self.comp.ids, &name, playback::file_info(info));
        if info.is_still {
            c.set_still_transport(&mut self.comp.ids, bpm);
        }
    }

    /// Staged clips move in the list as others come and go (and an undo can
    /// bring back an older list): point each playing slot at its clip again,
    /// staging it anew when it went missing.
    fn fix_staged_slots(&mut self) {
        let mut want: Vec<(Id, usize)> = Vec::new();
        for li in 0..self.playing.len() {
            let slots = [
                self.playing[li].as_ref().map(|p| p.slot),
                self.opening.get(li).and_then(Option::as_ref).map(|o| o.slot),
                self.outgoing
                    .get(li)
                    .and_then(Option::as_ref)
                    .and_then(|o| o.pb.as_ref())
                    .map(|p| p.slot),
            ];
            want.extend(
                slots
                    .into_iter()
                    .flatten()
                    .filter(|s| s.deck == STAGE_DECK)
                    .map(|s| (s.clip, li)),
            );
        }
        for (sid, li) in want {
            let col = match self.comp.timeline.staged_index(sid) {
                Some(c) => Some(c),
                None => {
                    let col = timeline::restage(&mut self.comp, sid);
                    // A file clip staged anew takes its info from the open player.
                    let info = self.playing[li]
                        .as_ref()
                        .filter(|p| p.slot.clip == sid)
                        .and_then(|p| p.player.as_ref())
                        .map(|p| p.info().clone());
                    if let (Some(c), Some(info)) = (col, info) {
                        self.fill_staged(
                            Slot {
                                deck: STAGE_DECK,
                                layer: li,
                                col: c,
                                clip: sid,
                            },
                            &info,
                        );
                    }
                    col
                }
            };
            let Some(col) = col else { continue };
            let fix = |s: &mut Slot| {
                if s.deck == STAGE_DECK && s.clip == sid {
                    s.col = col;
                }
            };
            if let Some(p) = self.playing[li].as_mut() {
                fix(&mut p.slot);
            }
            if let Some(o) = self.opening.get_mut(li).and_then(Option::as_mut) {
                fix(&mut o.slot);
            }
            if let Some(p) = self
                .outgoing
                .get_mut(li)
                .and_then(Option::as_mut)
                .and_then(|o| o.pb.as_mut())
            {
                fix(&mut p.slot);
            }
        }
        // The Preview Monitor's bin clip: staged again, or the preview stops
        // when its clip is gone.
        for sid in self.preview_staged() {
            match self
                .comp
                .timeline
                .staged_index(sid)
                .or_else(|| timeline::restage(&mut self.comp, sid))
            {
                Some(col) => {
                    for s in [
                        self.preview.as_mut().map(|p| &mut p.slot),
                        self.preview_opening.as_mut().map(|o| &mut o.slot),
                    ]
                    .into_iter()
                    .flatten()
                    .filter(|s| s.deck == STAGE_DECK && s.clip == sid)
                    {
                        s.col = col;
                    }
                }
                None => self.stop_preview(),
            }
        }
    }

    /// The staged ids the Preview Monitor shows or opens (Media Bin clips):
    /// the one shown stays until the one opening is ready.
    fn preview_staged(&self) -> Vec<Id> {
        [
            self.preview.as_ref().map(|p| p.slot),
            self.preview_opening.as_ref().map(|o| o.slot),
        ]
        .into_iter()
        .flatten()
        .filter(|s| s.deck == STAGE_DECK)
        .map(|s| s.clip)
        .collect()
    }

    /// Drop staged clips nothing shows or plays any more.
    pub(super) fn unstage_unused(&mut self) {
        let mut keep: Vec<Id> = self.tl_run.shown.keys().copied().collect();
        keep.extend(self.tl_run.ahead.values().map(|a| a.0));
        keep.extend(self.tl_run.ready.values().map(|r| r.0));
        for li in 0..self.playing.len() {
            keep.extend(self.playing[li].as_ref().map(|p| p.slot.clip));
            keep.extend(self.opening.get(li).and_then(Option::as_ref).map(|o| o.slot.clip));
            keep.extend(
                self.outgoing
                    .get(li)
                    .and_then(Option::as_ref)
                    .and_then(|o| o.pb.as_ref())
                    .map(|p| p.slot.clip),
            );
        }
        // A Media Bin clip on the Preview Monitor.
        keep.extend(self.preview_staged());
        if self.comp.timeline.staged.iter().any(|c| !keep.contains(&c.id)) {
            timeline::unstage_except(&mut self.comp, &keep);
            self.fix_staged_slots();
        }
    }
}

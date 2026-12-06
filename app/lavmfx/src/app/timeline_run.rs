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
use crate::playback::{self, Opening, Slot};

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
            if self.layer_slot(li).is_some_and(|s| s.deck == STAGE_DECK) {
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
        let dt = wall * self.comp.speed.value;
        let Some(step) = self.tl_run.transport.tick(&self.comp.timeline, dt, external) else {
            return;
        };
        if step.jumped {
            self.tl_run.started.clear();
        }
        // Cue marks.
        for (mark, cut) in timeline::marks_for(&self.comp.timeline, step) {
            if let Some(i) = self.comp.cuelist.index_of(mark.cue) {
                self.recall_cue_cut(i, cut);
            }
        }
        // Layers.
        let ids: Vec<Id> = self.comp.layers.iter().map(|l| l.id).collect();
        let plan = self.comp.timeline.plan(step.to, |id| ids.iter().position(|&x| x == id));
        self.tl_run.shown.clear();
        self.ensure_layers();
        for p in plan {
            let li = p.layer;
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
            self.tl_run
                .shown
                .insert(sid, (shown.source_time, shown.gain.clamp(0.0, 1.0) as f32));
            if cur.is_some_and(|s| s.clip == sid) || self.tl_run.started.get(&li) == Some(&sid) {
                continue;
            }
            self.tl_run
                .displaced
                .entry(li)
                .or_insert_with(|| cur.filter(|s| s.deck != STAGE_DECK));
            self.tl_run.started.insert(li, sid);
            self.start_timeline_clip(li, shown.clip, shown.source_time);
        }
        self.unstage_unused();
    }

    /// Put timeline clip `id` on layer `li`, at file time `at`.
    fn start_timeline_clip(&mut self, li: usize, id: u64, at: f64) {
        let Some(col) = timeline::stage(&mut self.comp, id) else {
            self.status = "Timeline: a clip's grid clip or source is gone".into();
            return;
        };
        let slot = Slot {
            deck: STAGE_DECK,
            layer: li,
            col,
            clip: timeline::staged_id(id),
        };
        let staged = &self.comp.timeline.staged[col];
        if staged.source().is_some() {
            self.start_without_file(li, slot);
            return;
        }
        let path = match (staged.video_path(), self.comp.timeline.clip(id).map(|c| &c.source)) {
            (Some(p), _) => PathBuf::from(p),
            (None, Some(timeline::TlSource::File(p))) if !p.is_empty() => PathBuf::from(p),
            _ => return,
        };
        if !path.exists() {
            self.status = format!("Timeline: missing file {}", path.display());
            return;
        }
        self.opening[li] = Some(Opening::spawn(path, slot, at.max(0.0), self.native_bc));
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
        let name = if c.name.value.is_empty() {
            info.path
                .file_stem()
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
                    let col = timeline::stage(&mut self.comp, sid.unsigned_abs());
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
    }

    /// Drop staged clips nothing shows or plays any more.
    fn unstage_unused(&mut self) {
        let mut keep: Vec<Id> = self.tl_run.shown.keys().copied().collect();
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
        if self.comp.timeline.staged.iter().any(|c| !keep.contains(&c.id)) {
            timeline::unstage_except(&mut self.comp, &keep);
            self.fix_staged_slots();
        }
    }
}

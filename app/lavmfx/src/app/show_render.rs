//! Render the show (Timeline › Render): the timeline played from start to
//! end (or over the loop region while looping) on virtual time, frame by
//! frame at the recording frame rate, into a movie file (Preferences ›
//! Recording: preset, frame rate, sound). It runs the live engine, so the
//! whole composition is rendered: tracks, grid layers next to the show,
//! effects, cue marks, lanes, groups and the master.
//!
//! Each frame the show time moves by exactly one frame. A frame is taken
//! only when every playing clip shows the frame due at its position and the
//! sound of every clip is decoded; until then the time stands still (dt 0),
//! so slow decoding makes the render slower, never wrong. The tempo clock
//! runs on the same virtual time, and the sound is mixed offline (the
//! speakers stay quiet). The output windows show the render as it goes.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui::{self, RichText};
use lavmfx_audio::mixer::Bus;
use lavmfx_media::record::{self, RecordSettings, Recorder};

use super::LavmfxApp;
use super::render_ui::Rendered;
use crate::audio::Want;

/// A frame waits at most this long for its clips; then it is taken as it is
/// (counted as late).
const MAX_WAIT: Duration = Duration::from_secs(5);

pub struct ShowRender {
    out: PathBuf,
    rec: Option<Recorder>,
    fps: u32,
    /// Show seconds of frame 0.
    start: f64,
    total: u64,
    idx: u64,
    /// Show seconds the playhead moves this UI frame (0 while a frame waits).
    pub step: f64,
    /// This UI frame's sound (from `tick_audio`).
    pub sound: Option<(Vec<Want>, Vec<Bus>)>,
    audio_rate: Option<u32>,
    size: (u32, u32),
    waiting_since: Instant,
    late: u64,
    started: Instant,
}

impl ShowRender {
    /// Show time of the frame being rendered.
    pub fn time(&self) -> f64 {
        self.start + self.idx as f64 / f64::from(self.fps)
    }

    pub fn progress(&self) -> f32 {
        (self.idx as f64 / self.total.max(1) as f64) as f32
    }
}

/// Frames for `secs` at `fps` (at least one).
fn frame_count(secs: f64, fps: u32) -> u64 {
    ((secs * f64::from(fps)) - 1e-6).ceil().max(1.0) as u64
}

/// Stereo frames of sound that go with video frame `idx`, so the sound
/// never drifts from the picture: frame `idx` covers samples
/// `round(idx·rate/fps)` up to `round((idx+1)·rate/fps)`.
fn samples_for(idx: u64, rate: u32, fps: u32) -> usize {
    let at = |i: u64| (i as f64 * f64::from(rate) / f64::from(fps)).round() as u64;
    (at(idx + 1) - at(idx)) as usize
}

impl LavmfxApp {
    pub(super) fn show_rendering(&self) -> bool {
        self.show_render.is_some()
    }

    /// Start rendering the show.
    pub(super) fn start_show_render(&mut self) {
        if self.show_render.is_some() {
            return;
        }
        let (start, end) = self.comp.timeline.render_range();
        if self.comp.timeline.is_empty() || end - start < lavmfx_core::timeline::MIN_CLIP_SECS {
            self.status = "Nothing to render: the timeline is empty".into();
            return;
        }
        let r = &self.prefs.recording;
        let Some(preset) = record::preset(&r.preset) else {
            self.status = format!("Unknown recording preset {}", r.preset);
            return;
        };
        let fps = r.fps.max(1);
        let audio_rate = r.audio.then_some(self.prefs.audio.sample_rate.max(8000));
        let settings = RecordSettings {
            preset: r.preset.clone(),
            fps,
            audio: audio_rate.map(|rate| (rate, r.bit_depth)),
        };
        let dir = super::record_ui::folder_or_default(&self.prefs.folders.renders, "Renders");
        let name = self.comp.name.value.trim();
        let stem = if name.is_empty() {
            "Show".to_owned()
        } else {
            format!("{name} show")
        };
        let out = record::timestamped(&dir, &stem, preset.extension());
        let size = self.compositor.size();
        let rec = match Recorder::start(&out, size.0, size.1, &settings) {
            Ok(r) => r,
            Err(e) => {
                self.status = format!("Can't render the show: {e}");
                return;
            }
        };
        // Start the show from its first frame, as if play was pressed there.
        self.timeline_stop();
        self.tl_run.transport.seek(start);
        self.timeline_play();
        self.clock.hold();
        if let Some(rate) = audio_rate {
            self.audio.start_offline(rate);
        }
        let now = Instant::now();
        self.show_render = Some(ShowRender {
            out,
            rec: Some(rec),
            fps,
            start,
            total: frame_count(end - start, fps),
            idx: 0,
            step: 0.0,
            sound: None,
            audio_rate,
            size,
            waiting_since: now,
            late: 0,
            started: now,
        });
        self.status = "Rendering the show…".into();
        log::info!("show render: {:.2}–{:.2} s at {fps} fps", start, end);
    }

    /// Every clip on screen shows the frame due now, and all sound is decoded.
    fn show_frame_ready(&mut self) -> bool {
        if self.opening.iter().any(Option::is_some) {
            return false;
        }
        let mut ready = true;
        for pb in self.playing.iter_mut().flatten() {
            ready &= pb.caught_up();
        }
        for o in self.outgoing.iter_mut().flatten() {
            if let Some(pb) = &mut o.pb {
                ready &= pb.caught_up();
            }
        }
        if let Some((wants, _)) = self.show_render.as_ref().and_then(|r| r.sound.as_ref()) {
            ready &= self.audio.offline_ready(wants);
        }
        ready
    }

    /// After the composition rendered this UI frame: take the frame if it is
    /// ready, then move on (or finish).
    pub(super) fn tick_show_render(&mut self, ctx: &egui::Context) {
        let Some(r) = &self.show_render else { return };
        ctx.request_repaint();
        if !self.tl_run.playing() {
            self.finish_show_render(Some("the timeline was stopped".into()));
            return;
        }
        if self.compositor.size() != r.size {
            self.finish_show_render(Some("the composition size changed".into()));
            return;
        }
        if let Some(e) = r.rec.as_ref().and_then(|x| x.status().error) {
            self.finish_show_render(Some(e));
            return;
        }
        let ready = self.show_frame_ready();
        let Some(r) = &mut self.show_render else { return };
        let timed_out = r.waiting_since.elapsed() > MAX_WAIT;
        if !ready && !timed_out {
            r.step = 0.0;
            return;
        }
        if !ready {
            r.late += 1;
            log::warn!("show render: frame {} taken late (clips not ready)", r.idx);
        }
        let tex = self.compositor.texture();
        let (w, h) = (tex.width(), tex.height());
        let px = lavmfx_render::read_texture(&self.gpu.device, &self.gpu.queue, tex);
        let Some(r) = &mut self.show_render else { return };
        let dt = 1.0 / f64::from(r.fps);
        if let (Some(rate), Some(rec)) = (r.audio_rate, &r.rec) {
            let n = samples_for(r.idx, rate, r.fps);
            let mut samples = match r.sound.take() {
                Some((wants, buses)) => self.audio.render_offline(&wants, buses, dt, n),
                None => Vec::new(),
            };
            samples.resize(n * 2, 0.0);
            rec.push_audio_wait(samples);
        }
        let Some(r) = &mut self.show_render else { return };
        if let Some(rec) = &r.rec {
            rec.send_indexed(
                lavmfx_media::live::OutFrame {
                    data: px,
                    width: w,
                    height: h,
                    stride: w * 4,
                    rate: (r.fps as i32, 1),
                },
                r.idx as i64,
            );
        }
        r.idx += 1;
        r.step = dt;
        r.waiting_since = Instant::now();
        self.clock.advance(dt);
        if r.idx >= r.total {
            self.finish_show_render(None);
        }
    }

    /// Stop rendering: done (`None`), failed or cancelled (`Some(why)`).
    pub(super) fn finish_show_render(&mut self, failed: Option<String>) {
        let Some(mut r) = self.show_render.take() else { return };
        let st = r.rec.take().map(Recorder::finish);
        self.clock.release();
        self.audio.end_offline();
        self.timeline_stop();
        let error = failed.or_else(|| st.as_ref().and_then(|s| s.error.clone()));
        if let Some(e) = error {
            let _ = std::fs::remove_file(&r.out);
            self.status = format!("Show render stopped: {e}");
            log::warn!("{}", self.status);
            return;
        }
        let secs = r.idx as f64 / f64::from(r.fps);
        self.status = format!(
            "Rendered the show ({} frames, {:.1} s, in {:.1} s{}) to {}",
            r.idx,
            secs,
            r.started.elapsed().as_secs_f64(),
            if r.late > 0 {
                format!(", {} frames late", r.late)
            } else {
                String::new()
            },
            r.out.display()
        );
        log::info!("{}", self.status);
        let name = r
            .out
            .file_stem()
            .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
        self.render_queue.done.insert(
            0,
            Rendered {
                name,
                path: r.out,
                frames: r.idx,
                seconds: secs,
            },
        );
    }

    /// Progress window while the show renders.
    pub(super) fn show_render_window(&mut self, ctx: &egui::Context) {
        let Some(r) = &self.show_render else { return };
        let (p, idx, total, fps, t) = (r.progress(), r.idx, r.total, r.fps, r.time());
        let elapsed = r.started.elapsed().as_secs_f64();
        let mut cancel = false;
        egui::Modal::new(egui::Id::unique("show-render")).show(ctx, |ui| {
            ui.set_width(320.0);
            ui.label(RichText::new("Rendering the show").strong());
            ui.add(egui::ProgressBar::new(p).show_percentage());
            ui.label(format!(
                "Frame {idx} / {total} · {} · {fps} fps",
                super::timeline_ui::fmt_time(t)
            ));
            let left = if idx > 0 {
                elapsed / idx as f64 * (total - idx) as f64
            } else {
                0.0
            };
            ui.label(format!("{elapsed:.0} s so far, about {left:.0} s left"));
            if ui.button("Cancel").clicked() {
                cancel = true;
            }
        });
        if cancel {
            self.finish_show_render(Some("cancelled".into()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_and_samples() {
        assert_eq!(frame_count(10.0, 30), 300);
        assert_eq!(frame_count(10.01, 30), 301);
        assert_eq!(frame_count(0.001, 30), 1);
        // 48 kHz at 30 fps: 1600 per frame; at 29 fps the counts vary but add up.
        assert_eq!(samples_for(0, 48_000, 30), 1600);
        let total: usize = (0..29).map(|i| samples_for(i, 48_000, 29)).sum();
        assert_eq!(total, 48_000);
    }
}

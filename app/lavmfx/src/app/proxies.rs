//! Proxies for the show timeline (Timeline › Make proxies, PROXY): low-res
//! copies of heavy files (`lavmfx_media::proxy`), made in the background into
//! `<data folder>/proxies`. While PROXY is on, timeline clips play their
//! proxy when one exists, so editing a heavy show stays smooth. The grid,
//! the sound (always from the original) and show renders use the
//! originals. PROXY isn't saved: the app starts with it off, so a show is
//! never played from proxies by accident.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, channel};

use lavmfx_core::timeline::TlSource;
use lavmfx_media::proxy;

use super::LavmfxApp;

/// Proxies made at the same time (each one decodes and encodes on a core or more).
const AT_ONCE: usize = 2;

struct Job {
    src: PathBuf,
    /// Progress 0..1 as f32 bits.
    progress: Arc<AtomicU32>,
    cancel: Arc<AtomicBool>,
    /// None while waiting its turn.
    rx: Option<Receiver<Result<bool, String>>>,
}

impl Job {
    fn start(&mut self) {
        let (tx, rx) = channel();
        let (src, progress, cancel) = (self.src.clone(), self.progress.clone(), self.cancel.clone());
        let dst = proxy::proxy_path(&folder(), &src);
        let spawned = std::thread::Builder::new().name("proxy".into()).spawn(move || {
            let r = proxy::make(&src, &dst, &cancel, &|p| progress.store(p.to_bits(), Ordering::Relaxed));
            let _ = tx.send(r);
        });
        if spawned.is_ok() {
            self.rx = Some(rx);
        }
    }
}

#[derive(Default)]
pub struct Proxies {
    /// Timeline clips play proxies (this session only).
    pub on: bool,
    jobs: Vec<Job>,
    /// Proxy path → original, for proxies handed out.
    originals: HashMap<PathBuf, PathBuf>,
    made: usize,
    skipped: usize,
    failed: usize,
}

/// Folder the proxies go in.
pub fn folder() -> PathBuf {
    crate::app_dirs()
        .map(|d| d.data_dir().join("proxies"))
        .unwrap_or_else(|| std::env::temp_dir().join("lavmfx-proxies"))
}

impl Proxies {
    /// The proxy to play for `src`, when PROXY is on and one was made.
    pub fn for_file(&mut self, src: &Path) -> Option<PathBuf> {
        if !self.on {
            return None;
        }
        let p = proxy::proxy_path(&folder(), src);
        if !p.is_file() {
            return None;
        }
        self.originals.insert(p.clone(), src.to_owned());
        Some(p)
    }

    /// The original of a proxy handed out by [`Self::for_file`].
    pub fn original(&self, p: &Path) -> Option<&Path> {
        self.originals.get(p).map(PathBuf::as_path)
    }

    /// "2 left · 40 %" while making proxies.
    pub fn progress_label(&self) -> Option<String> {
        let j = self.jobs.iter().find(|j| j.rx.is_some())?;
        let p = f32::from_bits(j.progress.load(Ordering::Relaxed));
        Some(format!("{} left · {:.0} %", self.jobs.len(), p * 100.0))
    }

    /// Queue the proxies of `files` that have none yet ([`AT_ONCE`] are
    /// made at a time, each on its own worker).
    pub fn make(&mut self, files: Vec<PathBuf>) -> usize {
        let dir = folder();
        let mut added = 0;
        for src in files {
            if self.jobs.iter().any(|j| j.src == src) || proxy::proxy_path(&dir, &src).is_file() {
                continue;
            }
            self.jobs.push(Job {
                src,
                progress: Arc::default(),
                cancel: Arc::default(),
                rx: None,
            });
            added += 1;
        }
        self.start_next();
        added
    }

    fn start_next(&mut self) {
        let running = self.jobs.iter().filter(|j| j.rx.is_some()).count();
        for j in self
            .jobs
            .iter_mut()
            .filter(|j| j.rx.is_none())
            .take(AT_ONCE.saturating_sub(running))
        {
            j.start();
        }
    }

    pub fn cancel(&mut self) {
        self.jobs.retain(|j| j.rx.is_some());
        for j in &self.jobs {
            j.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Jobs that ended; a status line once all are done.
    pub fn poll(&mut self) -> Option<String> {
        if self.jobs.is_empty() {
            return None;
        }
        let mut i = 0;
        while i < self.jobs.len() {
            let Some(rx) = &self.jobs[i].rx else {
                i += 1;
                continue;
            };
            match rx.try_recv() {
                Ok(r) => {
                    let j = self.jobs.remove(i);
                    match r {
                        Ok(true) => self.made += 1,
                        Ok(false) => self.skipped += 1,
                        Err(e) if e == "cancelled" => {}
                        Err(e) => {
                            self.failed += 1;
                            log::warn!("proxy of {}: {e}", j.src.display());
                        }
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => i += 1,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.jobs.remove(i);
                    self.failed += 1;
                }
            }
        }
        self.start_next();
        if !self.jobs.is_empty() {
            return None;
        }
        let msg = format!(
            "Proxies: {} made{}{}",
            self.made,
            if self.skipped > 0 {
                format!(", {} not needed (small or still)", self.skipped)
            } else {
                String::new()
            },
            if self.failed > 0 {
                format!(", {} failed (see the log)", self.failed)
            } else {
                String::new()
            }
        );
        (self.made, self.skipped, self.failed) = (0, 0, 0);
        Some(msg)
    }
}

impl LavmfxApp {
    /// Files of the timeline's clips (file clips and grid clips with files).
    fn timeline_files(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = Vec::new();
        for c in self.comp.timeline.tracks.iter().flat_map(|t| &t.clips) {
            let p = match &c.source {
                TlSource::File(p) => Some(p.clone()),
                TlSource::Grid(id) => lavmfx_core::timeline::find_grid_clip(&self.comp, *id)
                    .and_then(|g| g.video_path().map(str::to_owned)),
                TlSource::Generator(_) => None,
            };
            if let Some(p) = p.filter(|p| !p.is_empty()).map(PathBuf::from)
                && !lavmfx_media::is_audio_file(&p)
                && p.is_file()
                && !out.contains(&p)
            {
                out.push(p);
            }
        }
        out
    }

    /// Timeline › Make proxies.
    pub(super) fn make_timeline_proxies(&mut self) {
        let files = self.timeline_files();
        let n = self.proxies.make(files);
        self.status = if n == 0 {
            "Proxies: every timeline file has one (or is being made)".into()
        } else {
            format!("Making {n} proxies in {}", folder().display())
        };
    }

    pub(super) fn tick_proxies(&mut self) {
        if let Some(msg) = self.proxies.poll() {
            self.status = msg;
            log::info!("{}", self.status);
        }
    }

    /// The file a timeline clip opens: its proxy while PROXY is on (never
    /// while rendering the show).
    pub(super) fn timeline_open_path(&mut self, path: PathBuf) -> PathBuf {
        if self.show_rendering() {
            return path;
        }
        self.proxies.for_file(&path).unwrap_or(path)
    }
}

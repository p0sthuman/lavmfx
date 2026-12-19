//! Update check and one-click install (Preferences › General › Updates).
//!
//! Never interrupts a show: the check runs on a background thread, the result is
//! a small chip in the status bar, and nothing is installed or restarted until
//! the user asks. The network and signature work is in `lavmfx-update`.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};

use eframe::egui::{self, RichText};
use lavmfx_update::{InstallKind, Release};

use super::prefs::Preferences;
use super::theme;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Set by Preferences › General › "Check now".
pub static CHECK_NOW: AtomicBool = AtomicBool::new(false);

enum Msg {
    Checked {
        result: Result<Option<Release>, String>,
        manual: bool,
    },
    Installed(Result<Done, String>),
}

/// What the install produced.
enum Done {
    /// The AppImage file was replaced; start it again to finish.
    AppImage(PathBuf),
    /// The setup program is downloaded; it runs when the app closes.
    Installer(PathBuf),
}

enum Phase {
    Idle,
    Checking,
    Available(Release),
    Installing(Release),
    /// New version is in place; waiting for a restart.
    Restart,
    Failed(String),
}

/// What happens when the app closes.
enum Pending {
    Relaunch(PathBuf),
    RunInstaller(PathBuf),
}

pub struct Updater {
    kind: InstallKind,
    phase: Phase,
    rx: Option<mpsc::Receiver<Msg>>,
    progress: Arc<(AtomicU64, AtomicU64)>,
    popup: bool,
    started: bool,
    pending: Option<Pending>,
    /// "Restart now" was chosen: relaunch (AppImage) when the app closes.
    relaunch: bool,
}

impl Updater {
    pub fn new() -> Self {
        Self {
            kind: lavmfx_update::current_install_kind(),
            phase: Phase::Idle,
            rx: None,
            progress: Default::default(),
            popup: false,
            started: false,
            pending: None,
            relaunch: false,
        }
    }

    fn start_check(&mut self, ctx: &egui::Context, manual: bool) {
        if matches!(self.phase, Phase::Checking | Phase::Installing(_) | Phase::Restart) {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        self.phase = Phase::Checking;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = lavmfx_update::check(VERSION);
            let _ = tx.send(Msg::Checked { result, manual });
            ctx.request_repaint();
        });
    }

    fn start_install(&mut self, ctx: &egui::Context, release: Release) {
        let kind = self.kind.clone();
        let dir = match &kind {
            InstallKind::AppImage(p) => p.parent().map(|d| d.to_owned()).unwrap_or_else(std::env::temp_dir),
            _ => std::env::temp_dir(),
        };
        self.progress = Default::default();
        let progress = self.progress.clone();
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        self.phase = Phase::Installing(release.clone());
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let report = |done: u64, total: u64| {
                progress.0.store(done, Ordering::Relaxed);
                progress.1.store(total, Ordering::Relaxed);
                ctx.request_repaint();
            };
            let result =
                lavmfx_update::download(&release, &kind, &dir, lavmfx_update::public_key(), &report).and_then(|file| {
                    match kind {
                        InstallKind::AppImage(target) => {
                            lavmfx_update::apply_appimage(&file, &target).map(|()| Done::AppImage(target))
                        }
                        _ => Ok(Done::Installer(file)),
                    }
                });
            let _ = tx.send(Msg::Installed(result));
            ctx.request_repaint();
        });
    }

    /// Call once per frame. Returns true when preferences changed (caller saves) and
    /// a message for the status bar, if any.
    pub fn tick(&mut self, ctx: &egui::Context, prefs: &mut Preferences) -> (bool, Option<String>) {
        let mut changed = false;
        let mut message = None;
        let g = &mut prefs.general;
        let manual = CHECK_NOW.swap(false, Ordering::Relaxed);
        if manual {
            self.start_check(ctx, true);
        } else if !self.started {
            self.started = true;
            let now = lavmfx_update::now_secs();
            if g.check_for_updates && lavmfx_update::due(g.last_update_check, now) {
                self.start_check(ctx, false);
            }
        }
        while let Some(msg) = self.rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            match msg {
                Msg::Checked { result, manual } => {
                    g.last_update_check = lavmfx_update::now_secs();
                    changed = true;
                    self.phase = Phase::Idle;
                    match result {
                        Ok(Some(r)) if manual || g.skipped_version.as_deref() != Some(&r.version.to_string()) => {
                            if manual {
                                self.popup = true;
                            }
                            self.phase = Phase::Available(r);
                        }
                        Ok(Some(_)) => {}
                        Ok(None) if manual => message = Some(format!("LAVMFX {VERSION} is up to date")),
                        Ok(None) => {}
                        Err(e) => {
                            log::info!("update check: {e}");
                            if manual {
                                message = Some(format!("Update check failed: {e}"));
                            }
                        }
                    }
                }
                Msg::Installed(Ok(done)) => {
                    self.pending = Some(match done {
                        Done::AppImage(p) => Pending::Relaunch(p),
                        Done::Installer(p) => Pending::RunInstaller(p),
                    });
                    self.phase = Phase::Restart;
                    self.popup = true;
                }
                Msg::Installed(Err(e)) => {
                    log::warn!("update install: {e}");
                    self.phase = Phase::Failed(e);
                    self.popup = true;
                }
            }
        }
        (changed, message)
    }

    /// Status-bar chip; opens the popup.
    pub fn chip(&mut self, ui: &mut egui::Ui) {
        let (text, hover) = match &self.phase {
            Phase::Available(r) => (format!("Update {} available", r.version), "Click for details"),
            Phase::Installing(_) => ("Updating…".to_owned(), "Downloading and verifying"),
            Phase::Restart => (
                "Restart to finish update".to_owned(),
                "The new version starts on the next launch",
            ),
            Phase::Failed(_) => ("Update failed".to_owned(), "Click for details"),
            _ => return,
        };
        let color = theme::cur().accent;
        if ui
            .add(egui::Button::new(RichText::new(text).color(color)).small())
            .on_hover_text(hover)
            .clicked()
        {
            self.popup = !self.popup;
        }
        ui.separator();
    }

    /// The popup with notes and the Install / Skip / Later / Restart buttons.
    /// Returns true when the app should close (Restart now) and the skipped version if changed.
    pub fn window(&mut self, ctx: &egui::Context, prefs: &mut Preferences) -> bool {
        if !self.popup {
            return false;
        }
        let mut open = true;
        let mut install: Option<Release> = None;
        let mut close_app = false;
        let mut dismiss = false;
        let can_install = self.kind.can_install() && !lavmfx_update::public_key().trim().is_empty();
        egui::Window::new("Update")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(420.0)
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-12.0, -36.0))
            .show(ctx, |ui| match &self.phase {
                Phase::Available(r) => {
                    ui.label(RichText::new(format!("LAVMFX {} is available", r.version)).strong());
                    ui.label(format!("You have {VERSION}."));
                    egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                        ui.add(egui::Label::new(&r.notes).wrap());
                    });
                    ui.horizontal(|ui| {
                        if can_install {
                            if ui.button("Install").clicked() {
                                install = Some(r.clone());
                            }
                        } else {
                            let hover = if self.kind.can_install() {
                                "This build has no update key, so it can't verify a download"
                            } else {
                                "Portable and distro builds are updated by hand"
                            };
                            ui.add_enabled(false, egui::Button::new("Install"))
                                .on_disabled_hover_text(hover);
                            if ui.button("Open release page").clicked() {
                                ctx.open_url(egui::OpenUrl::new_tab(&r.page_url));
                            }
                        }
                        if ui.button("Skip this version").clicked() {
                            prefs.general.skipped_version = Some(r.version.to_string());
                            dismiss = true;
                        }
                        if ui.button("Later").clicked() {
                            dismiss = true;
                        }
                    });
                }
                Phase::Installing(r) => {
                    ui.label(format!("Downloading {}…", r.version));
                    let (done, total) = (
                        self.progress.0.load(Ordering::Relaxed),
                        self.progress.1.load(Ordering::Relaxed),
                    );
                    let frac = if total > 0 { done as f32 / total as f32 } else { 0.0 };
                    ui.add(egui::ProgressBar::new(frac).show_percentage());
                }
                Phase::Restart => {
                    ui.label(RichText::new("Update ready").strong());
                    ui.label("Restart now, or keep working: the new version starts the next time you launch LAVMFX.");
                    ui.horizontal(|ui| {
                        if ui.button("Restart now").clicked() {
                            self.relaunch = true;
                            close_app = true;
                        }
                        if ui.button("Restart later").clicked() {
                            dismiss = true;
                        }
                    });
                }
                Phase::Failed(e) => {
                    ui.label(RichText::new("The update was not installed").strong());
                    ui.add(egui::Label::new(e.as_str()).wrap());
                    ui.label("Nothing was changed.");
                    if ui.button("Close").clicked() {
                        dismiss = true;
                    }
                }
                _ => dismiss = true,
            });
        if !open || dismiss {
            self.popup = false;
            if matches!(self.phase, Phase::Failed(_)) {
                self.phase = Phase::Idle;
            }
        }
        if let Some(r) = install {
            self.start_install(ctx, r);
        }
        close_app
    }
}

impl Drop for Updater {
    /// Runs when the app closes: starts the setup program (Windows), or the new
    /// AppImage when "Restart now" was chosen.
    fn drop(&mut self) {
        match self.pending.take() {
            Some(Pending::RunInstaller(p)) => {
                if let Err(e) = lavmfx_update::launch_installer(&p, self.relaunch) {
                    log::warn!("update: {e}");
                }
            }
            Some(Pending::Relaunch(p)) if self.relaunch => {
                if let Err(e) = lavmfx_update::relaunch(&p) {
                    log::warn!("update: {e}");
                }
            }
            _ => {}
        }
    }
}

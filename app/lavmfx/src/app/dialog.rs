//! Native file dialogs on their own thread.
//!
//! A dialog opened on the UI thread stops the whole app until it is closed:
//! the main window and the output windows (the UI thread draws both) freeze,
//! and the desktop may end an app that stops answering (KDE did, while a
//! picker sat behind another window). So every dialog runs on a worker; the
//! panel that opened it asks for the answer with [`take`] each frame, under
//! the same key, and gets it once.

use std::any::Any;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};

use eframe::egui;

/// Per key: `None` while the dialog is open, then its answer.
type Slots = HashMap<egui::Id, Option<Box<dyn Any + Send>>>;

static SLOTS: LazyLock<Mutex<Slots>> = LazyLock::new(Mutex::default);

fn slots() -> std::sync::MutexGuard<'static, Slots> {
    SLOTS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Run `job` (which shows a dialog) on a worker; its answer waits under `key`
/// until [`take`] asks. Does nothing while a dialog with that key is open
/// (a second click). Returns whether it started one.
pub fn spawn<T: Send + 'static>(ctx: &egui::Context, key: egui::Id, job: impl FnOnce() -> T + Send + 'static) -> bool {
    {
        let mut s = slots();
        if matches!(s.get(&key), Some(None)) {
            return false;
        }
        s.insert(key, None);
    }
    let ctx = ctx.clone();
    let viewport = ctx.viewport_id();
    let started = std::thread::Builder::new().name("file-dialog".into()).spawn(move || {
        let answer = job();
        slots().insert(key, Some(Box::new(answer)));
        // The panel may sit in an output-editor or other window.
        ctx.request_repaint_of(viewport);
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    });
    if let Err(e) = started {
        log::warn!("can't open the file dialog: {e}");
        slots().remove(&key);
        return false;
    }
    true
}

/// The answer under `key`, once its dialog has closed (then forgotten).
pub fn take<T: 'static>(key: egui::Id) -> Option<T> {
    let mut s = slots();
    if !matches!(s.get(&key), Some(Some(_))) {
        return None;
    }
    let answer = s.remove(&key).flatten()?;
    match answer.downcast::<T>() {
        Ok(v) => Some(*v),
        Err(_) => {
            log::warn!("file dialog answer of another type under {key:?}");
            None
        }
    }
}

/// Whether the dialog under `key` is still open.
pub fn is_open(key: egui::Id) -> bool {
    matches!(slots().get(&key), Some(None))
}

/// Open a picker (`pick` = `FileDialog::pick_file`, `pick_folder` or
/// `save_file`) on a worker; read the path back with [`take_path`].
pub fn path(
    ctx: &egui::Context,
    key: egui::Id,
    d: rfd::FileDialog,
    pick: fn(rfd::FileDialog) -> Option<PathBuf>,
) -> bool {
    spawn(ctx, key, move || pick(d))
}

/// The path chosen in the dialog under `key`; `None` while it is open, when
/// it was cancelled, or when there is none.
pub fn take_path(key: egui::Id) -> Option<PathBuf> {
    take::<Option<PathBuf>>(key).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    fn wait(key: egui::Id) {
        for _ in 0..200 {
            if !is_open(key) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("job never finished");
    }

    #[test]
    fn answer_comes_back_once() {
        let ctx = egui::Context::default();
        let key = egui::Id::unique("dialog-test-once");
        assert!(spawn(&ctx, key, || Some(PathBuf::from("a.cube"))));
        wait(key);
        assert_eq!(take_path(key), Some(PathBuf::from("a.cube")));
        assert_eq!(take_path(key), None);
    }

    #[test]
    fn second_open_while_open_is_ignored() {
        let ctx = egui::Context::default();
        let key = egui::Id::unique("dialog-test-busy");
        let (tx, rx) = mpsc::channel::<()>();
        assert!(spawn(&ctx, key, move || {
            let _ = rx.recv();
            1u32
        }));
        assert!(is_open(key));
        assert!(!spawn(&ctx, key, || 2u32));
        assert_eq!(take::<u32>(key), None, "nothing while open");
        tx.send(()).unwrap();
        wait(key);
        assert_eq!(take::<u32>(key), Some(1));
    }

    #[test]
    fn cancelled_is_none_and_keys_are_apart() {
        let ctx = egui::Context::default();
        let (a, b) = (egui::Id::unique("dialog-test-a"), egui::Id::unique("dialog-test-b"));
        spawn(&ctx, a, || None::<PathBuf>);
        spawn(&ctx, b, || Some(PathBuf::from("b")));
        wait(a);
        wait(b);
        assert_eq!(take_path(a), None);
        assert!(!is_open(a));
        assert_eq!(take_path(b), Some(PathBuf::from("b")));
    }

    /// No native dialog on the UI thread: outside this module, every call
    /// that shows one (`.pick_file()`, `.save_file()`…) sits in a worker
    /// (`spawn(` a few lines up). Passing `rfd::FileDialog::pick_file` to
    /// [`path`] is fine: that runs on the worker.
    #[test]
    fn no_dialog_on_the_ui_thread() {
        const SHOWS: [&str; 5] = [
            ".pick_file()",
            ".pick_files()",
            ".pick_folder()",
            ".pick_folders()",
            ".save_file()",
        ];
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut bad = Vec::new();
        let mut stack = vec![src];
        while let Some(dir) = stack.pop() {
            for e in std::fs::read_dir(&dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                    continue;
                }
                if p.extension().is_none_or(|x| x != "rs") || p.ends_with("app/dialog.rs") {
                    continue;
                }
                let text = std::fs::read_to_string(&p).unwrap();
                let lines: Vec<&str> = text.lines().collect();
                for (i, l) in lines.iter().enumerate() {
                    if !SHOWS.iter().any(|c| l.contains(c)) {
                        continue;
                    }
                    let near = &lines[i.saturating_sub(20)..=i];
                    let worker = near.iter().any(|l| l.contains("spawn("));
                    if !worker {
                        bad.push(format!("{}:{}", p.display(), i + 1));
                    }
                }
            }
        }
        assert!(
            bad.is_empty(),
            "file dialogs on the UI thread (use app::dialog):\n{}",
            bad.join("\n")
        );
    }
}

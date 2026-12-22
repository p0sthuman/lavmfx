//! Debug: `LAVMFX_PROFILE=1` times the sections of each UI frame and logs,
//! every 2 s, the frame time (avg / max) and each section's avg / max (ms).
//! `mark("name")` closes the section that ran since the previous mark.
//!
//! Always on: a watchdog thread logs when the UI thread stops reaching marks
//! for more than 2 s (a freeze), naming the last mark it passed, and logs
//! again when it moves on. And every step between two marks that takes over
//! [`HITCH_MS`] is a hitch: logged with its name (at most once per
//! [`HITCH_LOG_S`], with how many more there were) and counted for
//! [`hitches`]. The wait between frames isn't a step: an idle or minimised
//! window waits on purpose.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Last mark the UI thread passed, and when.
static LAST: Mutex<Option<(&'static str, Instant)>> = Mutex::new(None);

fn note(name: &'static str) {
    if let Ok(mut l) = LAST.lock() {
        *l = Some((name, Instant::now()));
    }
}

/// Start the freeze watchdog (once).
pub fn start_watchdog() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new().name("ui-watchdog".into()).spawn(|| {
            let mut reported: Option<(&'static str, Instant)> = None;
            loop {
                std::thread::sleep(Duration::from_millis(500));
                let Some((name, at)) = LAST.lock().ok().and_then(|l| *l) else {
                    continue;
                };
                let stalled = at.elapsed();
                match reported {
                    Some((n, t)) if n == name && t == at => {}
                    Some((n, t)) => {
                        log::warn!(
                            "watchdog: UI thread moved on after {:.1} s stuck after '{n}'",
                            (at - t).as_secs_f32()
                        );
                        reported = None;
                    }
                    None if stalled > Duration::from_secs(2) => {
                        log::warn!(
                            "watchdog: UI thread stuck for {:.1} s after '{name}' (in the step after that mark; normal while the window is minimized)",
                            stalled.as_secs_f32()
                        );
                        reported = Some((name, at));
                    }
                    None => {}
                }
            }
        });
    });
}

/// A step slower than this shows as a dropped frame or more.
pub const HITCH_MS: f64 = 50.0;

/// Hitches are logged at most this often (the rest are counted).
const HITCH_LOG_S: f32 = 5.0;

/// Hitches since the app started (for the REST overview / checks).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hitches {
    pub count: u64,
    /// The slowest step: its name and ms.
    pub worst: Option<(&'static str, f64)>,
}

static HITCHES: Mutex<Hitches> = Mutex::new(Hitches { count: 0, worst: None });

pub fn hitches() -> Hitches {
    HITCHES.lock().map(|h| h.clone()).unwrap_or_default()
}

/// Hitches not logged yet, and when the last log line was.
struct HitchLog {
    pending: u32,
    worst: Option<(&'static str, f64)>,
    logged: Option<Instant>,
}

fn hitch(log: &mut HitchLog, name: &'static str, ms: f64) {
    if let Ok(mut h) = HITCHES.lock() {
        h.count += 1;
        if h.worst.is_none_or(|(_, w)| ms > w) {
            h.worst = Some((name, ms));
        }
    }
    if log.worst.is_none_or(|(_, w)| ms > w) {
        log.worst = Some((name, ms));
    }
    log.pending += 1;
    flush_hitches(log);
}

fn flush_hitches(log: &mut HitchLog) {
    if log.pending == 0 || log.logged.is_some_and(|t| t.elapsed().as_secs_f32() < HITCH_LOG_S) {
        return;
    }
    if let Some((name, ms)) = log.worst.take() {
        let more = match log.pending - 1 {
            0 => String::new(),
            n => format!(" ({n} more since the last report)"),
        };
        log::warn!("hitch: '{name}' took {ms:.0} ms{more}");
    }
    log.pending = 0;
    log.logged = Some(Instant::now());
}

struct State {
    on: bool,
    /// The previous mark (or frame start) this frame, always kept.
    step: Option<Instant>,
    log: HitchLog,
    last: Option<Instant>,
    frame_start: Option<Instant>,
    /// name → (total ms, max ms, count)
    sections: HashMap<&'static str, (f64, f64, u32)>,
    frames: (f64, f64, u32),
    since: Instant,
}

thread_local! {
    static S: RefCell<State> = RefCell::new(State {
        on: std::env::var_os("LAVMFX_PROFILE").is_some(),
        step: None,
        log: HitchLog {
            pending: 0,
            worst: None,
            logged: None,
        },
        last: None,
        frame_start: None,
        sections: HashMap::new(),
        frames: (0.0, 0.0, 0),
        since: Instant::now(),
    });
}

/// Start of a frame (also ends the previous frame).
pub fn frame() {
    note("frame start");
    S.with_borrow_mut(|s| {
        let now = Instant::now();
        s.step = Some(now);
        flush_hitches(&mut s.log);
        if !s.on {
            return;
        }
        if let Some(f) = s.frame_start {
            let ms = (now - f).as_secs_f64() * 1000.0;
            s.frames.0 += ms;
            s.frames.1 = s.frames.1.max(ms);
            s.frames.2 += 1;
        }
        s.frame_start = Some(now);
        s.last = Some(now);
        if s.since.elapsed().as_secs_f32() >= 2.0 && s.frames.2 > 0 {
            let (t, m, n) = s.frames;
            // Cost per frame (sections that run every few frames are averaged
            // over all frames), most expensive first; max = worst single run.
            let mut v: Vec<_> = s
                .sections
                .iter()
                .map(|(k, &(st, m, _))| (*k, st / n as f64, m))
                .collect();
            v.sort_by(|a, b| b.1.total_cmp(&a.1));
            let top: Vec<String> = v
                .iter()
                .take(12)
                .map(|(k, a, m)| format!("{k} {a:.1}/{m:.1}"))
                .collect();
            log::warn!(
                "profile: frame avg {:.1} max {:.1} ms ({n} frames) | {}",
                t / n as f64,
                m,
                top.join(" · ")
            );
            s.sections.clear();
            s.frames = (0.0, 0.0, 0);
            s.since = Instant::now();
        }
    });
}

/// End of the section `name` (time since the previous mark / frame start).
pub fn mark(name: &'static str) {
    note(name);
    S.with_borrow_mut(|s| {
        let now = Instant::now();
        if let Some(t) = s.step.replace(now) {
            let ms = (now - t).as_secs_f64() * 1000.0;
            if ms > HITCH_MS {
                hitch(&mut s.log, name, ms);
            }
        }
        if !s.on {
            return;
        }
        if let Some(l) = s.last {
            let ms = (now - l).as_secs_f64() * 1000.0;
            let e = s.sections.entry(name).or_insert((0.0, 0.0, 0));
            e.0 += ms;
            e.1 = e.1.max(ms);
            e.2 += 1;
        }
        s.last = Some(now);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hitches_are_counted_and_logged_sparingly() {
        let mut log = HitchLog {
            pending: 0,
            worst: None,
            logged: None,
        };
        let before = hitches().count;
        hitch(&mut log, "a", 60.0);
        assert_eq!(log.pending, 0, "the first one is logged at once");
        assert!(log.logged.is_some());
        hitch(&mut log, "b", 190.0);
        hitch(&mut log, "c", 70.0);
        assert_eq!(log.pending, 2, "the next ones wait for the next report");
        assert_eq!(log.worst, Some(("b", 190.0)));
        log.logged = Some(Instant::now() - std::time::Duration::from_secs(6));
        flush_hitches(&mut log);
        assert_eq!((log.pending, log.worst), (0, None));
        // Other tests may count hitches too (the counter is global).
        let h = hitches();
        assert!(h.count >= before + 3);
        assert!(h.worst.is_some_and(|(_, ms)| ms >= 190.0));
    }
}

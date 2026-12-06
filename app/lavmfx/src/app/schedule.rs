//! Preferences › Schedule: once a second the entries are checked against
//! the clock ([`lavmfx_core::schedule::Checker`]); a due one opens a
//! composition, launches a column or stops everything. What fired goes to
//! the log file and to the list on the Schedule page.

use std::collections::VecDeque;
use std::time::Instant;

use lavmfx_core::schedule::{Action, Checker};

use super::LavmfxApp;

/// Lines kept for the Schedule page.
const LOG_LINES: usize = 50;

#[derive(Default)]
pub struct Scheduler {
    checker: Checker,
    polled: Option<Instant>,
    /// What fired, newest last.
    pub log: VecDeque<String>,
}

impl LavmfxApp {
    pub(super) fn tick_schedule(&mut self) {
        if self.schedule.polled.is_some_and(|t| t.elapsed().as_millis() < 1000) {
            return;
        }
        self.schedule.polled = Some(Instant::now());
        let entries = self.prefs.schedule.clone();
        for i in self.schedule.checker.poll(&entries) {
            let action = &entries[i].action;
            let result = self.run_scheduled(action);
            let line = format!(
                "{} · {} · {}",
                self.schedule.checker.now_text(),
                action.describe(),
                result.err().as_deref().unwrap_or("done")
            );
            log::info!("schedule: {line}");
            self.schedule.log.push_back(line);
            while self.schedule.log.len() > LOG_LINES {
                self.schedule.log.pop_front();
            }
        }
        // For the Schedule page: when each entry fires next, and the log.
        if self.prefs_win.open {
            self.prefs_win.schedule_next = entries.iter().map(|e| self.schedule.checker.next_text(e)).collect();
            self.prefs_win.schedule_log = self.schedule.log.iter().rev().cloned().collect();
        }
    }

    /// Do a scheduled action; Err with what went wrong.
    fn run_scheduled(&mut self, action: &Action) -> Result<(), String> {
        match action {
            Action::Open { path } => {
                let p = std::path::Path::new(path);
                if !p.is_file() {
                    return Err(format!("failed: no file {path}"));
                }
                self.load(p);
                Ok(())
            }
            Action::Column { column } => {
                let ci = column.saturating_sub(1);
                if *column == 0 || ci >= self.comp.columns.len() {
                    return Err(format!("failed: no column {column}"));
                }
                self.launch_column(ci);
                Ok(())
            }
            Action::Stop => {
                self.stop_all();
                Ok(())
            }
        }
    }
}

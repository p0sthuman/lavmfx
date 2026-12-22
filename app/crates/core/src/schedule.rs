//! Scheduled playback: entries that fire at a local time on chosen weekdays
//! and open a composition, launch a column or stop everything.
//!
//! Times are wall-clock times in the computer's time zone. On a daylight
//! saving change a time that doesn't exist that day (clocks jump forward
//! over it) fires right after the jump, at the same distance past it; a time
//! that happens twice (clocks go back) fires once, the first time.

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

/// An entry due longer ago than this (the computer slept, the app was busy)
/// is skipped instead of firing late.
pub const MISSED_GRACE_SECS: i64 = 60;

/// Weekday names, Monday first (the order of [`Entry::days`]).
pub const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum Action {
    /// Open this composition file.
    Open { path: String },
    /// Launch column `column` (1-based, as in OSC / REST addresses).
    Column { column: usize },
    /// Stop every layer.
    #[default]
    Stop,
}

impl Action {
    pub const KINDS: [&str; 3] = ["Open composition", "Launch column", "Stop all"];

    pub fn kind(&self) -> usize {
        match self {
            Action::Open { .. } => 0,
            Action::Column { .. } => 1,
            Action::Stop => 2,
        }
    }

    /// The same action turned into kind `k` (keeping nothing of the old one).
    pub fn with_kind(&self, k: usize) -> Action {
        if k == self.kind() {
            return self.clone();
        }
        match k {
            0 => Action::Open { path: String::new() },
            1 => Action::Column { column: 1 },
            _ => Action::Stop,
        }
    }

    /// For the log and the list: "open show.lavmfx", "column 3", "stop".
    pub fn describe(&self) -> String {
        match self {
            Action::Open { path } => {
                let name = std::path::Path::new(path)
                    .file_name()
                    .map_or_else(|| path.clone(), |n| n.to_string_lossy().into_owned());
                format!("open {name}")
            }
            Action::Column { column } => format!("launch column {column}"),
            Action::Stop => "stop all".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub enabled: bool,
    pub hour: u8,
    pub minute: u8,
    /// Monday first; no day ticked = never.
    pub days: [bool; 7],
    pub action: Action,
    /// A label (an imported calendar event's title).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Only on this date ("YYYY-MM-DD", local); the weekdays don't count then.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    /// Not before this date ("YYYY-MM-DD", local, inclusive).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// Not after this date ("YYYY-MM-DD", local, inclusive).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
}

impl Default for Entry {
    fn default() -> Self {
        Self {
            enabled: true,
            hour: 20,
            minute: 0,
            days: [true; 7],
            action: Action::Stop,
            name: String::new(),
            date: None,
            from: None,
            until: None,
        }
    }
}

impl Entry {
    /// "20:00 Mon–Fri" style summary of when it fires.
    pub fn when(&self) -> String {
        if let Some(d) = &self.date {
            return format!("{:02}:{:02} on {d}", self.hour.min(23), self.minute.min(59));
        }
        let days = match self.days {
            [true, true, true, true, true, true, true] => "every day".to_owned(),
            [true, true, true, true, true, false, false] => "Mon–Fri".to_owned(),
            [false, false, false, false, false, true, true] => "Sat, Sun".to_owned(),
            d if !d.contains(&true) => "never".to_owned(),
            d => WEEKDAYS
                .iter()
                .zip(d)
                .filter(|(_, on)| *on)
                .map(|(n, _)| *n)
                .collect::<Vec<_>>()
                .join(", "),
        };
        format!("{:02}:{:02} {days}", self.hour.min(23), self.minute.min(59))
    }
}

/// When `e` next fires after `after` (strictly later), in time zone `tz`.
pub fn next_due(e: &Entry, after: Timestamp, tz: &TimeZone) -> Option<Timestamp> {
    if !e.enabled {
        return None;
    }
    // Gap: shifted past the jump; fold: the first of the two.
    let at = |date: Date| {
        let dt = date.at(e.hour.min(23) as i8, e.minute.min(59) as i8, 0, 0);
        tz.to_ambiguous_timestamp(dt).compatible().ok().filter(|ts| *ts > after)
    };
    if let Some(d) = &e.date {
        return at(d.parse().ok()?);
    }
    if !e.days.contains(&true) {
        return None;
    }
    let parse = |d: &Option<String>| -> Result<Option<Date>, ()> {
        d.as_deref().map(|s| s.parse::<Date>().map_err(|_| ())).transpose()
    };
    let (from, until) = (parse(&e.from).ok()?, parse(&e.until).ok()?);
    let mut date: Date = after.to_zoned_datetime(tz.clone()).date();
    // From the day before (a jumped time may land after midnight) to 8 days on.
    date = date.yesterday().ok()?;
    if let Some(f) = from {
        date = date.max(f);
    }
    for _ in 0..10 {
        if until.is_some_and(|u| date > u) {
            return None;
        }
        if e.days[date.weekday().to_monday_zero_offset() as usize]
            && let Some(ts) = at(date)
        {
            return Some(ts);
        }
        date = date.tomorrow().ok()?;
    }
    None
}

/// Entries that came due in (`last`, `now`], skipping ones missed by more
/// than [`MISSED_GRACE_SECS`]. Call about once a second with the previous
/// call's `now` as `last`.
pub fn due(entries: &[Entry], last: Timestamp, now: Timestamp, tz: &TimeZone) -> Vec<usize> {
    entries
        .iter()
        .enumerate()
        .filter(|(_, e)| {
            next_due(e, last, tz).is_some_and(|t| t <= now && now.as_second() - t.as_second() <= MISSED_GRACE_SECS)
        })
        .map(|(i, _)| i)
        .collect()
}

/// Re-read the system time zone this often (the user may change it while the app runs).
const TZ_REFRESH: std::time::Duration = std::time::Duration::from_secs(600);

/// Watches the clock for the app: [`Checker::poll`] about once a second.
pub struct Checker {
    last: Option<Timestamp>,
    tz: TimeZone,
    tz_read: std::time::Instant,
}

impl Default for Checker {
    fn default() -> Self {
        Self {
            last: None,
            tz: TimeZone::system(),
            tz_read: std::time::Instant::now(),
        }
    }
}

impl Checker {
    /// Entries due since the last poll (none on the first: what was due
    /// before the app started doesn't fire).
    pub fn poll(&mut self, entries: &[Entry]) -> Vec<usize> {
        if self.tz_read.elapsed() >= TZ_REFRESH {
            self.tz = TimeZone::system();
            self.tz_read = std::time::Instant::now();
        }
        let now = Timestamp::now();
        let fired = match self.last {
            Some(last) if now > last => due(entries, last, now, &self.tz),
            _ => Vec::new(),
        };
        if self.last.is_none_or(|l| now > l) {
            self.last = Some(now);
        }
        fired
    }

    /// When `e` fires next, local time ("Mon 07 Dec 20:00"), if ever.
    pub fn next_text(&self, e: &Entry) -> Option<String> {
        let t = next_due(e, self.last.unwrap_or_else(Timestamp::now), &self.tz)?;
        Some(
            t.to_zoned_datetime(self.tz.clone())
                .strftime("%a %d %b %H:%M")
                .to_string(),
        )
    }

    /// Local date and time now, for the log ("2026-12-06 20:00:01").
    pub fn now_text(&self) -> String {
        Timestamp::now()
            .to_zoned_datetime(self.tz.clone())
            .strftime("%Y-%m-%d %H:%M:%S")
            .to_string()
    }
}

/// Local time of day in seconds (timecode out).
pub fn seconds_of_day() -> f64 {
    let t = Timestamp::now().to_zoned_datetime(TimeZone::system()).time();
    (t.hour() as f64 * 60.0 + t.minute() as f64) * 60.0 + t.second() as f64 + t.subsec_nanosecond() as f64 * 1e-9
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Central Europe with its daylight saving rules (same on every machine,
    /// unlike the system zone): summer time from the last Sunday of March
    /// 02:00 to the last Sunday of October 03:00.
    fn cet() -> TimeZone {
        TimeZone::posix("CET-1CEST,M3.5.0,M10.5.0/3").unwrap()
    }

    fn at(tz: &TimeZone, y: i16, mo: i8, d: i8, h: i8, mi: i8) -> Timestamp {
        tz.to_ambiguous_timestamp(Date::new(y, mo, d).unwrap().at(h, mi, 0, 0))
            .compatible()
            .unwrap()
    }

    fn local(tz: &TimeZone, t: Timestamp) -> String {
        t.to_zoned_datetime(tz.clone())
            .strftime("%a %Y-%m-%d %H:%M %Z")
            .to_string()
    }

    fn entry(hour: u8, minute: u8, days: [bool; 7]) -> Entry {
        Entry {
            hour,
            minute,
            days,
            ..Default::default()
        }
    }

    #[test]
    fn next_due_follows_time_and_weekdays() {
        let tz = cet();
        // 2026-12-07 is a Monday.
        let mon_noon = at(&tz, 2026, 12, 7, 12, 0);
        let daily = entry(20, 30, [true; 7]);
        assert_eq!(
            local(&tz, next_due(&daily, mon_noon, &tz).unwrap()),
            "Mon 2026-12-07 20:30 CET"
        );
        let late = at(&tz, 2026, 12, 7, 21, 0);
        assert_eq!(
            local(&tz, next_due(&daily, late, &tz).unwrap()),
            "Tue 2026-12-08 20:30 CET"
        );
        // Exactly at the time: the next one (it already fired).
        let exact = at(&tz, 2026, 12, 7, 20, 30);
        assert_eq!(
            local(&tz, next_due(&daily, exact, &tz).unwrap()),
            "Tue 2026-12-08 20:30 CET"
        );
        let weekend = entry(9, 0, [false, false, false, false, false, true, true]);
        assert_eq!(
            local(&tz, next_due(&weekend, mon_noon, &tz).unwrap()),
            "Sat 2026-12-12 09:00 CET"
        );
        let mondays = entry(8, 0, [true, false, false, false, false, false, false]);
        assert_eq!(
            local(&tz, next_due(&mondays, mon_noon, &tz).unwrap()),
            "Mon 2026-12-14 08:00 CET",
            "a full week on"
        );
        assert_eq!(next_due(&entry(8, 0, [false; 7]), mon_noon, &tz), None);
        let off = Entry {
            enabled: false,
            ..daily.clone()
        };
        assert_eq!(next_due(&off, mon_noon, &tz), None);
    }

    #[test]
    fn daylight_saving_gap_and_fold() {
        let tz = cet();
        // 2027-03-28: clocks jump 02:00 → 03:00. 02:30 doesn't exist: fires at 03:30 CEST.
        let e = entry(2, 30, [true; 7]);
        let sat = at(&tz, 2027, 3, 27, 12, 0);
        let t = next_due(&e, sat, &tz).unwrap();
        assert_eq!(local(&tz, t), "Sun 2027-03-28 03:30 CEST");
        assert_eq!(t.as_second() - at(&tz, 2027, 3, 28, 1, 30).as_second(), 3600);
        // ...and the next day it's 02:30 again.
        assert_eq!(local(&tz, next_due(&e, t, &tz).unwrap()), "Mon 2027-03-29 02:30 CEST");
        // 2027-10-31: clocks go back 03:00 → 02:00. 02:30 happens twice: fires once, the first.
        let sat = at(&tz, 2027, 10, 30, 12, 0);
        let first = next_due(&e, sat, &tz).unwrap();
        assert_eq!(local(&tz, first), "Sun 2027-10-31 02:30 CEST");
        let again = next_due(&e, first, &tz).unwrap();
        assert_eq!(
            local(&tz, again),
            "Mon 2027-11-01 02:30 CET",
            "not at 02:30 CET the same night"
        );
        // A day across the change is 25 h long; 20:00 stays 20:00 local.
        let ev = entry(20, 0, [true; 7]);
        let a = next_due(&ev, sat, &tz).unwrap();
        let b = next_due(&ev, a, &tz).unwrap();
        assert_eq!(b.as_second() - a.as_second(), 25 * 3600);
        assert_eq!(local(&tz, b), "Sun 2027-10-31 20:00 CET");
    }

    #[test]
    fn due_fires_once_and_skips_stale() {
        let tz = cet();
        let list = vec![
            entry(20, 0, [true; 7]),
            Entry {
                action: Action::Column { column: 2 },
                ..entry(20, 0, [true; 7])
            },
            entry(21, 0, [true; 7]),
        ];
        let t = at(&tz, 2026, 12, 7, 20, 0);
        let before = Timestamp::from_second(t.as_second() - 1).unwrap();
        assert_eq!(due(&list, before, t, &tz), [0, 1]);
        let after = Timestamp::from_second(t.as_second() + 1).unwrap();
        assert!(due(&list, t, after, &tz).is_empty(), "already fired");
        // Slept from 19:00 to 20:05: missed by 5 minutes, skipped.
        let slept = at(&tz, 2026, 12, 7, 19, 0);
        let woke = at(&tz, 2026, 12, 7, 20, 5);
        assert!(due(&list, slept, woke, &tz).is_empty());
        // A second late (a slow frame): still fires.
        let late = Timestamp::from_second(t.as_second() + 2).unwrap();
        assert_eq!(due(&list, before, late, &tz), [0, 1]);
    }

    #[test]
    fn one_date_and_until() {
        let tz = cet();
        let mon_noon = at(&tz, 2026, 12, 7, 12, 0);
        let once = Entry {
            date: Some("2026-12-24".into()),
            ..entry(18, 0, [false; 7])
        };
        let t = next_due(&once, mon_noon, &tz).unwrap();
        assert_eq!(
            local(&tz, t),
            "Thu 2026-12-24 18:00 CET",
            "weeks ahead, weekdays ignored"
        );
        assert_eq!(next_due(&once, t, &tz), None, "only once");
        assert_eq!(once.when(), "18:00 on 2026-12-24");
        let until = Entry {
            until: Some("2026-12-09".into()),
            ..entry(20, 0, [true; 7])
        };
        let wed = at(&tz, 2026, 12, 9, 12, 0);
        assert_eq!(
            local(&tz, next_due(&until, wed, &tz).unwrap()),
            "Wed 2026-12-09 20:00 CET"
        );
        let wed_late = at(&tz, 2026, 12, 9, 21, 0);
        assert_eq!(next_due(&until, wed_late, &tz), None, "past the last day");
        let from = Entry {
            from: Some("2027-01-04".into()),
            ..entry(20, 0, [true, false, false, false, false, false, false])
        };
        assert_eq!(
            local(&tz, next_due(&from, mon_noon, &tz).unwrap()),
            "Mon 2027-01-04 20:00 CET",
            "starts weeks later"
        );
        let bad = Entry {
            date: Some("soon".into()),
            ..entry(20, 0, [true; 7])
        };
        assert_eq!(next_due(&bad, mon_noon, &tz), None);
    }

    #[test]
    fn entries_load_save_and_describe() {
        let e = Entry {
            action: Action::Open {
                path: "/shows/opening.lavmfx".into(),
            },
            ..entry(19, 5, [true, true, true, true, true, false, false])
        };
        let back: Entry = serde_json::from_str(&serde_json::to_string(&e).unwrap()).unwrap();
        assert_eq!(back, e);
        assert_eq!(e.when(), "19:05 Mon–Fri");
        assert_eq!(e.action.describe(), "open opening.lavmfx");
        assert_eq!(
            entry(7, 0, [false, true, false, true, false, false, false]).when(),
            "07:00 Tue, Thu"
        );
        assert_eq!(Action::Stop.with_kind(1), Action::Column { column: 1 });
        let old: Entry = serde_json::from_str("{}").unwrap();
        assert_eq!(old, Entry::default());
    }
}

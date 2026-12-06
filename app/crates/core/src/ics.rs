//! Calendar (.ics) import for the schedule: each event becomes a
//! [`schedule::Entry`]. Its title says what to do: "Stop", "Column 3" or
//! "Open /shows/evening.lavmfx" (or just a composition path); the
//! description and location are tried when the title doesn't say.
//!
//! Read: one-off events and repeating ones with `FREQ=DAILY` / `WEEKLY`,
//! `BYDAY`, `UNTIL` and `COUNT`. Start times in UTC, with a `TZID` or
//! floating are turned into this computer's local time. Not read (reported
//! as skipped): all-day events, other repeat rules (monthly, every second
//! week…), cancelled events, exceptions (`EXDATE`, `RECURRENCE-ID`).

use jiff::Timestamp;
use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;

use crate::schedule::{Action, Entry, WEEKDAYS};

#[derive(Debug, Default, PartialEq)]
pub struct Import {
    pub entries: Vec<Entry>,
    /// "Event title: why it was skipped".
    pub skipped: Vec<String>,
}

/// Events in `text` (an .ics file) as schedule entries in time zone `tz`;
/// events wholly before `now` are left out.
pub fn import(text: &str, tz: &TimeZone, now: Timestamp) -> Import {
    let mut out = Import::default();
    let mut event: Option<Vec<Prop>> = None;
    for line in unfold(text) {
        let Some(p) = Prop::parse(&line) else { continue };
        match (p.name.as_str(), p.value.to_ascii_uppercase().as_str()) {
            ("BEGIN", "VEVENT") => event = Some(Vec::new()),
            ("END", "VEVENT") => {
                if let Some(props) = event.take() {
                    match to_entry(&props, tz, now) {
                        Ok(Some(e)) => out.entries.push(e),
                        Ok(None) => {}
                        Err(why) => {
                            let title = get(&props, "SUMMARY").map_or("(no title)".to_owned(), |p| p.text());
                            out.skipped.push(format!("{title}: {why}"));
                        }
                    }
                }
            }
            _ => {
                if let Some(props) = &mut event {
                    props.push(p);
                }
            }
        }
    }
    out
}

/// [`import`] in this computer's time zone, as of now.
pub fn import_local(text: &str) -> Import {
    import(text, &TimeZone::system(), Timestamp::now())
}

/// What a title / description asks for.
pub fn parse_action(text: &str) -> Option<Action> {
    let t = text.trim();
    let lower = t.to_ascii_lowercase();
    if matches!(lower.as_str(), "stop" | "stop all") {
        return Some(Action::Stop);
    }
    for prefix in ["launch column", "column", "col"] {
        if let Some(n) = lower.strip_prefix(prefix)
            && let Ok(column) = n.trim().parse::<usize>()
            && column > 0
        {
            return Some(Action::Column { column });
        }
    }
    if lower.starts_with("open ") {
        return Some(Action::Open {
            path: t[5..].trim().to_owned(),
        });
    }
    let is_comp = [".lavmfx", ".avc"].iter().any(|ext| lower.ends_with(ext));
    is_comp.then(|| Action::Open { path: t.to_owned() })
}

/// One content line: name, parameters, value (still escaped).
#[derive(Debug, Clone)]
struct Prop {
    name: String,
    params: Vec<(String, String)>,
    value: String,
}

impl Prop {
    fn parse(line: &str) -> Option<Prop> {
        // The value starts at the first ':' outside a quoted parameter value.
        let mut quoted = false;
        let colon = line.char_indices().find_map(|(i, c)| match c {
            '"' => {
                quoted = !quoted;
                None
            }
            ':' if !quoted => Some(i),
            _ => None,
        })?;
        let (head, value) = (&line[..colon], &line[colon + 1..]);
        let mut parts = head.split(';');
        let name = parts.next()?.trim().to_ascii_uppercase();
        let params = parts
            .filter_map(|p| {
                let (k, v) = p.split_once('=')?;
                Some((k.trim().to_ascii_uppercase(), v.trim().trim_matches('"').to_owned()))
            })
            .collect();
        Some(Prop {
            name,
            params,
            value: value.to_owned(),
        })
    }

    fn param(&self, key: &str) -> Option<&str> {
        self.params.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    /// The value as text (escapes undone).
    fn text(&self) -> String {
        let mut out = String::with_capacity(self.value.len());
        let mut chars = self.value.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('n' | 'N') => out.push('\n'),
                    Some(o) => out.push(o),
                    None => {}
                }
            } else {
                out.push(c);
            }
        }
        out
    }
}

/// Lines with folded continuations (a leading space or tab) joined.
fn unfold(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for raw in text.lines() {
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        match (raw.strip_prefix([' ', '\t']), lines.last_mut()) {
            (Some(rest), Some(last)) => last.push_str(rest),
            _ if raw.trim().is_empty() => {}
            _ => lines.push(raw.to_owned()),
        }
    }
    lines
}

fn get<'a>(props: &'a [Prop], name: &str) -> Option<&'a Prop> {
    props.iter().find(|p| p.name == name)
}

/// "20261207T200000" → civil date-time (seconds kept); None for a date alone.
fn civil(v: &str) -> Option<DateTime> {
    let v = v.trim().trim_end_matches(['Z', 'z']);
    let (d, t) = v.split_once(['T', 't'])?;
    let num = |s: &str| s.parse::<i16>().ok();
    if d.len() != 8 || t.len() < 4 {
        return None;
    }
    let date = Date::new(num(&d[..4])?, num(&d[4..6])? as i8, num(&d[6..8])? as i8).ok()?;
    let sec = if t.len() >= 6 { num(&t[4..6])? } else { 0 };
    Some(date.at(num(&t[..2])? as i8, num(&t[2..4])? as i8, sec.min(59) as i8, 0))
}

fn date_only(v: &str) -> Option<Date> {
    let d = v.trim();
    let num = |s: &str| s.parse::<i16>().ok();
    if d.len() < 8 {
        return None;
    }
    Date::new(num(&d[..4])?, num(&d[4..6])? as i8, num(&d[6..8])? as i8).ok()
}

/// A DTSTART / UNTIL value as an instant: UTC ("…Z"), in its TZID, or
/// floating (local). An unknown TZID counts as local.
fn instant(value: &str, tzid: Option<&str>, local: &TimeZone) -> Option<Timestamp> {
    let dt = civil(value)?;
    let zone = if value.trim().ends_with(['Z', 'z']) {
        TimeZone::UTC
    } else {
        tzid.and_then(|id| TimeZone::get(id).ok())
            .unwrap_or_else(|| local.clone())
    };
    zone.to_ambiguous_timestamp(dt).compatible().ok()
}

fn to_entry(props: &[Prop], tz: &TimeZone, now: Timestamp) -> Result<Option<Entry>, String> {
    if get(props, "STATUS").is_some_and(|s| s.value.eq_ignore_ascii_case("CANCELLED")) {
        return Err("cancelled".into());
    }
    if get(props, "RECURRENCE-ID").is_some() {
        return Err("a changed occurrence of a repeating event (not read)".into());
    }
    let title = get(props, "SUMMARY").map(Prop::text).unwrap_or_default();
    let action = ["SUMMARY", "DESCRIPTION", "LOCATION"]
        .iter()
        .filter_map(|n| get(props, n))
        .find_map(|p| parse_action(&p.text()))
        .ok_or("no action in its title (write Stop, Column 3 or Open /path/show.lavmfx)")?;
    let start = get(props, "DTSTART").ok_or("no start time")?;
    if start.param("VALUE").is_some_and(|v| v.eq_ignore_ascii_case("DATE")) || civil(&start.value).is_none() {
        return Err("all-day event (needs a start time)".into());
    }
    let t = instant(&start.value, start.param("TZID"), tz).ok_or("start time not readable")?;
    let local = t.to_zoned_datetime(tz.clone());
    let (date, hour, minute) = (local.date(), local.hour() as u8, local.minute() as u8);
    let mut e = Entry {
        hour,
        minute,
        days: [false; 7],
        action,
        name: title,
        ..Default::default()
    };
    let Some(rule) = get(props, "RRULE") else {
        if t <= now {
            return Ok(None); // already over
        }
        e.date = Some(date.to_string());
        return Ok(Some(e));
    };
    let parts: Vec<(String, String)> = rule
        .value
        .split(';')
        .filter_map(|p| p.split_once('='))
        .map(|(k, v)| (k.trim().to_ascii_uppercase(), v.trim().to_ascii_uppercase()))
        .collect();
    let part = |k: &str| parts.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    let freq = part("FREQ").unwrap_or("");
    if part("INTERVAL").is_some_and(|i| i != "1") {
        return Err(format!(
            "repeats every {} periods (only every day / week is read)",
            part("INTERVAL").unwrap_or("")
        ));
    }
    match freq {
        "DAILY" => e.days = [true; 7],
        "WEEKLY" => e.days[date.weekday().to_monday_zero_offset() as usize] = true,
        f => {
            return Err(format!(
                "repeats {} (only daily / weekly is read)",
                f.to_ascii_lowercase()
            ));
        }
    }
    if let Some(by) = part("BYDAY") {
        let mut days = [false; 7];
        for d in by.split(',') {
            // Ordinals ("1MO") only mean something for monthly rules.
            let code = d.trim_start_matches(|c: char| c == '+' || c == '-' || c.is_ascii_digit());
            let i = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"]
                .iter()
                .position(|n| *n == code)
                .ok_or_else(|| format!("unknown day {d}"))?;
            days[i] = true;
        }
        e.days = days;
    }
    if get(props, "EXDATE").is_some() {
        // Still imported; the left-out dates aren't.
        e.name = format!("{} (without its exceptions)", e.name);
    }
    e.from = Some(date.to_string());
    let until = if let Some(u) = part("UNTIL") {
        let d = match instant(u, start.param("TZID"), tz) {
            Some(ts) => ts.to_zoned_datetime(tz.clone()).date(),
            None => date_only(u).ok_or("UNTIL not readable")?,
        };
        Some(d)
    } else if let Some(c) = part("COUNT") {
        let n: usize = c.parse().map_err(|_| "COUNT not readable")?;
        last_of(&e, date, n)
    } else {
        None
    };
    if let Some(u) = until {
        let end = u.at(23, 59, 59, 0);
        if tz.to_ambiguous_timestamp(end).compatible().is_ok_and(|ts| ts <= now) {
            return Ok(None); // the series is over
        }
        e.until = Some(u.to_string());
    }
    if !e.days.contains(&true) {
        return Err("repeats on no day".into());
    }
    Ok(Some(e))
}

/// Date of the `n`th occurrence from `start` on `e`'s weekdays.
fn last_of(e: &Entry, start: Date, n: usize) -> Option<Date> {
    if n == 0 || !e.days.contains(&true) {
        return None;
    }
    let mut d = start;
    let mut seen = 0;
    loop {
        if e.days[d.weekday().to_monday_zero_offset() as usize] {
            seen += 1;
            if seen == n {
                return Some(d);
            }
        }
        d = d.tomorrow().ok()?;
    }
}

/// "Fri, Sat" for a summary line (unused days left out).
pub fn days_text(days: &[bool; 7]) -> String {
    WEEKDAYS
        .iter()
        .zip(days)
        .filter(|(_, on)| **on)
        .map(|(n, _)| *n)
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cet() -> TimeZone {
        TimeZone::posix("CET-1CEST,M3.5.0,M10.5.0/3").unwrap()
    }

    /// Monday 2026-12-07, noon CET.
    fn now() -> Timestamp {
        cet()
            .to_ambiguous_timestamp(Date::new(2026, 12, 7).unwrap().at(12, 0, 0, 0))
            .compatible()
            .unwrap()
    }

    fn cal(events: &str) -> String {
        format!(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//test//test//EN\r\n{}END:VCALENDAR\r\n",
            events.replace('\n', "\r\n")
        )
    }

    #[test]
    fn one_off_and_weekly_events() {
        let text = cal("BEGIN:VEVENT
UID:1
SUMMARY:Open /shows/new year.lavmfx
DTSTART:20261231T230000Z
END:VEVENT
BEGIN:VEVENT
UID:2
SUMMARY:Column 3
DTSTART;TZID=Europe/London:20261211T190000
RRULE:FREQ=WEEKLY;BYDAY=FR,SA
END:VEVENT
BEGIN:VEVENT
UID:3
SUMMARY:Stop
DTSTART:20261208T020000
RRULE:FREQ=DAILY;COUNT=3
END:VEVENT
");
        let r = import(&text, &cet(), now());
        assert!(r.skipped.is_empty(), "{:?}", r.skipped);
        assert_eq!(r.entries.len(), 3);
        let a = &r.entries[0];
        // 23:00 UTC = midnight in Central Europe, the next day.
        assert_eq!((a.hour, a.minute, a.date.as_deref()), (0, 0, Some("2027-01-01")));
        assert_eq!(
            a.action,
            Action::Open {
                path: "/shows/new year.lavmfx".into()
            }
        );
        let b = &r.entries[1];
        assert_eq!((b.hour, b.minute), (20, 0), "19:00 London = 20:00 here");
        assert_eq!(days_text(&b.days), "Fri, Sat");
        assert_eq!((b.from.as_deref(), b.until.as_deref()), (Some("2026-12-11"), None));
        assert_eq!(b.action, Action::Column { column: 3 });
        let c = &r.entries[2];
        assert_eq!(
            (c.hour, c.minute, c.action.clone()),
            (2, 0, Action::Stop),
            "floating = local"
        );
        assert_eq!(c.days, [true; 7]);
        assert_eq!(
            (c.from.as_deref(), c.until.as_deref()),
            (Some("2026-12-08"), Some("2026-12-10"))
        );
        // The entries fire as the calendar says.
        let first = crate::schedule::next_due(b, now(), &cet()).unwrap();
        assert_eq!(
            first.to_zoned_datetime(cet()).strftime("%a %Y-%m-%d %H:%M").to_string(),
            "Fri 2026-12-11 20:00"
        );
    }

    #[test]
    fn folded_lines_escapes_and_params() {
        let text = cal("BEGIN:VEVENT
SUMMARY;LANGUAGE=en:Open /shows/a\\, b
 \\; c.lavmfx
DESCRIPTION:ignored
DTSTART;TZID=\"Europe/Berlin\":20261220T183000
END:VEVENT
");
        let r = import(&text, &cet(), now());
        assert_eq!(r.entries.len(), 1, "{:?}", r.skipped);
        assert_eq!(
            r.entries[0].action,
            Action::Open {
                path: "/shows/a, b; c.lavmfx".into()
            }
        );
        assert_eq!(r.entries[0].name, "Open /shows/a, b; c.lavmfx");
        assert_eq!((r.entries[0].hour, r.entries[0].minute), (18, 30));
    }

    #[test]
    fn action_from_description_and_skips() {
        let text = cal("BEGIN:VEVENT
SUMMARY:Club night
DESCRIPTION:column 2
DTSTART:20261212T220000
END:VEVENT
BEGIN:VEVENT
SUMMARY:Dentist
DTSTART:20261212T090000
END:VEVENT
BEGIN:VEVENT
SUMMARY:Stop
DTSTART;VALUE=DATE:20261224
END:VEVENT
BEGIN:VEVENT
SUMMARY:Stop
DTSTART:20261201T090000
RRULE:FREQ=MONTHLY;BYDAY=1MO
END:VEVENT
BEGIN:VEVENT
SUMMARY:Stop
DTSTART:20261201T090000
RRULE:FREQ=WEEKLY;INTERVAL=2
END:VEVENT
BEGIN:VEVENT
SUMMARY:Stop
STATUS:CANCELLED
DTSTART:20261212T090000
END:VEVENT
BEGIN:VEVENT
SUMMARY:Stop
DTSTART:20261201T090000
END:VEVENT
BEGIN:VEVENT
SUMMARY:Stop
DTSTART:20261101T090000
RRULE:FREQ=DAILY;UNTIL=20261130T090000Z
END:VEVENT
");
        let r = import(&text, &cet(), now());
        assert_eq!(r.entries.len(), 1, "only the club night; past events left out quietly");
        assert_eq!(r.entries[0].name, "Club night");
        assert_eq!(r.entries[0].action, Action::Column { column: 2 });
        let why: Vec<&str> = r.skipped.iter().map(|s| s.split_once(": ").unwrap().1).collect();
        assert_eq!(why.len(), 5, "{:?}", r.skipped);
        assert!(why[0].starts_with("no action"));
        assert!(why[1].starts_with("all-day"));
        assert!(why[2].contains("monthly"));
        assert!(why[3].contains("every 2"));
        assert_eq!(why[4], "cancelled");
        assert!(r.skipped[0].starts_with("Dentist: "));
    }

    #[test]
    fn actions_from_text() {
        assert_eq!(parse_action(" stop all "), Some(Action::Stop));
        assert_eq!(parse_action("Launch Column 12"), Some(Action::Column { column: 12 }));
        assert_eq!(parse_action("col 1"), Some(Action::Column { column: 1 }));
        assert_eq!(parse_action("column 0"), None);
        assert_eq!(
            parse_action("C:\\Shows\\Opening.AVC"),
            Some(Action::Open {
                path: "C:\\Shows\\Opening.AVC".into()
            })
        );
        assert_eq!(parse_action("Lunch"), None);
        assert_eq!(import("not a calendar", &cet(), now()), Import::default());
    }
}

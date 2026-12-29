//! Calendar events from linked calendars (`AppState::agenda`;
//! `App::calendar_events` is where they go in): what an event is, which links
//! may be opened, and the days that are read. The person's own events, and
//! what the Today page draws of a day, are in `planner`.
use crate::datetime::{civil_from_days, days_from_civil, weekday_from_days};
use serde::Deserialize;

/// The page's month grid: six weeks.
pub const GRID_DAYS: i64 = 42;
/// How far a calendar is read ahead of today, today included.
pub const ASK_DAYS: u32 = GRID_DAYS as u32;

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Event {
    pub title: String,
    /// "YYYY-MM-DD HH:MM" in the PC's zone; "YYYY-MM-DD" when `all_day`
    /// (the end is then the day after the last one).
    pub start: String,
    pub end: String,
    #[serde(default)]
    pub all_day: bool,
    #[serde(default)]
    pub place: Option<String>,
    #[serde(default)]
    pub join: Option<String>,
    /// The event's own page, opened when it's clicked (see [`open_ok`]).
    #[serde(default)]
    pub link: Option<String>,
    /// The event's notes, as plain text.
    #[serde(default)]
    pub description: Option<String>,
    /// Which linked calendar it is from (`callink::Link::id`).
    #[serde(default)]
    pub calendar: u32,
}

/// A meeting link Join may open: https, on Google Meet, Zoom, Microsoft Teams
/// or Webex, with no name, password or port, so no other link can ever get
/// behind the button.
pub fn join_ok(url: &str) -> bool {
    let Some((host, _)) = https_parts(url) else { return false };
    let under = |domain: &str| host == domain || host.ends_with(&format!(".{domain}"));
    host == "meet.google.com" || under("zoom.us") || host == "teams.microsoft.com" || host == "teams.live.com" || under("webex.com")
}

/// An event's page a click may open: https on Google Calendar's own pages
/// (`www.google.com/calendar/…` or `calendar.google.com`), with no name,
/// password or port.
pub fn open_ok(url: &str) -> bool {
    let Some((host, path)) = https_parts(url) else { return false };
    (host == "www.google.com" && path.starts_with("/calendar/")) || host == "calendar.google.com"
}

/// An https URL's host (lowercase) and the rest after it, when it has no
/// name, password, port, space or control character and isn't too long.
fn https_parts(url: &str) -> Option<(String, &str)> {
    let rest = url.strip_prefix("https://")?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains(['@', ':']) || url.len() > 500 || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    Some((authority.to_ascii_lowercase(), &rest[authority.len()..]))
}

/// The service a Join link is on, said instead of a missing place.
pub fn meeting_service(url: &str) -> &'static str {
    let host = url.strip_prefix("https://").and_then(|r| r.split('/').next()).unwrap_or("").to_ascii_lowercase();
    if host == "meet.google.com" {
        "Google Meet"
    } else if host == "zoom.us" || host.ends_with(".zoom.us") {
        "Zoom"
    } else if host.starts_with("teams.") {
        "Microsoft Teams"
    } else if host.ends_with("webex.com") {
        "Webex"
    } else {
        "Online"
    }
}

fn date_parts(s: &str) -> Option<(i32, u8, u8)> {
    let mut it = s.get(..10)?.split('-');
    let y = it.next()?.parse().ok()?;
    let m: u8 = it.next()?.parse().ok()?;
    let d: u8 = it.next()?.parse().ok()?;
    ((1..=12).contains(&m) && (1..=31).contains(&d) && (s.len() == 10 || s.as_bytes().get(10) == Some(&b' '))).then_some((y, m, d))
}

/// "YYYY-MM-DD" (or "YYYY-MM-DD HH:MM") as days since 1970-01-01.
pub fn day_num(s: &str) -> Option<i64> {
    let (y, m, d) = date_parts(s)?;
    Some(days_from_civil(y, m, d))
}

/// Days since 1970-01-01 as "YYYY-MM-DD".
pub fn day_key(day: i64) -> String {
    let (y, m, d) = civil_from_days(day);
    format!("{y:04}-{m:02}-{d:02}")
}

/// The Monday of `day`'s week.
pub fn week_start(day: i64) -> i64 {
    day - (i64::from(weekday_from_days(day)) + 6) % 7
}

/// The first date of a month's grid: the Monday on or before its 1st.
pub fn month_start(year: i32, month: u8) -> i64 {
    week_start(days_from_civil(year, month, 1))
}

/// The stretches of days (first, one past the last) a calendar is read for:
/// from today on, and the grid of the month being looked at (`view`, its
/// first date), joined where they meet. Repeating events are expanded in
/// these only.
pub fn read_ranges(today: i64, view: Option<i64>) -> Vec<(i64, i64)> {
    let ahead = (today, today + i64::from(ASK_DAYS));
    match view.map(|v| (v, v + GRID_DAYS)) {
        None => vec![ahead],
        Some(v) if v.0 <= ahead.1 && ahead.0 <= v.1 => vec![(v.0.min(ahead.0), v.1.max(ahead.1))],
        Some(v) if v.0 < ahead.0 => vec![v, ahead],
        Some(v) => vec![ahead, v],
    }
}

/// The events the self-test draws, around the clock it runs at: today a meeting
/// on Google Meet that started 12 minutes ago, lunch later and a call on Zoom,
/// then the weeks: standups, a two-day offsite, reviews.
pub fn sample(today: &str, now_min: i32) -> Vec<Event> {
    let t0 = day_num(today).unwrap_or(0);
    let on = |days: i64| day_key(t0 + days);
    let at = |days: i64, min: i32| (min < 1440).then(|| format!("{} {:02}:{:02}", on(days), min / 60, min % 60));
    let mut n = 0;
    let mut event = |title: &str, days: i64, start: i32, len: i32, place: Option<&str>, join: Option<&str>| {
        n += 1;
        Some(Event {
            title: title.into(),
            start: at(days, start.max(0))?,
            end: at(days, (start + len).min(1439))?,
            all_day: false,
            place: place.map(Into::into),
            join: join.map(Into::into),
            link: Some(format!("https://www.google.com/calendar/event?eid=c2FtcGxl{n}")),
            description: (n == 1).then(|| "Agenda: the release checklist, what slipped last week, and who takes the demo.\nBring the printed mock-ups.".to_string()),
            calendar: 1,
        })
    };
    let meet = Some("https://meet.google.com/abc-defg-hij");
    let zoom = Some("https://acme.zoom.us/j/123");
    let mut events: Vec<Event> = [
        event("Product review", 0, now_min - 12, 60, None, meet),
        event("Lunch with the team", 0, now_min + 138, 60, Some("Senopati"), None).map(|e| Event { calendar: 2, ..e }),
        event("Content plan check-in", 0, now_min + 288, 30, None, zoom),
        event("Standup", 1, 9 * 60 + 30, 15, None, meet),
        event("Planning review", 1, 14 * 60, 60, None, zoom),
        event("Standup", 2, 9 * 60 + 30, 15, None, meet),
        event("Design sync", 3, 10 * 60, 45, None, meet),
        event("Weekly wrap", 4, 15 * 60, 45, None, zoom),
        event("Standup", 7, 9 * 60 + 30, 15, None, meet),
        event("Product review", 9, 10 * 60, 60, None, meet),
        event("Quarter planning", 16, 12 * 60, 90, Some("Office"), None),
        event("Weekly wrap", 18, 15 * 60, 45, None, zoom),
        event("Product review", 23, 10 * 60, 60, None, meet),
    ]
    .into_iter()
    .flatten()
    .collect();
    events.push(Event {
        title: "Team offsite".into(),
        start: on(10),
        end: on(12),
        all_day: true,
        place: Some("Bandung".into()),
        join: None,
        link: Some("https://www.google.com/calendar/event?eid=b2Zmc2l0ZQ".into()),
        description: None,
        calendar: 2,
    });
    events
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> i64 {
        day_num(s).expect("a date")
    }

    #[test]
    fn join_only_on_meeting_services() {
        for ok in ["https://meet.google.com/abc-defg-hij", "https://us02web.zoom.us/j/1?pwd=x", "https://zoom.us/j/1", "https://teams.microsoft.com/l/meetup-join/1", "https://teams.live.com/meet/1", "https://acme.webex.com/meet/x"] {
            assert!(join_ok(ok), "{ok}");
        }
        for bad in ["http://meet.google.com/abc", "https://zoom.us.example.test/j/1", "https://evilzoom.us/j/1", "https://user@meet.google.com/abc", "https://meet.google.com:8443/abc", "https://meet.google.com/a b", "javascript:alert(1)", ""] {
            assert!(!join_ok(bad), "{bad}");
        }
        assert_eq!(meeting_service("https://acme.zoom.us/j/1"), "Zoom");
        assert_eq!(meeting_service("https://meet.google.com/x"), "Google Meet");
    }

    #[test]
    fn opens_only_google_calendar_pages() {
        for ok in ["https://www.google.com/calendar/event?eid=abc", "https://calendar.google.com/calendar/event?eid=abc", "https://WWW.google.com/calendar/r"] {
            assert!(open_ok(ok), "{ok}");
        }
        for bad in ["http://www.google.com/calendar/event?eid=abc", "https://www.google.com/search?q=calendar", "https://user@calendar.google.com/x", "https://example.test/calendar/event", ""] {
            assert!(!open_ok(bad), "{bad}");
        }
    }

    #[test]
    fn grids_start_on_a_monday() {
        assert_eq!(day_key(week_start(d("2026-11-01"))), "2026-10-26");
        assert_eq!(day_key(month_start(2026, 10)), "2026-09-28");
        assert_eq!(day_key(month_start(2027, 2)), "2027-02-01");
    }

    #[test]
    fn a_month_looked_at_is_read_beside_what_is_ahead() {
        let t = d("2026-10-26");
        let n = i64::from(ASK_DAYS);
        assert_eq!(read_ranges(t, None), vec![(t, t + n)]);
        assert_eq!(read_ranges(t, Some(month_start(2026, 10))), vec![(d("2026-09-28"), t + n)]);
        let june = month_start(2027, 6);
        assert_eq!(read_ranges(t, Some(june)), vec![(t, t + n), (june, june + GRID_DAYS)]);
        let may = month_start(2026, 5);
        assert_eq!(read_ranges(t, Some(may)), vec![(may, may + GRID_DAYS), (t, t + n)]);
    }
}

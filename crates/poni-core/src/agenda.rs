//! The days on the Today page: a list of calendar events, wherever it comes
//! from (`AppState::agenda`; `App::calendar_events` is where one goes in).
//! Pure: what the page draws (the meeting on now, the days that hold
//! something, and which dates get a dot in the five-week grid).
use crate::datetime::{civil_from_days, days_from_civil, weekday_from_days, MONTH_SHORT, WEEKDAY_SHORT};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

/// The next event becomes the card this long before it starts.
const NEXT_WITHIN_MIN: i32 = 60;
/// The grid: five weeks from this week's Monday.
pub const GRID_DAYS: i64 = 35;
/// How far ahead a calendar is read, today included.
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

// ---------------------------------------------------------------- rows

/// The event on now, or the next one starting within the hour.
#[derive(Clone, Debug, PartialEq)]
pub struct Focus {
    /// On now (else coming up).
    pub now: bool,
    pub title: String,
    /// "10:00–11:00".
    pub when: String,
    /// "48 min left", "in 25 min".
    pub left: String,
    /// The place, else the meeting service.
    pub place: Option<String>,
    pub join: Option<String>,
    pub link: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// "12:30", "All day", "Earlier".
    pub when: String,
    pub title: String,
    pub detail: String,
    pub join: Option<String>,
    /// Its page in Google Calendar (checked with [`open_ok`]).
    pub link: Option<String>,
}

/// One date of the list (days since 1970-01-01) and its rows: all-day events
/// first, then events by time.
#[derive(Clone, Debug, PartialEq)]
pub struct DayRows {
    pub day: i64,
    pub rows: Vec<Row>,
}

/// What the Today page draws.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Weeks {
    /// The meeting on now, or the next one within the hour (today's).
    pub focus: Option<Focus>,
    /// Today first, always (what's still to come), then each later date that
    /// holds something, up to `last`.
    pub days: Vec<DayRows>,
    /// The dates that get a dot, from today to `last` (today's past events count).
    pub busy: BTreeSet<i64>,
    pub today: i64,
    /// The last date of the list.
    pub last: i64,
}

impl Weeks {
    /// Today held something already ("Nothing else today" rather than "Nothing today").
    pub fn today_had(&self) -> bool {
        self.busy.contains(&self.today)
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

/// "Today · Mon 26 Oct", "Tomorrow · Tue 27 Oct", "Wed 28 Oct".
pub fn day_label(day: i64, today: i64) -> String {
    let (_, m, d) = civil_from_days(day);
    let base = format!("{} {d} {}", WEEKDAY_SHORT[weekday_from_days(day) as usize % 7], MONTH_SHORT[(m as usize).clamp(1, 12) - 1]);
    match day - today {
        0 => format!("Today · {base}"),
        1 => format!("Tomorrow · {base}"),
        _ => base,
    }
}

/// The grid's first date: the Monday of `today`'s week.
pub fn grid_start(today: i64) -> i64 {
    today - (i64::from(weekday_from_days(today)) + 6) % 7
}

/// Minutes from `today`'s midnight to "YYYY-MM-DD HH:MM" (negative before it).
fn minutes_from(today: &str, at: &str) -> Option<i32> {
    let days = day_num(at)? - day_num(today)?;
    Some(days as i32 * 1440 + hm(at.get(11..16)?)?)
}

/// "HH:MM" as minutes.
fn hm(s: &str) -> Option<i32> {
    let (h, m) = s.trim().split_once(':')?;
    let (h, m): (i32, i32) = (h.parse().ok()?, m.parse().ok()?);
    ((0..24).contains(&h) && (0..60).contains(&m)).then_some(h * 60 + m)
}

fn clock(min: i32) -> String {
    let m = min.rem_euclid(1440);
    format!("{:02}:{:02}", m / 60, m % 60)
}

fn span(min: i32) -> String {
    let min = min.max(1);
    match (min / 60, min % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The place, else the service of a meeting link.
fn place_of(e: &Event) -> Option<String> {
    let p = e.place.as_deref().map(one_line).filter(|p| !p.is_empty());
    p.or_else(|| e.join.as_deref().filter(|j| join_ok(j)).map(|j| meeting_service(j).to_string()))
}

/// The days as the page shows them at `now_min` (minutes since the PC's
/// midnight) on `today`, through five weeks: what's on now (the card), what's
/// still to come today, and each later date that holds something. Past events
/// are left out of today's list (they still count for its dot). `pick`, a date
/// clicked in the grid, gets a place in the list even with nothing on it.
pub fn weeks(events: &[Event], today: &str, now_min: i32, pick: Option<i64>) -> Weeks {
    let Some(t0) = day_num(today) else { return Weeks::default() };
    let last = t0 + GRID_DAYS - 1;
    let mut busy: BTreeSet<i64> = BTreeSet::new();
    // Rows by date, each with its place in the day: all-day -1, else a time in minutes.
    let mut by_day: BTreeMap<i64, Vec<(i32, Row)>> = BTreeMap::new();
    let mut timed_today: Vec<(i32, i32, &Event)> = Vec::new();

    for e in events {
        let title = one_line(&e.title);
        let title = if title.is_empty() { "Busy".to_string() } else { title };
        let link = e.link.clone().filter(|l| open_ok(l));
        if e.all_day {
            let (Some(start), Some(end)) = (day_num(&e.start), day_num(&e.end)) else { continue };
            let detail = e.place.as_deref().map(one_line).unwrap_or_default();
            for d in start.max(t0)..end.max(start + 1).min(last + 1) {
                busy.insert(d);
                let row = Row { when: "All day".into(), title: title.clone(), detail: detail.clone(), join: None, link: link.clone() };
                by_day.entry(d).or_default().push((-1, row));
            }
            continue;
        }
        let (Some(s), Some(en)) = (minutes_from(today, &e.start), minutes_from(today, &e.end)) else { continue };
        let en = en.max(s);
        if s < 1440 && en > 0 {
            // Today's, or one that began before today and runs into it.
            busy.insert(t0);
            if en > now_min {
                timed_today.push((s, en, e));
            }
        } else if s >= 1440 && t0 + i64::from(s / 1440) <= last {
            let d = t0 + i64::from(s / 1440);
            busy.insert(d);
            let row = Row { when: clock(s), title, detail: place_of(e).unwrap_or_default(), join: e.join.clone().filter(|j| join_ok(j)), link };
            by_day.entry(d).or_default().push((s % 1440, row));
        }
    }

    // The card: what's on now (the latest to start), else the next within the hour.
    timed_today.sort_by_key(|(s, en, _)| (*s, *en));
    let on_now = timed_today.iter().rposition(|(s, en, _)| *s <= now_min && now_min < *en);
    let pick_i = on_now.or_else(|| timed_today.iter().position(|(s, _, _)| *s > now_min && *s - now_min <= NEXT_WITHIN_MIN));
    let focus = pick_i.map(|i| {
        let (s, en, e) = timed_today[i];
        let now = s <= now_min;
        Focus {
            now,
            title: one_line(&e.title),
            when: format!("{}–{}", clock(s.max(0)), clock(en.min(1440))),
            left: if now { format!("{} left", span(en - now_min)) } else { format!("in {}", span(s - now_min)) },
            place: place_of(e),
            join: e.join.clone().filter(|j| join_ok(j)),
            link: e.link.clone().filter(|l| open_ok(l)),
        }
    });
    for (i, (s, _, e)) in timed_today.iter().enumerate() {
        if Some(i) == pick_i {
            continue;
        }
        let when = if *s < 0 { "Earlier".to_string() } else { clock(*s) };
        let title = one_line(&e.title);
        let title = if title.is_empty() { "Busy".to_string() } else { title };
        let row = Row { when, title, detail: place_of(e).unwrap_or_default(), join: e.join.clone().filter(|j| join_ok(j)), link: e.link.clone().filter(|l| open_ok(l)) };
        by_day.entry(t0).or_default().push(((*s).max(0), row));
    }

    let rows_of = |mut v: Vec<(i32, Row)>| {
        v.sort_by_key(|(at, _)| *at);
        v.into_iter().map(|(_, r)| r).collect::<Vec<_>>()
    };
    let mut days = vec![DayRows { day: t0, rows: rows_of(by_day.remove(&t0).unwrap_or_default()) }];
    days.extend(by_day.into_iter().filter(|(d, _)| *d > t0).map(|(day, v)| DayRows { day, rows: rows_of(v) }));
    if let Some(p) = pick.filter(|p| *p > t0 && *p <= last && !days.iter().any(|d| d.day == *p)) {
        let at = days.iter().position(|d| d.day > p).unwrap_or(days.len());
        days.insert(at, DayRows { day: p, rows: Vec::new() });
    }
    Weeks { focus, days, busy, today: t0, last }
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
        })
    };
    let meet = Some("https://meet.google.com/abc-defg-hij");
    let zoom = Some("https://acme.zoom.us/j/123");
    let mut events: Vec<Event> = [
        event("Product review", 0, now_min - 12, 60, None, meet),
        event("Lunch with the team", 0, now_min + 138, 60, Some("Senopati"), None),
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
    });
    events
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(title: &str, start: &str, end: &str) -> Event {
        Event { title: title.into(), start: start.into(), end: end.into(), all_day: false, place: None, join: None, link: None }
    }

    fn all_day(title: &str, start: &str, end: &str) -> Event {
        Event { all_day: true, ..event(title, start, end) }
    }

    const TODAY: &str = "2026-10-26";
    // 10:12
    const NOW: i32 = 10 * 60 + 12;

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
    fn the_card_is_the_meeting_on_now_then_the_rest_of_the_day() {
        let mut review = event("Product review", "2026-10-26 10:00", "2026-10-26 11:00");
        review.join = Some("https://meet.google.com/abc".into());
        let mut lunch = event("Lunch with the team", "2026-10-26 12:30", "2026-10-26 13:30");
        lunch.place = Some("Senopati".into());
        let standup = event("Standup", "2026-10-26 09:30", "2026-10-26 09:45");
        let w = weeks(&[lunch, review, standup], TODAY, NOW, None);
        let focus = w.focus.clone().expect("a card");
        assert!(focus.now);
        assert_eq!((focus.title.as_str(), focus.when.as_str(), focus.left.as_str()), ("Product review", "10:00\u{2013}11:00", "48 min left"));
        assert_eq!(focus.place.as_deref(), Some("Google Meet"));
        assert_eq!(w.days[0].rows.iter().map(|r| (r.when.as_str(), r.title.as_str())).collect::<Vec<_>>(), vec![("12:30", "Lunch with the team")]);
        assert!(w.busy.contains(&d(TODAY)));
    }

    #[test]
    fn nothing_on_now_the_next_within_the_hour_is_the_card() {
        let w = weeks(&[event("Design crit", "2026-10-26 10:40", "2026-10-26 11:10")], TODAY, NOW, None);
        assert_eq!(w.focus.expect("a card").left, "in 28 min");
        let w = weeks(&[event("Dinner", "2026-10-26 19:00", "2026-10-26 21:00")], TODAY, NOW, None);
        assert!(w.focus.is_none());
        assert_eq!(w.days[0].rows[0].when, "19:00");
    }

    #[test]
    fn long_events_show_on_each_of_their_days_up_to_five_weeks() {
        let events = [all_day("Trip", "2026-10-25", "2026-10-28"), event("Beyond", "2026-12-15 10:00", "2026-12-15 11:00")];
        let w = weeks(&events, TODAY, NOW, None);
        assert_eq!(w.days.iter().map(|x| day_key(x.day)).collect::<Vec<_>>(), vec!["2026-10-26", "2026-10-27"]);
        assert!(!w.busy.contains(&d("2026-12-15")), "past the weeks");
        let picked = weeks(&events, TODAY, NOW, Some(d("2026-10-29")));
        assert_eq!(picked.days.len(), 3);
        assert!(picked.days[2].rows.is_empty());
    }

    #[test]
    fn labels_and_the_grid_start_on_a_monday() {
        let t = d(TODAY);
        assert_eq!(day_label(t, t), "Today \u{b7} Mon 26 Oct");
        assert_eq!(day_label(t + 6, t), "Sun 1 Nov");
        assert_eq!(grid_start(t), t);
        assert_eq!(day_key(grid_start(d("2026-11-01"))), TODAY);
    }

    #[test]
    fn the_sample_has_a_meeting_on_now_and_five_weeks_after_it() {
        let w = weeks(&sample(TODAY, NOW), TODAY, NOW, None);
        assert!(w.focus.as_ref().is_some_and(|f| f.now && f.join.is_some() && f.link.is_some()));
        assert_eq!(w.days[0].rows.len(), 2);
        assert!(w.days.len() > 8);
    }
}
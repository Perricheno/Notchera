//! The Today page's calendar without any account: the person's own events
//! (kept in `store::Store`), their reminders, what a day holds (those and the
//! linked calendars' `agenda::Event`s), and the words for it. Pure.
//!
//! Days are days since 1970-01-01, times minutes of the day, both on the PC's
//! own clock; a "local minute" is `day * 1440 + minute`, as `caffeine`'s.

mod quick;
pub use quick::{parse_quick, Quick};

use crate::agenda::{self, Event};
use crate::datetime::{civil_from_days, weekday_from_days};
use serde::{Deserialize, Serialize};

pub const MAX_EVENTS: usize = 2_000;
pub const MAX_TITLE: usize = 120;
/// The colours an own event can have (the calendar colours' count).
pub const COLOURS: u8 = 8;
/// An all-day event's reminder counts from this time of its day.
pub const ALL_DAY_REMIND_AT: u16 = 9 * 60;
/// A reminder still comes this long after the event began (or after its own
/// minute, if that is later): a PC that was asleep or locked.
const LATE_MIN: i64 = 15;
/// A new event's length.
pub const DEFAULT_LEN: u16 = 60;
/// The lengths the editor steps through.
pub const LENGTHS: [u16; 10] = [15, 30, 45, 60, 90, 120, 180, 240, 360, 480];
/// The card (and Join) of the next event comes this long before it starts.
pub const NEXT_WITHIN_MIN: i32 = 60;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Remind {
    #[default]
    None,
    AtStart,
    Min10,
    Hour1,
}

impl Remind {
    pub const ALL: [Remind; 4] = [Remind::None, Remind::AtStart, Remind::Min10, Remind::Hour1];

    /// Minutes before the start; None: no reminder.
    pub fn lead(self) -> Option<i64> {
        match self {
            Remind::None => None,
            Remind::AtStart => Some(0),
            Remind::Min10 => Some(10),
            Remind::Hour1 => Some(60),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Remind::None => "No reminder",
            Remind::AtStart => "At start",
            Remind::Min10 => "10 minutes before",
            Remind::Hour1 => "1 hour before",
        }
    }
}

/// One of the person's own events.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OwnEvent {
    pub id: u64,
    pub title: String,
    /// "YYYY-MM-DD".
    pub day: String,
    /// Minute of the day; None: all day.
    pub start: Option<u16>,
    /// Minutes long (timed events).
    pub len: u16,
    pub colour: u8,
    pub remind: Remind,
    /// The local minute of the reminder already shown, so it shows once.
    pub reminded: Option<i64>,
}

impl OwnEvent {
    pub fn day_num(&self) -> Option<i64> {
        agenda::day_num(&self.day)
    }

    fn start_minute(&self) -> Option<i64> {
        Some(self.day_num()? * 1440 + i64::from(self.start.unwrap_or(ALL_DAY_REMIND_AT).min(1439)))
    }

    /// The local minute its reminder is for.
    pub fn remind_at(&self) -> Option<i64> {
        Some(self.start_minute()? - self.remind.lead()?)
    }

    /// The reminder not yet shown: its minute and the last one it may show on.
    fn pending(&self) -> Option<(i64, i64)> {
        let at = self.remind_at().filter(|at| self.reminded != Some(*at))?;
        let until = if self.start.is_some() { self.start_minute()?.max(at) + LATE_MIN } else { self.day_num()? * 1440 + 1439 };
        Some((at, until))
    }
}

/// What the editor or the quick line gives.
#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    pub title: String,
    pub day: i64,
    pub start: Option<u16>,
    pub len: u16,
    pub colour: u8,
    pub remind: Remind,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Planner {
    pub events: Vec<OwnEvent>,
    pub next_id: u64,
}

fn tidy_title(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(MAX_TITLE).collect()
}

impl Planner {
    fn build(id: u64, d: &Draft) -> OwnEvent {
        let title = tidy_title(&d.title);
        OwnEvent {
            id,
            title: if title.is_empty() { "New event".into() } else { title },
            day: agenda::day_key(d.day),
            start: d.start.map(|s| s.min(1439)),
            len: d.len.clamp(5, 1440),
            colour: d.colour % COLOURS,
            remind: d.remind,
            reminded: None,
        }
    }

    pub fn get(&self, id: u64) -> Option<&OwnEvent> {
        self.events.iter().find(|e| e.id == id)
    }

    /// Adds an event; None when there are too many.
    pub fn add(&mut self, d: &Draft) -> Option<u64> {
        if self.events.len() >= MAX_EVENTS {
            return None;
        }
        let id = self.next_id.max(1).max(self.events.iter().map(|e| e.id + 1).max().unwrap_or(1));
        self.next_id = id + 1;
        self.events.push(Self::build(id, d));
        Some(id)
    }

    /// Changes an event. A reminder already shown stays shown unless its
    /// minute moves.
    pub fn update(&mut self, id: u64, d: &Draft) -> bool {
        let Some(e) = self.events.iter_mut().find(|e| e.id == id) else { return false };
        let told = e.reminded;
        *e = Self::build(id, d);
        e.reminded = told;
        true
    }

    pub fn remove(&mut self, id: u64) -> Option<OwnEvent> {
        let i = self.events.iter().position(|e| e.id == id)?;
        Some(self.events.remove(i))
    }

    /// Puts a removed event back (Undo).
    pub fn restore(&mut self, e: OwnEvent) {
        if self.get(e.id).is_none() {
            self.events.push(e);
        }
    }

    /// The event whose reminder is due at local minute `now`, the earliest.
    pub fn due(&self, now: i64) -> Option<u64> {
        self.events.iter().filter_map(|e| e.pending().filter(|(at, until)| *at <= now && now <= *until).map(|(at, _)| (at, e.id))).min().map(|(_, id)| id)
    }

    /// The minute of the next reminder after `now`.
    pub fn next_reminder(&self, now: i64) -> Option<i64> {
        self.events.iter().filter_map(|e| e.pending()).map(|(at, _)| at).filter(|at| *at > now).min()
    }

    pub fn told(&mut self, id: u64) {
        if let Some(e) = self.events.iter_mut().find(|e| e.id == id) {
            e.reminded = e.remind_at();
        }
    }
}

// ---------------------------------------------------------------- a day

/// Which event a line of a day is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// `OwnEvent::id`.
    Own(u64),
    /// Its place in the linked calendars' list.
    Feed(usize),
}

/// Whose colour a line has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tint {
    /// The colour the person gave their event.
    Own(u8),
    /// A linked calendar's (`callink::Link::id`).
    Calendar(u32),
}

/// An event as one day shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub source: Source,
    pub title: String,
    /// All day, or it covers this whole day.
    pub all_day: bool,
    /// Minutes of this day, 0..=1440 (0 and 1440 for all day).
    pub start: i32,
    pub end: i32,
    pub tint: Tint,
    pub place: Option<String>,
    /// Checked with `agenda::join_ok`.
    pub join: Option<String>,
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The first and last day a linked event touches.
fn feed_days(e: &Event) -> Option<(i64, i64)> {
    let start = agenda::day_num(&e.start)?;
    let end = agenda::day_num(&e.end)?;
    let last = if e.all_day {
        end - 1
    } else {
        // Ending at midnight, it does not touch that day.
        if e.end.get(11..16) == Some("00:00") { end - 1 } else { end }
    };
    Some((start, last.max(start)))
}

/// Minutes from the start of `day` to "YYYY-MM-DD HH:MM".
fn minutes_from(day: i64, at: &str) -> Option<i64> {
    let (h, m) = at.get(11..16)?.split_once(':')?;
    let (h, m): (i64, i64) = (h.parse().ok()?, m.parse().ok()?);
    Some((agenda::day_num(at)? - day) * 1440 + h.clamp(0, 23) * 60 + m.clamp(0, 59))
}

fn feed_item(i: usize, e: &Event, day: i64) -> Option<Item> {
    let (first, last) = feed_days(e)?;
    if day < first || day > last {
        return None;
    }
    let (start, end) = if e.all_day {
        (0, 1440)
    } else {
        let s = minutes_from(day, &e.start)?;
        let en = minutes_from(day, &e.end)?.max(s);
        (s.clamp(0, 1440) as i32, en.clamp(0, 1440) as i32)
    };
    let title = one_line(&e.title);
    let join = e.join.clone().filter(|j| agenda::join_ok(j));
    let place = e.place.as_deref().map(one_line).filter(|p| !p.is_empty()).or_else(|| join.as_deref().map(|j| agenda::meeting_service(j).to_string()));
    Some(Item {
        source: Source::Feed(i),
        title: if title.is_empty() { "Busy".into() } else { title },
        all_day: e.all_day || (start == 0 && end == 1440),
        start,
        end,
        tint: Tint::Calendar(e.calendar),
        place,
        join,
    })
}

fn own_item(e: &OwnEvent) -> Item {
    let start = e.start.map_or(0, |s| i32::from(s.min(1439)));
    Item {
        source: Source::Own(e.id),
        title: e.title.clone(),
        all_day: e.start.is_none(),
        start,
        end: e.start.map_or(1440, |_| (start + i32::from(e.len)).min(1440)),
        tint: Tint::Own(e.colour),
        place: None,
        join: None,
    }
}

fn order(i: &Item) -> (bool, i32, i32) {
    (!i.all_day, i.start, i.end)
}

/// What `day` holds: all-day events first, then by time.
pub fn day_items(feed: &[Event], own: &[OwnEvent], day: i64) -> Vec<Item> {
    let key = agenda::day_key(day);
    let mut out: Vec<Item> = feed.iter().enumerate().filter_map(|(i, e)| feed_item(i, e, day)).collect();
    out.extend(own.iter().filter(|e| e.day == key).map(own_item));
    out.sort_by(|a, b| order(a).cmp(&order(b)).then_with(|| a.title.cmp(&b.title)));
    out
}

/// The colours of up to three events on each of `n` days from `first`, in the
/// order the day lists them.
pub fn dots(feed: &[Event], own: &[OwnEvent], first: i64, n: usize) -> Vec<Vec<Tint>> {
    let mut days: Vec<Vec<((bool, i32), Tint)>> = vec![Vec::new(); n];
    let end = first + n as i64;
    let mut put = |day: i64, at: (bool, i32), tint: Tint| {
        days[(day - first) as usize].push((at, tint));
    };
    for e in feed {
        let Some((a, b)) = feed_days(e) else { continue };
        for d in a.max(first)..(b + 1).min(end) {
            let at = if e.all_day || d > a { (false, 0) } else { (true, minutes_from(d, &e.start).unwrap_or(0) as i32) };
            put(d, at, Tint::Calendar(e.calendar));
        }
    }
    for e in own {
        if let Some(d) = e.day_num().filter(|d| (first..end).contains(d)) {
            put(d, (e.start.is_some(), e.start.map_or(0, i32::from)), Tint::Own(e.colour));
        }
    }
    days.into_iter()
        .map(|mut v| {
            v.sort_by_key(|(at, _)| *at);
            v.into_iter().take(3).map(|(_, t)| t).collect()
        })
        .collect()
}

/// Today's event to hold up: the one on now (the latest to start), else the
/// next within the hour. Its place in `items`, whether it is on, and the
/// minutes left of it or until it.
pub fn focus(items: &[Item], now: i32) -> Option<(usize, bool, i32)> {
    let timed = || items.iter().enumerate().filter(|(_, i)| !i.all_day);
    if let Some((k, i)) = timed().filter(|(_, i)| i.start <= now && now < i.end).max_by_key(|(_, i)| i.start) {
        return Some((k, true, i.end - now));
    }
    let (k, i) = timed().filter(|(_, i)| i.start > now && i.start - now <= NEXT_WITHIN_MIN).min_by_key(|(_, i)| i.start)?;
    Some((k, false, i.start - now))
}

// ---------------------------------------------------------------- words

pub const WEEKDAY_LONG: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
pub const MONTH_LONG: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// "Tuesday".
pub fn weekday_name(day: i64) -> &'static str {
    WEEKDAY_LONG[weekday_from_days(day) as usize % 7]
}

/// "29 December", with the year when it isn't `today`'s.
pub fn date_name(day: i64, today: i64) -> String {
    let (y, m, d) = civil_from_days(day);
    let month = MONTH_LONG[usize::from(m.clamp(1, 12)) - 1];
    if y == civil_from_days(today).0 {
        format!("{d} {month}")
    } else {
        format!("{d} {month} {y}")
    }
}

/// "Today", "Tomorrow", "Yesterday", "In 5 days", "3 days ago".
pub fn relative(day: i64, today: i64) -> String {
    match day - today {
        0 => "Today".into(),
        1 => "Tomorrow".into(),
        -1 => "Yesterday".into(),
        n if n > 0 => format!("In {n} days"),
        n => format!("{} days ago", -n),
    }
}

/// "45 min", "1 h", "1 h 30 min".
pub fn span(min: i32) -> String {
    let min = min.max(0);
    match (min / 60, min % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// "15:05", or "3:05 PM"; 24:00 reads as the midnight it is.
pub fn clock(min: i32, use_24h: bool) -> String {
    let m = min.rem_euclid(1440);
    let (h, m) = (m / 60, m % 60);
    if use_24h {
        format!("{h:02}:{m:02}")
    } else {
        let h12 = if h % 12 == 0 { 12 } else { h % 12 };
        format!("{h12}:{m:02} {}", if h < 12 { "AM" } else { "PM" })
    }
}

/// "All day", "10:00 – 11:00".
pub fn times(item: &Item, use_24h: bool) -> String {
    if item.all_day {
        "All day".into()
    } else if item.end <= item.start {
        clock(item.start, use_24h)
    } else {
        format!("{} \u{2013} {}", clock(item.start, use_24h), clock(item.end, use_24h))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> i64 {
        agenda::day_num(s).expect("a date")
    }

    fn feed(title: &str, start: &str, end: &str) -> Event {
        Event { title: title.into(), start: start.into(), end: end.into(), all_day: start.len() == 10, place: None, join: None, link: None, description: None, calendar: 7 }
    }

    fn draft(title: &str, day: &str, start: Option<u16>, remind: Remind) -> Draft {
        Draft { title: title.into(), day: d(day), start, len: 60, colour: 2, remind }
    }

    const TODAY: &str = "2026-12-29";

    #[test]
    fn events_are_added_changed_removed_and_put_back() {
        let mut p = Planner::default();
        let a = p.add(&draft("  Dentist   visit ", TODAY, Some(930), Remind::None)).unwrap();
        let b = p.add(&draft("", TODAY, None, Remind::None)).unwrap();
        assert_ne!(a, b);
        assert_eq!(p.get(a).unwrap().title, "Dentist visit");
        assert_eq!(p.get(b).unwrap().title, "New event");
        assert!(p.update(a, &draft("Dentist", "2026-12-30", Some(960), Remind::Min10)));
        assert_eq!(p.get(a).unwrap().day, "2026-12-30");
        let gone = p.remove(a).unwrap();
        assert!(p.get(a).is_none());
        p.restore(gone.clone());
        p.restore(gone);
        assert_eq!(p.events.len(), 2);
    }

    #[test]
    fn a_reminder_comes_once_on_its_minute() {
        let mut p = Planner::default();
        let id = p.add(&draft("Call", TODAY, Some(900), Remind::Min10)).unwrap();
        let at = d(TODAY) * 1440 + 890;
        assert_eq!(p.next_reminder(at - 100), Some(at));
        assert_eq!(p.due(at - 1), None);
        assert_eq!(p.due(at), Some(id));
        assert_eq!(p.due(at + 25), Some(id), "a PC that slept a little still says it");
        assert_eq!(p.due(at + 26), None, "long gone by");
        p.told(id);
        assert_eq!((p.due(at), p.next_reminder(at - 100)), (None, None));
        assert!(p.update(id, &draft("Call Ann", TODAY, Some(900), Remind::Min10)));
        assert_eq!(p.due(at), None, "a new name alone doesn't say it again");
        assert!(p.update(id, &draft("Call Ann", TODAY, Some(960), Remind::Min10)));
        assert_eq!(p.next_reminder(at), Some(at + 60), "moved, it comes again");
    }

    #[test]
    fn an_all_day_reminder_counts_from_nine() {
        let mut p = Planner::default();
        let id = p.add(&draft("Birthday", TODAY, None, Remind::Hour1)).unwrap();
        let day = d(TODAY) * 1440;
        assert_eq!(p.next_reminder(day), Some(day + 8 * 60));
        assert_eq!(p.due(day + 20 * 60), Some(id), "it holds all day");
        assert_eq!(p.due(day + 1440), None);
        p.events[0].remind = Remind::None;
        assert_eq!((p.due(day + 9 * 60), p.next_reminder(day)), (None, None));
    }

    #[test]
    fn a_day_lists_all_day_first_then_by_time() {
        let mut p = Planner::default();
        p.add(&draft("Dentist", TODAY, Some(930), Remind::None)).unwrap();
        p.add(&draft("Pay rent", TODAY, None, Remind::None)).unwrap();
        let mut review = feed("Review", "2026-12-29 10:00", "2026-12-29 11:00");
        review.join = Some("https://meet.google.com/abc".into());
        let events = [feed("Trip", "2026-12-28", "2026-12-31"), review, feed("Night", "2026-12-28 23:00", "2026-12-29 00:00")];
        let items = day_items(&events, &p.events, d(TODAY));
        assert_eq!(items.iter().map(|i| i.title.as_str()).collect::<Vec<_>>(), ["Pay rent", "Trip", "Review", "Dentist"]);
        assert_eq!(items[2].place.as_deref(), Some("Google Meet"));
        assert_eq!(times(&items[3], true), "15:30 \u{2013} 16:30");
        assert_eq!(times(&items[0], true), "All day");
    }

    #[test]
    fn an_event_over_midnight_shows_on_both_days() {
        let e = [feed("Flight", "2026-12-29 22:00", "2026-12-30 02:00")];
        assert_eq!(day_items(&e, &[], d(TODAY))[0].end, 1440);
        let next = day_items(&e, &[], d("2026-12-30"));
        assert_eq!((next[0].start, next[0].end), (0, 120));
        assert!(day_items(&e, &[], d("2026-12-31")).is_empty());
    }

    #[test]
    fn dots_are_three_at_most_past_and_future() {
        let mut p = Planner::default();
        for h in [8, 9, 10, 11] {
            p.add(&draft("x", "2026-12-01", Some(h * 60), Remind::None)).unwrap();
        }
        let got = dots(&[feed("Trip", "2026-12-28", "2026-12-31")], &p.events, d("2026-11-30"), 42);
        assert_eq!(got[1], vec![Tint::Own(2); 3]);
        assert_eq!((got[28].len(), got[30].len(), got[31].len()), (1, 1, 0));
        assert_eq!(got[28][0], Tint::Calendar(7));
    }

    #[test]
    fn the_meeting_on_now_then_the_next_within_the_hour() {
        let events = [feed("A", "2026-12-29 10:00", "2026-12-29 11:00"), feed("B", "2026-12-29 12:30", "2026-12-29 13:00")];
        let items = day_items(&events, &[], d(TODAY));
        assert_eq!(focus(&items, 10 * 60 + 12), Some((0, true, 48)));
        assert_eq!(focus(&items, 12 * 60), Some((1, false, 30)));
        assert_eq!(focus(&items, 11 * 60), None);
        assert_eq!(focus(&items, 20 * 60), None);
    }

    #[test]
    fn words() {
        let t = d(TODAY);
        assert_eq!((relative(t + 5, t), relative(t - 3, t), relative(t, t)), ("In 5 days".into(), "3 days ago".into(), "Today".into()));
        assert_eq!((weekday_name(t), date_name(t, t)), ("Tuesday", "29 December".into()));
        assert_eq!(date_name(t + 3, t), "1 January 2027");
        assert_eq!((clock(0, false), clock(13 * 60 + 5, false), clock(1440, true)), ("12:00 AM".into(), "1:05 PM".into(), "00:00".into()));
        assert_eq!(span(90), "1 h 30 min");
    }

    #[test]
    fn a_store_from_before_loads_with_no_events() {
        let old = r#"{"version":1,"tasks":{"tasks":[],"next_id":1},"last_page":"today"}"#;
        let store: crate::store::Store = crate::store::parse_json(old).expect("an old store");
        assert_eq!(store.planner, Planner::default());
        assert_eq!(store.last_page, "today");
        // A partial event keeps what it has.
        let some: Planner = serde_json::from_str(r#"{"events":[{"id":3,"title":"x","day":"2026-12-29"}]}"#).unwrap();
        assert_eq!((some.events[0].start, some.events[0].remind), (None, Remind::None));
        let mut some = some;
        assert_eq!(some.add(&draft("y", TODAY, None, Remind::None)), Some(4), "ids never repeat");
    }
}

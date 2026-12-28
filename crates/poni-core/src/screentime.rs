//! Screen time: how long the PC was used, by app, by day and by hour.
//!
//! Pure bookkeeping; `services::screentime` supplies the foreground app, the
//! monotonic clock, the local time and the idle time. Only the program's file
//! name, display name and path are kept: no window titles, no addresses.
//!
//! What never adds false hours:
//! * durations come from the monotonic clock, never from the wall clock;
//! * a step longer than [`MAX_GAP`] (sleep, a stalled process) counts nothing;
//! * an hour bucket holds at most an hour, so a clock set back (or the hour
//!   repeated in autumn) can't count the same hour twice.

use crate::datetime::{civil_from_days, days_from_civil, LocalDateTime};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Days of history kept, today included.
pub const KEEP_DAYS: i64 = 60;
/// Seconds without input after which nothing counts.
pub const IDLE_LIMIT: f64 = 180.0;
/// The same while something keeps the display on (a film). Capped, so a
/// program that holds the display all day can't count a whole night.
pub const VIDEO_LIMIT: f64 = 3.0 * 3600.0;
/// The longest step counted. The service steps every 30 s, so anything much
/// longer means the PC slept or the process was stopped.
pub const MAX_GAP: f64 = 120.0;

const HOUR_MS: u64 = 3_600_000;
const DAY_S: i64 = 86_400;

/// The app in front.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    /// File name in lower case ("chrome.exe").
    pub key: String,
    pub name: String,
    /// The program's path, for its icon.
    pub path: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppInfo {
    pub name: String,
    pub path: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Day {
    /// Milliseconds per app key.
    pub apps: BTreeMap<String, u64>,
    /// Milliseconds per hour of the day (24; shorter or missing is zero).
    pub hours: Vec<u64>,
}

impl Day {
    pub fn total_ms(&self) -> u64 {
        self.hours.iter().take(24).fold(0, |a, &b| a.saturating_add(b.min(HOUR_MS)))
    }
}

/// Everything saved.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct History {
    pub paused: bool,
    pub apps: BTreeMap<String, AppInfo>,
    /// Keyed `YYYY-MM-DD` (local).
    pub days: BTreeMap<String, Day>,
}

/// One row of the "most used" list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Used {
    pub name: String,
    pub path: String,
    pub ms: u64,
}

/// What today is compared with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Baseline {
    Yesterday(u64),
    /// The average of the earlier days of the week that have any time.
    Average(u64),
}

/// `t` moved back by `secs` seconds.
fn minus_secs(t: &LocalDateTime, secs: i64) -> LocalDateTime {
    let all = days_from_civil(t.year, t.month, t.day) * DAY_S + i64::from(t.hour) * 3600 + i64::from(t.minute) * 60 + i64::from(t.second) - secs;
    let (year, month, day) = civil_from_days(all.div_euclid(DAY_S));
    let s = all.rem_euclid(DAY_S);
    LocalDateTime { year, month, day, hour: (s / 3600) as u8, minute: (s / 60 % 60) as u8, second: (s % 60) as u8 }
}

impl History {
    /// Count `ms` for `app`, ending at local time `end`, split at hours and midnight.
    pub fn add(&mut self, app: &App, end: &LocalDateTime, ms: u64) {
        let mut date = *end;
        let mut end_ms = (u64::from(end.hour) * 3600 + u64::from(end.minute) * 60 + u64::from(end.second)) * 1000;
        let mut left = ms;
        while left > 0 {
            if end_ms == 0 {
                date = date.add_days(-1);
                end_ms = 24 * HOUR_MS;
            }
            let hour = ((end_ms - 1) / HOUR_MS).min(23);
            let chunk = left.min(end_ms - hour * HOUR_MS);
            let day = self.days.entry(date.day_key()).or_default();
            day.hours.resize(24, 0);
            let slot = &mut day.hours[hour as usize];
            let counted = chunk.min(HOUR_MS.saturating_sub(*slot));
            if counted > 0 {
                *slot += counted;
                let a = day.apps.entry(app.key.clone()).or_default();
                *a = a.saturating_add(counted);
                let info = self.apps.entry(app.key.clone()).or_default();
                if info.name != app.name || info.path != app.path {
                    *info = AppInfo { name: app.name.clone(), path: app.path.clone() };
                }
            }
            left -= chunk;
            end_ms -= chunk;
        }
    }

    /// Drop days older than [`KEEP_DAYS`] and apps no day mentions.
    pub fn prune(&mut self, today: &LocalDateTime) {
        let oldest = today.add_days(1 - KEEP_DAYS).day_key();
        let before = self.days.len();
        self.days.retain(|k, _| *k >= oldest);
        if self.days.len() != before {
            let days = &self.days;
            self.apps.retain(|k, _| days.values().any(|d| d.apps.contains_key(k)));
        }
    }

    /// Forget all history; Pause stays as it is.
    pub fn clear(&mut self) {
        self.days.clear();
        self.apps.clear();
    }

    pub fn day_ms(&self, date: &LocalDateTime) -> u64 {
        self.days.get(&date.day_key()).map_or(0, Day::total_ms)
    }

    pub fn hours(&self, date: &LocalDateTime) -> [u64; 24] {
        let mut out = [0; 24];
        if let Some(d) = self.days.get(&date.day_key()) {
            for (o, v) in out.iter_mut().zip(&d.hours) {
                *o = (*v).min(HOUR_MS);
            }
        }
        out
    }

    /// The last seven days, oldest first, today last.
    pub fn week(&self, today: &LocalDateTime) -> [(LocalDateTime, u64); 7] {
        std::array::from_fn(|i| {
            let d = today.add_days(i as i64 - 6);
            (d, self.day_ms(&d))
        })
    }

    /// Apps of the last `days` days up to today, most used first.
    pub fn top(&self, today: &LocalDateTime, days: i64) -> Vec<Used> {
        let mut sum: BTreeMap<&str, u64> = BTreeMap::new();
        for i in 0..days {
            if let Some(d) = self.days.get(&today.add_days(-i).day_key()) {
                for (k, ms) in &d.apps {
                    let s = sum.entry(k).or_default();
                    *s = s.saturating_add(*ms);
                }
            }
        }
        let mut out: Vec<Used> = sum
            .into_iter()
            .map(|(k, ms)| {
                let info = self.apps.get(k);
                let name = info.map(|i| i.name.as_str()).filter(|n| !n.is_empty()).unwrap_or(k);
                Used { name: name.to_string(), path: info.map(|i| i.path.clone()).unwrap_or_default(), ms }
            })
            .collect();
        out.sort_by(|a, b| b.ms.cmp(&a.ms).then_with(|| a.name.cmp(&b.name)));
        out
    }

    /// Yesterday when it has time, else the week's average, else nothing.
    pub fn baseline(&self, today: &LocalDateTime) -> Option<Baseline> {
        let week = self.week(today);
        let yesterday = week[5].1;
        if yesterday > 0 {
            return Some(Baseline::Yesterday(yesterday));
        }
        let earlier: Vec<u64> = week[..6].iter().map(|d| d.1).filter(|&ms| ms > 0).collect();
        (!earlier.is_empty()).then(|| Baseline::Average(earlier.iter().sum::<u64>() / earlier.len() as u64))
    }
}

/// Turns "this app is in front" into counted time.
#[derive(Debug, Default)]
pub struct Tracker {
    app: Option<App>,
    /// Monotonic seconds counted up to; None while stopped (away).
    last: Option<f64>,
    /// The last step found no input for too long.
    idle: bool,
}

impl Tracker {
    /// Count the time since the last step for the current app, then `next` is
    /// in front. `idle_s`: seconds since the last input. `video`: something
    /// keeps the display on.
    pub fn step(&mut self, h: &mut History, mono: f64, wall: &LocalDateTime, idle_s: f64, video: bool, next: Option<App>) {
        let app = std::mem::replace(&mut self.app, next);
        let limit = if video { VIDEO_LIMIT } else { IDLE_LIMIT };
        let was_idle = std::mem::replace(&mut self.idle, idle_s >= limit);
        let Some(last) = self.last.replace(mono) else { return };
        let elapsed = mono - last;
        if h.paused || !(elapsed > 0.0 && elapsed <= MAX_GAP) {
            return;
        }
        // Back from being away: when exactly isn't known, so this step counts nothing.
        if was_idle && !self.idle {
            return;
        }
        let excess = (idle_s - limit).max(0.0);
        let counted = elapsed - excess.min(elapsed);
        if let Some(app) = app.filter(|_| counted > 0.0) {
            h.add(&app, &minus_secs(wall, excess.round() as i64), (counted * 1000.0).round() as u64);
        }
    }

    /// The app being counted.
    pub fn front(&self) -> Option<&App> {
        self.app.as_ref()
    }

    /// Stop counting (locked, display off): the time until the next step is skipped.
    pub fn stop(&mut self) {
        self.last = None;
        self.idle = false;
    }
}

/// "2 h 14 min", "3 h", "14 min"; under a minute is "0 min".
pub fn fmt_span(ms: u64) -> String {
    let min = ms / 60_000;
    match (min / 60, min % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(day: u8, hour: u8, minute: u8, second: u8) -> LocalDateTime {
        LocalDateTime { year: 2026, month: 12, day, hour, minute, second }
    }

    fn app(key: &str) -> App {
        App { key: key.into(), name: key.to_uppercase(), path: format!("C:\\{key}") }
    }

    /// Step every 30 s from `mono` for `n` steps with `a` in front.
    fn run(t: &mut Tracker, h: &mut History, wall: LocalDateTime, mono: f64, n: i64, a: &str) {
        for i in 0..=n {
            t.step(h, mono + 30.0 * i as f64, &minus_secs(&wall, -30 * i), 0.0, false, Some(app(a)));
        }
    }

    #[test]
    fn splits_at_midnight() {
        let mut h = History::default();
        h.add(&app("a"), &at(29, 0, 0, 40), 100_000);
        assert_eq!(h.day_ms(&at(28, 0, 0, 0)), 60_000);
        assert_eq!(h.hours(&at(28, 0, 0, 0))[23], 60_000);
        assert_eq!(h.day_ms(&at(29, 0, 0, 0)), 40_000);
        assert_eq!(h.hours(&at(29, 0, 0, 0))[0], 40_000);
    }

    #[test]
    fn splits_at_hours() {
        let mut h = History::default();
        h.add(&app("a"), &at(29, 11, 10, 0), 80 * 60_000);
        let hours = h.hours(&at(29, 0, 0, 0));
        assert_eq!((hours[9], hours[10], hours[11]), (10 * 60_000, 60 * 60_000, 10 * 60_000));
        assert_eq!(h.day_ms(&at(29, 0, 0, 0)), 80 * 60_000);
    }

    #[test]
    fn a_clock_set_back_never_counts_an_hour_twice() {
        let (mut h, mut t) = (History::default(), Tracker::default());
        run(&mut t, &mut h, at(29, 10, 0, 0), 0.0, 120, "a");
        assert_eq!(h.day_ms(&at(29, 0, 0, 0)), HOUR_MS);
        // Set back an hour: the same hour again.
        run(&mut t, &mut h, at(29, 10, 0, 30), 3630.0, 119, "a");
        assert_eq!(h.day_ms(&at(29, 0, 0, 0)), HOUR_MS);
        assert_eq!(h.days[&at(29, 0, 0, 0).day_key()].apps["a"], HOUR_MS);
    }

    #[test]
    fn sleep_and_wall_jumps_add_nothing() {
        let (mut h, mut t) = (History::default(), Tracker::default());
        t.step(&mut h, 0.0, &at(29, 9, 0, 0), 0.0, false, Some(app("a")));
        // Eight hours asleep.
        t.step(&mut h, 28_800.0, &at(29, 17, 0, 0), 0.0, false, Some(app("a")));
        assert!(h.days.is_empty());
        // The wall clock jumps ahead, 30 s really passed.
        t.step(&mut h, 28_830.0, &at(29, 23, 0, 0), 0.0, false, Some(app("a")));
        assert_eq!(h.day_ms(&at(29, 0, 0, 0)), 30_000);
        // Away: the gap while stopped is skipped.
        t.stop();
        t.step(&mut h, 28_890.0, &at(29, 23, 1, 0), 0.0, false, Some(app("a")));
        assert_eq!(h.day_ms(&at(29, 0, 0, 0)), 30_000);
    }

    #[test]
    fn nothing_counts_after_three_idle_minutes() {
        let (mut h, mut t) = (History::default(), Tracker::default());
        // No input from 0 s on, stepping every 30 s for 10 minutes.
        for i in 0..=20 {
            let s = 30.0 * f64::from(i);
            t.step(&mut h, s, &minus_secs(&at(29, 9, 0, 0), -(30 * i64::from(i))), s, false, Some(app("a")));
        }
        assert_eq!(h.day_ms(&at(29, 0, 0, 0)), 180_000);
        // Back: the step that notices counts nothing, the next one does.
        t.step(&mut h, 630.0, &at(29, 9, 10, 30), 1.0, false, Some(app("a")));
        assert_eq!(h.day_ms(&at(29, 0, 0, 0)), 180_000);
        t.step(&mut h, 660.0, &at(29, 9, 11, 0), 1.0, false, Some(app("a")));
        assert_eq!(h.day_ms(&at(29, 0, 0, 0)), 210_000);
    }

    #[test]
    fn a_film_counts_but_not_forever() {
        let (mut h, mut t) = (History::default(), Tracker::default());
        t.step(&mut h, 0.0, &at(29, 9, 0, 0), 0.0, true, Some(app("a")));
        t.step(&mut h, 30.0, &at(29, 9, 0, 30), 1000.0, true, Some(app("a")));
        assert_eq!(h.day_ms(&at(29, 0, 0, 0)), 30_000);
        t.step(&mut h, 60.0, &at(29, 9, 1, 0), VIDEO_LIMIT + 60.0, true, Some(app("a")));
        assert_eq!(h.day_ms(&at(29, 0, 0, 0)), 30_000);
    }

    #[test]
    fn time_goes_to_the_app_that_was_in_front_and_pause_stops() {
        let (mut h, mut t) = (History::default(), Tracker::default());
        t.step(&mut h, 0.0, &at(29, 9, 0, 0), 0.0, false, Some(app("a")));
        t.step(&mut h, 20.0, &at(29, 9, 0, 20), 0.0, false, Some(app("b")));
        t.step(&mut h, 30.0, &at(29, 9, 0, 30), 0.0, false, None);
        t.step(&mut h, 40.0, &at(29, 9, 0, 40), 0.0, false, Some(app("a")));
        let top = h.top(&at(29, 9, 0, 0), 1);
        assert_eq!(top.iter().map(|u| (u.name.as_str(), u.ms)).collect::<Vec<_>>(), [("A", 20_000), ("B", 10_000)]);
        h.paused = true;
        t.step(&mut h, 70.0, &at(29, 9, 1, 10), 0.0, false, Some(app("a")));
        assert_eq!(h.day_ms(&at(29, 0, 0, 0)), 30_000);
    }

    #[test]
    fn keeps_sixty_days() {
        let mut h = History::default();
        let today = at(29, 12, 0, 0);
        for back in 0..70 {
            h.add(&app(if back > 62 { "old" } else { "a" }), &today.add_days(-back), 1000);
        }
        h.prune(&today);
        assert_eq!(h.days.len(), 60);
        assert_eq!(h.days.keys().next(), Some(&today.add_days(-59).day_key()));
        assert!(!h.apps.contains_key("old"));
    }

    #[test]
    fn week_totals_and_baseline() {
        let mut h = History::default();
        let today = at(29, 12, 0, 0);
        assert_eq!(h.baseline(&today), None);
        h.add(&app("a"), &today.add_days(-6), 1000);
        h.add(&app("a"), &today.add_days(-3), 3000);
        h.add(&app("a"), &today.add_days(-7), 9000);
        h.add(&app("b"), &today, 5000);
        assert_eq!(h.week(&today).map(|d| d.1), [1000, 0, 0, 3000, 0, 0, 5000]);
        assert_eq!(h.top(&today, 7)[0].ms, 5000);
        assert_eq!(h.top(&today, 7)[1].ms, 4000);
        assert_eq!(h.baseline(&today), Some(Baseline::Average(2000)));
        h.add(&app("a"), &today.add_days(-1), 7000);
        assert_eq!(h.baseline(&today), Some(Baseline::Yesterday(7000)));
    }

    #[test]
    fn reads_partial_files_and_round_trips() {
        let h: History = serde_json::from_str(r#"{"days":{"2026-12-29":{"apps":{"a":5}}},"future":1}"#).unwrap();
        assert_eq!(h.day_ms(&at(29, 0, 0, 0)), 0);
        assert_eq!(h.hours(&at(29, 0, 0, 0)), [0; 24]);
        let mut h = h;
        h.add(&app("a"), &at(29, 9, 0, 0), 1000);
        assert_eq!(serde_json::from_str::<History>(&serde_json::to_string(&h).unwrap()).unwrap(), h);
    }

    #[test]
    fn spans_read_as_people_say_them() {
        assert_eq!(fmt_span(59_000), "0 min");
        assert_eq!(fmt_span(14 * 60_000), "14 min");
        assert_eq!(fmt_span(134 * 60_000), "2 h 14 min");
        assert_eq!(fmt_span(3 * HOUR_MS), "3 h");
    }
}

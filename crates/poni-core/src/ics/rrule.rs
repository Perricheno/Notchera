//! RRULE, as far as calendar apps write it: daily, weekly, monthly and yearly
//! rules with INTERVAL, COUNT, UNTIL, BYDAY, BYMONTH, BYMONTHDAY, BYSETPOS
//! and WKST. Written here because the `rrule` crate brings chrono, chrono-tz
//! (the whole time zone database) and regex with it.
//!
//! Everything is in the wall time of the event's own zone (seconds since
//! 1970-01-01 of that clock). A rule with anything else (by the second,
//! minute or hour, BYYEARDAY, BYWEEKNO) is not guessed at: the event shows on
//! its first date only.

use crate::datetime::{civil_from_days, days_from_civil, days_in_month, weekday_from_days};

pub const DAY: i64 = 86_400;
/// Periods looked at per rule, so a hostile file cannot keep a thread busy.
const MAX_PERIODS: i64 = 100_000;
/// Instances returned per rule.
const MAX_HITS: usize = 1500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Freq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

/// UNTIL as written: a date, a wall time, or a UTC instant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Until {
    Date(i64),
    Wall(i64),
    Utc(i64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub freq: Freq,
    pub interval: i64,
    pub count: Option<u32>,
    pub until: Option<Until>,
    /// (ordinal such as 2 or -1, weekday with Monday = 0).
    pub byday: Vec<(Option<i32>, u8)>,
    pub bymonthday: Vec<i32>,
    pub bymonth: Vec<u8>,
    pub bysetpos: Vec<i32>,
    pub wkst: u8,
}

/// Monday = 0.
fn weekday(day: i64) -> u8 {
    ((i64::from(weekday_from_days(day)) + 6) % 7) as u8
}

fn weekday_code(s: &str) -> Option<u8> {
    ["MO", "TU", "WE", "TH", "FR", "SA", "SU"].iter().position(|c| c.eq_ignore_ascii_case(s)).map(|i| i as u8)
}

impl Rule {
    /// None for a rule this reader does not expand.
    pub fn parse(value: &str, date_time: impl Fn(&str) -> Option<Until>) -> Option<Rule> {
        let mut r = Rule { freq: Freq::Daily, interval: 1, count: None, until: None, byday: Vec::new(), bymonthday: Vec::new(), bymonth: Vec::new(), bysetpos: Vec::new(), wkst: 0 };
        let mut freq = None;
        fn list<T>(v: &str, one: impl Fn(&str) -> Option<T>) -> Option<Vec<T>> {
            let out: Option<Vec<T>> = v.split(',').take(400).map(one).collect();
            out.filter(|o| !o.is_empty())
        }
        for part in value.split(';') {
            let Some((k, v)) = part.split_once('=') else { continue };
            let v = v.trim();
            match k.trim().to_ascii_uppercase().as_str() {
                "FREQ" => {
                    freq = Some(match v.to_ascii_uppercase().as_str() {
                        "DAILY" => Freq::Daily,
                        "WEEKLY" => Freq::Weekly,
                        "MONTHLY" => Freq::Monthly,
                        "YEARLY" => Freq::Yearly,
                        _ => return None,
                    })
                }
                "INTERVAL" => r.interval = v.parse::<i64>().ok().filter(|n| (1..=10_000).contains(n))?,
                "COUNT" => r.count = Some(v.parse().ok()?),
                "UNTIL" => r.until = Some(date_time(v)?),
                "BYDAY" => {
                    r.byday = list(v, |d| {
                        let at = d.len().checked_sub(2)?;
                        let (n, code) = (d.get(..at)?, d.get(at..)?);
                        let n = if n.is_empty() { None } else { Some(n.trim_start_matches('+').parse::<i32>().ok().filter(|n| *n != 0 && n.abs() <= 53)?) };
                        Some((n, weekday_code(code)?))
                    })?
                }
                "BYMONTHDAY" => r.bymonthday = list(v, |d| d.parse::<i32>().ok().filter(|n| *n != 0 && n.abs() <= 31))?,
                "BYMONTH" => r.bymonth = list(v, |d| d.parse::<u8>().ok().filter(|n| (1..=12).contains(n)))?,
                "BYSETPOS" => r.bysetpos = list(v, |d| d.parse::<i32>().ok().filter(|n| *n != 0 && n.abs() <= 366))?,
                "WKST" => r.wkst = weekday_code(v)?,
                _ => return None,
            }
        }
        r.freq = freq?;
        Some(r)
    }

    fn weekday_listed(&self, day: i64) -> bool {
        self.byday.is_empty() || self.byday.iter().any(|(_, w)| *w == weekday(day))
    }

    /// The `n`-th `wd` of the days `first..=last` (from the end when negative).
    fn nth(first: i64, last: i64, n: i32, wd: u8) -> Option<i64> {
        let day = if n > 0 {
            first + i64::from((wd + 7 - weekday(first)) % 7) + 7 * i64::from(n - 1)
        } else {
            last - i64::from((weekday(last) + 7 - wd) % 7) - 7 * i64::from(-n - 1)
        };
        (first..=last).contains(&day).then_some(day)
    }

    /// The weekdays of BYDAY within `first..=last`.
    fn days_by_weekday(&self, first: i64, last: i64, out: &mut Vec<i64>) {
        for &(n, wd) in &self.byday {
            match n {
                Some(n) => out.extend(Self::nth(first, last, n, wd)),
                None => {
                    let mut d = first + i64::from((wd + 7 - weekday(first)) % 7);
                    while d <= last {
                        out.push(d);
                        d += 7;
                    }
                }
            }
        }
    }

    fn month_days(&self, year: i32, month: u8, start_day: u8, out: &mut Vec<i64>) {
        let len = i32::from(days_in_month(year, month));
        let first = days_from_civil(year, month, 1);
        if !self.bymonthday.is_empty() {
            // BYDAY beside it narrows the days, ordinals and all.
            let mut named = Vec::new();
            self.days_by_weekday(first, first + i64::from(len - 1), &mut named);
            for &n in &self.bymonthday {
                let d = if n > 0 { n } else { len + 1 + n };
                if (1..=len).contains(&d) {
                    let day = first + i64::from(d - 1);
                    if self.byday.is_empty() || named.contains(&day) {
                        out.push(day);
                    }
                }
            }
        } else if !self.byday.is_empty() {
            self.days_by_weekday(first, first + i64::from(len - 1), out);
        } else if i32::from(start_day) <= len {
            out.push(first + i64::from(start_day) - 1);
        }
    }

    /// The first day of period `k` and the dates it holds, in order.
    fn period(&self, start_day: i64, k: i64) -> Option<(i64, Vec<i64>)> {
        let (sy, sm, sd) = civil_from_days(start_day);
        let step = k.checked_mul(self.interval)?;
        let mut out = Vec::new();
        let in_months = |m: u8| self.bymonth.is_empty() || self.bymonth.contains(&m);
        let first = match self.freq {
            Freq::Daily => {
                let day = start_day.checked_add(step)?;
                let (y, m, d) = civil_from_days(day);
                let len = i32::from(days_in_month(y, m));
                let by_monthday = self.bymonthday.is_empty() || self.bymonthday.iter().any(|&n| (if n > 0 { n } else { len + 1 + n }) == i32::from(d));
                if in_months(m) && by_monthday && self.weekday_listed(day) {
                    out.push(day);
                }
                day
            }
            Freq::Weekly => {
                let week = start_day - i64::from((weekday(start_day) + 7 - self.wkst) % 7) + 7 * step;
                for day in week..week + 7 {
                    let wanted = if self.byday.is_empty() { weekday(day) == weekday(start_day) } else { self.weekday_listed(day) };
                    if wanted && in_months(civil_from_days(day).1) {
                        out.push(day);
                    }
                }
                week
            }
            Freq::Monthly => {
                let months = i64::from(sy) * 12 + i64::from(sm) - 1 + step;
                let (y, m) = (i32::try_from(months.div_euclid(12)).ok()?, months.rem_euclid(12) as u8 + 1);
                if y > 9999 {
                    return None;
                }
                if in_months(m) {
                    self.month_days(y, m, sd, &mut out);
                }
                days_from_civil(y, m, 1)
            }
            Freq::Yearly => {
                let y = i32::try_from(i64::from(sy) + step).ok().filter(|y| *y <= 9999)?;
                let first = days_from_civil(y, 1, 1);
                if !self.bymonth.is_empty() {
                    for &m in &self.bymonth {
                        self.month_days(y, m, sd, &mut out);
                    }
                } else if !self.bymonthday.is_empty() {
                    for m in 1..=12 {
                        self.month_days(y, m, sd, &mut out);
                    }
                } else if !self.byday.is_empty() {
                    self.days_by_weekday(first, days_from_civil(y, 12, 31), &mut out);
                } else if sd <= days_in_month(y, sm) {
                    out.push(days_from_civil(y, sm, sd));
                }
                first
            }
        };
        out.sort_unstable();
        out.dedup();
        if !self.bysetpos.is_empty() {
            let n = out.len() as i32;
            let mut picked: Vec<i64> = self.bysetpos.iter().filter_map(|&p| usize::try_from(if p > 0 { p - 1 } else { n + p }).ok().and_then(|i| out.get(i).copied())).collect();
            picked.sort_unstable();
            picked.dedup();
            out = picked;
        }
        Some((first, out))
    }

    /// A period at or before the one holding `day`: where to begin when the
    /// instances before it don't have to be counted.
    fn period_before(&self, start_day: i64, day: i64) -> i64 {
        if day <= start_day {
            return 0;
        }
        let (sy, sm, _) = civil_from_days(start_day);
        let (y, m, _) = civil_from_days(day);
        let periods = match self.freq {
            Freq::Daily => day - start_day,
            Freq::Weekly => (day - start_day) / 7,
            Freq::Monthly => (i64::from(y) * 12 + i64::from(m)) - (i64::from(sy) * 12 + i64::from(sm)),
            Freq::Yearly => i64::from(y - sy),
        };
        (periods / self.interval - 2).max(0)
    }

    /// The starts of the instances from `start` (which is the first one) that
    /// fall on the days `from_day..=to_day`. `to_utc` turns a wall time into
    /// an instant, for an UNTIL written in UTC.
    pub fn between(&self, start: i64, from_day: i64, to_day: i64, to_utc: impl Fn(i64) -> i64) -> Vec<i64> {
        let (start_day, time) = (start.div_euclid(DAY), start.rem_euclid(DAY));
        let past_until = |at: i64| match self.until {
            None => false,
            Some(Until::Date(d)) => at.div_euclid(DAY) > d,
            Some(Until::Wall(w)) => at > w,
            Some(Until::Utc(u)) => to_utc(at) > u,
        };
        let mut hits = Vec::new();
        let mut made = 1u32;
        if (from_day..=to_day).contains(&start_day) && self.count != Some(0) {
            hits.push(start);
        }
        let first_k = if self.count.is_some() { 0 } else { self.period_before(start_day, from_day) };
        for k in first_k..first_k + MAX_PERIODS {
            let Some((period_first, days)) = self.period(start_day, k) else { break };
            if period_first > to_day {
                break;
            }
            for day in days {
                let at = day * DAY + time;
                if at <= start {
                    continue;
                }
                if past_until(at) || self.count.is_some_and(|c| made >= c) || day > to_day || hits.len() >= MAX_HITS {
                    return hits;
                }
                made = made.saturating_add(1);
                if day >= from_day {
                    hits.push(at);
                }
            }
        }
        hits
    }
}

//! Reading a calendar file (iCalendar, RFC 5545) into the Today page's events.
//!
//! The file comes from a link someone pasted, so all of it is treated as
//! untrusted: every list is capped, nothing in it is opened or run, and the
//! only links kept are meeting links on known services (`agenda::join_ok`).
//!
//! Only the days asked for are expanded ([`Calendar::events`]). Time zones
//! come from the file's own VTIMEZONE blocks (Google, iCloud and Outlook all
//! write them); a zone the file doesn't define is asked of [`Zones`].

pub mod rrule;
#[cfg(test)]
mod tests;

use crate::agenda::{self, Event};
use crate::datetime::{civil_from_days, days_from_civil, days_in_month};
use rrule::{Rule, Until, DAY};
use std::collections::{HashMap, HashSet};

const MAX_LINE: usize = 64 * 1024;
const MAX_EVENTS: usize = 50_000;
const MAX_ZONES: usize = 200;
const MAX_DATES: usize = 5_000;
const MAX_OUT: usize = 2_000;
const MAX_TEXT: usize = 200;
/// Notes kept of an event.
const MAX_NOTES: usize = 1_200;

/// What the file doesn't say about time: the PC's own zone, and zones named
/// without a definition.
pub trait Zones {
    /// Seconds east of UTC on this PC at the instant `utc`.
    fn pc_offset(&self, utc: i64) -> i32;
    /// A wall time in the zone called `name` as an instant; None if unknown
    /// (the time is then read as the PC's own).
    fn named_to_utc(&self, name: &str, wall: i64) -> Option<i64>;

    /// A wall time on the PC's clock as an instant.
    fn pc_to_utc(&self, wall: i64) -> i64 {
        let near = wall - i64::from(self.pc_offset(wall));
        wall - i64::from(self.pc_offset(near))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Zone {
    Floating,
    Utc,
    Named(String),
}

/// A DATE or DATE-TIME value: seconds on its own clock.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Stamp {
    wall: i64,
    date: bool,
    zone: Zone,
}

#[derive(Default)]
struct VEvent {
    uid: String,
    title: String,
    place: String,
    notes: String,
    /// The meeting link and how much the property it came from is trusted.
    join: Option<(u8, String)>,
    link: Option<String>,
    start: Option<Stamp>,
    end: Option<Stamp>,
    duration: Option<i64>,
    rule: Option<Rule>,
    rdates: Vec<Stamp>,
    exdates: Vec<Stamp>,
    recurrence_id: Option<Stamp>,
    cancelled: bool,
}

/// One STANDARD or DAYLIGHT block of a VTIMEZONE.
#[derive(Default)]
struct Observance {
    start: Option<i64>,
    from: i32,
    to: i32,
    rule: Option<Rule>,
    rdates: Vec<i64>,
}

#[derive(Default)]
pub struct Calendar {
    /// X-WR-CALNAME, a suggested name.
    pub name: Option<String>,
    events: Vec<VEvent>,
    zones: HashMap<String, Vec<Observance>>,
}

// ---------------------------------------------------------------- lines

/// Lines with their folded continuations joined (a fold may split a letter's
/// bytes, so this works on bytes).
fn unfold(data: &[u8]) -> impl Iterator<Item = String> + '_ {
    let mut raw = data.split(|b| *b == b'\n').map(|l| l.strip_suffix(b"\r").unwrap_or(l)).peekable();
    std::iter::from_fn(move || {
        let mut line = raw.next()?.to_vec();
        while let Some(next) = raw.peek() {
            if !matches!(next.first(), Some(b' ' | b'\t')) {
                break;
            }
            if line.len() < MAX_LINE {
                line.extend_from_slice(&next[1..]);
            }
            raw.next();
        }
        line.truncate(MAX_LINE);
        Some(String::from_utf8_lossy(&line).into_owned())
    })
}

struct Line<'a> {
    name: String,
    params: Vec<(String, String)>,
    value: &'a str,
}

impl Line<'_> {
    fn param(&self, name: &str) -> Option<&str> {
        self.params.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

/// `NAME;P=v;Q="a:b":value`.
fn content_line(s: &str) -> Option<Line<'_>> {
    let mut quoted = false;
    let mut cuts = Vec::new();
    let mut colon = None;
    for (i, c) in s.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ';' if !quoted && cuts.len() < 20 => cuts.push(i),
            ':' if !quoted => {
                colon = Some(i);
                break;
            }
            _ => {}
        }
    }
    let colon = colon?;
    let head_end = cuts.first().copied().unwrap_or(colon);
    let mut params = Vec::new();
    for (n, &at) in cuts.iter().enumerate() {
        let end = cuts.get(n + 1).copied().unwrap_or(colon);
        if let Some((k, v)) = s[at + 1..end].split_once('=') {
            params.push((k.to_ascii_uppercase(), v.trim_matches('"').to_string()));
        }
    }
    Some(Line { name: s[..head_end].to_ascii_uppercase(), params, value: &s[colon + 1..] })
}

/// TEXT escapes: `\n`, `\,`, `\;`, `\\`.
fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n' | 'N') => out.push('\n'),
            Some(x) => out.push(x),
            None => {}
        }
    }
    out
}

/// One line of words for the island: no control or direction-override
/// characters, not too long.
fn tidy(s: &str) -> String {
    clean(s, MAX_TEXT)
}

fn clean(s: &str, max: usize) -> String {
    let clean: String = s.chars().map(|c| if c.is_control() || c.is_whitespace() { ' ' } else { c }).filter(|c| !matches!(*c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')).collect();
    clean.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(max).collect()
}

/// An event's notes as plain lines: the markup some calendars write taken out,
/// no control or direction-override characters, no empty lines.
fn notes(s: &str) -> String {
    let mut plain = String::new();
    let mut tag: Option<String> = None;
    for c in s.chars().take(20_000) {
        match (&mut tag, c) {
            (None, '<') => tag = Some(String::new()),
            (None, c) => plain.push(c),
            (Some(t), '>') => {
                let name = t.trim_start_matches('/').split([' ', '/']).next().unwrap_or("").to_ascii_lowercase();
                if ["br", "p", "div", "li", "tr", "ul", "ol"].contains(&name.as_str()) {
                    plain.push('\n');
                } else if t.starts_with("http") {
                    // A link written between angle brackets stays.
                    plain.push_str(t);
                }
                tag = None;
            }
            (Some(t), c) => t.push(c),
        }
    }
    // A "<" with no ">" after it was never a tag.
    if let Some(t) = tag {
        plain.push('<');
        plain.push_str(&t);
    }
    let plain = plain.replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&");
    let lines: Vec<String> = plain.lines().map(|l| clean(l, MAX_NOTES)).filter(|l| !l.is_empty()).collect();
    lines.join("\n").chars().take(MAX_NOTES).collect()
}

// ---------------------------------------------------------------- values

fn digits(s: &str) -> Option<i64> {
    (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok()).flatten()
}

/// `20261229` or `20261229T140000[Z]`: (seconds on its clock, date only, UTC).
fn date_time(s: &str) -> Option<(i64, bool, bool)> {
    let s = s.trim();
    let (y, m, d) = (digits(s.get(0..4)?)? as i32, digits(s.get(4..6)?)? as u8, digits(s.get(6..8)?)? as u8);
    if !(1..=12).contains(&m) || d == 0 || d > days_in_month(y, m) {
        return None;
    }
    let day = days_from_civil(y, m, d) * DAY;
    if s.len() == 8 {
        return Some((day, true, false));
    }
    if s.get(8..9)? != "T" {
        return None;
    }
    let (h, min, sec) = (digits(s.get(9..11)?)?, digits(s.get(11..13)?)?, digits(s.get(13..15)?)?);
    let utc = match s.get(15..)? {
        "" => false,
        "Z" | "z" => true,
        _ => return None,
    };
    (h < 24 && min < 60 && sec < 61).then_some((day + h * 3600 + min * 60 + sec.min(59), false, utc))
}

fn stamps(line: &Line) -> Vec<Stamp> {
    let tzid = line.param("TZID").map(|z| z.trim().to_string()).filter(|z| !z.is_empty() && z.len() <= 120);
    line.value
        .split(',')
        .take(MAX_DATES)
        .filter_map(|v| {
            // An RDATE period: its start.
            let v = v.split('/').next()?;
            let (wall, date, utc) = date_time(v)?;
            let zone = match &tzid {
                _ if utc => Zone::Utc,
                _ if date => Zone::Floating,
                Some(z) if ["UTC", "Etc/UTC", "GMT", "Etc/GMT"].iter().any(|u| z.eq_ignore_ascii_case(u)) => Zone::Utc,
                Some(z) => Zone::Named(z.clone()),
                None => Zone::Floating,
            };
            Some(Stamp { wall, date, zone })
        })
        .collect()
}

/// `P1DT2H30M`, `PT45M`, `P2W`.
fn duration(s: &str) -> Option<i64> {
    let s = s.trim().trim_start_matches('+');
    let body = s.strip_prefix('P')?;
    let (mut total, mut num, mut time) = (0i64, 0i64, false);
    for c in body.chars() {
        match c {
            '0'..='9' => num = num.checked_mul(10)?.checked_add(i64::from(c as u8 - b'0'))?,
            'T' => time = true,
            _ => {
                let unit = match (c, time) {
                    ('W', false) => 7 * DAY,
                    ('D', false) => DAY,
                    ('H', true) => 3600,
                    ('M', true) => 60,
                    ('S', true) => 1,
                    _ => return None,
                };
                total = total.checked_add(num.checked_mul(unit)?)?;
                num = 0;
            }
        }
    }
    (total <= 3660 * DAY).then_some(total)
}

/// `+0530`, `-080000`.
fn utc_offset(s: &str) -> Option<i32> {
    let s = s.trim();
    let sign = match s.get(..1)? {
        "+" => 1,
        "-" => -1,
        _ => return None,
    };
    let (h, m) = (digits(s.get(1..3)?)?, digits(s.get(3..5)?)?);
    let sec = s.get(5..7).and_then(digits).unwrap_or(0);
    (h < 24 && m < 60).then_some(sign * (h * 3600 + m * 60 + sec) as i32)
}

fn until(v: &str) -> Option<Until> {
    let (wall, date, utc) = date_time(v)?;
    Some(if date { Until::Date(wall.div_euclid(DAY)) } else if utc { Until::Utc(wall) } else { Until::Wall(wall) })
}

/// The first meeting link in `text`.
fn meeting_link(text: &str) -> Option<String> {
    text.match_indices("https://").take(50).find_map(|(at, _)| {
        let rest = &text[at..];
        let end = rest.find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | ')' | '(' | '[' | ']')).unwrap_or(rest.len());
        let url = rest[..end].trim_end_matches(['.', ',', ';', ':', '!', '?']);
        agenda::join_ok(url).then(|| url.to_string())
    })
}

// ---------------------------------------------------------------- reading

fn event_line(e: &mut VEvent, l: &Line) {
    let join = |e: &mut VEvent, rank: u8, text: &str| {
        if e.join.as_ref().is_none_or(|(r, _)| rank < *r) {
            if let Some(url) = meeting_link(text) {
                e.join = Some((rank, url));
            }
        }
    };
    match l.name.as_str() {
        "UID" => e.uid = l.value.chars().take(300).collect(),
        "SUMMARY" => e.title = tidy(&unescape(l.value)),
        "LOCATION" => {
            let v = unescape(l.value);
            join(e, 2, &v);
            e.place = tidy(&v);
        }
        "DESCRIPTION" => {
            let v = unescape(l.value);
            join(e, 3, &v);
            e.notes = notes(&v);
        }
        "X-GOOGLE-CONFERENCE" | "X-MICROSOFT-SKYPETEAMSMEETINGURL" => join(e, 0, l.value),
        "URL" => {
            join(e, 1, l.value);
            if agenda::open_ok(l.value) {
                e.link = Some(l.value.to_string());
            }
        }
        "DTSTART" => e.start = stamps(l).into_iter().next(),
        "DTEND" => e.end = stamps(l).into_iter().next(),
        "DURATION" => e.duration = duration(l.value),
        "RRULE" => e.rule = Rule::parse(l.value, until),
        "RDATE" if e.rdates.len() < MAX_DATES => e.rdates.extend(stamps(l)),
        "EXDATE" if e.exdates.len() < MAX_DATES => e.exdates.extend(stamps(l)),
        "RECURRENCE-ID" => e.recurrence_id = stamps(l).into_iter().next(),
        "STATUS" => e.cancelled = l.value.trim().eq_ignore_ascii_case("CANCELLED"),
        _ => {}
    }
}

fn observance_line(o: &mut Observance, l: &Line) {
    match l.name.as_str() {
        "DTSTART" => o.start = date_time(l.value).map(|(w, _, _)| w),
        "TZOFFSETFROM" => o.from = utc_offset(l.value).unwrap_or(0),
        "TZOFFSETTO" => o.to = utc_offset(l.value).unwrap_or(0),
        "RRULE" => o.rule = Rule::parse(l.value, until),
        "RDATE" if o.rdates.len() < MAX_DATES => o.rdates.extend(stamps(l).iter().map(|s| s.wall)),
        _ => {}
    }
}

/// Reads a calendar file. None when it isn't one (an error page, say).
pub fn parse(data: &[u8]) -> Option<Calendar> {
    let data = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data);
    let mut cal = Calendar::default();
    let mut seen = false;
    // The components we are inside of.
    let mut stack: Vec<String> = Vec::new();
    let mut event = VEvent::default();
    let mut tzid = String::new();
    let mut zone: Vec<Observance> = Vec::new();
    let mut observance = Observance::default();
    for text in unfold(data) {
        let Some(line) = content_line(&text) else { continue };
        match line.name.as_str() {
            "BEGIN" => {
                let what = line.value.trim().to_ascii_uppercase();
                match what.as_str() {
                    "VCALENDAR" => seen = true,
                    "VEVENT" => event = VEvent::default(),
                    "VTIMEZONE" => {
                        tzid.clear();
                        zone.clear();
                    }
                    "STANDARD" | "DAYLIGHT" => observance = Observance::default(),
                    _ => {}
                }
                if stack.len() < 16 {
                    stack.push(what);
                }
            }
            "END" => {
                let what = line.value.trim().to_ascii_uppercase();
                if stack.last() != Some(&what) {
                    continue;
                }
                stack.pop();
                match what.as_str() {
                    // A cancelled instance of a series need not say when it would have started.
                    "VEVENT" if (event.start.is_some() || (event.cancelled && event.recurrence_id.is_some())) && cal.events.len() < MAX_EVENTS => cal.events.push(std::mem::take(&mut event)),
                    "VTIMEZONE" if !tzid.is_empty() && cal.zones.len() < MAX_ZONES => {
                        cal.zones.insert(std::mem::take(&mut tzid), std::mem::take(&mut zone));
                    }
                    "STANDARD" | "DAYLIGHT" if observance.start.is_some() && zone.len() < 500 => zone.push(std::mem::take(&mut observance)),
                    _ => {}
                }
            }
            // Properties of a VALARM and the like stay out of the event.
            _ => match stack.last().map(String::as_str) {
                Some("VEVENT") => event_line(&mut event, &line),
                Some("VTIMEZONE") if line.name == "TZID" => tzid = line.value.trim().to_string(),
                Some("STANDARD" | "DAYLIGHT") => observance_line(&mut observance, &line),
                Some("VCALENDAR") if line.name == "X-WR-CALNAME" => cal.name = Some(tidy(&unescape(line.value))).filter(|n| !n.is_empty()),
                _ => {}
            },
        }
    }
    seen.then_some(cal)
}

// ---------------------------------------------------------------- time

/// The offset a VTIMEZONE gives the wall time `wall`. A time the clocks
/// skipped takes the offset from before the jump, and one they repeated means
/// its first pass (RFC 5545, 3.3.5).
fn zone_offset(zone: &[Observance], wall: i64) -> Option<i32> {
    let day = wall.div_euclid(DAY);
    let mut latest: Option<(i64, &Observance)> = None;
    for o in zone {
        let start = o.start?;
        let mut onsets: Vec<i64> = o.rdates.clone();
        onsets.push(start);
        if let Some(rule) = &o.rule {
            // Two years back covers a yearly rule; an UNTIL in UTC is close
            // enough read on the old clock.
            onsets.extend(rule.between(start, day - 800, day + 1, |w| w - i64::from(o.from)));
            if let Some(last) = last_onset(rule, start, day, o.from) {
                onsets.push(last);
            }
        }
        for at in onsets.into_iter().filter(|at| *at <= wall) {
            if latest.is_none_or(|(l, _)| at > l) {
                latest = Some((at, o));
            }
        }
    }
    match latest {
        Some((at, o)) if o.to > o.from && wall < at + i64::from(o.to - o.from) => Some(o.from),
        Some((_, o)) => Some(o.to),
        None => zone.iter().min_by_key(|o| o.start).map(|o| o.from),
    }
}

/// A rule that ended long ago (a zone that stopped using summer time): its
/// last onset still sets today's offset.
fn last_onset(rule: &Rule, start: i64, day: i64, from: i32) -> Option<i64> {
    let end = match rule.until? {
        Until::Date(d) => d,
        Until::Wall(w) | Until::Utc(w) => w.div_euclid(DAY),
    };
    (end < day - 800).then(|| rule.between(start, end - 800, end + 1, |w| w - i64::from(from)).last().copied()).flatten()
}

impl Calendar {
    fn to_utc(&self, zone: &Zone, wall: i64, z: &dyn Zones) -> i64 {
        match zone {
            Zone::Utc => wall,
            Zone::Floating => z.pc_to_utc(wall),
            Zone::Named(name) => match self.zones.get(name).and_then(|o| zone_offset(o, wall)) {
                Some(offset) => wall - i64::from(offset),
                None => z.named_to_utc(name, wall).unwrap_or_else(|| z.pc_to_utc(wall)),
            },
        }
    }

    fn stamp_utc(&self, s: &Stamp, z: &dyn Zones) -> i64 {
        self.to_utc(&s.zone, s.wall, z)
    }

    /// The events on the PC's days `from_day..to_day` (days since 1970-01-01),
    /// by start.
    pub fn events(&self, from_day: i64, to_day: i64, z: &dyn Zones) -> Vec<Event> {
        // Instances of a series that were moved, changed or cancelled.
        let mut changed: HashSet<(&str, i64)> = HashSet::new();
        for e in &self.events {
            if let Some(id) = &e.recurrence_id {
                changed.insert((e.uid.as_str(), if id.date { id.wall } else { self.stamp_utc(id, z) }));
            }
        }
        let mut out: Vec<(i64, Event)> = Vec::new();
        for e in &self.events {
            let Some(start) = &e.start else { continue };
            if e.cancelled {
                continue;
            }
            let length = self.length(e, start, z);
            let span_days = length / DAY + 1;
            // Wall days in the event's zone that can reach the window: two
            // spare days cover any offset between the zones.
            let (first, last) = (from_day - span_days - 2, to_day + 2);
            let mut walls: Vec<i64> = match (&e.rule, &e.recurrence_id) {
                (Some(rule), None) => rule.between(start.wall, first, last, |w| self.to_utc(&start.zone, w, z)),
                _ => (first..=last).contains(&start.wall.div_euclid(DAY)).then_some(start.wall).into_iter().collect(),
            };
            let mut extra: Vec<Stamp> = Vec::new();
            if e.recurrence_id.is_none() {
                extra.extend(e.rdates.iter().filter(|r| (first..=last).contains(&r.wall.div_euclid(DAY))).cloned());
            }
            let series = e.recurrence_id.is_none() && (e.rule.is_some() || !e.rdates.is_empty());
            let mut all: Vec<Stamp> = walls.drain(..).map(|wall| Stamp { wall, date: start.date, zone: start.zone.clone() }).collect();
            all.append(&mut extra);
            let mut had = HashSet::new();
            for s in all {
                let utc = if s.date { s.wall } else { self.stamp_utc(&s, z) };
                if !had.insert(utc) {
                    continue;
                }
                if series {
                    let excluded = e.exdates.iter().any(|x| if x.date { x.wall.div_euclid(DAY) == s.wall.div_euclid(DAY) } else { self.stamp_utc(x, z) == utc });
                    if excluded || changed.contains(&(e.uid.as_str(), utc)) {
                        continue;
                    }
                }
                if let Some(ev) = self.shown(e, &s, utc, length, from_day, to_day, z) {
                    out.push(ev);
                }
                if out.len() >= MAX_OUT {
                    break;
                }
            }
            if out.len() >= MAX_OUT {
                break;
            }
        }
        out.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.title.cmp(&b.1.title)));
        out.into_iter().map(|(_, e)| e).collect()
    }

    /// How long each instance lasts, in seconds.
    fn length(&self, e: &VEvent, start: &Stamp, z: &dyn Zones) -> i64 {
        let length = match (&e.end, e.duration) {
            (Some(end), _) if start.date => end.wall - start.wall,
            (Some(end), _) => self.stamp_utc(end, z) - self.stamp_utc(start, z),
            (None, Some(d)) => d,
            (None, None) => 0,
        };
        let length = length.clamp(0, 3660 * DAY);
        if start.date {
            (length / DAY).max(1) * DAY
        } else {
            length
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn shown(&self, e: &VEvent, s: &Stamp, utc: i64, length: i64, from_day: i64, to_day: i64, z: &dyn Zones) -> Option<(i64, Event)> {
        let (start, end) = if s.date {
            (s.wall, s.wall + length)
        } else {
            let end = utc + length;
            (utc + i64::from(z.pc_offset(utc)), end + i64::from(z.pc_offset(end)))
        };
        if start >= to_day * DAY || end.max(start + 1) <= from_day * DAY {
            return None;
        }
        let text = |at: i64| {
            let (y, m, d) = civil_from_days(at.div_euclid(DAY));
            if s.date {
                format!("{y:04}-{m:02}-{d:02}")
            } else {
                let t = at.rem_euclid(DAY);
                format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", t / 3600, t / 60 % 60)
            }
        };
        let place = Some(e.place.clone()).filter(|p| !p.is_empty() && !p.starts_with("http"));
        let event = Event {
            title: e.title.clone(),
            start: text(start),
            end: text(end),
            all_day: s.date,
            place,
            join: e.join.as_ref().map(|(_, u)| u.clone()),
            link: e.link.clone(),
            description: Some(e.notes.clone()).filter(|n| !n.is_empty()),
            calendar: 0,
        };
        Some((start, event))
    }
}

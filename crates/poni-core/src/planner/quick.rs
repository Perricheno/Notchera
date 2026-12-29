//! The quick line: "Dentist tomorrow 15:30", "Стоматолог в пятницу в 9".
//!
//! A time may be anywhere ("15:30", "3pm", "3:30 PM", "15:00-16:00", "at 15",
//! "в 9"); a day word ("today", "tomorrow", "Friday", "завтра", "в среду")
//! only at the start or the end, so a sentence that merely mentions a day
//! keeps its words. What is left is the title.

use crate::datetime::weekday_from_days;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Quick {
    pub title: String,
    pub day: Option<i64>,
    /// Minute of the day.
    pub start: Option<u16>,
    /// Minutes, when a range was written.
    pub len: Option<u16>,
}

/// A word without the punctuation around it, in lower case.
fn bare(w: &str) -> String {
    w.trim_matches(|c: char| matches!(c, ',' | ';' | '.' | '!' | '?' | '(' | ')')).to_lowercase()
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Clock {
    hour: u16,
    minute: u16,
    /// Some(true) = pm.
    half: Option<bool>,
    /// "15:30" rather than "3".
    minutes_written: bool,
}

impl Clock {
    fn minute_of_day(self) -> u16 {
        let h = match self.half {
            Some(true) => self.hour % 12 + 12,
            Some(false) => self.hour % 12,
            None => self.hour,
        };
        h * 60 + self.minute
    }
}

fn number(s: &str) -> Option<u16> {
    (!s.is_empty() && s.len() <= 2 && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok()).flatten()
}

/// "15:30", "9", "3pm", "3:30pm".
fn clock(w: &str) -> Option<Clock> {
    let (body, half) = match (w.strip_suffix("pm"), w.strip_suffix("am")) {
        (Some(b), _) => (b, Some(true)),
        (_, Some(b)) => (b, Some(false)),
        _ => (w, None),
    };
    let (h, m, minutes_written) = match body.split_once(':') {
        Some((h, m)) if m.len() == 2 => (number(h)?, number(m)?, true),
        Some(_) => return None,
        None => (number(body)?, 0, false),
    };
    let fits = if half.is_some() { (1..=12).contains(&h) } else { h < 24 };
    (fits && m < 60).then_some(Clock { hour: h, minute: m, half, minutes_written })
}

/// A time starting at word `i`: the clock (with an "am"/"pm" word after it)
/// and how many words it took.
fn clock_at(words: &[String], i: usize) -> Option<(Clock, usize)> {
    let mut c = clock(words.get(i)?)?;
    let mut n = 1;
    if c.half.is_none() && (1..=12).contains(&c.hour) {
        match words.get(i + 1).map(String::as_str) {
            Some("pm") => (c.half, n) = (Some(true), 2),
            Some("am") => (c.half, n) = (Some(false), 2),
            _ => {}
        }
    }
    Some((c, n))
}

fn at_word(w: &str) -> bool {
    matches!(w, "at" | "в" | "во" | "с" | "from")
}

/// The first time in the line: the words it takes and the start and length.
fn find_time(words: &[String]) -> Option<(std::ops::Range<usize>, u16, Option<u16>)> {
    for i in 0..words.len() {
        let preposed = i > 0 && at_word(&words[i - 1]);
        let from = if preposed { i - 1 } else { i };
        // "15:00-16:00" in one word.
        if let Some((a, b)) = words[i].split_once(['-', '\u{2013}', '\u{2014}']) {
            if let (Some(a), Some(b)) = (clock(a), clock(b)) {
                if (a.minutes_written || a.half.is_some() || preposed) && (b.minutes_written || b.half.is_some() || preposed) {
                    return Some((from..i + 1, a.minute_of_day(), length(a, b)));
                }
            }
        }
        let Some((mut a, n)) = clock_at(words, i) else { continue };
        // A bare number is a time only after "at" / "в".
        if !(a.minutes_written || a.half.is_some() || preposed) {
            continue;
        }
        // "at 3" is the afternoon.
        if !a.minutes_written && a.half.is_none() && (1..=7).contains(&a.hour) {
            a.half = Some(true);
        }
        let mut end = i + n;
        let mut len = None;
        if matches!(words.get(end).map(String::as_str), Some("-" | "\u{2013}" | "\u{2014}" | "to" | "до")) {
            if let Some((b, m)) = clock_at(words, end + 1) {
                if b.minutes_written || b.half.is_some() {
                    len = length(a, b);
                    end += 1 + m;
                }
            }
        }
        return Some((from..end, a.minute_of_day(), len));
    }
    None
}

fn length(a: Clock, b: Clock) -> Option<u16> {
    let (a, b) = (a.minute_of_day(), b.minute_of_day());
    (b > a).then(|| b - a)
}

/// 0 = Sunday.
fn weekday(w: &str) -> Option<u8> {
    Some(match w {
        "sunday" | "воскресенье" | "вс" => 0,
        "monday" | "mon" | "понедельник" | "пн" => 1,
        "tuesday" | "tue" | "tues" | "вторник" | "вт" => 2,
        "wednesday" | "среда" | "среду" | "ср" => 3,
        "thursday" | "thu" | "thur" | "thurs" | "четверг" | "чт" => 4,
        "friday" | "fri" | "пятница" | "пятницу" | "пт" => 5,
        "saturday" | "суббота" | "субботу" | "сб" => 6,
        _ => return None,
    })
}

/// The day a word means: a weekday is the coming one, never today.
fn day_word(w: &str, today: i64) -> Option<i64> {
    Some(match w {
        "today" | "сегодня" => today,
        "tomorrow" | "завтра" => today + 1,
        "послезавтра" => today + 2,
        _ => {
            let want = i64::from(weekday(w)?);
            today + (want - i64::from(weekday_from_days(today)) + 6).rem_euclid(7) + 1
        }
    })
}

fn before_day(w: &str) -> bool {
    matches!(w, "on" | "в" | "во" | "next")
}

/// Reads the quick line on the day `today` (days since 1970-01-01).
pub fn parse_quick(line: &str, today: i64) -> Quick {
    let mut raw: Vec<&str> = line.split_whitespace().collect();
    let mut words: Vec<String> = raw.iter().map(|w| bare(w)).collect();
    let mut q = Quick::default();
    if let Some((range, start, len)) = find_time(&words) {
        q.start = Some(start);
        q.len = len;
        raw.drain(range.clone());
        words.drain(range);
    }
    // The end first ("Dentist tomorrow"), then the start ("Завтра зубной").
    let n = words.len();
    if let Some(day) = n.checked_sub(1).and_then(|i| day_word(&words[i], today)) {
        q.day = Some(day);
        let from = if n >= 2 && before_day(&words[n - 2]) { n - 2 } else { n - 1 };
        raw.truncate(from);
        words.truncate(from);
    } else {
        let skip = usize::from(words.len() > 1 && before_day(&words[0]));
        if let Some(day) = words.get(skip).and_then(|w| day_word(w, today)) {
            q.day = Some(day);
            raw.drain(..=skip);
        }
    }
    let title = raw.join(" ");
    q.title = title.trim_matches(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | ':' | '-' | '\u{2013}' | '\u{2014}')).to_string();
    q
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agenda::day_num;

    /// A Tuesday.
    const TODAY: &str = "2026-12-29";

    fn t() -> i64 {
        day_num(TODAY).unwrap()
    }

    fn read(line: &str) -> (String, Option<i64>, Option<(u16, u16)>, Option<u16>) {
        let q = parse_quick(line, t());
        (q.title, q.day.map(|d| d - t()), q.start.map(|s| (s / 60, s % 60)), q.len)
    }

    fn is(line: &str, title: &str, day: Option<i64>, at: Option<(u16, u16)>) {
        let got = read(line);
        assert_eq!((got.0.as_str(), got.1, got.2), (title, day, at), "{line}");
    }

    #[test]
    fn times_in_their_many_shapes() {
        is("Dentist 15:30", "Dentist", None, Some((15, 30)));
        is("15:30 Dentist", "Dentist", None, Some((15, 30)));
        is("Dentist at 15:30", "Dentist", None, Some((15, 30)));
        is("Dentist at 15", "Dentist", None, Some((15, 0)));
        is("Coffee 3pm", "Coffee", None, Some((15, 0)));
        is("Coffee 3 PM", "Coffee", None, Some((15, 0)));
        is("Gym 7:15am", "Gym", None, Some((7, 15)));
        is("Lunch 12pm", "Lunch", None, Some((12, 0)));
        is("Party 12am", "Party", None, Some((0, 0)));
        is("Call at 3", "Call", None, Some((15, 0)));
        is("Звонок в 9", "Звонок", None, Some((9, 0)));
        is("Звонок в 9:05 с Аней", "Звонок с Аней", None, Some((9, 5)));
    }

    #[test]
    fn ranges_give_a_length() {
        assert_eq!(read("Review 10:00-11:30").3, Some(90));
        assert_eq!(read("Review 10:00 \u{2013} 11:00").3, Some(60));
        assert_eq!(read("Встреча с 14:00 до 14:45"), ("Встреча".into(), None, Some((14, 0)), Some(45)));
        assert_eq!(read("Night shift 23:00-01:00").3, None, "over midnight: the start alone");
    }

    #[test]
    fn days_in_english_and_russian() {
        is("Dentist today", "Dentist", Some(0), None);
        is("Dentist tomorrow 15:30", "Dentist", Some(1), Some((15, 30)));
        is("Tomorrow dentist", "dentist", Some(1), None);
        is("Стоматолог завтра в 15:30", "Стоматолог", Some(1), Some((15, 30)));
        is("Сегодня спортзал 19:00", "спортзал", Some(0), Some((19, 0)));
        is("Послезавтра отчёт", "отчёт", Some(2), None);
        is("Demo on Friday", "Demo", Some(3), None);
        is("Demo next fri 11:00", "Demo", Some(3), Some((11, 0)));
        is("Баня в субботу", "Баня", Some(4), None);
        is("В понедельник планёрка в 10", "планёрка", Some(6), Some((10, 0)));
        is("Ср созвон", "созвон", Some(1), None);
        // Today's own weekday is next week's.
        is("Yoga Tuesday", "Yoga", Some(7), None);
        is("йога во вторник", "йога", Some(7), None);
    }

    #[test]
    fn ordinary_words_and_numbers_stay() {
        is("Buy 2 apples", "Buy 2 apples", None, None);
        is("Call about the Friday report", "Call about the Friday report", None, None);
        is("Sun cream", "Sun cream", None, None);
        is("Version 1.5 release", "Version 1.5 release", None, None);
        is("Room 25:00", "Room 25:00", None, None);
        is("Meet Ann, tomorrow, 18:00", "Meet Ann", Some(1), Some((18, 0)));
        is("", "", None, None);
        is("15:30", "", None, Some((15, 30)));
        is("завтра", "", Some(1), None);
    }
}

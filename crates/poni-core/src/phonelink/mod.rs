//! The iPhone link: what Apple's Shortcuts app sends from the person's iPhone
//! to this PC over their own network, and what the PC keeps of it.
//!
//! [`server`] is the small HTTP receiver. The bodies are read strictly here:
//! known fields only, every number in range. Shortcuts builds JSON from
//! variables, so a number may arrive as text ("6420", "4,7", "") and that is
//! accepted; anything else is not. To add a kind of thing the phone can send,
//! add a [`Payload`] variant and its route in [`parse`].
//!
//! A phone's key is a long random string it was shown once; only its SHA-256
//! is kept (sealed by the Windows crate), so the file holds nothing that
//! could be used to send.

pub mod server;

use crate::agenda::{day_key, day_num};
use crate::health::{HealthDay, HealthSnapshot, HealthSource};
use crate::sha256;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// Days of readings kept.
pub const KEEP_DAYS: i64 = 90;
pub const MAX_PHONES: usize = 8;
pub const DEFAULT_GOAL: u32 = 8000;
const MAX_SHARE: usize = 4000;

/// What is kept of a phone's key.
pub fn key_hash(token: &str) -> String {
    sha256::hex(&sha256::sha256(token.as_bytes()))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Phone {
    pub id: u32,
    pub label: String,
    /// [`key_hash`] of its key.
    pub key: String,
    /// Allowed at the PC.
    pub confirmed: bool,
    #[serde(default)]
    pub last_seen: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Battery {
    pub level: u8,
    pub charging: bool,
    /// When it arrived (unix seconds).
    pub at: i64,
}

/// The paired phones and their settings, as sealed on disk.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    /// Receiving is on: the receiver starts with the app.
    pub enabled: bool,
    pub goal: u32,
    pub phones: Vec<Phone>,
    pub battery: Option<Battery>,
}

impl Default for Saved {
    fn default() -> Self {
        Saved { enabled: false, goal: DEFAULT_GOAL, phones: Vec::new(), battery: None }
    }
}

/// One day's readings; any of them may be missing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reading {
    pub steps: Option<u32>,
    pub distance_m: Option<u32>,
    pub active_kcal: Option<u32>,
    pub exercise_min: Option<u32>,
    pub sleep_min: Option<u32>,
    pub heart_rate: Option<u32>,
}

impl Reading {
    /// Newer numbers replace older ones; what wasn't sent stays.
    fn update(&mut self, new: Reading) {
        self.steps = new.steps.or(self.steps);
        self.distance_m = new.distance_m.or(self.distance_m);
        self.active_kcal = new.active_kcal.or(self.active_kcal);
        self.exercise_min = new.exercise_min.or(self.exercise_min);
        self.sleep_min = new.sleep_min.or(self.sleep_min);
        self.heart_rate = new.heart_rate.or(self.heart_rate);
    }
}

/// The last [`KEEP_DAYS`] days, as sealed on disk.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Readings {
    pub days: BTreeMap<String, Reading>,
    /// When the phone last sent some (unix seconds).
    pub updated_at: i64,
}

impl Readings {
    /// False when the date is older than what is kept, or in the future
    /// (a day's grace for a phone ahead of the PC).
    pub fn add(&mut self, date: &str, r: Reading, today: &str, unix: i64) -> bool {
        let (Some(d), Some(t)) = (day_num(date), day_num(today)) else { return false };
        if d > t + 1 || d <= t - KEEP_DAYS {
            return false;
        }
        self.days.entry(day_key(d)).or_default().update(r);
        self.updated_at = unix;
        self.prune(today);
        true
    }

    /// True when something was dropped, so the file has to be written again.
    pub fn prune(&mut self, today: &str) -> bool {
        let Some(t) = day_num(today) else { return false };
        let before = self.days.len();
        self.days.retain(|k, _| day_num(k).is_some_and(|d| d > t - KEEP_DAYS && d <= t + 1));
        self.days.len() != before
    }

    /// The last seven days as the Health page draws them; None with nothing.
    pub fn snapshot(&self, goal: u32, today: &str) -> Option<HealthSnapshot> {
        let t = day_num(today)?;
        let days: Vec<HealthDay> = self
            .days
            .iter()
            .filter(|(k, r)| day_num(k).is_some_and(|d| d > t - 7 && d <= t) && (r.steps.is_some() || r.distance_m.is_some() || r.active_kcal.is_some()))
            .map(|(k, r)| HealthDay { date: k.clone(), steps: r.steps.unwrap_or(0), distance_m: r.distance_m, active_kcal: r.active_kcal })
            .collect();
        (!days.is_empty()).then_some(HealthSnapshot { goal, source: HealthSource::AppleHealth, updated_at: self.updated_at, days })
    }
}

/// Something a phone sent.
#[derive(Clone, PartialEq)]
pub enum Payload {
    Health { date: String, reading: Reading },
    Battery { level: u8, charging: bool },
    Share(String),
}

/// No health numbers or shared text in a log.
impl std::fmt::Debug for Payload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Payload::Health { .. } => "Health",
            Payload::Battery { .. } => "Battery",
            Payload::Share(_) => "Share",
        })
    }
}

/// The routes that take a body, after `/v1/`.
pub const ROUTES: [&str; 3] = ["health", "battery", "share"];

/// A number, or text holding one, as Shortcuts writes it: "" is nothing sent,
/// a comma may be the decimal point, spaces may group thousands.
fn number(map: &Map<String, Value>, key: &str, max: f64) -> Result<Option<f64>, String> {
    let bad = || format!("\"{key}\" isn't a number from 0 to {max}");
    let n = match map.get(key) {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Number(n)) => n.as_f64().ok_or_else(bad)?,
        Some(Value::String(s)) => {
            let mut s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
            if s.is_empty() {
                return Ok(None);
            }
            // "6,420.5" groups with commas; "4,7" is a decimal.
            s = if s.contains('.') { s.replace(',', "") } else { s.replace(',', ".") };
            if s.len() > 20 || !s.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
                return Err(bad());
            }
            s.parse().map_err(|_| bad())?
        }
        _ => return Err(bad()),
    };
    if n.is_finite() && (0.0..=max).contains(&n) {
        Ok(Some(n))
    } else {
        Err(bad())
    }
}

fn whole(n: Option<f64>) -> Option<u32> {
    n.map(|n| n.round() as u32)
}

/// Steps are always whole, so "6,420" and "6.420" are grouped thousands.
fn steps(map: &Map<String, Value>) -> Result<Option<u32>, String> {
    if let Some(Value::String(s)) = map.get("steps") {
        let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        let mut groups = s.split([',', '.']);
        let head = groups.next().unwrap_or("");
        let rest: Vec<&str> = groups.collect();
        let numeric = |g: &str| !g.is_empty() && g.bytes().all(|b| b.is_ascii_digit());
        if (1..=3).contains(&head.len()) && numeric(head) && !rest.is_empty() && rest.iter().all(|g| g.len() == 3 && numeric(g)) {
            let joined: String = std::iter::once(head).chain(rest).collect();
            return joined.parse::<u32>().ok().filter(|n| *n <= 200_000).map(Some).ok_or_else(|| "\"steps\" is too large".into());
        }
    }
    Ok(whole(number(map, "steps", 200_000.0)?))
}

/// Minutes asleep: minutes, hours, seconds, or "7:25[:00]".
fn sleep(map: &Map<String, Value>) -> Result<Option<u32>, String> {
    if let Some(Value::String(s)) = map.get("sleep_min") {
        if s.contains(':') {
            let parts: Vec<Option<u32>> = s.trim().split(':').map(|p| p.parse().ok()).collect();
            return match parts.as_slice() {
                [Some(h), Some(m)] | [Some(h), Some(m), Some(_)] if *h <= 24 && *m < 60 && h * 60 + m <= 1440 => Ok(Some(h * 60 + m)),
                _ => Err("\"sleep_min\" isn't a time".into()),
            };
        }
    }
    if let Some(m) = number(map, "sleep_min", 1440.0)? {
        return Ok(Some(m.round() as u32));
    }
    if let Some(h) = number(map, "sleep_h", 24.0)? {
        return Ok(Some((h * 60.0).round() as u32));
    }
    Ok(number(map, "sleep_s", 86_400.0)?.map(|s| (s / 60.0).round() as u32))
}

fn only(map: &Map<String, Value>, known: &[&str]) -> Result<(), String> {
    match map.keys().find(|k| !known.contains(&k.as_str())) {
        // The key comes from the sender: quoted back only shortened.
        Some(k) => Err(format!("unknown field \"{}\"", k.chars().filter(|c| c.is_ascii_graphic()).take(30).collect::<String>())),
        None => Ok(()),
    }
}

/// The body of `POST /v1/<route>`. The error is a sentence the phone shows.
pub fn parse(route: &str, body: &[u8]) -> Result<Payload, String> {
    let Ok(Value::Object(map)) = serde_json::from_slice::<Value>(body) else { return Err("the body isn't a JSON object".into()) };
    match route {
        "health" => {
            only(&map, &["date", "steps", "distance_m", "distance_km", "distance_mi", "active_kcal", "active_kj", "exercise_min", "sleep_min", "sleep_h", "sleep_s", "heart_rate"])?;
            // "2026-12-29" or a longer ISO time of that day.
            let date = map.get("date").and_then(Value::as_str).and_then(|d| d.trim().get(..10)).filter(|d| day_num(d).is_some()).ok_or("\"date\" must be yyyy-MM-dd")?;
            let distance = match number(&map, "distance_m", 500_000.0)? {
                Some(m) => Some(m),
                None => match number(&map, "distance_km", 500.0)? {
                    Some(km) => Some(km * 1000.0),
                    None => number(&map, "distance_mi", 311.0)?.map(|mi| mi * 1609.344),
                },
            };
            let kcal = match number(&map, "active_kcal", 30_000.0)? {
                Some(k) => Some(k),
                None => number(&map, "active_kj", 125_000.0)?.map(|kj| kj / 4.184),
            };
            let reading = Reading {
                steps: steps(&map)?,
                distance_m: whole(distance),
                active_kcal: whole(kcal),
                exercise_min: whole(number(&map, "exercise_min", 1440.0)?),
                sleep_min: sleep(&map)?,
                // A day without a measurement sends 0 or nothing.
                heart_rate: whole(number(&map, "heart_rate", 300.0)?).filter(|h| *h >= 20),
            };
            if reading == Reading::default() {
                return Err("no readings in it: check that Shortcuts may read Health".into());
            }
            Ok(Payload::Health { date: date.to_string(), reading })
        }
        "battery" => {
            only(&map, &["level", "charging"])?;
            let level = match map.get("level") {
                Some(Value::String(s)) => {
                    let mut m = map.clone();
                    m.insert("level".into(), Value::String(s.trim().trim_end_matches('%').to_string()));
                    number(&m, "level", 100.0)?
                }
                _ => number(&map, "level", 100.0)?,
            };
            let charging = match map.get("charging") {
                None | Some(Value::Null) => false,
                Some(Value::Bool(b)) => *b,
                Some(Value::Number(n)) => n.as_f64() != Some(0.0),
                Some(Value::String(s)) => matches!(s.trim().to_ascii_lowercase().as_str(), "yes" | "true" | "1" | "charging" | "full"),
                _ => return Err("\"charging\" isn't yes or no".into()),
            };
            let level = level.ok_or("\"level\" is missing")?.round() as u8;
            Ok(Payload::Battery { level, charging })
        }
        "share" => {
            only(&map, &["text", "url"])?;
            let text = ["url", "text"].iter().find_map(|k| map.get(*k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())).ok_or("\"text\" or \"url\" is missing")?;
            if text.chars().count() > MAX_SHARE {
                return Err("that's too long: 4000 characters at most".into());
            }
            let text: String = text.chars().filter(|c| (!c.is_control() || matches!(c, '\n' | '\t')) && !matches!(*c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')).collect();
            Ok(Payload::Share(text))
        }
        _ => Err("there is nothing at this address".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn health(body: &str) -> Result<Reading, String> {
        match parse("health", body.as_bytes())? {
            Payload::Health { reading, .. } => Ok(reading),
            _ => unreachable!(),
        }
    }

    #[test]
    fn reads_what_shortcuts_sends() {
        let r = health(r#"{"date":"2026-12-29","steps":"6,420","distance_km":"4,71","active_kj":1305.4,"exercise_min":32,"sleep_min":"7:25","heart_rate":"61.4"}"#).unwrap();
        assert_eq!(r, Reading { steps: Some(6420), distance_m: Some(4710), active_kcal: Some(312), exercise_min: Some(32), sleep_min: Some(445), heart_rate: Some(61) });
        // Whichever are present; empty text is nothing sent.
        let r = health(r#"{"date":"2026-12-29T21:00:00+05:00","steps":12,"distance_km":"","heart_rate":0,"sleep_h":"7.5"}"#).unwrap();
        assert_eq!(r, Reading { steps: Some(12), sleep_min: Some(450), ..Reading::default() });
    }

    #[test]
    fn refuses_the_rest() {
        for bad in [
            "",
            "[]",
            "not json",
            r#"{"steps":1}"#,
            r#"{"date":"29.12.2026","steps":1}"#,
            r#"{"date":"2026-12-29"}"#,
            r#"{"date":"2026-12-29","steps":-1}"#,
            r#"{"date":"2026-12-29","steps":900000}"#,
            r#"{"date":"2026-12-29","steps":"1e3"}"#,
            r#"{"date":"2026-12-29","steps":[1]}"#,
            r#"{"date":"2026-12-29","steps":1,"weight":80}"#,
            r#"{"date":"2026-12-29","sleep_min":"99:99"}"#,
        ] {
            assert!(health(bad).is_err(), "{bad}");
        }
        assert!(parse("battery", br#"{"charging":true}"#).is_err());
        assert!(parse("battery", br#"{"level":101}"#).is_err());
        assert!(parse("share", br#"{"text":"  "}"#).is_err());
        assert!(parse("share", format!(r#"{{"text":"{}"}}"#, "x".repeat(4001)).as_bytes()).is_err());
        assert!(parse("files", b"{}").is_err());
    }

    #[test]
    fn battery_and_share() {
        assert_eq!(parse("battery", br#"{"level":"82 %","charging":"Yes"}"#), Ok(Payload::Battery { level: 82, charging: true }));
        assert_eq!(parse("battery", br#"{"level":5}"#), Ok(Payload::Battery { level: 5, charging: false }));
        assert_eq!(parse("share", br#"{"url":"https://example.com/a","text":"A page"}"#), Ok(Payload::Share("https://example.com/a".into())));
        assert_eq!(format!("{:?}", Payload::Share("secret".into())), "Share");
    }

    #[test]
    fn ninety_days_and_a_week_for_the_health_page() {
        let mut all = Readings::default();
        let today = "2026-12-29";
        let steps = |n| Reading { steps: Some(n), ..Reading::default() };
        assert!(all.add("2026-10-01", steps(1), today, 10));
        assert!(all.add("2026-12-23", steps(2), today, 11));
        assert!(all.add(today, steps(3), today, 12));
        assert!(all.add(today, Reading { distance_m: Some(900), ..Reading::default() }, today, 13));
        assert!(all.add("2026-12-30", steps(4), today, 14), "a phone a day ahead");
        assert!(!all.add("2026-09-30", steps(5), today, 15), "too old");
        assert!(!all.add("2027-01-05", steps(5), today, 15), "the future");
        assert_eq!(all.days.len(), 4);
        let s = all.snapshot(9000, today).unwrap();
        assert_eq!((s.goal, s.updated_at, s.days.len()), (9000, 14, 2));
        assert_eq!((s.steps_on(today), s.day(today).unwrap().distance_m), (3, Some(900)));
        assert!(!all.prune("2027-01-01") || all.days.len() < 90);
        all.prune("2027-03-30");
        assert!(!all.prune("2027-03-30"), "nothing more to drop");
        assert!(all.days.is_empty());
        assert_eq!(all.snapshot(9000, today), None);
    }
}

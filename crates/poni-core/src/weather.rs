//! The weather on the Sun & weather page: what a forecast holds, its words and
//! units, when to fetch the next one and when rain or snow is about to start.
//! Where forecasts come from is [`openmeteo`]'s business alone.
//!
//! A forecast keeps metric values (Celsius, metres a second); [`Units`] turns
//! them into what the person reads.

pub mod openmeteo;

use serde::{Deserialize, Serialize};

/// A forecast is fresh this long; then the next is fetched while the page is
/// open or an option needs it. The service updates its current values every
/// 15 minutes, and half an hour is gentle on a free service.
pub const REFRESH_S: i64 = 30 * 60;
/// Rain or snow counts from this much in a quarter hour (mm).
const WET_MM: f32 = 0.1;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Forecast {
    /// When it arrived, UTC seconds.
    pub fetched_at: i64,
    /// The place's clock, seconds east of UTC.
    pub offset_s: i32,
    pub now: Current,
    pub hours: Vec<Hour>,
    pub days: Vec<Daily>,
    /// Quarter hours from around now: each holds what fell in the 15 minutes
    /// before its time.
    pub quarters: Vec<Quarter>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Current {
    pub temp: f32,
    pub feels: Option<f32>,
    /// WMO weather code.
    pub code: u8,
    /// Relative, percent.
    pub humidity: Option<f32>,
    /// Metres a second.
    pub wind: Option<f32>,
    pub uv: Option<f32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Hour {
    pub at: i64,
    pub temp: f32,
    pub code: u8,
    /// Chance of rain or snow, percent.
    pub chance: Option<u8>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Daily {
    /// The place's midnight that starts the day, UTC seconds.
    pub at: i64,
    pub code: u8,
    pub high: f32,
    pub low: f32,
    pub chance: Option<u8>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Quarter {
    pub at: i64,
    pub mm: f32,
    pub snow: bool,
}

impl Forecast {
    /// The day that holds `now` on the place's clock.
    pub fn today(&self, now: i64) -> Option<&Daily> {
        self.days.iter().rev().find(|d| d.at <= now).filter(|d| now - d.at < 86_400 + 3600)
    }

    /// The hours from the one that holds `now` on.
    pub fn next_hours(&self, now: i64) -> impl Iterator<Item = &Hour> {
        self.hours.iter().filter(move |h| h.at + 3600 > now)
    }

    /// The days from today on.
    pub fn next_days(&self, now: i64) -> impl Iterator<Item = &Daily> {
        self.days.iter().filter(move |d| d.at + 86_400 > now)
    }

    /// What to show as the weather at `now`: the current reading while it's
    /// fresh enough, and after that the forecast's hour for `now`.
    pub fn current(&self, now: i64) -> Option<Current> {
        if now - self.fetched_at < 3600 {
            return Some(self.now);
        }
        let h = self.next_hours(now).next().filter(|h| h.at <= now)?;
        Some(Current { temp: h.temp, code: h.code, ..Current::default() })
    }

    /// Rain or snow that starts within the hour after `now`, while it's dry:
    /// what, and when.
    pub fn starting(&self, now: i64) -> Option<(Fall, i64)> {
        if Sky::of(self.now.code).wet() {
            return None;
        }
        let ahead = self.quarters.iter().filter(|q| q.at > now);
        for (i, q) in ahead.enumerate() {
            let from = q.at - 900;
            if q.mm >= WET_MM {
                // Wet in the quarter under way: it has started already.
                return (i > 0 && from - now <= 3600).then_some((if q.snow { Fall::Snow } else { Fall::Rain }, from.max(now)));
            }
        }
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fall {
    Rain,
    Snow,
}

/// What a weather code looks like.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sky {
    Clear,
    PartlyCloudy,
    Cloudy,
    Fog,
    Drizzle,
    Rain,
    Sleet,
    Snow,
    Thunder,
}

impl Sky {
    /// WMO weather interpretation codes; one the list doesn't have is cloud.
    pub fn of(code: u8) -> Sky {
        match code {
            0 | 1 => Sky::Clear,
            2 => Sky::PartlyCloudy,
            45 | 48 => Sky::Fog,
            51 | 53 | 55 => Sky::Drizzle,
            56 | 57 | 66 | 67 => Sky::Sleet,
            61 | 63 | 65 | 80..=82 => Sky::Rain,
            71 | 73 | 75 | 77 | 85 | 86 => Sky::Snow,
            95..=99 => Sky::Thunder,
            _ => Sky::Cloudy,
        }
    }

    pub fn wet(self) -> bool {
        matches!(self, Sky::Drizzle | Sky::Rain | Sky::Sleet | Sky::Snow | Sky::Thunder)
    }
}

/// A weather code in words.
pub fn words(code: u8) -> &'static str {
    match code {
        0 => "Clear",
        1 => "Mostly clear",
        2 => "Partly cloudy",
        45 | 48 => "Fog",
        51 | 53 | 55 => "Drizzle",
        56 | 57 => "Freezing drizzle",
        61 => "Light rain",
        63 => "Rain",
        65 => "Heavy rain",
        66 | 67 => "Freezing rain",
        71 => "Light snow",
        73 => "Snow",
        75 => "Heavy snow",
        77 => "Snow grains",
        80..=82 => "Showers",
        85 | 86 => "Snow showers",
        95 => "Thunderstorm",
        96..=99 => "Thunder and hail",
        3 => "Overcast",
        _ => "Cloudy",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TempUnit {
    Celsius,
    Fahrenheit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindUnit {
    Ms,
    Kmh,
    Mph,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Units {
    pub temp: TempUnit,
    pub wind: WindUnit,
}

impl Units {
    /// What people in a country (its two-letter code) read.
    pub fn for_region(region: &str) -> Units {
        let region = region.to_ascii_uppercase();
        let temp = match region.as_str() {
            "US" | "BS" | "BZ" | "KY" | "PW" | "FM" | "MH" | "LR" | "PR" => TempUnit::Fahrenheit,
            _ => TempUnit::Celsius,
        };
        let wind = match region.as_str() {
            "US" | "GB" | "LR" | "PR" => WindUnit::Mph,
            "RU" | "KZ" | "KG" | "UZ" | "TJ" | "BY" | "UA" | "AM" | "AZ" | "GE" | "MD" | "NO" | "SE" | "FI" | "DK" | "IS" | "EE" | "LV" | "LT" => WindUnit::Ms,
            _ => WindUnit::Kmh,
        };
        Units { temp, wind }
    }

    /// "-12°".
    pub fn degrees(&self, celsius: f32) -> String {
        let v = match self.temp {
            TempUnit::Celsius => celsius,
            TempUnit::Fahrenheit => celsius * 9.0 / 5.0 + 32.0,
        };
        // Adding zero turns -0 into 0.
        format!("{:.0}\u{b0}", v.round() + 0.0)
    }

    /// "4 m/s".
    pub fn speed(&self, ms: f32) -> String {
        match self.wind {
            WindUnit::Ms => format!("{:.0} m/s", ms),
            WindUnit::Kmh => format!("{:.0} km/h", ms * 3.6),
            WindUnit::Mph => format!("{:.0} mph", ms * 2.236_936),
        }
    }
}

/// When the next fetch may go, UTC seconds: once the forecast is stale, and
/// after failures a minute, then twice as long each time up to an hour.
pub fn next_fetch_at(fetched_at: Option<i64>, last_try: Option<i64>, failures: u32) -> i64 {
    let stale = fetched_at.map_or(0, |t| t + REFRESH_S);
    let wait = match failures {
        0 => 60,
        n => (60i64 << (n - 1).min(6)).min(3600),
    };
    stale.max(last_try.map_or(0, |t| t + wait))
}

/// Coordinates as they leave this PC: to a tenth of a degree (about 10 km).
pub fn coarse(deg: f64) -> f64 {
    (deg * 10.0).round() / 10.0 + 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn forecast(mm: &[f32], snow: bool) -> Forecast {
        Forecast { quarters: mm.iter().enumerate().map(|(i, &mm)| Quarter { at: 1000 + i as i64 * 900, mm, snow }).collect(), ..Forecast::default() }
    }

    #[test]
    fn rain_about_to_start_is_noticed_once_it_is_within_the_hour() {
        let f = forecast(&[0.0, 0.0, 0.5, 0.5], false);
        assert_eq!(f.starting(900), Some((Fall::Rain, 1900)));
        assert_eq!(forecast(&[0.0, 0.3], true).starting(900), Some((Fall::Snow, 1000)));
        assert_eq!(forecast(&[0.0; 8], false).starting(900), None);
        // Already falling.
        assert_eq!(forecast(&[0.4, 0.4], false).starting(900), None);
        let mut wet = forecast(&[0.0, 0.0, 0.5], false);
        wet.now.code = 63;
        assert_eq!(wet.starting(900), None);
        // More than an hour away.
        assert_eq!(forecast(&[0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.9], false).starting(900), None);
    }

    #[test]
    fn units_follow_the_region_and_convert() {
        let us = Units::for_region("us");
        assert_eq!((us.degrees(0.0), us.speed(10.0)), ("32\u{b0}".into(), "22 mph".into()));
        let kz = Units::for_region("KZ");
        assert_eq!((kz.degrees(-0.4), kz.speed(4.4)), ("0\u{b0}".into(), "4 m/s".into()));
        assert_eq!(Units::for_region("DE").speed(10.0), "36 km/h");
        assert_eq!(Units::for_region("").temp, TempUnit::Celsius);
    }

    #[test]
    fn fetches_every_half_hour_and_backs_off_on_errors() {
        assert_eq!(next_fetch_at(None, None, 0), 0);
        assert_eq!(next_fetch_at(Some(10_000), Some(10_000), 0), 10_000 + REFRESH_S);
        assert_eq!(next_fetch_at(None, Some(100), 1), 160);
        assert_eq!(next_fetch_at(None, Some(100), 3), 340);
        assert_eq!(next_fetch_at(None, Some(100), 40), 3700);
    }

    #[test]
    fn an_old_forecast_reads_its_hour() {
        let mut f = Forecast { fetched_at: 0, ..Forecast::default() };
        f.now.temp = 1.0;
        f.hours = vec![Hour { at: 7200, temp: 5.0, code: 3, chance: None }];
        assert_eq!(f.current(60).unwrap().temp, 1.0);
        assert_eq!(f.current(7300).unwrap().temp, 5.0);
        assert_eq!(f.current(90_000), None);
        assert_eq!(coarse(51.5074), 51.5);
        assert_eq!(coarse(-0.04), 0.0);
    }
}

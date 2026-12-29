//! Open-Meteo (open-meteo.com): the addresses asked and the replies read. No
//! key. Its free service is for non-commercial use, under 10,000 calls a day,
//! and its data is CC BY 4.0: the page shows [`CREDIT`] beside it, linked
//! (terms read 29 December 2026).
//!
//! Replies are untrusted: sizes, ranges and text are checked here, and a value
//! that makes no sense is left out.

use super::{coarse, Current, Daily, Forecast, Hour, Quarter};
use crate::urlenc::with_query;
use serde::Deserialize;

pub const CREDIT: &str = "Weather data by Open-Meteo.com";
pub const CREDIT_URL: &str = "https://open-meteo.com/";
/// A week's forecast is about 3 KB.
const MAX_BYTES: usize = 256 * 1024;
const MAX_RESULTS: usize = 8;

/// The forecast for a point, rounded to a tenth of a degree.
pub fn forecast_url(lat: f64, lng: f64) -> String {
    let (lat, lng) = (format!("{:.1}", coarse(lat)), format!("{:.1}", coarse(lng)));
    with_query(
        "https://api.open-meteo.com/v1/forecast",
        &[
            ("latitude", &lat),
            ("longitude", &lng),
            ("current", "temperature_2m,relative_humidity_2m,apparent_temperature,weather_code,wind_speed_10m,uv_index"),
            ("hourly", "temperature_2m,weather_code,precipitation_probability"),
            ("daily", "weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max"),
            ("minutely_15", "precipitation,snowfall"),
            ("timezone", "auto"),
            ("timeformat", "unixtime"),
            ("wind_speed_unit", "ms"),
            ("forecast_days", "7"),
            ("forecast_hours", "26"),
            ("forecast_minutely_15", "8"),
        ],
    )
}

/// Places by name (Open-Meteo's geocoding, from GeoNames).
pub fn search_url(name: &str) -> String {
    with_query("https://geocoding-api.open-meteo.com/v1/search", &[("name", name.trim()), ("count", "8"), ("language", "en"), ("format", "json")])
}

type Values = Vec<Option<f64>>;

#[derive(Deserialize)]
struct Reply {
    utc_offset_seconds: i64,
    current: NowReply,
    #[serde(default)]
    hourly: HoursReply,
    #[serde(default)]
    daily: DaysReply,
    #[serde(default)]
    minutely_15: QuartersReply,
}

#[derive(Deserialize)]
struct NowReply {
    temperature_2m: Option<f64>,
    relative_humidity_2m: Option<f64>,
    apparent_temperature: Option<f64>,
    weather_code: Option<f64>,
    wind_speed_10m: Option<f64>,
    uv_index: Option<f64>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct HoursReply {
    time: Vec<i64>,
    temperature_2m: Values,
    weather_code: Values,
    precipitation_probability: Values,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct DaysReply {
    time: Vec<i64>,
    weather_code: Values,
    temperature_2m_max: Values,
    temperature_2m_min: Values,
    precipitation_probability_max: Values,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct QuartersReply {
    time: Vec<i64>,
    precipitation: Values,
    snowfall: Values,
}

fn within(v: Option<f64>, lo: f64, hi: f64) -> Option<f32> {
    v.filter(|v| (lo..=hi).contains(v)).map(|v| v as f32)
}

fn temp(v: Option<f64>) -> Option<f32> {
    within(v, -110.0, 70.0)
}

fn code(v: Option<f64>) -> Option<u8> {
    within(v, 0.0, 99.0).map(|v| v as u8)
}

fn chance(v: Option<f64>) -> Option<u8> {
    within(v, 0.0, 100.0).map(|v| v.round() as u8)
}

/// Row `i` of a column, if it has one.
fn at(values: &Values, i: usize) -> Option<f64> {
    values.get(i).copied().flatten()
}

/// The first `max` times of a table, those a clock can hold.
fn times(t: &[i64], max: usize) -> impl Iterator<Item = (usize, i64)> + '_ {
    t.iter().copied().take(max).enumerate().filter(|(_, t)| (0..4_000_000_000).contains(t))
}

pub fn parse_forecast(body: &str, fetched_at: i64) -> Result<Forecast, String> {
    if body.len() > MAX_BYTES {
        return Err("the reply is too big".into());
    }
    let r: Reply = serde_json::from_str(body).map_err(|_| "can't read the forecast")?;
    if r.utc_offset_seconds.abs() > 18 * 3600 {
        return Err("the reply's clock makes no sense".into());
    }
    let c = &r.current;
    let now = Current {
        temp: temp(c.temperature_2m).ok_or("the reply has no temperature")?,
        feels: temp(c.apparent_temperature),
        code: code(c.weather_code).ok_or("the reply has no weather")?,
        humidity: within(c.relative_humidity_2m, 0.0, 100.0),
        wind: within(c.wind_speed_10m, 0.0, 150.0),
        uv: within(c.uv_index, 0.0, 30.0),
    };
    let h = &r.hourly;
    let hours = times(&h.time, 48)
        .filter_map(|(i, t)| Some(Hour { at: t, temp: temp(at(&h.temperature_2m, i))?, code: code(at(&h.weather_code, i))?, chance: chance(at(&h.precipitation_probability, i)) }))
        .collect();
    let d = &r.daily;
    let days = times(&d.time, 10)
        .filter_map(|(i, t)| {
            Some(Daily {
                at: t,
                code: code(at(&d.weather_code, i))?,
                high: temp(at(&d.temperature_2m_max, i))?,
                low: temp(at(&d.temperature_2m_min, i))?,
                chance: chance(at(&d.precipitation_probability_max, i)),
            })
        })
        .collect();
    let q = &r.minutely_15;
    let quarters = times(&q.time, 16)
        .filter_map(|(i, t)| Some(Quarter { at: t, mm: within(at(&q.precipitation, i), 0.0, 500.0)?, snow: at(&q.snowfall, i).is_some_and(|s| s > 0.0) }))
        .collect();
    Ok(Forecast { fetched_at, offset_s: r.utc_offset_seconds as i32, now, hours, days, quarters })
}

/// A place found by name.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub name: String,
    /// "England, United Kingdom".
    pub region: String,
    pub lat: f64,
    pub lng: f64,
}

#[derive(Deserialize)]
struct SearchReply {
    #[serde(default)]
    results: Vec<PlaceReply>,
}

#[derive(Deserialize)]
struct PlaceReply {
    name: Option<String>,
    latitude: Option<f64>,
    longitude: Option<f64>,
    country: Option<String>,
    admin1: Option<String>,
}

/// Text from outside, safe to draw: one line, no control or direction marks,
/// not too long.
pub fn clean(s: &str) -> String {
    let odd = |c: char| c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}');
    s.chars().filter(|&c| !odd(c)).take(60).collect::<String>().trim().to_string()
}

pub fn parse_search(body: &str) -> Result<Vec<Found>, String> {
    if body.len() > MAX_BYTES {
        return Err("the reply is too big".into());
    }
    let r: SearchReply = serde_json::from_str(body).map_err(|_| "can't read the places")?;
    Ok(r.results
        .into_iter()
        .filter_map(|p| {
            let name = clean(&p.name?);
            let (lat, lng) = (p.latitude?, p.longitude?);
            if name.is_empty() || !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lng) {
                return None;
            }
            let country = clean(p.country.as_deref().unwrap_or(""));
            let area = clean(p.admin1.as_deref().unwrap_or(""));
            let region = match (area.is_empty() || area == name, country.is_empty()) {
                (false, false) => format!("{area}, {country}"),
                (false, true) => area,
                _ => country,
            };
            Some(Found { name, region, lat, lng })
        })
        .take(MAX_RESULTS)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{"latitude":51.5,"longitude":-0.1,"utc_offset_seconds":3600,
        "current":{"time":1000,"temperature_2m":-3.4,"relative_humidity_2m":81,"apparent_temperature":-8.0,"weather_code":73,"wind_speed_10m":4.2,"uv_index":0.3},
        "hourly":{"time":[0,3600,7200],"temperature_2m":[-3.0,null,-2.0],"weather_code":[73,73,3],"precipitation_probability":[90,80,null]},
        "daily":{"time":[0,86400],"weather_code":[73,0],"temperature_2m_max":[-1.0,2.0],"temperature_2m_min":[-7.0,-4.0],"precipitation_probability_max":[95,5]},
        "minutely_15":{"time":[900,1800],"precipitation":[0.0,0.4],"snowfall":[0.0,0.3]}}"#;

    #[test]
    fn reads_a_forecast() {
        let f = parse_forecast(SAMPLE, 1234).unwrap();
        assert_eq!((f.fetched_at, f.offset_s, f.now.temp, f.now.code, f.now.feels), (1234, 3600, -3.4, 73, Some(-8.0)));
        // The hour without a temperature is left out; a missing chance isn't 0.
        assert_eq!(f.hours.len(), 2);
        assert_eq!((f.hours[0].chance, f.hours[1].chance), (Some(90), None));
        assert_eq!((f.days.len(), f.days[1].low), (2, -4.0));
        assert_eq!((f.quarters[1].mm, f.quarters[1].snow), (0.4, true));
    }

    #[test]
    fn refuses_bad_replies() {
        for bad in [
            "",
            "<html>sorry</html>",
            "{}",
            r#"{"error":true,"reason":"x"}"#,
            r#"{"utc_offset_seconds":999999,"current":{"temperature_2m":1,"weather_code":1}}"#,
            r#"{"utc_offset_seconds":0,"current":{"temperature_2m":9999,"weather_code":1}}"#,
            r#"{"utc_offset_seconds":0,"current":{"temperature_2m":1,"weather_code":512}}"#,
            r#"{"utc_offset_seconds":0,"current":{"temperature_2m":"1","weather_code":1}}"#,
        ] {
            assert!(parse_forecast(bad, 0).is_err(), "{bad}");
        }
        assert!(parse_forecast(&" ".repeat(MAX_BYTES + 1), 0).is_err());
        // Short columns and wild times give fewer rows, not a panic.
        let f = parse_forecast(r#"{"utc_offset_seconds":0,"current":{"temperature_2m":1,"weather_code":1},"hourly":{"time":[-5,9999999999,7200],"temperature_2m":[1]}}"#, 0).unwrap();
        assert!(f.hours.is_empty() && f.days.is_empty() && f.quarters.is_empty());
    }

    #[test]
    fn reads_places_and_cleans_their_names() {
        let body = r#"{"results":[{"name":"Lon\u202edon\n","latitude":51.5,"longitude":-0.13,"country":"United Kingdom","admin1":"England"},
            {"name":"Nowhere","latitude":200,"longitude":0},{"latitude":1,"longitude":1}]}"#;
        let found = parse_search(body).unwrap();
        assert_eq!(found, [Found { name: "London".into(), region: "England, United Kingdom".into(), lat: 51.5, lng: -0.13 }]);
        assert_eq!(parse_search("{}").unwrap(), []);
        assert!(parse_search("nope").is_err());
    }

    #[test]
    fn coordinates_leave_rounded() {
        let url = forecast_url(51.128_2, 71.430_6);
        assert!(url.starts_with("https://api.open-meteo.com/v1/forecast?latitude=51.1&longitude=71.4&"), "{url}");
        assert!(search_url(" New York ").contains("name=New%20York&"));
    }
}

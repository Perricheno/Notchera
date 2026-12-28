//! Sun & weather's lookups: the forecast and the place search from the
//! weather provider (`poni_core::weather::openmeteo`, the only module that
//! knows it), and the nearest city's name for a location, from the small
//! square files of `poni_core::places`. Shared by the Windows and Mac apps.
//!
//! Each lookup gets its own short-lived thread: it asks once, sends its
//! [`AppEvent`] and ends. Nothing runs while nothing is wanted.

use crate::events::{AppEvent, EventSink};
use crate::services::http::{Client, MtaGuard};
use poni_core::places::{self, City};
use poni_core::weather::{openmeteo, Forecast};
use serde::{Deserialize, Serialize};
use std::time::Duration;

const USER_AGENT: &str = concat!("Notchera/", env!("CARGO_PKG_VERSION"), " (+https://github.com/Perricheno/Notchera)");

/// Every reply is a few tens of KB; this is plenty on a slow line.
const TIMEOUT: Duration = Duration::from_secs(10);

/// The last forecast and the rounded point it is for, kept in the cache
/// folder so the page has something to show offline.
#[derive(Serialize, Deserialize)]
pub struct Cached {
    pub lat: f64,
    pub lng: f64,
    pub forecast: Forecast,
}

fn cache_file() -> std::path::PathBuf {
    crate::paths::cache_dir().join("weather.json")
}

pub fn load_cache() -> Option<Cached> {
    poni_core::store::load_json(&cache_file()).0
}

pub fn save_cache(c: &Cached) {
    if let Err(e) = poni_core::store::save_json_atomic(&cache_file(), c) {
        crate::pwarn!("weather: could not keep the forecast ({e})");
    }
}

/// The PC's region as two letters ("US"), for the default units.
#[cfg(windows)]
pub fn region() -> String {
    windows::Globalization::GeographicRegion::new().and_then(|r| r.CodeTwoLetter()).map(|c| c.to_string()).unwrap_or_default()
}

#[cfg(not(windows))]
pub fn region() -> String {
    String::new()
}

fn spawn(sink: EventSink, work: impl FnOnce() -> AppEvent + Send + 'static, failed: AppEvent) {
    let started = std::thread::Builder::new().name("poni-weather".into()).spawn({
        let sink = sink.clone();
        move || {
            let _com = MtaGuard::new();
            sink.send(work());
        }
    });
    if let Err(e) = started {
        crate::pwarn!("weather: could not start a thread ({e})");
        sink.send(failed);
    }
}

/// The body of a reply. The URL carries the place, so errors never repeat it.
fn get(url: &str) -> Result<String, String> {
    let client = Client::private(USER_AGENT).map_err(|e| e.to_string())?;
    let resp = client.get(url, TIMEOUT).map_err(|e| e.to_string())?;
    match resp.status {
        200 => Ok(resp.body),
        s => Err(format!("HTTP {s}")),
    }
}

/// The forecast for a point (already rounded); the answer is `AppEvent::Forecast`.
pub fn forecast(lat: f64, lng: f64, now: i64, sink: EventSink) {
    let work = move || {
        let got = get(&openmeteo::forecast_url(lat, lng)).and_then(|b| openmeteo::parse_forecast(&b, now));
        if let Err(e) = &got {
            crate::pwarn!("weather: forecast: {e}");
        }
        AppEvent::Forecast { lat, lng, got: got.map(Box::new) }
    };
    spawn(sink, work, AppEvent::Forecast { lat, lng, got: Err("no thread".into()) });
}

/// Places named like `query`; the answer is `AppEvent::Places`.
pub fn search(query: String, sink: EventSink) {
    let failed = AppEvent::Places { query: query.clone(), got: Err("no thread".into()) };
    let work = move || {
        let got = get(&openmeteo::search_url(&query)).and_then(|b| openmeteo::parse_search(&b));
        if let Err(e) = &got {
            crate::pwarn!("weather: place search: {e}");
        }
        AppEvent::Places { query, got }
    };
    spawn(sink, work, failed);
}

/// The city nearest a location (already rounded), from the square files
/// around it; the answer is `AppEvent::PlaceName`.
pub fn name_place(lat: f64, lng: f64, sink: EventSink) {
    let work = move || {
        let mut best: Option<City> = None;
        for file in places::files_near(lat, lng) {
            // A square with no cities has no file: 404.
            let Ok(text) = get(&places::url(&file)) else { continue };
            if let Some(c) = places::nearest(&text, lat, lng) {
                if best.as_ref().is_none_or(|b| c.km < b.km) {
                    best = Some(c);
                }
            }
        }
        AppEvent::PlaceName { lat, lng, city: best }
    };
    spawn(sink, work, AppEvent::PlaceName { lat, lng, city: None });
}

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

/// What the lookups offer to take compressed: gzip only. Windows' HttpClient
/// offers `deflate` as well on its own, api.open-meteo.com then picks it, and
/// Windows can't decode the (correct, zlib-wrapped) reply: every forecast
/// failed with 0x80072F8F, which reads as a failed secure connection.
const ENCODING: [(&str, &str); 1] = [("Accept-Encoding", "gzip")];

/// The body of a reply. The URL carries the place, so errors never repeat it.
fn get(url: &str) -> Result<String, String> {
    let client = Client::private(USER_AGENT).map_err(|e| e.to_string())?;
    let resp = client.get_with_headers(url, &ENCODING, TIMEOUT).map_err(|e| e.to_string())?;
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

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    /// In a process of its own: late in the whole suite, earlier tests have
    /// left the apartment and unloaded Windows' HTTP from under windows-rs'
    /// cached factories.
    #[test]
    fn a_lookup_offers_gzip_and_never_deflate() {
        use std::os::windows::process::CommandExt;
        let run = std::process::Command::new(std::env::current_exe().expect("this test binary"))
            .creation_flags(windows::Win32::System::Threading::CREATE_NO_WINDOW.0)
            .args(["services::weather::tests::the_lookup_on_the_wire", "--exact", "--ignored"])
            .status()
            .expect("the run");
        assert!(run.success(), "{run}");
    }

    #[test]
    #[ignore = "run by the test above"]
    fn the_lookup_on_the_wire() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
        let port = listener.local_addr().expect("its address").port();
        let server = std::thread::spawn(move || {
            let (mut c, _) = listener.accept().expect("a connection");
            let (mut head, mut chunk) = (Vec::new(), [0u8; 4096]);
            while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = c.read(&mut chunk).expect("a request");
                assert!(n > 0, "closed early");
                head.extend_from_slice(&chunk[..n]);
            }
            let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nCache-Control: no-store\r\nConnection: close\r\n\r\nok");
            String::from_utf8_lossy(&head).to_ascii_lowercase()
        });
        let _com = MtaGuard::new();
        assert_eq!(get(&format!("http://127.0.0.1:{port}/")).as_deref(), Ok("ok"));
        let head = server.join().expect("the request");
        let offered = head.lines().find(|l| l.starts_with("accept-encoding:")).expect("an Accept-Encoding");
        assert_eq!(offered.trim(), "accept-encoding: gzip");
    }

    /// Against the real service (a public city), by hand.
    #[test]
    #[ignore = "goes online"]
    fn fetches_a_real_forecast() {
        let _com = MtaGuard::new();
        let body = get(&openmeteo::forecast_url(51.5, -0.1)).expect("a reply");
        let f = openmeteo::parse_forecast(&body, 0).expect("a forecast");
        assert!(!f.days.is_empty() && !f.hours.is_empty());
    }
}
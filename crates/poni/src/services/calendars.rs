//! Calendar links on Windows: the sealed files, the HTTPS reads and Windows'
//! time zones. There is no standing thread: each read gets a short-lived one,
//! which ends when the answers are sent.
//!
//! A link is a secret (whoever has it can read the calendar), so it is kept
//! only DPAPI-sealed, and neither it nor a calendar's contents is ever logged.
//! The last good copy of each calendar is kept sealed too, for offline.

use super::http::{buffer_bytes, classify, header, wait, FetchError, MtaGuard};
use super::secret;
use crate::events::{AppEvent, EventSink};
use poni_core::agenda::{self, Event};
use poni_core::callink::{self, Link};
use poni_core::datetime::{civil_from_days, days_from_civil};
use poni_core::ics::{self, Zones};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use windows::core::{h, s, w, HSTRING};
use windows::Foundation::Uri;
use windows::Storage::Streams::{Buffer, InputStreamOptions};
use windows::Web::Http::Filters::{HttpBaseProtocolFilter, HttpCacheReadBehavior, HttpCacheWriteBehavior, HttpCookieUsageBehavior};
use windows::Web::Http::{HttpClient, HttpCompletionOption, HttpMethod, HttpRequestMessage};
use windows::Win32::Foundation::SYSTEMTIME;
use std::sync::LazyLock;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};
use windows::Win32::System::Time::{EnumDynamicTimeZoneInformation, SystemTimeToTzSpecificLocalTimeEx, TzSpecificLocalTimeToSystemTimeEx, DYNAMIC_TIME_ZONE_INFORMATION};

/// One calendar's whole read, redirects included.
const TIMEOUT: Duration = Duration::from_secs(60);

fn list_path() -> PathBuf {
    crate::paths::cache_dir().join("calendars.bin")
}

fn cache_path(id: u32) -> PathBuf {
    crate::paths::cache_dir().join(format!("calendar-{id}.bin"))
}

pub fn load_links() -> Vec<Link> {
    secret::load(&list_path()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn save_links(links: &[Link]) -> std::io::Result<()> {
    if links.is_empty() {
        return secret::delete(&list_path());
    }
    std::fs::create_dir_all(crate::paths::cache_dir())?;
    secret::save(&list_path(), &serde_json::to_string(links)?)
}

pub fn forget(id: u32) {
    let _ = secret::delete(&cache_path(id));
}

/// The last good copy of a calendar.
#[derive(Default, Serialize, Deserialize)]
struct Cache {
    etag: Option<String>,
    modified: Option<String>,
    /// When the server last confirmed it (unix seconds).
    updated: i64,
    body: String,
}

/// What one calendar's read came to.
#[derive(Clone)]
pub struct Done {
    pub id: u32,
    /// The events in the days shown; None when there is no copy to read.
    pub events: Option<Vec<Event>>,
    /// The calendar's own name, a suggestion.
    pub name: Option<String>,
    pub updated: Option<i64>,
    pub error: Option<String>,
    /// The server was asked (not only the copy on disk read).
    pub asked: bool,
    /// The first of the days the events were worked out for.
    pub day: i64,
    /// The month grid they cover besides (`Calendars::view`).
    pub view: Option<i64>,
}

/// Reads these calendars on a thread of their own and sends a [`Done`] for
/// each. `network` false reads only the copies on disk (start-up, a new day).
pub fn read(links: Vec<Link>, network: bool, from_day: i64, view: Option<i64>, sink: EventSink) {
    let spawned = std::thread::Builder::new().name("calendars".into()).spawn(move || {
        let _com = MtaGuard::new();
        let zones = WinZones::default();
        for link in links {
            sink.send(AppEvent::Calendar(one(&link, network, from_day, view, &zones)));
        }
    });
    if let Err(e) = spawned {
        crate::pwarn!("calendars: no thread ({e})");
    }
}

fn one(link: &Link, network: bool, from_day: i64, view: Option<i64>, zones: &WinZones) -> Done {
    let cache: Option<Cache> = secret::load(&cache_path(link.id)).and_then(|t| serde_json::from_str(&t).ok());
    let mut error = None;
    let mut fresh = None;
    if network {
        match fetch(&link.url, cache.as_ref()) {
            Ok(got) => fresh = Some(got),
            Err(why) => error = Some(why),
        }
    }
    let now = crate::clock::unix_now();
    let mut parsed = None;
    let cache = match (fresh, cache) {
        // Nothing new: the copy is confirmed.
        (Some(None), Some(mut c)) => {
            c.updated = now;
            store(link.id, &c);
            Some(c)
        }
        (Some(Some((body, etag, modified))), old) => match ics::parse(&body) {
            Some(cal) => {
                parsed = Some(cal);
                let c = Cache { etag, modified, updated: now, body: String::from_utf8_lossy(&body).into_owned() };
                store(link.id, &c);
                Some(c)
            }
            None => {
                error = Some("That link doesn't give a calendar. Copy the ICS address, not the web page.".into());
                old
            }
        },
        (_, old) => old,
    };
    let parsed = parsed.or_else(|| cache.as_ref().and_then(|c| ics::parse(c.body.as_bytes())));
    if let Some(why) = &error {
        crate::pwarn!("calendar {}: {why}", link.id);
    }
    Done {
        day: from_day,
        view,
        id: link.id,
        events: parsed.as_ref().map(|c| expand(c, from_day, view, zones)),
        name: parsed.and_then(|c| c.name),
        updated: cache.map(|c| c.updated),
        error,
        asked: network,
    }
}

/// The events of the days to come, and of the month shown when it lies
/// further off (recurring ones are worked out for these days only).
fn expand(cal: &ics::Calendar, today: i64, view: Option<i64>, zones: &WinZones) -> Vec<Event> {
    let ranges = agenda::read_ranges(today, view);
    let mut out: Vec<Event> = ranges.iter().flat_map(|(a, b)| cal.events(*a, *b, zones)).collect();
    if ranges.len() > 1 {
        out.sort_by(|a, b| (&a.start, &a.title, &a.end).cmp(&(&b.start, &b.title, &b.end)));
        out.dedup_by(|a, b| a.start == b.start && a.title == b.title && a.end == b.end);
    }
    out
}

fn store(id: u32, cache: &Cache) {
    let saved = serde_json::to_string(cache).map_err(std::io::Error::from).and_then(|t| secret::save(&cache_path(id), &t));
    if let Err(e) = saved {
        crate::pwarn!("calendar {id}: could not keep a copy ({e})");
    }
}

/// Ok(None): unchanged since the copy. Err: a sentence that never holds the
/// link.
#[allow(clippy::type_complexity)]
fn fetch(url: &str, cache: Option<&Cache>) -> Result<Option<(Vec<u8>, Option<String>, Option<String>)>, String> {
    let deadline = Instant::now() + TIMEOUT;
    let failed = |e: FetchError| match e {
        FetchError::Timeout => "The calendar's server took too long. Trying again later.".to_string(),
        FetchError::Network(_) => "Couldn't reach the calendar. Check the internet connection.".to_string(),
        FetchError::Other(_) => "Couldn't read the calendar. Trying again later.".to_string(),
    };
    let com = |e: windows::core::Error| failed(classify(e));
    let client = client().map_err(com)?;
    let mut url = url.to_string();
    for _ in 0..=callink::MAX_REDIRECTS {
        // Also what a redirect pointed to.
        // (A test talks to a server of its own on this PC, without TLS.)
        if !url.starts_with("https://") && !(cfg!(test) && url.starts_with("http://127.0.0.1:")) {
            break;
        }
        let uri = Uri::CreateUri(&HSTRING::from(url.as_str())).map_err(com)?;
        let request = HttpRequestMessage::Create(&HttpMethod::Get().map_err(com)?, &uri).map_err(com)?;
        let headers = request.Headers().map_err(com)?;
        let add = |name: &str, value: &str| headers.TryAppendWithoutValidation(&HSTRING::from(name), &HSTRING::from(value)).map_err(com);
        add("User-Agent", "Notchera")?;
        add("Accept", "text/calendar, */*;q=0.5")?;
        if let Some(c) = cache {
            if let Some(v) = &c.etag {
                add("If-None-Match", v)?;
            }
            if let Some(v) = &c.modified {
                add("If-Modified-Since", v)?;
            }
        }
        let op = client.SendRequestWithOptionAsync(&request, HttpCompletionOption::ResponseHeadersRead).map_err(com)?;
        let resp = wait(&op, deadline).map_err(failed)?;
        let status = resp.StatusCode().map_err(com)?.0 as u16;
        match status {
            304 if cache.is_some() => return Ok(None),
            301 | 302 | 303 | 307 | 308 => {
                url = header(&resp, "Location").and_then(|l| callink::redirect(&url, &l)).ok_or("The link redirects somewhere that isn't https.")?;
                continue;
            }
            200 => {}
            s => return Err(callink::status_text(s)),
        }
        let content = resp.Content().map_err(com)?;
        let too_big = || "That calendar is larger than 20 MB.".to_string();
        let length = content.Headers().and_then(|h| h.ContentLength()).and_then(|r| r.Value()).ok();
        if length.is_some_and(|n| n > callink::MAX_BYTES) {
            return Err(too_big());
        }
        // The content's headers hold Last-Modified, the response's the ETag.
        let etag = header(&resp, "ETag");
        let modified = content.Headers().and_then(|h| h.Lookup(h!("Last-Modified"))).ok().map(|v| v.to_string_lossy());
        let stream = wait(&content.ReadAsInputStreamAsync().map_err(com)?, deadline).map_err(failed)?;
        let chunk = Buffer::Create(64 * 1024).map_err(com)?;
        let mut body = Vec::new();
        loop {
            let got = wait(&stream.ReadAsync(&chunk, 64 * 1024, InputStreamOptions::Partial).map_err(com)?, deadline).map_err(failed)?;
            let bytes = buffer_bytes(&got).map_err(failed)?;
            if bytes.is_empty() {
                break;
            }
            body.extend_from_slice(&bytes);
            if body.len() as u64 > callink::MAX_BYTES {
                return Err(too_big());
            }
        }
        let _ = resp.Close();
        return Ok(Some((body, etag, modified)));
    }
    Err("The link redirects too many times.".into())
}

/// No redirects of its own (each hop is checked), no cookies, no disk cache.
fn client() -> windows::core::Result<HttpClient> {
    let filter = HttpBaseProtocolFilter::new()?;
    filter.SetAllowAutoRedirect(false)?;
    filter.SetAllowUI(false)?;
    filter.SetCookieUsageBehavior(HttpCookieUsageBehavior::NoCookies)?;
    let cache = filter.CacheControl()?;
    cache.SetReadBehavior(HttpCacheReadBehavior::NoCache).or_else(|_| cache.SetReadBehavior(HttpCacheReadBehavior::MostRecent))?;
    cache.SetWriteBehavior(HttpCacheWriteBehavior::NoCache)?;
    HttpClient::Create(&filter)
}

// ---------------------------------------------------------------- time zones

/// Windows' zones: the PC's own, and any named one a calendar file uses
/// without defining it.
#[derive(Default)]
struct WinZones {
    named: RefCell<HashMap<String, Option<DYNAMIC_TIME_ZONE_INFORMATION>>>,
}

fn system_time(secs: i64) -> SYSTEMTIME {
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    let t = secs.rem_euclid(86_400);
    SYSTEMTIME { wYear: y.clamp(1601, 30_000) as u16, wMonth: m.into(), wDay: d.into(), wHour: (t / 3600) as u16, wMinute: (t / 60 % 60) as u16, wSecond: (t % 60) as u16, ..Default::default() }
}

fn seconds(t: &SYSTEMTIME) -> i64 {
    days_from_civil(t.wYear.into(), t.wMonth as u8, t.wDay as u8) * 86_400 + i64::from(t.wHour) * 3600 + i64::from(t.wMinute) * 60 + i64::from(t.wSecond)
}

impl Zones for WinZones {
    fn pc_offset(&self, utc: i64) -> i32 {
        let mut local = SYSTEMTIME::default();
        match unsafe { SystemTimeToTzSpecificLocalTimeEx(None, &system_time(utc), &mut local) } {
            Ok(()) => (seconds(&local) - utc) as i32,
            Err(_) => 0,
        }
    }

    fn named_to_utc(&self, name: &str, wall: i64) -> Option<i64> {
        let zone = *self.named.borrow_mut().entry(name.to_string()).or_insert_with(|| windows_zone(name).or_else(|| windows_zone(&from_iana(name)?)));
        let mut utc = SYSTEMTIME::default();
        unsafe { TzSpecificLocalTimeToSystemTimeEx(Some(&zone?), &system_time(wall), &mut utc) }.ok()?;
        Some(seconds(&utc))
    }
}

/// The zone Windows calls `name` ("W. Europe Standard Time").
fn windows_zone(name: &str) -> Option<DYNAMIC_TIME_ZONE_INFORMATION> {
    let text = |w: &[u16]| String::from_utf16_lossy(&w[..w.iter().position(|c| *c == 0).unwrap_or(w.len())]);
    for i in 0..1000 {
        let mut zone = DYNAMIC_TIME_ZONE_INFORMATION::default();
        if unsafe { EnumDynamicTimeZoneInformation(i, &mut zone) } != 0 {
            break;
        }
        if text(&zone.TimeZoneKeyName).eq_ignore_ascii_case(name) || text(&zone.StandardName).eq_ignore_ascii_case(name) {
            return Some(zone);
        }
    }
    None
}

/// "Europe/Berlin" as Windows names it, asked of the ICU that ships with
/// Windows 10 (loaded only when a file needs it).
fn from_iana(name: &str) -> Option<String> {
    type Ask = unsafe extern "C" fn(*const u16, i32, *mut u16, i32, *mut i32) -> i32;
    // Loaded once and kept for as long as the app runs.
    static ASK: LazyLock<Option<Ask>> = LazyLock::new(|| {
        // SAFETY: the signature is ucal_getWindowsTimeZoneID's.
        unsafe {
            let icu = LoadLibraryExW(w!("icu.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
            Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, Ask>(GetProcAddress(icu, s!("ucal_getWindowsTimeZoneID"))?))
        }
    });
    let ask = (*ASK)?;
    let id: Vec<u16> = name.encode_utf16().collect();
    let mut out = [0u16; 128];
    let mut status = 0i32;
    // SAFETY: the lengths passed are those of the buffers.
    let n = unsafe { ask(id.as_ptr(), id.len() as i32, out.as_mut_ptr(), out.len() as i32, &mut status) };
    (status <= 0 && n > 0 && (n as usize) < out.len()).then(|| String::from_utf16_lossy(&out[..n as usize]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The real fetch and reader against a server on this PC: a first read,
    /// "unchanged" for the copy's ETag, and a link that is gone.
    #[test]
    fn a_local_server_is_read_then_heard_to_be_unchanged() {
        use std::io::{Read, Write};
        let ics = "BEGIN:VCALENDAR\r\nX-WR-CALNAME:Local\r\nBEGIN:VEVENT\r\nUID:1\r\nDTSTART:20261229T100000Z\r\nDTEND:20261229T110000Z\r\nSUMMARY:Sync\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://127.0.0.1:{}/private.ics", listener.local_addr().unwrap().port());
        let server = std::thread::spawn(move || {
            let mut asked = Vec::new();
            for reply in [
                format!("HTTP/1.1 200 OK\r\nContent-Type: text/calendar\r\nETag: \"v1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{ics}", ics.len()),
                "HTTP/1.1 304 Not Modified\r\nConnection: close\r\n\r\n".to_string(),
                "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string(),
            ] {
                let (mut s, _) = listener.accept().unwrap();
                let mut head = Vec::new();
                let mut chunk = [0u8; 1024];
                while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                    let n = s.read(&mut chunk).unwrap();
                    if n == 0 {
                        break;
                    }
                    head.extend_from_slice(&chunk[..n]);
                }
                asked.push(String::from_utf8_lossy(&head).to_ascii_lowercase());
                s.write_all(reply.as_bytes()).unwrap();
            }
            asked
        });
        let _com = MtaGuard::new();
        let (body, etag, _) = fetch(&url, None).unwrap().expect("a calendar");
        assert_eq!(etag.as_deref(), Some("\"v1\""));
        let cal = ics::parse(&body).expect("readable");
        assert_eq!(cal.name.as_deref(), Some("Local"));
        let day = days_from_civil(2026, 12, 29);
        assert_eq!(cal.events(day, day + i64::from(poni_core::agenda::ASK_DAYS), &WinZones::default())[0].title, "Sync");
        let copy = Cache { etag, modified: None, updated: 0, body: String::new() };
        assert_eq!(fetch(&url, Some(&copy)), Ok(None));
        assert!(fetch(&url, None).is_err());
        let asked = server.join().unwrap();
        assert!(asked[0].contains("user-agent: notchera") && !asked[0].contains("if-none-match"));
        assert!(asked[1].contains("if-none-match: \"v1\""));
    }

    #[test]
    fn windows_knows_its_zones_and_the_common_ones() {
        let z = WinZones::default();
        let noon = days_from_civil(2026, 7, 1) * 86_400 + 12 * 3600;
        assert_eq!(z.named_to_utc("W. Europe Standard Time", noon), Some(noon - 2 * 3600));
        assert_eq!(z.named_to_utc("Europe/Berlin", noon), Some(noon - 2 * 3600));
        assert_eq!(z.named_to_utc("Nowhere/Else", noon), None);
        assert!(z.pc_offset(noon).abs() <= 14 * 3600);
    }
}

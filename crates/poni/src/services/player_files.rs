//! The player's one-off jobs, each on a thread of its own that ends with it:
//! a radio search, the folder picker, and reading a music folder.

use crate::events::{AppEvent, EventSink};
use crate::services::http::Client;
use poni_core::discover::{Catalogue, Feed, Song};
use poni_core::music::{is_audio, Track, MOST_TRACKS};
use poni_core::player::PlayerEvent;
use poni_core::radio;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;
use windows::core::{HSTRING, PWSTR};
use windows::Win32::Storage::EnhancedStorage::{PKEY_Media_Duration, PKEY_Music_Artist, PKEY_Title};
use windows::Win32::System::Com::StructuredStorage::{PropVariantToStringAlloc, PropVariantToUInt64};
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreFromParsingName, GPS_DEFAULT, PROPERTYKEY};
use windows::Win32::UI::Shell::{FOLDERID_Music, SHGetKnownFolderPath, KF_FLAG_DEFAULT};

/// Radio Browser asks apps to say who they are; nothing about the person goes.
const AGENT: &str = concat!("Notchera/", env!("CARGO_PKG_VERSION"));
const TIMEOUT: Duration = Duration::from_secs(8);
/// How deep a music folder is read (Artist / Album / Disc is three).
const DEPTH: usize = 8;

fn spawn(name: &str, f: impl FnOnce() + Send + 'static) -> bool {
    std::thread::Builder::new().name(name.into()).spawn(f).map_err(|e| pwarn!("player: no thread ({e})")).is_ok()
}

/// Ask Radio Browser for stations named `query`.
pub fn search(query: String, sink: EventSink) {
    let q = query.clone();
    let back = sink.clone();
    let started = spawn("poni-radio-search", move || {
        let got = find(&q);
        back.send(AppEvent::Player(PlayerEvent::Found { query: q, got }));
    });
    if !started {
        sink.send(AppEvent::Player(PlayerEvent::Found { query, got: Err("The search didn't start".into()) }));
    }
}

fn find(query: &str) -> Result<Vec<radio::Station>, String> {
    const DOWN: &str = "The station directory didn't answer";
    super::player::keep_mta();
    let client = Client::new(AGENT).map_err(|_| DOWN.to_string())?;
    let offline = |e: crate::services::http::FetchError| match e {
        crate::services::http::FetchError::Network(_) => "No internet connection".to_string(),
        _ => DOWN.to_string(),
    };
    let list = client.get(radio::SERVERS_URL, TIMEOUT).map_err(offline)?;
    let servers = radio::servers(&list.body);
    // The mirrors in turn, from a different one each time.
    let first = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_millis() as usize);
    for k in 0..servers.len().min(3) {
        let server = &servers[(first + k) % servers.len()];
        match client.get(&radio::search_url(server, query), TIMEOUT) {
            Ok(r) if r.status == 200 => return radio::found(&r.body).map_err(|_| DOWN.to_string()),
            Ok(r) => pwarn!("radio search: {server} answered {}", r.status),
            Err(e) => pwarn!("radio search: {server}: {e}"),
        }
    }
    Err(DOWN.into())
}

/// The person picks a folder (cancelled: nothing changes).
pub fn pick_folder(sink: EventSink) {
    spawn("poni-music-pick", move || {
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        let picked = super::phone_folder::pick(sink.hwnd());
        if com.is_ok() {
            unsafe { CoUninitialize() };
        }
        sink.send(AppEvent::Player(PlayerEvent::Folder(picked)));
    });
}

/// Windows' own Music folder.
pub fn music_folder(sink: EventSink) {
    spawn("poni-music-folder", move || {
        super::player::keep_mta();
        let folder = unsafe {
            SHGetKnownFolderPath(&FOLDERID_Music, KF_FLAG_DEFAULT, None).ok().map(|p| {
                let s = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0 as *const _));
                s
            })
        };
        sink.send(AppEvent::Player(PlayerEvent::Folder(folder.filter(|f| !f.is_empty()))));
    });
}

/// Read the music under `folder`, with Windows' own tags.
pub fn scan(folder: String, sink: EventSink) {
    let back = sink.clone();
    let name = folder.clone();
    let started = spawn("poni-music-scan", move || {
        super::player::keep_mta();
        let mut files = Vec::new();
        walk(Path::new(&name), DEPTH, &mut files);
        files.sort_by_cached_key(|p| p.to_string_lossy().to_lowercase());
        let tracks = files.iter().map(|p| read(&p.to_string_lossy())).collect();
        back.send(AppEvent::Player(PlayerEvent::Tracks { folder: name, tracks }));
    });
    if !started {
        sink.send(AppEvent::Player(PlayerEvent::Tracks { folder, tracks: Vec::new() }));
    }
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut folders = Vec::new();
    for e in entries.flatten() {
        if out.len() >= MOST_TRACKS {
            return;
        }
        // A link to a folder isn't followed: it could lead round in circles.
        match e.file_type() {
            Ok(t) if t.is_dir() => folders.push(e.path()),
            Ok(t) if t.is_file() && is_audio(&e.file_name().to_string_lossy()) => out.push(e.path()),
            _ => {}
        }
    }
    folders.sort();
    for f in folders {
        if depth > 0 {
            walk(&f, depth - 1, out);
        }
    }
}

/// A file's title, artist and length; its name where it has no tags.
fn read(path: &str) -> Track {
    let mut t = Track::from_path(path);
    let store: windows::core::Result<IPropertyStore> = unsafe { SHGetPropertyStoreFromParsingName(&HSTRING::from(path), None, GPS_DEFAULT) };
    let Ok(store) = store else { return t };
    let text = |key: &PROPERTYKEY| -> Option<String> {
        unsafe {
            let v = store.GetValue(key).ok()?;
            let s: PWSTR = PropVariantToStringAlloc(&v).ok()?;
            let out = s.to_string().ok();
            CoTaskMemFree(Some(s.0 as *const _));
            out.map(|o| o.trim().to_string()).filter(|o| !o.is_empty())
        }
    };
    if let Some(title) = text(&PKEY_Title) {
        t.title = title;
    }
    if let Some(artist) = text(&PKEY_Music_Artist) {
        t.artist = artist;
    }
    // 100 ns units.
    t.secs = unsafe { store.GetValue(&PKEY_Media_Duration).and_then(|v| PropVariantToUInt64(&v)) }.map_or(0, |d| (d / 10_000_000) as u32);
    t
}

/// Ask a catalogue for a list of songs (Discover).
pub fn fetch(catalogue: Catalogue, feed: Feed, sink: EventSink) {
    let (f, back) = (feed.clone(), sink.clone());
    let started = spawn("poni-discover", move || {
        let got = ask(catalogue, &f);
        back.send(AppEvent::Player(PlayerEvent::Feed { feed: f, got }));
    });
    if !started {
        sink.send(AppEvent::Player(PlayerEvent::Feed { feed, got: Err(format!("{} isn\u{2019}t answering", catalogue.name())) }));
    }
}

fn ask(catalogue: Catalogue, feed: &Feed) -> Result<Vec<Song>, String> {
    super::player::keep_mta();
    let down = || format!("{} isn\u{2019}t answering", catalogue.name());
    let client = Client::new(AGENT).map_err(|_| down())?;
    let answer = client.get(&catalogue.url(feed), TIMEOUT).map_err(|e| match e {
        crate::services::http::FetchError::Network(_) => "No internet connection".to_string(),
        _ => down(),
    })?;
    match answer.status {
        200 => catalogue.songs(&answer.body).map_err(|e| {
            pwarn!("discover: {e}");
            down()
        }),
        429 => Err(format!("{} asks to slow down. Try again in a minute.", catalogue.name())),
        other => {
            pwarn!("discover: answered {other}");
            Err(down())
        }
    }
}

/// Pictures waiting to be fetched, and whether a thread is at it.
static ART: Mutex<(VecDeque<String>, bool)> = Mutex::new((VecDeque::new(), false));
const ART_BYTES: u64 = 512 * 1024;
const ART_PX: u32 = 96;

/// A song's small picture, answered as the Shelf's thumbnails are
/// (`AppEvent::ShelfThumb`, the address for its path). Kept in memory only.
pub fn artwork(url: String, sink: EventSink) {
    let mut q = ART.lock().unwrap_or_else(PoisonError::into_inner);
    q.0.push_back(url);
    if !q.1 {
        q.1 = spawn("poni-art", move || pictures(sink));
    }
}

fn pictures(sink: EventSink) {
    super::player::keep_mta();
    let client = Client::new(AGENT).ok();
    loop {
        let url = {
            let mut q = ART.lock().unwrap_or_else(PoisonError::into_inner);
            // The newest first: the rows in sight now.
            let Some(url) = q.0.pop_back() else {
                q.1 = false;
                return;
            };
            url
        };
        let image = client
            .as_ref()
            .and_then(|c| c.get_bytes(&url, TIMEOUT, ART_BYTES, |_| ()).ok())
            .filter(|(status, _)| *status == 200)
            .and_then(|(_, bytes)| crate::services::imaging::decode_bytes(&bytes, ART_PX).ok());
        sink.send(AppEvent::ShelfThumb { path: url, image });
    }
}

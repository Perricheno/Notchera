//! Clipboard history (`poni_core::cliphistory`), kept by `clipboard_store`.
//!
//! Nothing runs until the person turns it on. Then one thread with a
//! message-only window hears of each copy from Windows
//! (`AddClipboardFormatListener`, no polling; paused, it stops listening),
//! reads it, seals it on disk and writes an entry back when asked. The UI
//! thread only reads a shared snapshot and queues requests.

use super::clipboard_store::{self as store, Store};
use crate::gfx::{Image, ImageData};
use poni_core::cliphistory as core;
use poni_core::cliphistory::{Config, History, Kind, Meta, Part, Payload, MAX_ITEM_BYTES};
use std::cell::Cell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;
use windows::core::{w, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData, GetClipboardOwner,
    GetClipboardSequenceNumber, IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, RemoveClipboardFormatListener,
    SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::{CF_BITMAP, CF_DIB, CF_DIBV5, CF_HDROP, CF_UNICODETEXT};
use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId,
    PostMessageW, PostQuitMessage, RegisterClassW, HWND_MESSAGE, MSG, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_CLIPBOARDUPDATE,
    WNDCLASSW,
};

/// Look at the request queue.
const WM_WORK: u32 = WM_APP + 1;
/// The clipboard changed.
const WM_CHANGED: u32 = WM_APP + 2;
/// Pauses between attempts to open a clipboard another program holds.
const OPEN_RETRY_MS: [u64; 8] = [0, 5, 10, 20, 40, 80, 160, 320];
/// A picture's thumbnail, on its longer side.
const THUMB_PX: u32 = 360;
/// Bigger pictures are kept as they came (the decoder stops here).
const DECODE_MAX: u32 = 4096;
/// The most paths kept from one copied file list.
const MAX_FILES: u32 = 10_000;
/// Set on what the history itself puts back, so it isn't taken as a new copy.
pub(crate) const OWN_MARK: PCWSTR = w!("Notchera.ClipboardHistory");

#[derive(Default)]
struct Shared {
    /// Where the history lives; none until [`init`] (tests, the self-test).
    dir: Option<PathBuf>,
    config: Config,
    history: History,
    /// The entries are still being read from disk.
    loading: bool,
    /// The key couldn't be unsealed: nothing is read or written.
    unavailable: bool,
    /// Something the person should know, and when (`clock::mono`).
    note: Option<(String, f64)>,
    /// The entry last written back to the clipboard, and when.
    copied: Option<(u64, f64)>,
    /// Hashes of texts pasted into secret fields: never kept again this run.
    secrets: HashSet<String>,
    thumbs: HashMap<u64, Option<Image>>,
    /// Thumbnails asked for and not yet answered.
    pending: HashSet<u64>,
}

enum Request {
    Copy(u64),
    Pin(u64, bool),
    Delete(u64),
    Clear,
    /// The settings changed, or the page opened: listen or not, and drop what
    /// is now too old or too much.
    Sync,
    Forget(String),
    Thumbs(Vec<u64>),
    Quit,
}

static SHARED: LazyLock<Mutex<Shared>> = LazyLock::new(Mutex::default);
static QUEUE: Mutex<VecDeque<Request>> = Mutex::new(VecDeque::new());
static WORKER: Mutex<Option<(JoinHandle<()>, mpsc::Receiver<()>)>> = Mutex::new(None);
/// The worker's window (0 without one).
static WINDOW: AtomicIsize = AtomicIsize::new(0);
static LISTENING: AtomicBool = AtomicBool::new(false);
/// The self-test: never touch the clipboard.
static FAKE: AtomicBool = AtomicBool::new(false);
static REVISION: AtomicU64 = AtomicU64::new(1);
/// The settings waiting to be written, and whether a thread is writing them.
static SAVE: Mutex<(bool, Option<(PathBuf, Config)>)> = Mutex::new((false, None));

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn changed() {
    REVISION.fetch_add(1, Ordering::Release);
    crate::events::wake_ui();
}

fn note(text: impl Into<String>) {
    lock(&SHARED).note = Some((text.into(), crate::clock::mono()));
    changed();
}

// ------------------------------------------------------------------ control

pub fn default_dir() -> PathBuf {
    crate::paths::cache_dir().join("clipboard")
}

/// At app start: read the settings, and start only if the person turned the
/// history on.
pub fn init() {
    init_at(default_dir());
}

fn init_at(dir: PathBuf) {
    let (config, outcome) = poni_core::store::load_json::<Config>(&dir.join("config.json"));
    if let Some(m) = outcome.message() {
        crate::pwarn!("clipboard history: {m}");
    }
    let on = {
        let mut s = lock(&SHARED);
        s.config = config.sanitized();
        s.dir = Some(dir);
        s.config.on
    };
    if on {
        start();
    }
}

/// The self-test: whatever is asked, no thread starts and no clipboard is read
/// or written.
pub fn set_fake() {
    FAKE.store(true, Ordering::SeqCst);
}

/// Invented entries for the self-test's pictures.
pub fn set_demo(config: Config, items: Vec<Meta>, thumbs: HashMap<u64, Image>) {
    set_fake();
    let mut s = lock(&SHARED);
    s.config = config;
    s.history = History::from_items(items);
    s.thumbs = thumbs.into_iter().map(|(k, v)| (k, Some(v))).collect();
    s.note = None;
    drop(s);
    changed();
}

/// Whether copies are being heard of right now.
pub fn listening() -> bool {
    LISTENING.load(Ordering::SeqCst)
}

fn start() {
    let mut worker = lock(&WORKER);
    if worker.is_some() || FAKE.load(Ordering::SeqCst) {
        return;
    }
    let Some(dir) = lock(&SHARED).dir.clone() else { return };
    lock(&SHARED).loading = true;
    let (ready_tx, ready) = mpsc::channel();
    let (done_tx, done) = mpsc::channel();
    let spawned = std::thread::Builder::new().name("clipboard".into()).spawn(move || {
        run(dir, ready_tx);
        let _ = done_tx.send(());
    });
    match spawned {
        Ok(handle) if ready.recv().is_ok() => *worker = Some((handle, done)),
        _ => {
            lock(&SHARED).loading = false;
            crate::pwarn!("clipboard history: its thread didn't start");
        }
    }
}

pub fn stop() {
    finish_saving(Duration::from_millis(800));
    let Some((handle, done)) = lock(&WORKER).take() else { return };
    post(Request::Quit);
    // Never wait long: the worker may be sending a message to this thread.
    if done.recv_timeout(Duration::from_millis(800)).is_ok() {
        let _ = handle.join();
    }
}

fn post(r: Request) {
    let hwnd = WINDOW.load(Ordering::Acquire);
    if hwnd == 0 {
        return apply_in_memory(r);
    }
    lock(&QUEUE).push_back(r);
    let _ = unsafe { PostMessageW(HWND(hwnd as *mut ::core::ffi::c_void), WM_WORK, WPARAM(0), LPARAM(0)) };
}

/// Without a worker (the self-test, or the history off) the list still answers.
fn apply_in_memory(r: Request) {
    let mut s = lock(&SHARED);
    match r {
        Request::Copy(id) => {
            s.history.touch(id, now());
        }
        Request::Pin(id, on) => {
            s.history.set_pinned(id, on);
        }
        Request::Delete(id) => {
            s.history.remove(id);
        }
        Request::Clear => {
            s.history.clear_unpinned();
        }
        _ => return,
    }
    drop(s);
    changed();
}

// ------------------------------------------------------------------ the UI's side

/// What the page shows.
#[derive(Clone)]
pub struct View {
    pub config: Config,
    pub items: Arc<Vec<Arc<Meta>>>,
    pub bytes: u64,
    pub loading: bool,
    pub unavailable: bool,
    pub note: Option<(String, f64)>,
    pub copied: Option<(u64, f64)>,
}

/// Changes whenever [`view`] would.
pub fn revision() -> u64 {
    REVISION.load(Ordering::Acquire)
}

pub fn view() -> View {
    let s = lock(&SHARED);
    View {
        config: s.config.clone(),
        items: s.history.items.clone(),
        bytes: s.history.total_bytes(),
        loading: s.loading,
        unavailable: s.unavailable,
        note: s.note.clone(),
        copied: s.copied,
    }
}

pub fn config() -> Config {
    lock(&SHARED).config.clone()
}

pub fn set_config(config: Config) {
    let (dir, config) = {
        let mut s = lock(&SHARED);
        s.config = config.sanitized();
        (s.dir.clone(), s.config.clone())
    };
    if let Some(dir) = dir {
        let on = config.on;
        save_config(dir, config);
        if on {
            start();
        }
    }
    post(Request::Sync);
    changed();
}

/// Writing flushes to disk, which can take a while: a short-lived thread does
/// it, and changes made meanwhile are written once, as the last of them.
fn save_config(dir: PathBuf, config: Config) {
    let mut save = lock(&SAVE);
    save.1 = Some((dir, config));
    if save.0 {
        return;
    }
    save.0 = true;
    drop(save);
    let spawned = std::thread::Builder::new().name("clipboard-settings".into()).spawn(|| loop {
        let next = {
            let mut save = lock(&SAVE);
            let next = save.1.take();
            save.0 = next.is_some();
            next
        };
        let Some((dir, config)) = next else { break };
        let saved = std::fs::create_dir_all(&dir).and_then(|_| {
            let json = serde_json::to_vec_pretty(&config).map_err(std::io::Error::other)?;
            store::write_atomic(&dir.join("config.json"), &json)
        });
        if let Err(e) = saved {
            crate::pwarn!("clipboard history: settings not saved ({e})");
        }
    });
    if spawned.is_err() {
        lock(&SAVE).0 = false;
        crate::pwarn!("clipboard history: settings not saved (no thread)");
    }
}

/// Wait, a moment at most, for the settings to reach the disk.
fn finish_saving(wait: Duration) {
    let until = std::time::Instant::now() + wait;
    while lock(&SAVE).0 && std::time::Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
}
pub fn turn_on() {
    set_config(Config { on: true, paused: false, ..config() });
}

pub fn set_paused(paused: bool) {
    set_config(Config { paused, ..config() });
}

/// Put an entry back on the clipboard.
pub fn copy(id: u64) {
    post(Request::Copy(id));
}

pub fn set_pinned(id: u64, pinned: bool) {
    post(Request::Pin(id, pinned));
}

pub fn delete(id: u64) {
    post(Request::Delete(id));
}

/// Everything that isn't pinned.
pub fn clear_all() {
    post(Request::Clear);
}

/// The page came on screen: drop what has expired since.
pub fn opened() {
    post(Request::Sync);
}

/// Take back a text that was pasted into a secret field, exactly as it was on
/// the clipboard: kept copies go, pinned ones and those on disk while the
/// history is off too, and a copy still waiting to be read is not kept.
pub fn forget_text(text: &str) {
    let hashes: Vec<String> = [text, text.trim()]
        .iter()
        .filter(|t| !t.is_empty())
        .map(|t| Payload { parts: vec![(Part::Text, t.as_bytes().to_vec())] }.hash())
        .collect();
    let dir = {
        let mut s = lock(&SHARED);
        s.secrets.extend(hashes.iter().cloned());
        s.dir.clone()
    };
    for hash in hashes {
        if WINDOW.load(Ordering::Acquire) != 0 {
            post(Request::Forget(hash));
            continue;
        }
        let gone: Vec<u64> = {
            let mut s = lock(&SHARED);
            let ids: Vec<u64> = s.history.items.iter().filter(|m| m.hash == hash).map(|m| m.id).collect();
            for &id in &ids {
                s.history.remove(id);
            }
            ids
        };
        if !gone.is_empty() {
            changed();
        }
    }
    // The history off, never started this run: what it kept is still on disk.
    if WINDOW.load(Ordering::Acquire) == 0 && !FAKE.load(Ordering::SeqCst) {
        if let Some(dir) = dir.filter(|d| d.join("key.bin").is_file()) {
            // Reading the entries takes a while: not on the UI thread.
            if std::thread::Builder::new().name("clipboard-purge".into()).spawn(move || purge_secrets(&dir)).is_err() {
                note("A pasted password may still be in the history: use Clear history");
            }
        }
    }
}

/// Delete the kept entries whose text is a secret, with no worker running.
fn purge_secrets(dir: &Path) {
    let Ok(store) = Store::open(dir) else { return };
    let secrets = lock(&SHARED).secrets.clone();
    for m in store.load().0.iter().filter(|m| secrets.contains(&m.hash)) {
        if let Err(e) = store.remove(m.id) {
            crate::pwarn!("clipboard history: a secret couldn't be deleted ({e})");
            note("A pasted password is still in the history: use Clear history");
        }
    }
}

pub fn thumb(id: u64) -> Option<Image> {
    lock(&SHARED).thumbs.get(&id)?.clone()
}

/// The pictures on screen: theirs are read, the others' let go.
pub fn want_thumbs(ids: &[u64]) {
    if FAKE.load(Ordering::SeqCst) || WINDOW.load(Ordering::Acquire) == 0 {
        return;
    }
    let mut s = lock(&SHARED);
    s.thumbs.retain(|id, _| ids.contains(id));
    let missing: Vec<u64> = ids.iter().copied().filter(|id| !s.thumbs.contains_key(id) && !s.pending.contains(id)).collect();
    s.pending.extend(&missing);
    drop(s);
    if !missing.is_empty() {
        post(Request::Thumbs(missing));
    }
}

// ------------------------------------------------------------------ the thread

fn now() -> i64 {
    crate::clock::unix_now()
}

struct Engine {
    dir: PathBuf,
    store: Option<Store>,
    hwnd: HWND,
    /// The clipboard's sequence number last dealt with.
    seen: u32,
    last_id: u64,
    /// Entries on disk that didn't read back: Clear removes them too.
    damaged: Vec<String>,
}

thread_local! {
    static QUIT: Cell<bool> = const { Cell::new(false) };
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_CLIPBOARDUPDATE {
        let _ = PostMessageW(hwnd, WM_CHANGED, WPARAM(0), LPARAM(0));
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

fn make_window() -> Option<HWND> {
    let class = w!("Notchera.ClipboardHistory");
    let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), lpszClassName: class, ..Default::default() };
    // Already registered when the thread starts again.
    unsafe { RegisterClassW(&wc) };
    unsafe {
        CreateWindowExW(WINDOW_EX_STYLE(0), class, w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, HWND_MESSAGE, None, None, None)
    }
    .ok()
}

fn run(dir: PathBuf, ready: mpsc::Sender<()>) {
    let Some(hwnd) = make_window() else {
        crate::pwarn!("clipboard history: no window");
        return;
    };
    WINDOW.store(hwnd.0 as isize, Ordering::Release);
    let _ = ready.send(());
    QUIT.set(false);
    let mut engine = Engine { dir, store: None, hwnd, seen: 0, last_id: 0, damaged: Vec::new() };
    engine.load();
    engine.sync();
    let mut msg = MSG::default();
    // 0 is WM_QUIT, -1 an error.
    while unsafe { GetMessageW(&mut msg, HWND::default(), 0, 0) }.0 > 0 {
        match msg.message {
            WM_CHANGED => engine.capture(),
            WM_WORK => loop {
                let Some(r) = lock(&QUEUE).pop_front() else { break };
                engine.handle(r);
                if QUIT.get() {
                    unsafe { PostQuitMessage(0) };
                    break;
                }
            },
            _ => {
                unsafe { DispatchMessageW(&msg) };
            }
        }
    }
    engine.listen(false);
    WINDOW.store(0, Ordering::Release);
    lock(&QUEUE).clear();
    let _ = unsafe { DestroyWindow(hwnd) };
}

impl Engine {
    fn load(&mut self) {
        let opened = Store::open(&self.dir);
        let (mut items, skipped) = match &opened {
            Ok(s) => s.load(),
            Err(e) => {
                crate::pwarn!("clipboard history: {e}");
                (Vec::new(), Vec::new())
            }
        };
        if !skipped.is_empty() {
            crate::pwarn!("clipboard history: {} damaged entries skipped", skipped.len());
        }
        self.damaged = skipped;
        // A secret pasted while nothing was running.
        let secrets = lock(&SHARED).secrets.clone();
        items.retain(|m| {
            let keep = !secrets.contains(&m.hash);
            if let (false, Ok(s)) = (keep, &opened) {
                if let Err(e) = s.remove(m.id) {
                    crate::pwarn!("clipboard history: a secret couldn't be deleted ({e})");
                }
            }
            keep
        });
        self.last_id = items.iter().map(|m| m.id).max().unwrap_or(0);
        self.store = opened.ok();
        let mut s = lock(&SHARED);
        s.unavailable = self.store.is_none();
        s.history = History::from_items(items);
        s.loading = false;
        drop(s);
        changed();
    }

    fn listen(&mut self, on: bool) {
        if on == LISTENING.load(Ordering::SeqCst) {
            return;
        }
        let done = unsafe {
            if on {
                // What is on the clipboard now was copied before this.
                self.seen = GetClipboardSequenceNumber();
                AddClipboardFormatListener(self.hwnd)
            } else {
                RemoveClipboardFormatListener(self.hwnd)
            }
        };
        match done {
            Ok(()) => LISTENING.store(on, Ordering::SeqCst),
            Err(e) => crate::pwarn!("clipboard history: listener ({e})"),
        }
    }

    /// Listen or not, and keep within the limits.
    fn sync(&mut self) {
        let (recording, gone) = {
            let mut s = lock(&SHARED);
            let config = s.config.clone();
            (config.recording() && !s.unavailable, s.history.enforce(&config, now()))
        };
        self.listen(recording);
        if !gone.is_empty() {
            self.remove_files(&gone);
            changed();
        }
    }

    fn remove_files(&self, ids: &[u64]) {
        if let Some(store) = &self.store {
            for &id in ids {
                if let Err(e) = store.remove(id) {
                    crate::pwarn!("clipboard history: not deleted ({e})");
                    note("An item couldn't be deleted from this PC");
                }
            }
        }
    }

    fn handle(&mut self, r: Request) {
        match r {
            Request::Quit => QUIT.set(true),
            Request::Sync => self.sync(),
            Request::Copy(id) => self.put_back(id),
            Request::Pin(id, on) => {
                let meta = {
                    let mut s = lock(&SHARED);
                    s.history.set_pinned(id, on);
                    s.history.get(id).cloned()
                };
                self.save_meta(meta.as_deref());
                changed();
                // Unpinned, it may be past its time.
                self.sync();
            }
            Request::Delete(id) => {
                lock(&SHARED).history.remove(id);
                self.remove_files(&[id]);
                changed();
            }
            Request::Clear => {
                if self.store.is_none() {
                    store::wipe(&self.dir);
                    self.load();
                    self.sync();
                } else {
                    let gone = lock(&SHARED).history.clear_unpinned();
                    self.remove_files(&gone);
                    if let Some(store) = &self.store {
                        self.damaged.retain(|stem| store.remove_damaged(stem).is_err());
                        if !self.damaged.is_empty() {
                            note("Some damaged items couldn't be deleted");
                        }
                    }
                    changed();
                }
            }
            Request::Forget(hash) => {
                let ids: Vec<u64> = lock(&SHARED).history.items.iter().filter(|m| m.hash == hash).map(|m| m.id).collect();
                for id in ids {
                    self.handle(Request::Delete(id));
                }
            }
            Request::Thumbs(ids) => {
                for id in ids {
                    let image = self
                        .store
                        .as_ref()
                        .and_then(|s| s.thumb(id))
                        .and_then(|png| crate::services::imaging::decode_bytes(&png, THUMB_PX).ok());
                    let mut s = lock(&SHARED);
                    s.pending.remove(&id);
                    s.thumbs.insert(id, image);
                }
                changed();
            }
        }
    }

    fn save_meta(&self, meta: Option<&Meta>) {
        if let (Some(store), Some(m)) = (&self.store, meta) {
            if let Err(e) = store.write_meta(m) {
                crate::pwarn!("clipboard history: not saved ({e})");
            }
        }
    }

    fn put_back(&mut self, id: u64) {
        // "Copied" shows for this one only once it is on the clipboard.
        lock(&SHARED).copied = None;
        let Some(payload) = self.store.as_ref().and_then(|s| s.payload(id)) else {
            return note("That item couldn't be read");
        };
        let formats = match formats_for(&payload) {
            Ok(f) => f,
            Err(e) => return note(e),
        };
        if let Err(e) = write_clipboard(self.hwnd, &formats) {
            crate::pwarn!("clipboard history: {e}");
            return note("The clipboard is busy. Try again.");
        }
        self.seen = unsafe { GetClipboardSequenceNumber() };
        let meta = {
            let mut s = lock(&SHARED);
            s.history.touch(id, now());
            s.copied = Some((id, crate::clock::mono()));
            s.history.get(id).cloned()
        };
        self.save_meta(meta.as_deref());
        changed();
    }

    fn capture(&mut self) {
        let config = config();
        if !LISTENING.load(Ordering::SeqCst) || !config.recording() {
            return;
        }
        // Held open from here to the read, so whose copy it is, which copy it
        // is and what it holds can't come from different programs.
        let (seq, source, read) = {
            let Some(_open) = OpenGuard::open(self.hwnd) else {
                crate::pwarn!("clipboard history: the clipboard stayed busy");
                return;
            };
            let seq = unsafe { GetClipboardSequenceNumber() };
            if (seq != 0 && seq == self.seen) || available(format_id(OWN_MARK)) {
                return;
            }
            let source = Source::of_clipboard();
            let read = (!config.ignores(&source.exe)).then(|| unsafe { read_clipboard() });
            (seq, source, read)
        };
        self.seen = seq;
        match read {
            None | Some(Read::Nothing) => {}
            Some(Read::TooBig(bytes)) => note(format!("A {} copy was too big to keep", core::size_text(bytes))),
            Some(Read::Got(payload)) => self.keep(payload, source.named()),
        }
    }
    fn keep(&mut self, mut payload: Payload, source: Source) {
        if self.store.is_none() {
            return;
        }
        let hash = payload.hash();
        if lock(&SHARED).secrets.contains(&hash) {
            return;
        }
        let mut meta = Meta { hash, used: now(), app: source.name, exe: source.exe, path: source.path, ..Meta::default() };
        let mut thumb = None;
        if let Some(text) = payload.get(Part::Text) {
            meta.preview = core::preview_of(&String::from_utf8_lossy(text));
        } else if payload.get(Part::Files).is_some() {
            meta.kind = Kind::Files;
            meta.files = payload.files();
            meta.preview = core::files_title(&meta.files);
        } else {
            meta.kind = Kind::Image;
            let Some(picture) = prepare_picture(&mut payload) else {
                return crate::pwarn!("clipboard history: a picture that couldn't be read");
            };
            (meta.width, meta.height, thumb) = (picture.0, picture.1, Some(picture.2));
        }
        let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
        self.last_id = ms.max(self.last_id + 1);
        meta.id = self.last_id;
        let Some(store) = &self.store else { return };
        let pinned = lock(&SHARED).history.items.iter().any(|m| m.pinned && m.hash == meta.hash && m.kind == meta.kind);
        meta.pinned = pinned;
        if let Err(e) = store.add(&mut meta, &payload, thumb.as_deref()) {
            crate::pwarn!("clipboard history: not saved ({e})");
            return note("A copy couldn't be saved. Is the disk full?");
        }
        let gone = {
            let mut s = lock(&SHARED);
            let config = s.config.clone();
            let mut gone: Vec<u64> = s.history.add(meta).into_iter().collect();
            gone.extend(s.history.enforce(&config, now()));
            gone
        };
        self.remove_files(&gone);
        changed();
    }
}

/// A copied picture's size and thumbnail. A bitmap is kept as PNG when that is
/// smaller (a screenshot shrinks many times over).
fn prepare_picture(payload: &mut Payload) -> Option<(u32, u32, Vec<u8>)> {
    use crate::services::imaging::decode_bytes;
    let (encoded, size) = match payload.get(Part::Png) {
        Some(png) => (png.to_vec(), core::png_size(png)?),
        None => {
            let dib = payload.get(Part::Dib)?;
            let size = core::dib_size(dib)?;
            let bmp = core::dib_to_bmp(dib)?;
            if size.0.max(size.1) <= DECODE_MAX {
                let full = decode_bytes(&bmp, 0).ok()?;
                let png = encode_png(&opaque_if_blank(&full));
                if png.len() < dib.len() {
                    payload.parts = vec![(Part::Png, png)];
                }
            }
            (bmp, size)
        }
    };
    let small = decode_bytes(&encoded, THUMB_PX).ok()?;
    Some((size.0, size.1, encode_png(&opaque_if_blank(&small))))
}

/// Many programs leave a bitmap's alpha all zero, meaning none.
fn opaque_if_blank(img: &Image) -> Image {
    if !img.pixels.iter().skip(3).step_by(4).all(|&a| a == 0) {
        return img.clone();
    }
    let mut px = img.pixels.clone();
    for p in px.chunks_exact_mut(4) {
        p[3] = 255;
    }
    ImageData::new(img.width, img.height, px)
}

fn encode_png(img: &Image) -> Vec<u8> {
    crate::png::encode_rgba(img.width, img.height, &crate::png::pbgra_to_rgba(&img.pixels))
}

// ------------------------------------------------------------------ the source

#[derive(Default)]
struct Source {
    name: String,
    exe: String,
    path: String,
    pid: u32,
}

impl Source {
    /// The program that owns the clipboard, or the one in front.
    fn of_clipboard() -> Source {
        let hwnd = unsafe { GetClipboardOwner() }.ok().filter(|h| !h.is_invalid()).unwrap_or_else(|| unsafe { GetForegroundWindow() });
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        let Some(path) = (pid != 0).then(|| process_path(pid)).flatten() else { return Source::default() };
        let exe = core::file_name(&path).to_lowercase();
        Source { name: String::new(), exe, path, pid }
    }

    /// With the program's own name, looked up once the clipboard is closed.
    fn named(mut self) -> Source {
        self.name = crate::services::sysmon::app_name(self.pid).unwrap_or_else(|| self.exe.trim_end_matches(".exe").to_string());
        self
    }
}

fn process_path(pid: u32) -> Option<String> {
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    let r = unsafe { QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len) };
    unsafe {
        let _ = CloseHandle(h);
    }
    r.ok()?;
    Some(String::from_utf16_lossy(&buf[..len as usize]))
}

// ------------------------------------------------------------------ the clipboard

struct OpenGuard;

impl OpenGuard {
    fn open(hwnd: HWND) -> Option<Self> {
        for pause in OPEN_RETRY_MS {
            if pause > 0 {
                std::thread::sleep(Duration::from_millis(pause));
            }
            if unsafe { OpenClipboard(hwnd) }.is_ok() {
                return Some(Self);
            }
        }
        None
    }
}

impl Drop for OpenGuard {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

fn format_id(name: PCWSTR) -> u32 {
    unsafe { RegisterClipboardFormatW(name) }
}

fn available(format: u32) -> bool {
    unsafe { IsClipboardFormatAvailable(format) }.is_ok()
}

/// The bytes of a format; the clipboard must be open.
unsafe fn size_of_format(format: u32) -> u64 {
    match GetClipboardData(format) {
        Ok(h) => GlobalSize(HGLOBAL(h.0)) as u64,
        Err(_) => 0,
    }
}

unsafe fn bytes_of(format: u32) -> Option<Vec<u8>> {
    let mem = HGLOBAL(GetClipboardData(format).ok()?.0);
    let size = GlobalSize(mem);
    let ptr = GlobalLock(mem) as *const u8;
    if ptr.is_null() {
        return None;
    }
    let out = std::slice::from_raw_parts(ptr, size).to_vec();
    let _ = GlobalUnlock(mem);
    Some(out)
}

enum Read {
    Nothing,
    TooBig(u64),
    Got(Payload),
}

/// The program that copied asks others to leave it be; the clipboard must be
/// open.
unsafe fn marked_private() -> bool {
    let can = format_id(w!("CanIncludeInClipboardHistory"));
    let can_include = available(can).then(|| bytes_of(can).and_then(|b| Some(u32::from_le_bytes(b.get(..4)?.try_into().ok()?))));
    core::is_private(
        available(format_id(w!("ExcludeClipboardContentFromMonitorProcessing"))),
        available(format_id(w!("Clipboard Viewer Ignore"))),
        can_include,
    )
}

/// What kind of thing is on the clipboard, for the mini notices, whether the
/// history is on or not. Nothing for what this app put there itself or what is
/// marked private. Only a text short enough to be a link is read, and
/// forgotten at once.
pub(crate) fn glance(hwnd: HWND) -> Option<poni_core::mini::Copied> {
    use poni_core::mini::{Formats, LINK_MAX};
    let (hdrop, unicode) = (u32::from(CF_HDROP.0), u32::from(CF_UNICODETEXT.0));
    let picture = [format_id(w!("PNG")), u32::from(CF_DIB.0), u32::from(CF_DIBV5.0), u32::from(CF_BITMAP.0)];
    let _open = OpenGuard::open(hwnd)?;
    if available(format_id(OWN_MARK)) || unsafe { marked_private() } {
        return None;
    }
    let owner = unsafe { GetClipboardOwner() }.unwrap_or_default();
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(owner, Some(&mut pid)) };
    // (In the tests this process is the other program too.)
    if pid == std::process::id() && !cfg!(test) {
        return None;
    }
    let files = || unsafe { GetClipboardData(hdrop) }.map_or(0, |h| unsafe { DragQueryFileW(HDROP(h.0), u32::MAX, None) });
    let text = || unsafe {
        let short = size_of_format(unicode) <= 2 * (LINK_MAX as u64 + 8);
        let bytes = short.then(|| bytes_of(unicode)).flatten()?;
        let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
        Some(String::from_utf16_lossy(&units))
    };
    Formats { files: available(hdrop), text: available(unicode), picture: picture.into_iter().any(available) }.kind(files, text)
}

/// What is worth keeping; the clipboard must be open. Marked content is not
/// even read.
unsafe fn read_clipboard() -> Read {
    if marked_private() {
        return Read::Nothing;
    }
    let (hdrop, unicode) = (u32::from(CF_HDROP.0), u32::from(CF_UNICODETEXT.0));
    if available(hdrop) {
        return read_files(hdrop);
    }
    if available(unicode) {
        let size = size_of_format(unicode);
        if size > MAX_ITEM_BYTES {
            return Read::TooBig(size);
        }
        let units: Vec<u16> =
            bytes_of(unicode).unwrap_or_default().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
        let text = String::from_utf16_lossy(&units);
        if text.len() as u64 > MAX_ITEM_BYTES {
            return Read::TooBig(text.len() as u64);
        }
        if !text.trim().is_empty() {
            let mut payload = Payload { parts: vec![(Part::Text, text.into_bytes())] };
            for (part, name) in [(Part::Html, w!("HTML Format")), (Part::Rtf, w!("Rich Text Format"))] {
                let f = format_id(name);
                // Formatting that would take it over the limit is left behind.
                if available(f) && payload.size() + size_of_format(f) <= MAX_ITEM_BYTES {
                    if let Some(mut b) = bytes_of(f) {
                        while b.last() == Some(&0) {
                            b.pop();
                        }
                        payload.parts.push((part, b));
                    }
                }
            }
            return Read::Got(payload);
        }
    }
    // A picture: PNG as it is, else whichever bitmap the program put first.
    let png = format_id(w!("PNG"));
    let (part, format) = if available(png) {
        (Part::Png, png)
    } else {
        let mut f = 0;
        let found = loop {
            f = EnumClipboardFormats(f);
            if f == 0 || f == u32::from(CF_DIB.0) || f == u32::from(CF_DIBV5.0) {
                break f;
            }
        };
        if found == 0 {
            return Read::Nothing;
        }
        (Part::Dib, found)
    };
    let size = size_of_format(format);
    if size > MAX_ITEM_BYTES {
        return Read::TooBig(size);
    }
    match bytes_of(format) {
        Some(b) if !b.is_empty() => Read::Got(Payload { parts: vec![(part, b)] }),
        _ => Read::Nothing,
    }
}

unsafe fn read_files(hdrop: u32) -> Read {
    let Ok(handle) = GetClipboardData(hdrop) else { return Read::Nothing };
    let drop = HDROP(handle.0);
    let count = DragQueryFileW(drop, u32::MAX, None).min(MAX_FILES);
    let mut list = Vec::new();
    for i in 0..count {
        let len = DragQueryFileW(drop, i, None) as usize;
        let mut buf = vec![0u16; len + 1];
        let n = (DragQueryFileW(drop, i, Some(&mut buf)) as usize).min(len);
        if n > 0 {
            list.extend_from_slice(String::from_utf16_lossy(&buf[..n]).as_bytes());
            list.push(0);
        }
        if list.len() as u64 > MAX_ITEM_BYTES {
            return Read::TooBig(list.len() as u64);
        }
    }
    if list.is_empty() {
        Read::Nothing
    } else {
        Read::Got(Payload { parts: vec![(Part::Files, list)] })
    }
}

/// What to put on the clipboard for a kept entry.
fn formats_for(payload: &Payload) -> Result<Vec<(u32, Vec<u8>)>, &'static str> {
    let mut out = vec![(format_id(OWN_MARK), 1u32.to_le_bytes().to_vec())];
    let nul = |d: &[u8]| {
        let mut v = d.to_vec();
        v.push(0);
        v
    };
    for (part, data) in &payload.parts {
        match part {
            Part::Text => {
                let units = String::from_utf8_lossy(data);
                let bytes = units.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
                out.push((u32::from(CF_UNICODETEXT.0), bytes));
            }
            Part::Html => out.push((format_id(w!("HTML Format")), nul(data))),
            Part::Rtf => out.push((format_id(w!("Rich Text Format")), nul(data))),
            Part::Png => {
                out.push((format_id(w!("PNG")), data.clone()));
                // For programs that only take bitmaps, see-through on white.
                if let Ok(img) = crate::services::imaging::decode_bytes(data, 0) {
                    out.push((u32::from(CF_DIB.0), dib_of(&img)));
                }
            }
            Part::Dib => {
                let v5 = data.first() == Some(&124);
                out.push((u32::from(if v5 { CF_DIBV5.0 } else { CF_DIB.0 }), data.clone()));
            }
            Part::Files => {
                let there: Vec<String> = payload.files().into_iter().filter(|f| Path::new(f).exists()).collect();
                if there.is_empty() {
                    return Err("Those files aren't there any more");
                }
                out.push((u32::from(CF_HDROP.0), drop_files(&there)));
                // Paste copies; it never moves the originals.
                out.push((format_id(w!("Preferred DropEffect")), 1u32.to_le_bytes().to_vec()));
            }
        }
    }
    Ok(out)
}

/// A `DROPFILES` block: its header, then the wide paths, doubly NUL ended.
fn drop_files(paths: &[String]) -> Vec<u8> {
    let mut out = Vec::new();
    for v in [20u32, 0, 0, 0, 1] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for p in paths {
        out.extend(HSTRING::from(p.as_str()).as_wide().iter().chain([&0]).flat_map(|u| u.to_le_bytes()));
    }
    out.extend_from_slice(&[0, 0]);
    out
}

/// A bottom-up 32-bit bitmap of premultiplied pixels laid over white.
fn dib_of(img: &ImageData) -> Vec<u8> {
    let (w, h) = (img.width as usize, img.height as usize);
    let mut out = Vec::with_capacity(40 + w * h * 4);
    for v in [40u32, img.width, img.height] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.resize(40, 0);
    for row in img.pixels.chunks_exact(w * 4).rev() {
        for p in row.chunks_exact(4) {
            let white = 255 - p[3];
            out.extend_from_slice(&[p[0].saturating_add(white), p[1].saturating_add(white), p[2].saturating_add(white), 255]);
        }
    }
    out
}

/// Puts a picture on the clipboard, as PNG and as a bitmap. It is the person's
/// own copy, so the history may keep it.
pub fn copy_picture(hwnd: HWND, png: Vec<u8>, img: &ImageData) -> bool {
    write_clipboard(hwnd, &[(format_id(w!("PNG")), png), (u32::from(CF_DIB.0), dib_of(img))]).is_ok()
}

fn write_clipboard(hwnd: HWND, formats: &[(u32, Vec<u8>)]) -> Result<(), String> {
    let _open = OpenGuard::open(hwnd).ok_or("the clipboard stayed busy")?;
    unsafe {
        EmptyClipboard().map_err(|e| e.to_string())?;
        for (format, data) in formats {
            let mem = GlobalAlloc(GMEM_MOVEABLE, data.len().max(1)).map_err(|e| e.to_string())?;
            let dst = GlobalLock(mem) as *mut u8;
            if dst.is_null() {
                let _ = GlobalFree(mem);
                return Err("out of memory".into());
            }
            std::ptr::copy_nonoverlapping(data.as_ptr(), dst, data.len());
            let _ = GlobalUnlock(mem);
            // The system owns it once this succeeds.
            if let Err(e) = SetClipboardData(*format, HANDLE(mem.0)) {
                let _ = GlobalFree(mem);
                return Err(e.to_string());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "cliphistory_tests.rs"]
mod tests;

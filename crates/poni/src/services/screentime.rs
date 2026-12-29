//! Screen time: which app is in front, counted by `poni_core::screentime`.
//!
//! Its own thread with a message loop takes Windows' foreground events (no
//! polling for switches). While the PC is in use a 30 s timer notices idle
//! time, which Windows announces nothing about, and keeps each counted step
//! short; it is off while locked, with the display off or while paused.
//!
//! The desktop, taskbar, Start, Search, the lock screen and the island itself
//! are not apps: they count toward nothing, so the total is always the sum of
//! the apps. Kept in `screentime.json` with the app's data: program file
//! names, names and paths only. Nothing leaves this PC.

use crate::clock;
use poni_core::datetime::LocalDateTime;
use poni_core::screentime::{App, Baseline, History, Tracker, Used, IDLE_LIMIT};
use poni_core::store::{backup_path, load_json, save_json_atomic};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HMODULE, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::System::Power::{CallNtPowerInformation, SystemExecutionState};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::{
    GetCurrentProcessId, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, FindWindowExW, GetClassNameW, GetForegroundWindow, GetMessageW, GetWindow, GetWindowLongW, GetWindowTextLengthW,
    GetWindowThreadProcessId, IsWindowVisible, KillTimer, PeekMessageW, PostThreadMessageW, SetTimer, EVENT_SYSTEM_FOREGROUND, GWL_EXSTYLE, GW_OWNER, MSG,
    PM_NOREMOVE, WINEVENT_OUTOFCONTEXT, WM_APP, WM_QUIT, WM_TIMER, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

/// Idle is noticed, and a step kept short, this often.
const TICK_MS: u32 = 30_000;
/// The file is written at most this often while counting (and when away and on quit).
const SAVE_S: f64 = 300.0;
/// Away, Pause or Clear changed: look at the timer and save.
const WM_SYNC: u32 = WM_APP + 1;
/// `ES_DISPLAY_REQUIRED`: a film or a call keeps the display on.
const DISPLAY_REQUIRED: u32 = 0x2;

struct Shared {
    history: History,
    tracker: Tracker,
    /// False when the file couldn't be read: it is never written over.
    writable: bool,
    dirty: bool,
    /// History was cleared: the backup copy goes too.
    wiped: bool,
}

static SHARED: Mutex<Option<Shared>> = Mutex::new(None);
static THREAD: Mutex<Option<(u32, JoinHandle<()>)>> = Mutex::new(None);
static AWAY: AtomicBool = AtomicBool::new(false);
static REVISION: AtomicU64 = AtomicU64::new(0);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn file() -> PathBuf {
    crate::paths::data_dir().join("screentime.json")
}

// ------------------------------------------------------------------ control

/// Load the history and start counting. Does nothing if already running.
pub fn start() {
    let mut thread = lock(&THREAD);
    if thread.is_some() {
        return;
    }
    let (history, outcome) = load_json::<History>(&file());
    if let Some(m) = outcome.message() {
        crate::pwarn!("screen time: {m}");
    }
    *lock(&SHARED) = Some(Shared { history, tracker: Tracker::default(), writable: outcome.writable(), dirty: false, wiped: false });
    REVISION.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = mpsc::channel();
    let spawned = std::thread::Builder::new().name("screentime".into()).spawn(move || run(tx));
    match spawned {
        Ok(handle) => match rx.recv() {
            Ok(tid) => *thread = Some((tid, handle)),
            Err(_) => crate::pwarn!("screen time: its thread stopped at start"),
        },
        Err(e) => crate::pwarn!("screen time: no thread ({e})"),
    }
}

/// Stop counting and save.
pub fn stop() {
    let Some((tid, handle)) = lock(&THREAD).take() else { return };
    if unsafe { PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0)) }.is_ok() {
        let _ = handle.join();
    }
}

/// Locked or the display off (true): nothing counts until it is false again.
pub fn set_away(away: bool) {
    if AWAY.swap(away, Ordering::SeqCst) == away {
        return;
    }
    if away {
        with(|s| {
            settle(s);
            s.tracker.stop();
        });
    }
    sync();
}

pub fn set_paused(paused: bool) {
    with(|s| {
        settle(s);
        s.history.paused = paused;
        s.tracker.stop();
        s.dirty = true;
    });
    sync();
}

pub fn clear() {
    with(|s| {
        s.history.clear();
        s.tracker.stop();
        s.dirty = true;
        s.wiped = true;
    });
    sync();
}

// ------------------------------------------------------------------ reading

/// What the page shows.
#[derive(Clone, Default)]
pub struct View {
    pub paused: bool,
    pub baseline: Option<Baseline>,
    pub hours: [u64; 24],
    /// Oldest first, today last.
    pub week: [(LocalDateTime, u64); 7],
    pub top_today: Vec<Used>,
    pub top_week: Vec<Used>,
}

/// Changes whenever [`view`] would.
pub fn revision() -> u64 {
    REVISION.load(Ordering::Relaxed)
}

/// An invented history for the self-test: nothing is counted or saved.
pub fn set_demo(history: History) {
    *lock(&SHARED) = Some(Shared { history, tracker: Tracker::default(), writable: false, dirty: false, wiped: false });
    REVISION.fetch_add(1, Ordering::Relaxed);
}

pub fn view(today: &LocalDateTime) -> View {
    match lock(&SHARED).as_ref() {
        Some(Shared { history: h, .. }) => View {
            paused: h.paused,
            baseline: h.baseline(today),
            hours: h.hours(today),
            week: h.week(today),
            top_today: h.top(today, 1),
            top_week: h.top(today, 7),
        },
        None => View { week: History::default().week(today), ..View::default() },
    }
}

// ------------------------------------------------------------------ counting

fn with(f: impl FnOnce(&mut Shared)) {
    if let Some(s) = lock(&SHARED).as_mut() {
        f(s);
        REVISION.fetch_add(1, Ordering::Relaxed);
    }
}

/// Count up to now; `front` is in front from here on.
fn step(s: &mut Shared, front: Option<App>) {
    let idle = idle_s();
    let video = watching(idle, display_required(), crate::services::quick::awake());
    s.tracker.step(&mut s.history, clock::mono(), &clock::local_now(), idle, video, front);
    s.dirty = true;
}

/// Count up to now for the app already in front.
fn settle(s: &mut Shared) {
    let front = s.tracker.front().cloned();
    step(s, front);
}

fn counting() -> bool {
    !AWAY.load(Ordering::SeqCst) && lock(&SHARED).as_ref().is_some_and(|s| !s.history.paused)
}

/// The window in front changed.
fn look() {
    if counting() {
        // Outside the lock: reading a program's name opens its file.
        let front = front_app();
        with(|s| step(s, front));
    }
}

fn tick() {
    if !counting() {
        return;
    }
    // A Store app's window can arrive after its frame came to the front:
    // only then is the front looked at again.
    let known = lock(&SHARED).as_ref().is_some_and(|s| s.tracker.front().is_some());
    if known {
        with(settle);
    } else {
        look();
    }
}

fn idle_s() -> f64 {
    let mut info = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    if !unsafe { GetLastInputInfo(&mut info) }.as_bool() {
        return 0.0;
    }
    f64::from(unsafe { GetTickCount() }.wrapping_sub(info.dwTime)) / 1000.0
}

/// Idle, but still looking: something else keeps the display on. Our own Keep
/// awake does that too, and Windows doesn't say who asks, so while it is on
/// idle time doesn't count.
fn watching(idle: f64, display_on: bool, keep_awake: bool) -> bool {
    idle >= IDLE_LIMIT && display_on && !keep_awake
}

/// Whether any program is keeping the display on. System-wide: Windows doesn't
/// say which one without elevation.
fn display_required() -> bool {
    let mut state = 0u32;
    let status = unsafe {
        CallNtPowerInformation(SystemExecutionState, None, 0, Some((&mut state as *mut u32).cast()), std::mem::size_of::<u32>() as u32)
    };
    status.is_ok() && state & DISPLAY_REQUIRED != 0
}

// ------------------------------------------------------------------ the app in front

/// Shell surfaces that come to the front without being an app.
const SHELL: [&str; 6] =
    ["lockapp.exe", "searchhost.exe", "searchapp.exe", "startmenuexperiencehost.exe", "shellexperiencehost.exe", "textinputhost.exe"];
/// Explorer is an app in these windows (folders, copy progress, dialogs), not
/// as the desktop or the taskbar.
const EXPLORER_WINDOWS: [&str; 4] = ["CabinetWClass", "ExploreWClass", "OperationStatusWindow", "#32770"];

/// Whether a window of `class` by the program `exe` (lower case) is an app.
fn counts(exe: &str, class: &str) -> bool {
    match exe {
        "explorer.exe" => EXPLORER_WINDOWS.contains(&class),
        // Its hosted app couldn't be told.
        "applicationframehost.exe" => false,
        _ => !SHELL.contains(&exe),
    }
}

fn exe_name(path: &str) -> String {
    path.rsplit('\\').next().unwrap_or(path).to_lowercase()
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

fn window_pid(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

thread_local! {
    /// Path → display name, so a program's file is read once.
    static NAMES: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
}

/// The program a window belongs to.
pub(crate) struct Program {
    pid: u32,
    /// Its file's name, lower case.
    key: String,
    pub path: String,
}

/// None for the island's own windows and for what isn't an app.
pub(crate) fn program_of(hwnd: HWND) -> Option<Program> {
    let mut pid = window_pid(hwnd);
    if pid == 0 || pid == unsafe { GetCurrentProcessId() } {
        return None;
    }
    let mut path = process_path(pid)?;
    // A Store app's frame belongs to Application Frame Host; the app's own
    // process owns the core window inside it.
    if exe_name(&path) == "applicationframehost.exe" {
        let core = unsafe { FindWindowExW(hwnd, HWND::default(), w!("Windows.UI.Core.CoreWindow"), PCWSTR::null()) }.ok()?;
        pid = window_pid(core);
        path = process_path(pid)?;
    }
    let key = exe_name(&path);
    let mut class = [0u16; 128];
    let n = unsafe { GetClassNameW(hwnd, &mut class) }.max(0) as usize;
    counts(&key, &String::from_utf16_lossy(&class[..n.min(class.len())])).then_some(Program { pid, key, path })
}

pub(crate) fn app_of(hwnd: HWND) -> Option<App> {
    let Program { pid, key, path } = program_of(hwnd)?;
    let name = NAMES.with(|names| {
        names
            .borrow_mut()
            .entry(path.clone())
            .or_insert_with(|| crate::services::sysmon::app_name(pid).unwrap_or_else(|| key.trim_end_matches(".exe").to_string()))
            .clone()
    });
    Some(App { key, name, path })
}

/// A window the person sees as an app's own: on screen, with a title, not a
/// dialog of another one and not a tool window.
pub(crate) fn app_window(hwnd: HWND) -> bool {
    unsafe {
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), 4);
        IsWindowVisible(hwnd).as_bool()
            && cloaked == 0
            && GetWindow(hwnd, GW_OWNER).map_or(true, |o| o.is_invalid())
            && GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) == 0
            && GetWindowTextLengthW(hwnd) > 0
    }
}

fn front_app() -> Option<App> {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_invalid() {
        return None;
    }
    app_of(hwnd)
}

// ------------------------------------------------------------------ the thread

/// Wake the thread after a change made elsewhere.
fn sync() {
    if let Some((tid, _)) = lock(&THREAD).as_ref() {
        let _ = unsafe { PostThreadMessageW(*tid, WM_SYNC, WPARAM(0), LPARAM(0)) };
    }
}

unsafe extern "system" fn on_foreground(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    look();
}

/// The timer runs only while there is something to count.
fn set_timer(timer: &mut usize) {
    match (counting(), *timer) {
        (true, 0) => *timer = unsafe { SetTimer(HWND::default(), 0, TICK_MS, None) },
        (false, id) if id != 0 => {
            let _ = unsafe { KillTimer(HWND::default(), id) };
            *timer = 0;
        }
        _ => {}
    }
}

fn save() {
    let (history, wiped) = {
        let mut guard = lock(&SHARED);
        let Some(s) = guard.as_mut() else { return };
        if !s.writable || !s.dirty {
            return;
        }
        s.dirty = false;
        s.history.prune(&clock::local_now());
        (s.history.clone(), std::mem::take(&mut s.wiped))
    };
    let path = file();
    if let Err(e) = save_json_atomic(&path, &history) {
        crate::pwarn!("screen time: not saved ({e})");
        with(|s| {
            s.dirty = true;
            s.wiped |= wiped;
        });
    } else if wiped {
        // The save just kept the old history as the backup.
        let _ = std::fs::remove_file(backup_path(&path));
    }
}

fn run(ready: mpsc::Sender<u32>) {
    let mut msg = MSG::default();
    // Make the queue before anyone posts to it.
    let _ = unsafe { PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_NOREMOVE) };
    let hook = unsafe {
        SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, HMODULE::default(), Some(on_foreground), 0, 0, WINEVENT_OUTOFCONTEXT)
    };
    if hook.is_invalid() {
        crate::pwarn!("screen time: no foreground hook");
    }
    let _ = ready.send(unsafe { GetCurrentThreadId() });
    let mut timer = 0usize;
    let mut saved = clock::mono();
    look();
    set_timer(&mut timer);
    // 0 is WM_QUIT, -1 an error.
    while unsafe { GetMessageW(&mut msg, HWND::default(), 0, 0) }.0 > 0 {
        match msg.message {
            WM_TIMER => {
                tick();
                if clock::mono() - saved >= SAVE_S {
                    save();
                    saved = clock::mono();
                }
            }
            WM_SYNC => {
                // Start counting again after away or Pause.
                if timer == 0 {
                    look();
                }
                set_timer(&mut timer);
                save();
                saved = clock::mono();
            }
            _ => {
                unsafe { DispatchMessageW(&msg) };
            }
        }
    }
    if counting() {
        with(settle);
    }
    save();
    if timer != 0 {
        let _ = unsafe { KillTimer(HWND::default(), timer) };
    }
    if !hook.is_invalid() {
        let _ = unsafe { UnhookWinEvent(hook) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_under_our_keep_awake_is_not_watching() {
        assert!(watching(IDLE_LIMIT, true, false));
        assert!(!watching(IDLE_LIMIT, true, true));
        assert!(!watching(IDLE_LIMIT, false, false));
        assert!(!watching(0.0, true, false));
    }

    #[test]
    fn shell_surfaces_are_not_apps() {
        assert!(counts("chrome.exe", "Chrome_WidgetWin_1"));
        assert!(counts("explorer.exe", "CabinetWClass"));
        for class in ["Progman", "WorkerW", "Shell_TrayWnd", "XamlExplorerHostIslandWindow"] {
            assert!(!counts("explorer.exe", class), "{class}");
        }
        assert!(!counts("lockapp.exe", "Windows.UI.Core.CoreWindow"));
        assert!(!counts("applicationframehost.exe", "ApplicationFrameWindow"));
    }

    #[test]
    fn a_process_resolves_to_its_program() {
        let path = process_path(std::process::id()).expect("our own path");
        let exe = std::env::current_exe().unwrap();
        assert_eq!(exe_name(&path), exe.file_name().unwrap().to_string_lossy().to_lowercase());
    }
}

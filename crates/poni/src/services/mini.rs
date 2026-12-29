//! What the mini notices (`mini_mark`) tell of, found out by one thread that
//! runs only while at least one of them is switched on:
//!
//! - copies: Windows' clipboard listener. Which formats are there, and for a
//!   short text whether it is a link; nothing is kept (`cliphistory::glance`);
//! - screenshots and downloads: Windows' notices about those two folders;
//! - USB drives: `WM_DEVICECHANGE`;
//! - opened apps: the shell's own notice of a new window
//!   (`RegisterShellHookWindow`), only while that switch is on;
//! - the keyboard layout and Caps Lock: Windows tells no other program of
//!   these. A keyboard hook or raw input would see every key, so neither is
//!   used: a timer asks twice a second whether there was any input at all, and
//!   only then what the layout and Caps Lock are.
//!
//! While nobody could see a notice (locked, display off, a full-screen app)
//! the timer stops, and what happens then is never told later.

use super::folders::Folder;
use crate::events::{AppEvent, EventSink};
use poni_core::mini::{self as core, Apps, Arriving, Change, Copied, Keys, Mini, MiniSettings, Names, Verdict};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, SystemTime};
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::{BOOL, HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Globalization::LCIDToLocaleName;
use windows::Win32::Storage::FileSystem::{
    CreateFileW, GetDriveTypeW, FILE_ACTION_ADDED, FILE_ACTION_MODIFIED, FILE_ACTION_REMOVED, FILE_ACTION_RENAMED_NEW_NAME, FILE_ACTION_RENAMED_OLD_NAME,
    FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::DataExchange::{AddClipboardFormatListener, GetClipboardSequenceNumber};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, GetKeyboardLayout, GetLastInputInfo, LASTINPUTINFO, VK_CAPITAL};
use windows::Win32::UI::Shell::{FOLDERID_Downloads, FOLDERID_Screenshots};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DeregisterShellHookWindow, DestroyWindow, DispatchMessageW, EnumWindows, GetForegroundWindow, GetGUIThreadInfo,
    GetWindowThreadProcessId, KillTimer, MsgWaitForMultipleObjectsEx, PeekMessageW, PostMessageW, RegisterClassW, RegisterShellHookWindow,
    RegisterWindowMessageW, SetCoalescableTimer, DBTF_NET, DBT_DEVICEARRIVAL, DBT_DEVTYP_VOLUME, DEV_BROADCAST_HDR, DEV_BROADCAST_VOLUME, GUITHREADINFO,
    HSHELL_WINDOWCREATED, MSG, MWMO_INPUTAVAILABLE, PM_REMOVE, QS_ALLINPUT, WM_APP, WM_CLIPBOARDUPDATE, WM_DEVICECHANGE, WM_POWERBROADCAST, WM_TIMER,
    WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};

/// The clipboard changed; volumes came (`wParam`: a bit for each letter); a
/// window was made (`lParam`); asleep (`wParam` 1) or awake again.
const WM_COPIED: u32 = WM_APP + 1;
const WM_VOLUMES: u32 = WM_APP + 2;
const WM_WINDOW: u32 = WM_APP + 3;
const WM_SLEEP: u32 = WM_APP + 4;
/// From the app: see [`MiniWatch::rest`]; and the end.
const WM_REST: u32 = WM_APP + 5;
const WM_END: u32 = WM_APP + 6;

/// The layout and Caps Lock are looked at this often while the person types or
/// moves the mouse: soon enough to belong to the key press. Without any input
/// one look asks Windows only for the time of the last one, and after
/// [`QUIET_LOOKS`] of them the looks come seldomer.
const KEYS_MS: u32 = 500;
const KEYS_QUIET_MS: u32 = 2000;
const QUIET_LOOKS: u32 = 20;
/// Programs put a copy on the clipboard in several steps.
const COPY_S: f64 = 0.06;
/// A copied picture waits this long for a screenshot's file: then it is told
/// as that.
const PICTURE_S: f64 = 0.4;
/// A new window gets its title and its program's frame a moment later.
const WINDOW_S: f64 = 0.4;
/// Drives come back by themselves after sleep.
const AWAKE_S: f64 = 8.0;
/// Room for the names in one notice about a folder.
const ROOM: usize = 16 * 1024;

pub struct MiniWatch {
    hwnd: isize,
    told: Cell<(bool, bool)>,
}

impl MiniWatch {
    /// `generation` comes back with each event, so that the app can tell this
    /// one's from those of the one before.
    pub fn start(generation: u32, choice: MiniSettings, sink: EventSink) -> Option<Self> {
        let places = Places { shots: crate::paths::known_folder(&FOLDERID_Screenshots), downloads: crate::paths::known_folder(&FOLDERID_Downloads) };
        Self::start_at(choice, places, move |m| {
            if !do_not_disturb() {
                sink.send(AppEvent::Mini(generation, m));
            }
        })
    }

    fn start_at(choice: MiniSettings, places: Places, tell: impl Fn(Mini) + Send + 'static) -> Option<Self> {
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new().name("mini-notices".into()).spawn(move || run(choice, places, Box::new(tell), tx));
        match spawned.ok().and_then(|_| rx.recv().ok()) {
            Some(hwnd) => Some(Self { hwnd, told: Cell::new((false, false)) }),
            None => {
                crate::pwarn!("mini notices: their thread didn't start");
                None
            }
        }
    }

    fn post(&self, msg: u32, wp: usize, lp: isize) {
        let _ = unsafe { PostMessageW(HWND(self.hwnd as *mut _), msg, WPARAM(wp), LPARAM(lp)) };
    }

    /// `away`: nobody would see a notice, nothing is told. `saver`: battery
    /// saver, only the timer rests. Every frame; it does something on a change.
    pub fn rest(&self, away: bool, saver: bool) {
        if self.told.replace((away, saver)) != (away, saver) {
            self.post(WM_REST, away.into(), saver.into());
        }
    }
}

impl Drop for MiniWatch {
    fn drop(&mut self) {
        self.post(WM_END, 0, 0);
    }
}

/// Windows' Do not disturb, which a focus session switches on too. Windows 11
/// says it; before that no program is told, and it counts as off.
fn do_not_disturb() -> bool {
    use windows::UI::Notifications::{ToastNotificationManager, ToastNotificationMode};
    ToastNotificationManager::GetDefault().and_then(|m| m.NotificationMode()).is_ok_and(|m| m != ToastNotificationMode::Unrestricted)
}

struct Places {
    shots: Option<PathBuf>,
    downloads: Option<PathBuf>,
}

/// A folder whose new files are told.
struct Watched {
    folder: Folder,
    names: Names,
    arriving: Vec<Arriving>,
    pictures: bool,
}

impl Watched {
    fn open(path: &Path, pictures: bool) -> Option<Self> {
        // Listened to first: what comes while its names are read isn't lost.
        let folder = Folder::open(path, false, ROOM)?;
        Some(Self { folder, names: Names::new(list(path)), arriving: Vec::new(), pictures })
    }

    /// False: the folder is gone.
    fn changed(&mut self, resting: bool, now: f64) -> bool {
        let changes = match self.folder.changes() {
            Ok(c) => c,
            // Too many at once to name them: none is told.
            Err(false) => {
                self.names = Names::new(list(&self.folder.path));
                return true;
            }
            Err(true) => return false,
        };
        for (action, path) in changes {
            let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else { continue };
            let what = match action {
                a if a == FILE_ACTION_ADDED.0 => Change::Added,
                a if a == FILE_ACTION_REMOVED.0 => Change::Removed,
                a if a == FILE_ACTION_RENAMED_OLD_NAME.0 => Change::RenamedFrom,
                a if a == FILE_ACTION_RENAMED_NEW_NAME.0 => Change::RenamedTo,
                a if a == FILE_ACTION_MODIFIED.0 => Change::Modified,
                _ => continue,
            };
            let Some(how) = self.names.change(what, &name, now) else { continue };
            if resting || (self.pictures && !core::is_picture(&name)) {
                self.names.keep(&name);
                continue;
            }
            self.arriving.retain(|a| !a.name.eq_ignore_ascii_case(&name));
            // (Only so many: something is unpacking a whole archive here.)
            if self.arriving.len() < 32 {
                self.arriving.push(Arriving::new(name, how, now));
            }
        }
        true
    }

    /// The names of those that have arrived.
    fn arrived(&mut self, now: f64) -> Vec<String> {
        let mut told = Vec::new();
        let (dir, names) = (&self.folder.path, &mut self.names);
        self.arriving.retain_mut(|a| {
            if now < a.next {
                return true;
            }
            let seen = std::fs::metadata(dir.join(&a.name)).ok().filter(|m| m.is_file()).map(|m| {
                let age = m.modified().ok().and_then(|t| SystemTime::now().duration_since(t).ok()).unwrap_or_default();
                (m.len(), age.as_secs_f64())
            });
            let verdict = a.look(seen, now);
            if seen.is_some_and(|s| s.0 > 0) && verdict != Verdict::Wait {
                names.keep(&a.name);
            }
            if verdict == Verdict::Tell {
                told.push(a.name.clone());
            }
            verdict == Verdict::Wait
        });
        told
    }
}

fn list(path: &Path) -> Vec<String> {
    std::fs::read_dir(path).map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default()
}

struct Engine {
    hwnd: HWND,
    choice: MiniSettings,
    places: Places,
    tell: Box<dyn Fn(Mini)>,
    shots: Option<Watched>,
    downloads: Option<Watched>,
    /// Nobody would see a notice.
    resting: bool,
    saver: bool,
    asleep: bool,
    awake_at: f64,
    /// The clipboard's number last dealt with, and when to look at the new one.
    copy: u32,
    copy_due: Option<f64>,
    picture_due: Option<f64>,
    keys: Keys,
    /// Its period now (0: off), the last input it saw, and the looks since.
    timer: u32,
    input: u32,
    quiet: u32,
    /// New windows to look at, and whether that is the second time.
    windows: Vec<(isize, f64, bool)>,
    apps: Apps,
}

fn now() -> f64 {
    crate::clock::mono()
}

thread_local! {
    /// The shell's message, a number Windows gives when it is asked for.
    static SHELL: Cell<u32> = const { Cell::new(0) };
}

/// Windows sends some of these from inside other calls: they are posted on,
/// and dealt with in [`run`]'s loop.
unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let on = |msg, wp, lp| {
        let _ = PostMessageW(hwnd, msg, WPARAM(wp), LPARAM(lp));
        LRESULT(0)
    };
    match msg {
        WM_CLIPBOARDUPDATE => on(WM_COPIED, 0, 0),
        WM_DEVICECHANGE if wp.0 as u32 == DBT_DEVICEARRIVAL && lp.0 != 0 => {
            let head = &*(lp.0 as *const DEV_BROADCAST_HDR);
            if head.dbch_devicetype == DBT_DEVTYP_VOLUME && head.dbch_size as usize >= std::mem::size_of::<DEV_BROADCAST_VOLUME>() {
                let v = &*(lp.0 as *const DEV_BROADCAST_VOLUME);
                if v.dbcv_flags.0 & DBTF_NET.0 == 0 {
                    on(WM_VOLUMES, v.dbcv_unitmask as usize, 0);
                }
            }
            LRESULT(1)
        }
        // PBT_APMSUSPEND, PBT_APMRESUMESUSPEND and PBT_APMRESUMEAUTOMATIC.
        WM_POWERBROADCAST => {
            if matches!(wp.0, 0x4 | 0x7 | 0x12) {
                on(WM_SLEEP, (wp.0 == 0x4).into(), 0);
            }
            LRESULT(1)
        }
        m if m != 0 && m == SHELL.get() && (wp.0 as u32 & 0x7fff) == HSHELL_WINDOWCREATED => on(WM_WINDOW, 0, lp.0),
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Never shown. Not a message-only window: Windows tells those nothing of
/// drives, sleep or other windows.
fn make_window() -> Option<HWND> {
    let class = w!("Notchera.MiniNotices");
    let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), lpszClassName: class, ..Default::default() };
    // Already registered when the thread starts again.
    unsafe { RegisterClassW(&wc) };
    unsafe { CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, class, w!(""), WS_POPUP, 0, 0, 0, 0, None, None, None, None) }.ok()
}

fn run(choice: MiniSettings, places: Places, tell: Box<dyn Fn(Mini)>, ready: mpsc::Sender<isize>) {
    let Some(hwnd) = make_window() else { return };
    // For the question about Do not disturb.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let mut e = Engine {
        hwnd,
        choice,
        places,
        tell,
        shots: None,
        downloads: None,
        resting: false,
        saver: false,
        asleep: false,
        awake_at: f64::NEG_INFINITY,
        copy: unsafe { GetClipboardSequenceNumber() },
        copy_due: None,
        picture_due: None,
        keys: Keys::default(),
        timer: 0,
        input: 0,
        quiet: 0,
        windows: Vec::new(),
        apps: Apps::default(),
    };
    e.open_folders();
    if e.choice.copied {
        if let Err(err) = unsafe { AddClipboardFormatListener(hwnd) } {
            crate::pwarn!("mini notices: no clipboard listener ({err})");
        }
    }
    if e.choice.opened {
        SHELL.set(unsafe { RegisterWindowMessageW(w!("SHELLHOOK")) });
        if !unsafe { RegisterShellHookWindow(hwnd) }.as_bool() {
            crate::pwarn!("mini notices: the shell won't tell of new windows");
        }
    }
    e.set_timer();
    let _ = ready.send(hwnd.0 as isize);
    e.serve();
    unsafe {
        let _ = DeregisterShellHookWindow(hwnd);
        let _ = DestroyWindow(hwnd);
    }
    drop(e);
    if com {
        unsafe { CoUninitialize() };
    }
}

impl Engine {
    fn serve(&mut self) {
        loop {
            let handles: Vec<HANDLE> = [&self.shots, &self.downloads].into_iter().flatten().map(|w| w.folder.event.0).collect();
            let wait = self.next_due().map_or(u32::MAX, |t| ((t - now()).max(0.0) * 1000.0).ceil() as u32);
            unsafe { MsgWaitForMultipleObjectsEx(Some(&handles), wait, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
            let mut msg = MSG::default();
            while unsafe { PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE) }.as_bool() {
                if msg.message == WM_END {
                    return;
                }
                self.handle(&msg);
            }
            self.look_at_folders();
            self.due();
        }
    }

    fn away(&self) -> bool {
        self.resting || self.asleep
    }

    fn handle(&mut self, msg: &MSG) {
        match msg.message {
            WM_COPIED if !self.away() => self.copy_due = Some(now() + COPY_S),
            WM_VOLUMES if self.choice.usb && !self.away() && now() - self.awake_at > AWAKE_S => {
                if (0..26).filter(|i| msg.wParam.0 >> i & 1 == 1).any(|i| on_usb(char::from(b'A' + i as u8))) {
                    (self.tell)(Mini::Usb);
                }
            }
            // (Many at once: a session is being restored.)
            WM_WINDOW if !self.away() && self.windows.len() < 32 => self.windows.push((msg.lParam.0, now() + WINDOW_S, false)),
            WM_SLEEP => {
                self.asleep = msg.wParam.0 == 1;
                self.awake_at = now();
                self.start_anew();
            }
            WM_REST => {
                (self.resting, self.saver) = (msg.wParam.0 == 1, msg.lParam.0 == 1);
                self.start_anew();
            }
            WM_TIMER => self.look_at_keys(),
            WM_COPIED | WM_VOLUMES | WM_WINDOW => {}
            _ => {
                unsafe { DispatchMessageW(msg) };
            }
        }
    }

    /// What there is now is no news.
    fn start_anew(&mut self) {
        self.copy = unsafe { GetClipboardSequenceNumber() };
        (self.copy_due, self.picture_due) = (None, None);
        self.windows.clear();
        self.keys.forget();
        (self.input, self.quiet) = (0, 0);
        for w in [&mut self.shots, &mut self.downloads].into_iter().flatten() {
            for a in w.arriving.drain(..) {
                w.names.keep(&a.name);
            }
        }
        self.open_folders();
        self.set_timer();
    }

    /// The folders that aren't followed yet: Windows makes the one for
    /// screenshots with the first of them.
    fn open_folders(&mut self) {
        let open = |on: bool, w: &mut Option<Watched>, path: &Option<PathBuf>, pictures| {
            if on && w.is_none() {
                *w = path.as_deref().and_then(|p| Watched::open(p, pictures));
            }
        };
        open(self.choice.screenshot, &mut self.shots, &self.places.shots, true);
        open(self.choice.downloaded, &mut self.downloads, &self.places.downloads, false);
    }

    fn look_at_folders(&mut self) {
        let (away, now) = (self.away(), now());
        for w in [&mut self.shots, &mut self.downloads] {
            if w.as_mut().is_some_and(|f| f.folder.told() && !f.changed(away, now)) {
                *w = None;
            }
        }
    }

    fn next_due(&self) -> Option<f64> {
        let files = [&self.shots, &self.downloads].into_iter().flatten().flat_map(|w| w.arriving.iter().map(|a| a.next));
        files.chain(self.copy_due).chain(self.picture_due).chain(self.windows.iter().map(|w| w.1)).reduce(f64::min)
    }

    fn due(&mut self) {
        let now = now();
        if self.shots.as_mut().is_some_and(|w| !w.arrived(now).is_empty()) {
            // Its copy on the clipboard is the same screenshot.
            self.picture_due = None;
            (self.tell)(Mini::Screenshot);
        }
        for name in self.downloads.as_mut().map(|w| w.arrived(now)).unwrap_or_default() {
            (self.tell)(Mini::Downloaded { name, count: 1 });
        }
        if self.copy_due.is_some_and(|t| now >= t) {
            self.copy_due = None;
            self.look_at_clipboard(now);
        }
        if self.picture_due.is_some_and(|t| now >= t) {
            self.picture_due = None;
            (self.tell)(Mini::Copied(Copied::Picture));
        }
        let ready: Vec<_> = self.windows.iter().copied().filter(|w| now >= w.1).collect();
        self.windows.retain(|w| now < w.1);
        for (hwnd, _, again) in ready {
            self.look_at_window(HWND(hwnd as *mut _), again, now);
        }
    }

    fn look_at_clipboard(&mut self, now: f64) {
        let copy = unsafe { GetClipboardSequenceNumber() };
        if copy != 0 && copy == self.copy {
            return;
        }
        self.copy = copy;
        self.picture_due = None;
        match super::cliphistory::glance(self.hwnd) {
            Some(Copied::Picture) if self.choice.screenshot => {
                self.open_folders();
                self.picture_due = Some(now + PICTURE_S);
            }
            Some(k) => (self.tell)(Mini::Copied(k)),
            None => {}
        }
    }

    fn look_at_window(&mut self, hwnd: HWND, again: bool, now: f64) {
        use super::screentime::{app_of, app_window, program_of};
        if !app_window(hwnd) {
            // A Store app's frame stays hidden until the app has started.
            if !again {
                self.windows.push((hwnd.0 as isize, now + 3.0 * WINDOW_S, true));
            }
            return;
        }
        let Some(app) = app_of(hwnd).filter(|a| !core::helper_program(&a.key)) else { return };
        let others = windows().into_iter().any(|w| w != hwnd && app_window(w) && program_of(w).is_some_and(|p| p.path == app.path));
        if self.apps.opened(&app.path, others, now) {
            (self.tell)(Mini::Opened { name: app.name, path: app.path });
        }
    }

    fn set_timer(&mut self) {
        let want = match (self.choice.layout || self.choice.caps) && !self.away() && !self.saver {
            false => 0,
            true if self.quiet >= QUIET_LOOKS => KEYS_QUIET_MS,
            true => KEYS_MS,
        };
        if want == self.timer {
            return;
        }
        self.timer = want;
        unsafe {
            if want == 0 {
                let _ = KillTimer(self.hwnd, 1);
            } else {
                // Together with other programs' timers where that is near.
                SetCoalescableTimer(self.hwnd, 1, want, None, want / 4);
            }
        }
    }

    fn look_at_keys(&mut self) {
        let mut last = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        let input = if unsafe { GetLastInputInfo(&mut last) }.as_bool() { last.dwTime } else { unsafe { GetTickCount() } };
        if input == self.input {
            // No key was pressed since: nothing can be different.
            self.quiet = self.quiet.saturating_add(1);
            return self.set_timer();
        }
        (self.input, self.quiet) = (input, 0);
        self.set_timer();
        if self.choice.caps {
            let on = unsafe { GetKeyState(VK_CAPITAL.0.into()) } & 1 == 1;
            if let Some(on) = self.keys.caps(on) {
                (self.tell)(Mini::Caps(on));
            }
        }
        if self.choice.layout {
            let (window, layout) = typed_into();
            if let Some((from, to)) = self.keys.layout(window, layout, now()) {
                if let Some((from, to)) = core::layout_names(&locale(from), &locale(to)) {
                    (self.tell)(Mini::Layout { from, to });
                }
            }
        }
    }
}

/// The window in front and the language of its keyboard layout (0: unknown).
fn typed_into() -> (isize, u32) {
    unsafe {
        let front = GetForegroundWindow();
        if front.is_invalid() {
            return (0, 0);
        }
        // A Store app's text field belongs to another thread than its frame.
        let mut thread = GetWindowThreadProcessId(front, None);
        let mut info = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        if GetGUIThreadInfo(thread, &mut info).is_ok() && !info.hwndFocus.is_invalid() {
            thread = GetWindowThreadProcessId(info.hwndFocus, None);
        }
        (front.0 as isize, GetKeyboardLayout(thread).0 as usize as u32 & 0xffff)
    }
}

/// "en-US" for 0x409.
fn locale(language: u32) -> String {
    let mut name = [0u16; 85];
    let n = unsafe { LCIDToLocaleName(language, Some(&mut name), 0) };
    String::from_utf16_lossy(&name[..(n - 1).max(0) as usize])
}

fn windows() -> Vec<HWND> {
    unsafe extern "system" fn each(hwnd: HWND, all: LPARAM) -> BOOL {
        (*(all.0 as *mut Vec<HWND>)).push(hwnd);
        true.into()
    }
    let mut all: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut all as *mut _ as isize)) };
    all
}

/// The volume `letter` is on a USB drive.
fn on_usb(letter: char) -> bool {
    // DRIVE_REMOVABLE and DRIVE_FIXED: not a disc, not a network drive.
    let kind = unsafe { GetDriveTypeW(&HSTRING::from(format!("{letter}:\\"))) };
    matches!(kind, 2 | 3) && core::is_usb(kind == 2, bus_of(letter))
}

/// How the volume's disk is attached (`STORAGE_BUS_TYPE`). Asked without
/// opening the disk for reading, which needs no rights.
fn bus_of(letter: char) -> Option<i32> {
    const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;
    /// `STORAGE_DEVICE_DESCRIPTOR.BusType`, in words.
    const BUS_TYPE: usize = 7;
    let share = FILE_SHARE_READ | FILE_SHARE_WRITE;
    let volume = unsafe { CreateFileW(&HSTRING::from(format!(r"\\.\{letter}:")), 0, share, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None) };
    let volume = super::folders::Handle(volume.ok()?);
    // STORAGE_PROPERTY_QUERY: StorageDeviceProperty, PropertyStandardQuery.
    let (ask, mut answer, mut n) = ([0u32; 3], [0u32; 256], 0u32);
    unsafe { DeviceIoControl(volume.0, IOCTL_STORAGE_QUERY_PROPERTY, Some(ask.as_ptr().cast()), 12, Some(answer.as_mut_ptr().cast()), 1024, Some(&mut n), None) }.ok()?;
    (n as usize >= (BUS_TYPE + 1) * 4).then_some(answer[BUS_TYPE] as i32)
}

#[cfg(test)]
#[path = "mini_tests.rs"]
mod tests;

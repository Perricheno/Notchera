//! Putting dictated text into the app the person was in: typed with
//! `SendInput` as Unicode, or pasted when long (the clipboard is put back
//! afterwards, and our text kept out of its history). Never into another
//! window than the one dictation started in, a program running as
//! administrator, or a password box. Runs on the dictation thread.

use poni_core::voice::TYPE_MOST;
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::{CloseHandle, GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData, GetClipboardSequenceNumber, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, VIRTUAL_KEY,
    VK_BACK, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, GUITHREADINFO};

pub const NO_TARGET: &str = "There was nowhere to type it.";
pub const MOVED: &str = "You switched windows, so it wasn't typed.";
pub const ELEVATED: &str = "That app runs as administrator, so it can't be typed into.";
pub const PASSWORD: &str = "That's a password box, so it wasn't typed.";
pub const KEYS_HELD: &str = "A modifier key stayed held, so it wasn't typed.";
pub const REFUSED: &str = "Windows didn't let it be typed.";

/// How long the pasted text stays on the clipboard before the old one returns:
/// the other app reads it when it handles Ctrl+V.
const PASTE_WAIT: Duration = Duration::from_millis(700);
/// Saved clipboards beyond this are left alone (the text is typed instead).
const SAVE_MOST: usize = 64 * 1024 * 1024;
const MODIFIER_WAIT: Duration = Duration::from_millis(2500);

/// Where the person was: the window in front and the control with the keyboard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Target {
    pub window: isize,
    pub focus: isize,
}

/// What was put there, for Undo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Inserted {
    pub target: Target,
    /// Characters typed; 0 when pasted.
    pub typed: usize,
}

pub fn target() -> Target {
    unsafe {
        let window = GetForegroundWindow();
        if window.0.is_null() {
            return Target::default();
        }
        let thread = GetWindowThreadProcessId(window, None);
        let mut info = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        let focus = if GetGUIThreadInfo(thread, &mut info).is_ok() { info.hwndFocus } else { HWND::default() };
        Target { window: window.0 as isize, focus: focus.0 as isize }
    }
}

/// Why `target` can't be typed into now, if it can't.
pub fn refusal(target: Target) -> Option<&'static str> {
    if target.window == 0 {
        return Some(NO_TARGET);
    }
    let now = self::target();
    if now.window != target.window || (target.focus != 0 && now.focus != target.focus) {
        return Some(MOVED);
    }
    let window = HWND(target.window as *mut _);
    let mut class = [0u16; 64];
    let n = unsafe { GetClassNameW(window, &mut class) }.max(0) as usize;
    // The desktop and the taskbar take keys as commands.
    if matches!(String::from_utf16_lossy(&class[..n]).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd") {
        return Some(NO_TARGET);
    }
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    if elevated(pid) && !elevated_self() {
        return Some(ELEVATED);
    }
    if password_focused() {
        return Some(PASSWORD);
    }
    None
}

/// Whether the process runs elevated. One that won't say is taken to be.
fn elevated(pid: u32) -> bool {
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return true };
        let r = token_elevated(process);
        let _ = CloseHandle(process);
        r.unwrap_or(true)
    }
}

fn elevated_self() -> bool {
    unsafe { token_elevated(GetCurrentProcess()).unwrap_or(false) }
}

unsafe fn token_elevated(process: HANDLE) -> Option<bool> {
    let mut token = HANDLE::default();
    OpenProcessToken(process, TOKEN_QUERY, &mut token).ok()?;
    let mut e = TOKEN_ELEVATION::default();
    let mut len = 0;
    let got = GetTokenInformation(token, TokenElevation, Some((&mut e as *mut TOKEN_ELEVATION).cast()), std::mem::size_of::<TOKEN_ELEVATION>() as u32, &mut len);
    let _ = CloseHandle(token);
    got.ok().map(|()| e.TokenIsElevated != 0)
}

/// UI Automation's word on the focused element (browsers, Win32 and WPF boxes
/// report it). No answer counts as not a password: many controls say nothing.
fn password_focused() -> bool {
    unsafe {
        let com = CoInitializeEx(None, COINIT_MULTITHREADED);
        let is = (|| -> windows::core::Result<bool> {
            let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
            Ok(uia.GetFocusedElement()?.CurrentIsPassword()?.as_bool())
        })()
        .unwrap_or(false);
        if com.is_ok() {
            CoUninitialize();
        }
        is
    }
}

fn down(vk: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(i32::from(vk.0)) < 0 }
}

/// Whether the hotkey's key is still held.
pub fn key_held(vk: u16) -> bool {
    down(VIRTUAL_KEY(vk))
}

/// Keys typed while Ctrl, Alt or Win are held are shortcuts, not text: wait
/// for the hotkey to be let go.
fn modifiers_up() -> bool {
    let until = Instant::now() + MODIFIER_WAIT;
    while [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN].into_iter().any(down) {
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    true
}

fn key(vk: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 } } }
}

fn send(keys: &[INPUT]) -> bool {
    keys.is_empty() || unsafe { SendInput(keys, std::mem::size_of::<INPUT>() as i32) } == keys.len() as u32
}

/// The events that type `text`: a press and release for each UTF-16 unit.
fn typing(text: &str) -> Vec<INPUT> {
    let none = VIRTUAL_KEY(0);
    text.encode_utf16().flat_map(|u| [key(none, u, KEYEVENTF_UNICODE), key(none, u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP)]).collect()
}

fn ctrl_with(letter: u8) -> [INPUT; 4] {
    let (v, up, plain) = (VIRTUAL_KEY(u16::from(letter)), KEYEVENTF_KEYUP, KEYBD_EVENT_FLAGS(0));
    [key(VK_CONTROL, 0, plain), key(v, 0, plain), key(v, 0, up), key(VK_CONTROL, 0, up)]
}

/// Put `text` into `target`. `owner`: the island's window, for the clipboard.
pub fn insert(text: &str, target: Target, owner: isize) -> Result<Inserted, &'static str> {
    if let Some(why) = refusal(target) {
        return Err(why);
    }
    if !modifiers_up() {
        return Err(KEYS_HELD);
    }
    // The wait for the keys may have been long enough to switch windows.
    if self::target().window != target.window {
        return Err(MOVED);
    }
    if text.chars().count() > TYPE_MOST && paste(text, HWND(owner as *mut _)) {
        return Ok(Inserted { target, typed: 0 });
    }
    // In pieces, so a slow app's queue keeps up and a switch of windows stops it.
    let chars: Vec<char> = text.chars().collect();
    for (i, piece) in chars.chunks(40).enumerate() {
        if i > 0 {
            std::thread::sleep(Duration::from_millis(8));
            if self::target().window != target.window {
                return Err(MOVED);
            }
        }
        if !send(&typing(&piece.iter().collect::<String>())) {
            return Err(REFUSED);
        }
    }
    Ok(Inserted { target, typed: chars.len() })
}

/// Take it back: Ctrl+Z for a paste, a Backspace for each typed character.
/// False when the person has moved on.
pub fn undo(done: Inserted) -> bool {
    if target() != done.target || !modifiers_up() {
        return false;
    }
    if done.typed == 0 {
        return send(&ctrl_with(b'Z'));
    }
    let keys: Vec<INPUT> = (0..done.typed).flat_map(|_| [key(VK_BACK, 0, KEYBD_EVENT_FLAGS(0)), key(VK_BACK, 0, KEYEVENTF_KEYUP)]).collect();
    keys.chunks(80).all(|c| {
        let ok = send(c);
        std::thread::sleep(Duration::from_millis(8));
        ok
    })
}

// ---------------------------------------------------------------- the clipboard

struct Open;

impl Open {
    fn new(owner: HWND) -> Option<Open> {
        for wait in [0, 5, 10, 20, 40] {
            std::thread::sleep(Duration::from_millis(wait));
            if unsafe { OpenClipboard(owner) }.is_ok() {
                return Some(Open);
            }
        }
        None
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

/// Formats whose handle is not a block of memory: GDI objects, metafiles and
/// an owner's own drawing. Windows remakes the bitmap ones from `CF_DIB`.
fn not_memory(format: u32) -> bool {
    matches!(format, 2 | 3 | 9 | 14 | 0x80 | 0x82 | 0x83 | 0x8E) || (0x200..=0x3FF).contains(&format)
}

/// The formats that keep a copy private: the monitors' mark, the history's
/// and the cloud's.
fn privacy_marks() -> [u32; 3] {
    // SAFETY: registering format names.
    unsafe {
        [
            RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing")),
            RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory")),
            RegisterClipboardFormatW(w!("CanUploadToCloudClipboard")),
        ]
    }
}

/// Everything on the clipboard, to put back. None: too much, or unreadable.
pub(crate) fn save(owner: HWND) -> Option<Vec<(u32, Vec<u8>)>> {
    let _open = Open::new(owner)?;
    let mut all = Vec::new();
    let (mut format, mut total) = (0, 0usize);
    loop {
        format = unsafe { EnumClipboardFormats(format) };
        if format == 0 {
            return Some(all);
        }
        if not_memory(format) {
            continue;
        }
        let Ok(handle) = (unsafe { GetClipboardData(format) }) else {
            // A mark left without data still has to come back: zeros keep
            // the copy out of histories and monitors.
            if privacy_marks().contains(&format) {
                all.push((format, vec![0; 4]));
            }
            continue;
        };
        let mem = HGLOBAL(handle.0);
        unsafe {
            let size = GlobalSize(mem);
            total = total.saturating_add(size);
            if total > SAVE_MOST {
                return None;
            }
            let ptr = GlobalLock(mem) as *const u8;
            if ptr.is_null() {
                if privacy_marks().contains(&format) {
                    all.push((format, vec![0; 4]));
                }
                continue;
            }
            all.push((format, std::slice::from_raw_parts(ptr, size).to_vec()));
            let _ = GlobalUnlock(mem);
        }
    }
}

pub(crate) fn restore(owner: HWND, all: &[(u32, Vec<u8>)]) {
    // The dictated text mustn't stay, so a busy clipboard is waited for.
    let Some(_open) = (0..10).find_map(|_| Open::new(owner)) else {
        crate::pwarn!("dictation: the clipboard stayed busy; it couldn't be put back");
        return;
    };
    // Putting it back is no new copy: the histories already had their say.
    let mut all = all.to_vec();
    if !all.is_empty() {
        let [_, can, cloud] = privacy_marks();
        // SAFETY: registering a format name.
        let own = unsafe { RegisterClipboardFormatW(crate::services::cliphistory::OWN_MARK) };
        for (format, value) in [(own, 1u32), (can, 0), (cloud, 0)] {
            if !all.iter().any(|(f, _)| *f == format) {
                all.push((format, value.to_le_bytes().to_vec()));
            }
        }
    }
    unsafe {
        if EmptyClipboard().is_err() {
            return;
        }
        for (format, bytes) in &all {
            let Ok(mem) = GlobalAlloc(GMEM_MOVEABLE, bytes.len()) else { continue };
            let dst = GlobalLock(mem) as *mut u8;
            if dst.is_null() {
                let _ = GlobalFree(mem);
                continue;
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len());
            let _ = GlobalUnlock(mem);
            if SetClipboardData(*format, HANDLE(mem.0)).is_err() {
                let _ = GlobalFree(mem);
            }
        }
    }
}

/// Paste `text` with Ctrl+V and put the old clipboard back. False when it
/// couldn't be done safely (the caller types instead).
fn paste(text: &str, owner: HWND) -> bool {
    let Some(before) = save(owner) else { return false };
    if !crate::services::clipboard::set_secret_text(owner, text) {
        restore(owner, &before);
        return false;
    }
    let ours = unsafe { GetClipboardSequenceNumber() };
    let sent = send(&ctrl_with(b'V'));
    if sent {
        std::thread::sleep(PASTE_WAIT);
    }
    // Something else copied meanwhile stays.
    if unsafe { GetClipboardSequenceNumber() } == ours {
        restore(owner, &before);
    }
    sent
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_is_a_press_and_release_per_unit() {
        let keys = typing("a\u{1F600}");
        assert_eq!(keys.len(), 6, "one unit and a surrogate pair");
        assert_eq!(unsafe { keys[0].Anonymous.ki.wScan }, u16::from(b'a'));
        assert_eq!(unsafe { keys[1].Anonymous.ki.dwFlags }, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP);
    }

    #[test]
    fn a_window_that_is_not_in_front_is_never_typed_into() {
        assert_eq!(insert("x", Target::default(), 0), Err(NO_TARGET));
        assert_eq!(insert("x", Target { window: 1, focus: 1 }, 0), Err(MOVED));
        assert!(!undo(Inserted { target: Target { window: 1, focus: 1 }, typed: 3 }));
    }

    /// Makes a window with a text box of its own, brings it to the front and
    /// types and pastes into it. It takes the keyboard for a few seconds, so
    /// it runs only when asked for: `cargo test -- --ignored into_a_window`.
    #[test]
    #[ignore = "takes the foreground: run it when nobody is typing"]
    fn into_a_window_of_our_own() {
        use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, DispatchMessageW, GetWindowTextW, PeekMessageW, SetForegroundWindow, ShowWindow, ES_PASSWORD, MSG, PM_REMOVE, SW_SHOW,
            WINDOW_EX_STYLE, WINDOW_STYLE, WS_BORDER, WS_CHILD, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
        };
        fn pump(ms: u64) {
            let until = Instant::now() + Duration::from_millis(ms);
            while Instant::now() < until {
                let mut m = MSG::default();
                while unsafe { PeekMessageW(&mut m, None, 0, 0, PM_REMOVE) }.as_bool() {
                    unsafe { DispatchMessageW(&m) };
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        unsafe {
            let top = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!("Notchera dictation test"), WS_OVERLAPPEDWINDOW | WS_VISIBLE, 200, 200, 420, 160, None, None, None, None).unwrap();
            let edit = |style: u32, y| {
                CreateWindowExW(WINDOW_EX_STYLE(0), w!("EDIT"), w!(""), WS_CHILD | WS_VISIBLE | WS_BORDER | WINDOW_STYLE(style | 0x80), 10, y, 380, 24, top, None, None, None).unwrap()
            };
            let (plain, secret) = (edit(0, 10), edit(ES_PASSWORD as u32, 50));
            let _ = ShowWindow(top, SW_SHOW);
            // Windows may refuse to bring it forward: then click it.
            if !SetForegroundWindow(top).as_bool() {
                println!("click the window \"Notchera dictation test\" within 15 s");
                let until = Instant::now() + Duration::from_secs(15);
                while target().window != top.0 as isize && Instant::now() < until {
                    pump(100);
                }
            }
            assert_eq!(target().window, top.0 as isize, "the test window isn't in front; nothing was typed");
            let _ = SetFocus(plain);
            pump(300);
            let read = || {
                let mut b = [0u16; 2048];
                let n = GetWindowTextW(plain, &mut b) as usize;
                String::from_utf16_lossy(&b[..n])
            };
            // Typed from another thread, as the app does, while this one pumps.
            let run = |text: String, target: Target| {
                let t = std::thread::spawn(move || insert(&text, target, 0));
                while !t.is_finished() {
                    pump(20);
                }
                pump(300);
                t.join().unwrap()
            };
            let at = target();
            assert_eq!(at.window, top.0 as isize);
            let done = run("Привет, мир! ok".into(), at).unwrap();
            assert_eq!(read(), "Привет, мир! ok");
            let t = std::thread::spawn(move || undo(done));
            while !t.is_finished() {
                pump(20);
            }
            pump(300);
            assert!(t.join().unwrap());
            assert_eq!(read(), "");
            // Long text goes through the clipboard, which comes back as it was.
            // Only tried when what's on it is plain text or nothing, so a run
            // can't cost the person something they copied.
            let held = save(top);
            if !held.as_ref().is_some_and(|a| a.iter().all(|(f, _)| matches!(f, 1 | 7 | 13 | 16))) {
                println!("paste not tried: the clipboard holds more than text");
                let _ = DestroyWindow(top);
                return;
            }
            let before = held.map(|a| a.len());
            let long = "слово ".repeat(60);
            let owner = top.0 as isize;
            let at = target();
            let text = long.clone();
            let t = std::thread::spawn(move || insert(&text, at, owner));
            while !t.is_finished() {
                pump(20);
            }
            pump(300);
            assert_eq!(t.join().unwrap().unwrap().typed, 0, "pasted");
            assert_eq!(read(), long);
            assert_eq!(save(top).map(|a| a.len()), before);
            // Focus moved to the password box: neither there.
            let at = target();
            let _ = SetFocus(secret);
            pump(200);
            assert_eq!(run("x".into(), at), Err(MOVED));
            assert_eq!(run("x".into(), target()), Err(PASSWORD));
            let _ = DestroyWindow(top);
        }
    }
}

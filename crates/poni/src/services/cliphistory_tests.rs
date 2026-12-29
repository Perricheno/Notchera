//! The listener and the write-back, live, on a clipboard of their own.
//!
//! A window station has its own clipboard. The test makes one and runs itself
//! again inside it, so the person's clipboard is never read or written. The
//! child checks where it is before it touches any clipboard.

use super::*;
use std::time::Instant;
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, CloseWindowStation, CreateDesktopW, CreateWindowStationW, GetProcessWindowStation, GetUserObjectInformationW,
    SetProcessWindowStation, DESKTOP_CONTROL_FLAGS, UOI_NAME,
};
use windows::Win32::System::Threading::{
    CreateMutexW, CreateProcessW, GetExitCodeProcess, TerminateProcess, WaitForSingleObject, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, STARTUPINFOW,
};

const CHILD: &str = "PONI_CLIPBOARD_TEST_STATION";
const TEST: &str = "services::cliphistory::tests::listens_and_writes_back_on_a_private_clipboard";

fn station_name() -> String {
    let mut buf = [0u16; 256];
    let mut needed = 0;
    let station = unsafe { GetProcessWindowStation() }.expect("a window station");
    unsafe {
        GetUserObjectInformationW(HANDLE(station.0), UOI_NAME, Some(buf.as_mut_ptr().cast()), 512, Some(&mut needed)).expect("its name");
    }
    String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(0)])
}

/// Run `TEST` in a new window station; its exit code, or why it couldn't.
fn in_private_station() -> Result<u32, String> {
    const ALL: u32 = 0x000F_037F;
    unsafe {
        let before = GetProcessWindowStation().map_err(|e| e.to_string())?;
        // Unnamed: a name needs an administrator.
        let station = CreateWindowStationW(PCWSTR::null(), 0, ALL, None).map_err(|e| format!("no window station ({e})"))?;
        SetProcessWindowStation(station).map_err(|e| e.to_string())?;
        let name = station_name();
        let desktop = CreateDesktopW(w!("cliptest"), PCWSTR::null(), None, DESKTOP_CONTROL_FLAGS(0), 0x000F_01FF, None);
        SetProcessWindowStation(before).map_err(|e| e.to_string())?;
        let desktop = desktop.map_err(|e| format!("no desktop ({e})"))?;
        if name.eq_ignore_ascii_case("WinSta0") {
            return Err("got the interactive station".into());
        }

        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut cmd: Vec<u16> =
            format!("\"{}\" {TEST} --exact --nocapture --test-threads=1", exe.display()).encode_utf16().chain([0]).collect();
        let mut place: Vec<u16> = format!("{name}\\cliptest").encode_utf16().chain([0]).collect();
        std::env::set_var(CHILD, "1");
        let si = STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOW>() as u32, lpDesktop: PWSTR(place.as_mut_ptr()), ..Default::default() };
        let mut pi = PROCESS_INFORMATION::default();
        let started = CreateProcessW(None, PWSTR(cmd.as_mut_ptr()), None, None, false, PROCESS_CREATION_FLAGS(0), None, None, &si, &mut pi);
        std::env::remove_var(CHILD);
        let code = started.map_err(|e| e.to_string()).and_then(|()| {
            let mut code = 1;
            if WaitForSingleObject(pi.hProcess, 60_000).0 != 0 {
                let _ = TerminateProcess(pi.hProcess, 1);
            }
            GetExitCodeProcess(pi.hProcess, &mut code).map_err(|e| e.to_string())?;
            let _ = CloseHandle(pi.hThread);
            let _ = CloseHandle(pi.hProcess);
            Ok(code)
        });
        let _ = CloseDesktop(desktop);
        let _ = CloseWindowStation(station);
        code
    }
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(10), "timed out: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Another program's copy: a window of ours, no history mark.
struct Other(HWND);

impl Other {
    fn copy(&self, formats: &[(u32, Vec<u8>)]) {
        write_clipboard(self.0, formats).expect("write");
    }

    fn text(&self, s: &str, extra: &[(u32, Vec<u8>)]) {
        let mut f = vec![(u32::from(CF_UNICODETEXT.0), s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect())];
        f.extend_from_slice(extra);
        self.copy(&f);
    }

    fn read(&self, format: u32) -> Option<Vec<u8>> {
        let _open = OpenGuard::open(self.0)?;
        unsafe { bytes_of(format) }
    }
}

fn previews() -> Vec<String> {
    view().items.iter().map(|m| m.preview.clone()).collect()
}

/// Give a copy that must not be kept time to be heard of.
fn settle() {
    std::thread::sleep(Duration::from_millis(300));
}

/// The mini notices' look at the clipboard, with the history off.
fn glances(other: &Other) {
    use poni_core::mini::Copied;
    let see = || glance(other.0);
    let exclude = (format_id(w!("ExcludeClipboardContentFromMonitorProcessing")), vec![0; 4]);
    let not_kept = (format_id(w!("CanIncludeInClipboardHistory")), vec![0; 4]);
    other.text("a few words", &[]);
    assert_eq!(see(), Some(Copied::Text));
    other.text(&"long ".repeat(4000), &[]);
    assert_eq!(see(), Some(Copied::Text));
    other.text("https://example.com/boats", &[]);
    assert_eq!(see(), Some(Copied::Link));
    other.text("secret", &[exclude]);
    assert_eq!(see(), None);
    other.text("secret", &[not_kept]);
    assert_eq!(see(), None);
    assert!(crate::services::clipboard::set_secret_text(other.0, "482913"));
    assert_eq!(see(), None);
    other.copy(&[(u32::from(CF_HDROP.0), drop_files(&["C:\\a".into(), "C:\\b".into(), "C:\\c".into()]))]);
    assert_eq!(see(), Some(Copied::Files(3)));
    other.copy(&[(u32::from(CF_DIB.0), vec![0; 44])]);
    assert_eq!(see(), Some(Copied::Picture));
    assert!(view().items.is_empty(), "nothing is kept");
}

fn child() {
    let station = station_name();
    assert!(!station.eq_ignore_ascii_case("WinSta0"), "refusing to touch the real clipboard");
    let dir = store::test_dir("live");
    init_at(dir.clone());
    assert!(!listening(), "off until turned on");
    let other = Other(make_window().expect("a window"));
    glances(&other);
    other.text("before turning on", &[]);
    turn_on();
    until("listening", listening);
    until("loaded", || !view().loading);
    assert!(previews().is_empty());

    other.text("first", &[]);
    until("first", || previews() == ["first"]);
    let html = format_id(w!("HTML Format"));
    other.text("second", &[(html, b"<b>second</b>\0".to_vec())]);
    until("second", || previews() == ["second", "first"]);
    other.text("first", &[]);
    until("first again", || previews() == ["first", "second"]);

    // Marked by a password manager, or not to be kept.
    let mark = |name, value: u32| (format_id(name), value.to_le_bytes().to_vec());
    other.text("secret 1", &[mark(w!("ExcludeClipboardContentFromMonitorProcessing"), 0)]);
    settle();
    other.text("secret 2", &[mark(w!("CanIncludeInClipboardHistory"), 0)]);
    settle();
    other.text("secret 3", &[mark(w!("Clipboard Viewer Ignore"), 0)]);
    settle();
    // A one-time code copied from its card: the same call the card makes.
    assert!(crate::services::clipboard::set_secret_text(other.0, "482913"));
    settle();
    assert_eq!(previews(), ["first", "second"]);

    // Put back with its formatting, and not taken as a new copy.
    let second = view().items[1].id;
    copy(second);
    until("moved up", || previews() == ["second", "first"]);
    assert_eq!(view().copied.map(|c| c.0), Some(second), "said once written");
    copy(12345);
    until("a failed copy says so", || view().note.is_some() && view().copied.is_none());
    assert_eq!(other.read(html).as_deref().map(|b| b.starts_with(b"<b>second</b>")), Some(true));
    settle();
    assert_eq!(view().items.len(), 2);

    // A bitmap, kept and given back.
    let mut dib = vec![0u8; 40];
    for (at, v) in [(0, 40u32), (4, 64), (8, 48)] {
        dib[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    dib[12] = 1;
    dib[14] = 32;
    dib.extend([10, 120, 200, 0].repeat(64 * 48));
    other.copy(&[(u32::from(CF_DIB.0), dib)]);
    until("picture", || view().items.first().is_some_and(|m| m.kind == Kind::Image));
    let picture = view().items[0].clone();
    assert_eq!((picture.width, picture.height), (64, 48));
    want_thumbs(&[picture.id]);
    until("thumbnail", || thumb(picture.id).is_some());
    other.text("in between", &[]);
    until("in between", || view().items.len() == 4);
    copy(picture.id);
    until("picture back", || view().items[0].id == picture.id);
    let back = other.read(u32::from(CF_DIB.0)).expect("a bitmap");
    assert_eq!(&back[40..44], [10, 120, 200, 255]);

    // Files: their paths only.
    let file = dir.join("a file.txt");
    std::fs::write(&file, b"contents stay where they are").unwrap();
    let path = file.display().to_string();
    other.copy(&[(u32::from(CF_HDROP.0), drop_files(std::slice::from_ref(&path)))]);
    until("files", || view().items.first().is_some_and(|m| m.kind == Kind::Files));
    assert_eq!(view().items[0].files, [path]);
    assert!(view().items[0].bytes < 1000);

    // Dictation borrows the clipboard for one paste and puts it back: that
    // is not a new copy, and what was marked private stays marked.
    other.text("borrowed", &[]);
    until("borrowed", || previews()[0] == "borrowed");
    let saved = crate::services::voice_insert::save(other.0).expect("saved");
    other.text("copied later", &[]);
    until("copied later", || previews()[0] == "copied later");
    assert!(crate::services::clipboard::set_secret_text(other.0, "dictated words"));
    crate::services::voice_insert::restore(other.0, &saved);
    settle();
    assert_eq!(previews()[..2], ["copied later", "borrowed"]);
    let can = format_id(w!("CanIncludeInClipboardHistory"));
    assert_eq!(other.read(can), Some(vec![0; 4]), "Windows' history isn't told twice");
    // A mark with no data of its own, as some password managers leave it.
    let exclude = format_id(w!("ExcludeClipboardContentFromMonitorProcessing"));
    {
        let _open = OpenGuard::open(other.0).expect("open");
        unsafe {
            EmptyClipboard().expect("emptied");
            // (A null handle reads as an error though Windows takes it.)
            let _ = SetClipboardData(exclude, HANDLE::default());
        }
    }
    let saved = crate::services::voice_insert::save(other.0).expect("saved");
    crate::services::voice_insert::restore(other.0, &saved);
    assert!(other.read(exclude).is_some(), "the mark is kept");

    // Pause stops listening; what is copied meanwhile is not kept.
    let n = view().items.len();
    set_paused(true);
    until("paused", || !listening());
    other.text("while paused", &[]);
    set_paused(false);
    until("resumed", listening);
    settle();
    assert_eq!(view().items.len(), n);

    // An ignored program (this one owns these copies).
    let me = core::file_name(&std::env::current_exe().unwrap().display().to_string()).to_lowercase();
    set_config(Config { ignored: vec![me], ..config() });
    other.text("from an ignored app", &[]);
    settle();
    assert_eq!(view().items.len(), n);
    set_config(Config { ignored: Vec::new(), ..config() });

    // Pinned entries survive Clear, and everything comes back after a restart.
    set_pinned(second, true);
    until("pinned", || view().items.iter().any(|m| m.pinned));
    clear_all();
    until("cleared", || view().items.len() == 1);
    other.text("after clear", &[]);
    until("after clear", || view().items.len() == 2);
    stop();
    assert!(!listening());
    init_at(dir.clone());
    until("reloaded", || previews() == ["after clear", "second"]);
    forget_text("after clear");
    until("forgotten", || previews() == ["second"]);

    // Text that grows past the limit as it is converted: 36 MB of UTF-16
    // here is 54 MB of UTF-8.
    let n = view().items.len();
    other.text(&"\u{4e2d}".repeat(18 * 1024 * 1024), &[]);
    until("told it was too big", || view().note.is_some_and(|(t, _)| t.contains("too big")));
    assert_eq!(view().items.len(), n);

    // A secret pasted before the history has even heard of the copy, with
    // the spaces it was copied with.
    other.text(" abcd efgh ", &[]);
    forget_text(" abcd efgh ");
    settle();
    assert_eq!(view().items.len(), n, "a pending copy of a pasted secret");

    // One already pinned goes too.
    other.text("pinned secret", &[]);
    until("pinned secret", || previews()[0] == "pinned secret");
    let id = view().items[0].id;
    set_pinned(id, true);
    until("pinned it", || view().items.iter().any(|m| m.id == id && m.pinned));
    forget_text("pinned secret");
    until("the pinned secret gone", || !previews().contains(&"pinned secret".to_string()));
    // And copying it again keeps nothing.
    other.text("pinned secret", &[]);
    settle();
    assert_eq!(view().items.len(), n);

    // Pasted while the history is off and was never started this run.
    other.text("kept on disk", &[]);
    until("kept on disk", || previews()[0] == "kept on disk");
    // Text the field turns down stays.
    assert!(crate::services::clipboard::paste_secret(other.0, |_| Err::<(), ()>(())).is_err());
    settle();
    assert_eq!(previews()[0], "kept on disk");
    other.text("sealed in a field", &[]);
    until("a secret on the clipboard", || previews()[0] == "sealed in a field");
    assert_eq!(crate::services::clipboard::paste_secret(other.0, |t| Ok::<_, ()>(t.len())), Ok(17));
    until("pasted, so gone", || previews()[0] == "kept on disk");
    set_config(Config { on: false, ..config() });
    stop();
    init_at(dir.clone());
    assert!(!listening());
    forget_text("kept on disk");
    settle();
    turn_on();
    until("on again", || listening() && !view().loading);
    assert!(!previews().contains(&"kept on disk".to_string()), "a secret left on disk");
    stop();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn listens_and_writes_back_on_a_private_clipboard() {
    if std::env::var_os(CHILD).is_some() {
        return child();
    }
    // Without a name the station is the logon session's: every checkout's
    // tests share its clipboard, so they take turns. Let go on exit.
    unsafe {
        let turn = CreateMutexW(None, false, w!("Local\\Notchera.ClipboardTest")).expect("a mutex");
        WaitForSingleObject(turn, 120_000);
    }
    match in_private_station() {
        Ok(code) => assert_eq!(code, 0, "the run on the private clipboard failed (see its output above)"),
        Err(e) => eprintln!("skipped, no private clipboard here: {e}"),
    }
}

#[test]
fn a_file_list_and_a_bitmap_are_laid_out_for_windows() {
    let d = drop_files(&["C:\\a".into()]);
    assert_eq!((d[0], d[16], d.len()), (20, 1, 20 + 10 + 2));
    let img = ImageData::new(1, 2, vec![0, 0, 0, 0, 1, 2, 3, 255]);
    let dib = dib_of(&img);
    // Bottom row first; a see-through pixel comes out white.
    assert_eq!(dib[40..], [1, 2, 3, 255, 255, 255, 255, 255]);
    assert_eq!(core::dib_size(&dib), Some((1, 2)));
}

//! The watcher against real folders of its own; nothing of this PC is touched.
//! The clipboard's part runs with the history's tests, on a private one.

use super::*;
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

const NONE: MiniSettings = MiniSettings { copied: false, opened: false, screenshot: false, downloaded: false, usb: false, layout: false, caps: false };

fn next(rx: &mpsc::Receiver<Mini>, s: u64) -> Result<Mini, RecvTimeoutError> {
    rx.recv_timeout(Duration::from_secs(s))
}

#[test]
fn new_files_are_told_once_they_have_arrived() {
    let dir = std::env::temp_dir().join(format!("notchera-mini-{}", std::process::id()));
    let (shots, downloads) = (dir.join("shots"), dir.join("downloads"));
    std::fs::create_dir_all(&shots).unwrap();
    std::fs::create_dir_all(&downloads).unwrap();
    std::fs::write(downloads.join("old.txt"), b"was here").unwrap();
    let (tx, rx) = mpsc::channel();
    let places = Places { shots: Some(shots.clone()), downloads: Some(downloads.clone()) };
    let watch = MiniWatch::start_at(MiniSettings { screenshot: true, downloaded: true, ..NONE }, places, move |m| drop(tx.send(m))).expect("a thread");

    // As a browser does: under another name until it is whole.
    let part = downloads.join("boats.zip.crdownload");
    std::fs::write(&part, b"half").unwrap();
    std::fs::rename(&part, downloads.join("boats.zip")).unwrap();
    assert_eq!(next(&rx, 10), Ok(Mini::Downloaded { name: "boats.zip".into(), count: 1 }));
    // One that was there only changes; a screenshot comes.
    std::fs::write(downloads.join("old.txt"), b"changed").unwrap();
    std::fs::write(shots.join("one.png"), b"a picture").unwrap();
    assert_eq!(next(&rx, 10), Ok(Mini::Screenshot));

    // What comes while nobody looks isn't told afterwards.
    watch.rest(true, false);
    std::thread::sleep(Duration::from_millis(300));
    std::fs::write(downloads.join("unseen.zip"), b"whole").unwrap();
    std::thread::sleep(Duration::from_millis(300));
    watch.rest(false, false);
    assert_eq!(next(&rx, 4), Err(RecvTimeoutError::Timeout));
    std::fs::write(downloads.join("seen.zip"), b"whole").unwrap();
    assert_eq!(next(&rx, 10), Ok(Mini::Downloaded { name: "seen.zip".into(), count: 1 }));

    // Its thread ends, and lets go of what it was given.
    drop(watch);
    assert_eq!(next(&rx, 10), Err(RecvTimeoutError::Disconnected));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_language_has_a_short_name() {
    assert_eq!(locale(0x409), "en-US");
    assert_eq!(core::layout_names(&locale(0x409), &locale(0x419)), Some(("EN".into(), "RU".into())));
}

/// The system drive is no USB drive on any PC this runs on, and asking it
/// needs no rights.
#[test]
fn the_system_drive_says_how_it_is_attached() {
    assert!(bus_of('C').is_some_and(|b| b > 0));
}

/// What the thread costs with everything on, on this PC's own desktop:
/// `cargo test -p poni --release mini_costs -- --ignored --nocapture`. It
/// prints no notice, only cycles.
#[test]
#[ignore = "takes a minute and depends on what the PC is doing"]
fn mini_costs() {
    use windows::Win32::System::Threading::GetCurrentProcess;
    use windows::Win32::System::WindowsProgramming::QueryProcessCycleTime;
    let spent = |s: u64| {
        let (mut a, mut b) = (0, 0);
        unsafe { QueryProcessCycleTime(GetCurrentProcess(), &mut a) }.unwrap();
        std::thread::sleep(Duration::from_secs(s));
        unsafe { QueryProcessCycleTime(GetCurrentProcess(), &mut b) }.unwrap();
        (b - a) as f64 / 1e6 / s as f64
    };
    let nothing = spent(5);
    let all = MiniSettings { copied: true, opened: true, screenshot: true, downloaded: true, usb: true, layout: true, caps: true };
    let watch = MiniWatch::start(1, all, EventSink::new(mpsc::channel().0, crate::events::SendHwnd(0))).expect("a thread");
    std::thread::sleep(Duration::from_secs(2));
    let runs: Vec<f64> = (0..5).map(|_| spent(10)).collect();
    watch.rest(true, false);
    std::thread::sleep(Duration::from_secs(1));
    println!("Mcycles/s: without {nothing:.4}, with {runs:.4?}, resting {:.4}", spent(10));
}

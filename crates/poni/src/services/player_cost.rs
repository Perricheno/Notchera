//! What playing costs, by hand: `cargo test -p poni --release player_cost --
//! --ignored --nocapture --test-threads=1`. Silent: the sounds play at master
//! volume 0, radio and files muted.

use crate::events::{AppEvent, EventSink, SendHwnd};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentThread};
use windows::Win32::System::WindowsProgramming::{QueryProcessCycleTime, QueryThreadCycleTime};

fn cycles() -> u64 {
    let mut c = 0;
    let _ = unsafe { QueryProcessCycleTime(GetCurrentProcess(), &mut c) };
    c
}

/// Cycles one core runs in a second (the time stamp counter's rate).
fn per_second() -> f64 {
    let (mut a, mut b) = (0, 0);
    let _ = unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut a) };
    let from = Instant::now();
    while from.elapsed() < Duration::from_millis(400) {
        std::hint::spin_loop();
    }
    let _ = unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut b) };
    (b - a) as f64 / from.elapsed().as_secs_f64()
}

/// Private bytes and working set, MB.
fn memory() -> (f64, f64) {
    let mut m = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    let _ = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), std::ptr::from_mut(&mut m).cast::<PROCESS_MEMORY_COUNTERS>(), size) };
    (m.PrivateUsage as f64 / 1e6, m.WorkingSetSize as f64 / 1e6)
}

/// `what`, over `secs` seconds from now.
pub fn report(what: &str, secs: u64) {
    let rate = per_second();
    let (before, from) = (cycles(), Instant::now());
    std::thread::sleep(Duration::from_secs(secs));
    let used = (cycles() - before) as f64 / from.elapsed().as_secs_f64();
    let (private, working) = memory();
    println!("{what:<28} {:>6.1} Mcycles/s = {:.2}% of one core; private {private:.1} MB, working set {working:.1} MB", used / 1e6, used / rate * 100.0);
}

#[test]
#[ignore = "uses the audio device"]
fn ambient_sounds() {
    use poni_core::ambient::{Sound, COUNT};
    let (tx, rx) = mpsc::channel::<AppEvent>();
    report("at rest", 5);
    let s = crate::services::ambient::AmbientService::new(EventSink::new(tx, SendHwnd(0)));
    let mut levels = [0.0; COUNT];
    for k in [Sound::Rain, Sound::Wind, Sound::Fire] {
        levels[k.index()] = 0.6;
    }
    s.mix(levels, 0.0);
    std::thread::sleep(Duration::from_secs(2));
    report("rain + wind + fire", 20);
    s.mix([0.6; COUNT], 0.0);
    std::thread::sleep(Duration::from_secs(2));
    report("all ten sounds", 20);
    s.mix([0.0; COUNT], 0.0);
    std::thread::sleep(Duration::from_secs(3));
    report("stopped", 5);
    drop(s);
    assert!(rx.try_recv().is_err());
}

//! cargo run -j 4 --offline --release --target-dir target/phone-bench -p poni-core --example phone_bench -- 3
//! Use 1 for the old serial page. Decimal sizes. Both endpoints in this
//! process. Includes file sync and placement, excludes time in the prompt.
//! Downloads read the just-uploaded files (warm cache).
use poni_core::phonedrop::{Config, Event, Server};
use serde_json::json;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::{fs, path::PathBuf, sync::mpsc, thread, time::Instant};

#[cfg(windows)]
fn counters() -> (u64, usize) {
    #[repr(C)]
    #[derive(Default)]
    struct Memory {
        size: u32,
        faults: u32,
        peak_ws: usize,
        rest: [usize; 7],
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> isize;
        fn QueryProcessCycleTime(process: isize, cycles: *mut u64) -> i32;
        fn K32GetProcessMemoryInfo(process: isize, memory: *mut Memory, size: u32) -> i32;
    }
    let mut m = Memory::default();
    let mut cycles = 0;
    // SAFETY: current process pseudo-handle, writable counters of the indicated sizes.
    unsafe {
        let p = GetCurrentProcess();
        assert_ne!(QueryProcessCycleTime(p, &mut cycles), 0);
        assert_ne!(K32GetProcessMemoryInfo(p, &mut m, std::mem::size_of::<Memory>() as u32), 0);
    }
    (cycles, m.peak_ws)
}

#[cfg(not(windows))]
fn counters() -> (u64, usize) {
    (0, 0)
}

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).expect("remove benchmark inbox");
    }
}

fn request(addr: SocketAddr, route: &str, len: usize) -> TcpStream {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(std::time::Duration::from_secs(120))).unwrap();
    let (method, path) = route.split_once(' ').unwrap();
    write!(s, "{method} /BENCH/{path} HTTP/1.1\r\nHost: {addr}\r\nContent-Length: {len}\r\n\r\n").unwrap();
    s
}

fn response(s: TcpStream) -> BufReader<TcpStream> {
    let mut r = BufReader::new(s);
    let mut line = String::new();
    r.read_line(&mut line).unwrap();
    assert!(line.contains(" 200 "), "{line}");
    loop {
        line.clear();
        assert!(r.read_line(&mut line).unwrap() > 0);
        if line == "\r\n" {
            return r;
        }
    }
}

fn main() {
    let jobs: usize = std::env::args().nth(1).unwrap_or("3".into()).parse().unwrap();
    assert!((1..=3).contains(&jobs));
    for (count, size) in [(1, 1_000_000_000usize), (200, 3_000_000)] {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("phone-bench-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let tmp = Temp(dir);
        let cfg = Config::new("127.0.0.1:0".parse().unwrap(), "BENCH".into(), "PC".into(), tmp.0.clone());
        let (tx, rx) = mpsc::channel();
        let server = Server::start(cfg, move |event| tx.send(event).unwrap()).unwrap();
        let addr = server.addr();
        let files: Vec<_> = (0..count).map(|i| json!({"name":format!("file-{i}.bin"),"size":size})).collect();
        let body = json!({"files":files}).to_string();
        let mut ask = request(addr, "POST ask", body.len());
        ask.write_all(body.as_bytes()).unwrap();
        let Event::Ask(a) = rx.recv().unwrap() else { panic!() };
        server.answer(a.id, true);
        let answer: serde_json::Value = serde_json::from_reader(response(ask)).unwrap();
        let id = answer["transfer"].as_u64().unwrap();
        for upload in [true, false] {
            let start_cycles = counters().0;
            let start = Instant::now();
            thread::scope(|scope| {
                for j in 0..jobs.min(count) {
                    scope.spawn(move || {
                        let mut block = vec![0x55; 256 * 1024];
                        for i in (j..count).step_by(jobs) {
                            let mut left = size;
                            if upload {
                                let mut s = request(addr, &format!("PUT up/{id}/{i}"), size);
                                while left > 0 {
                                    let n = block.len().min(left);
                                    s.write_all(&block[..n]).unwrap();
                                    left -= n;
                                }
                                let v: serde_json::Value = serde_json::from_reader(response(s)).unwrap();
                                assert_eq!(v["ok"], true);
                            } else {
                                let mut r = response(request(addr, &format!("GET get/1/{i}"), 0));
                                while left > 0 {
                                    let n = block.len().min(left);
                                    r.read_exact(&mut block[..n]).unwrap();
                                    left -= n;
                                }
                                assert_eq!(r.read(&mut block).unwrap(), 0);
                            }
                        }
                    });
                }
            });
            let secs = start.elapsed().as_secs_f64();
            let (cycles, peak) = counters();
            println!(
                "{} {count} x {size}, {} workers: {:.1} MB/s ({secs:.3}s), {:.0} Mcycles, {:.2} MiB peak WS (Windows)",
                if upload { "up" } else { "down" },
                jobs.min(count),
                (count * size) as f64 / 1e6 / secs,
                (cycles - start_cycles) as f64 / 1e6,
                peak as f64 / 1048576.
            );
            if upload {
                loop {
                    if let Event::Received { paths, .. } = rx.recv().unwrap() {
                        assert_eq!(paths.len(), count);
                        server.set_offer(paths);
                        break;
                    }
                }
            }
        }
        server.stop();
    }
}

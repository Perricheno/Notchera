//! Counts what Claude Code and Codex used on this computer, from their own
//! session logs (`studio_usage::logs` does the reading), on a thread of its
//! own: the first look at a long history can take seconds, and the limits
//! (`services::usage`) don't wait for it.
//!
//! The thread starts with the AI tab's worker and looks as the tab opens,
//! then every [`EVERY`] while it is on screen; for the notices alone once a
//! day, so days don't go missing when a tool deletes its old logs. In
//! between it sleeps on a condition variable, with nothing kept in memory
//! once the tab closed. A look reads only what the files gained.
//!
//! What it counted is kept in `paths::usage_days_path`: totals by day, hashes
//! of the answers' ids and of the files' paths, how far each file was read,
//! the last model and project folder name. The totals and the places in the
//! files are written together, so a crash in between counts nothing twice or
//! never. The log gets counts and times, never a name.

use super::{UsageEvent, Watch};
use crate::events::{AppEvent, EventSink};
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use studio_usage::logs::{self, Books, Cx, TOOLS};
use studio_usage::pace;

/// Between looks while the tab is on screen.
const EVERY: Duration = Duration::from_secs(15);
/// Between looks for the notices alone.
const DAILY: Duration = Duration::from_secs(24 * 3600);
/// Between writes while the tools keep working (and once more as the tab
/// closes).
const SAVE_EVERY: Duration = Duration::from_secs(120);

pub struct Counter {
    shared: Arc<Shared>,
}

#[derive(Default)]
struct Wanted {
    watch: Watch,
    /// Refresh was pressed.
    now: bool,
    shutdown: bool,
}

#[derive(Default)]
struct Shared {
    q: Mutex<Wanted>,
    cv: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Wanted> {
        self.q.lock().unwrap_or_else(|p| p.into_inner())
    }
}

impl Counter {
    pub fn start(sink: EventSink) -> Result<Counter, String> {
        let shared = Arc::new(Shared::default());
        let theirs = shared.clone();
        std::thread::Builder::new().name("poni-usage-log".into()).spawn(move || run(&theirs, &sink)).map_err(|e| e.to_string())?;
        Ok(Counter { shared })
    }

    pub fn set_watch(&self, w: Watch) {
        let mut q = self.shared.lock();
        if q.watch != w {
            q.watch = w;
            drop(q);
            self.shared.cv.notify_all();
        }
    }

    pub fn refresh(&self) {
        self.shared.lock().now = true;
        self.shared.cv.notify_all();
    }
}

impl Drop for Counter {
    fn drop(&mut self) {
        self.shared.lock().shutdown = true;
        self.shared.cv.notify_all();
    }
}

/// How long until the next look; None: not until something changes.
fn wait(w: &Watch, now: bool, since: Option<Duration>) -> Option<Duration> {
    let every = match (w.open, w.notices) {
        (true, _) => EVERY,
        (false, true) => DAILY,
        _ => return None,
    };
    match since {
        Some(s) if !(now && w.open) => Some(every.saturating_sub(s)),
        _ => Some(Duration::ZERO),
    }
}

/// The books while the tab is open.
struct Desk {
    books: Books,
    /// Something is not written yet.
    unsaved: bool,
    saved: Option<Instant>,
    /// Each tool's numbers were told since the books were opened.
    told: [bool; TOOLS.len()],
}

fn run(shared: &Shared, sink: &EventSink) {
    let path = crate::paths::usage_days_path();
    let mut desk: Option<Desk> = None;
    let mut last: Option<Instant> = None;
    loop {
        let (watch, quit) = {
            let mut q = shared.lock();
            loop {
                if q.shutdown {
                    break (q.watch, true);
                }
                let left = wait(&q.watch, q.now, last.map(|t| t.elapsed()));
                match left {
                    Some(d) if d.is_zero() => break (q.watch, false),
                    // Nobody looks: write and put the books away first.
                    _ if !q.watch.open && desk.is_some() => break (q.watch, false),
                    Some(d) => q = shared.cv.wait_timeout(q, d).map_or_else(|p| p.into_inner().0, |(g, _)| g),
                    None => q = shared.cv.wait(q).unwrap_or_else(|p| p.into_inner()),
                }
            }
        };
        let due = wait(&watch, shared.lock().now, last.map(|t| t.elapsed())).is_some_and(|d| d.is_zero());
        if due && !quit {
            shared.lock().now = false;
            let d = desk.get_or_insert_with(|| open(&path));
            look(shared, sink, d, &watch);
            last = Some(Instant::now());
        }
        if let Some(d) = &mut desk {
            let away = quit || !watch.open;
            if d.unsaved && (away || d.saved.is_none_or(|t| t.elapsed() >= SAVE_EVERY)) {
                d.unsaved = !save(&path, &d.books);
                d.saved = Some(Instant::now());
            }
            if away {
                desk = None;
            }
        }
        if quit {
            return;
        }
    }
}

fn look(shared: &Shared, sink: &EventSink, d: &mut Desk, w: &Watch) {
    let dirs = super::dirs();
    let home = dirs.home.to_string_lossy().into_owned();
    let day_of = |t: i64| {
        let l = crate::clock::local_at(t);
        poni_core::datetime::days_from_civil(l.year, l.month, l.day) as i32
    };
    let stop = || {
        let q = shared.lock();
        q.shutdown || !(q.watch.open || q.watch.notices)
    };
    let now = crate::clock::unix_now();
    let cx = Cx { home: &home, today: day_of(now), now_ms: now * 1000, day_of: &day_of, stop: &stop };
    for (i, tool) in TOOLS.into_iter().enumerate() {
        if w.hidden & pace::bit(tool) != 0 {
            continue;
        }
        let t = Instant::now();
        let books = &mut d.books;
        // The logs are other programs' files: should one trip the reader up,
        // the tab carries on with what was counted before.
        let looked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| books.look(tool, &logs::roots(tool, &dirs), &cx)));
        let Ok(l) = looked else {
            crate::pwarn!("usage: {}: reading its logs failed", tool.key());
            continue;
        };
        if !d.told[i] {
            crate::pinfo!("usage: {}: {} logs, {} read ({} KB) in {} ms", tool.key(), l.files, l.read, l.bytes / 1024, t.elapsed().as_millis());
        }
        d.unsaved |= l.changed;
        if l.changed || !d.told[i] {
            d.told[i] = true;
            sink.send(AppEvent::Usage(UsageEvent::Used(tool, d.books.used(tool))));
        }
    }
}

/// The kept books; new ones when there are none. One that can't be made
/// sense of is set aside, not written over: it holds days whose logs may be
/// gone.
fn open(path: &Path) -> Desk {
    let books = match std::fs::read_to_string(path) {
        Ok(s) => Books::from_json(&s).unwrap_or_else(|| {
            crate::pwarn!("usage: the kept days can't be read; counting again from the logs");
            let _ = std::fs::rename(path, path.with_extension("old.json"));
            Books::default()
        }),
        Err(_) => Books::default(),
    };
    Desk { books, unsaved: false, saved: None, told: [false; TOOLS.len()] }
}

fn save(path: &Path, books: &Books) -> bool {
    match poni_core::store::write_bytes_atomic(path, books.to_json().as_bytes()) {
        Ok(()) => true,
        Err(e) => {
            crate::pwarn!("usage: could not keep the days: {}", e.kind());
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_looks_only_while_wanted() {
        let s = Duration::from_secs;
        let shut = Watch::default();
        let open = Watch { open: true, ..shut };
        let notices = Watch { notices: true, ..shut };
        assert_eq!(wait(&shut, false, None), None);
        assert_eq!(wait(&shut, true, Some(s(9999))), None, "Refresh just before the tab closed");
        assert_eq!(wait(&open, false, None), Some(s(0)));
        assert_eq!(wait(&open, false, Some(s(5))), Some(s(10)));
        assert_eq!(wait(&open, true, Some(s(5))), Some(s(0)));
        assert_eq!(wait(&notices, false, Some(s(3600))), Some(s(23 * 3600)));
    }

    #[test]
    fn kept_days_that_make_no_sense_are_set_aside() {
        let dir = std::env::temp_dir().join(format!("poni-usage-days-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("usage-days.json");
        assert!(save(&path, &Books::default()));
        assert_eq!(open(&path).books, Books::default());
        std::fs::write(&path, "{\"version\":99}").unwrap();
        open(&path);
        assert!(!path.exists() && dir.join("usage-days.old.json").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

//! Code today: follows the journals Git keeps of each branch and tells the
//! island about commits, pushes, pulls and the lines of the day
//! (`poni_core::code_today` makes sense of them).
//!
//! Only reads: a repository is never changed, and no path, message, email or
//! line of code goes into Notchera's log or anywhere else.
//!
//! One thread, there while the feature is on. It sleeps until Windows reports
//! a change in one of the working folders. A notice about a journal is looked
//! into at once. One about another file only means "the lines not committed
//! yet may be others now": they are counted anew once it is quiet, on a
//! second thread and at idle priority, never more often than [`EVERY`] and
//! never for more than a fiftieth of the time ([`SHARE`]).
//!
//! The whole working folder is watched, not just `.git`: Windows won't let a
//! project be renamed or moved while a folder inside it is being watched.

use super::agent_activity::{logs_in, Roots};
use super::folders::{long, Folder, Handle};
use super::git::{Failed, Git, Pace};
use crate::events::{AppEvent, EventSink};
use poni_core::code_today::{commit_lines, entry, file_lines, nothing, places, text_lines, who, Day, Entry, Lines, News, Step, Today, What};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsStr;
use std::hash::{Hash, Hasher};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
use windows::Win32::System::Threading::{CreateEventW, GetCurrentThread, SetEvent, SetThreadPriority, WaitForMultipleObjects, INFINITE, THREAD_PRIORITY_BELOW_NORMAL};

/// One command moves several branches: their rows are read together, this
/// long after the first.
const GATHER: Duration = Duration::from_millis(120);
/// A build writes thousands of files. After a notice of such files the next
/// one is asked for this much later (Windows keeps them meanwhile).
const BREATHER: Duration = Duration::from_millis(300);
/// Files are being saved: the lines are counted once this much time is quiet,
/// or [`PATIENCE`] after the first.
const QUIET: Duration = Duration::from_secs(3);
const PATIENCE: Duration = Duration::from_secs(20);
/// Counts of one folder's lines are at least this far apart...
const EVERY: Duration = Duration::from_secs(10);
/// ...and this many times as long as the last one took.
const SHARE: u32 = 50;
/// A count that failed is taken to have cost this much.
const FAILED: Duration = Duration::from_secs(6);
/// After a commit the same lines are committed and, until counted again,
/// uncommitted. The total waits for that, no longer than this.
const HOLD: Duration = Duration::from_secs(5);
/// Room for the names in one notice; a build overflows it, which is fine.
const NAMES: usize = 16 * 1024;
/// Repositories, and folders watched (Windows waits for 64 things at most).
pub const MOST_REPOS: usize = 24;
const MOST_WATCHED: usize = 40;
/// The tools' logs: how old, how many, and how much of each is looked at for
/// the projects they worked on.
const LOG_DAYS: u64 = 7;
const LOGS: usize = 40;
const LOG_TAIL: u64 = 512 * 1024;
/// Logs that grow are read this long after, and this far apart.
const LOGS_SOON: Duration = Duration::from_secs(2);
const LOGS_EVERY: Duration = Duration::from_secs(15);
/// New files counted, and how big one may be.
const NEW_FILES: usize = 2000;
const NEW_FILE: u64 = 1 << 20;
/// Folders that builds and tools fill: nobody's own lines.
const NOISE: [&str; 7] = [".git", "target", "node_modules", "__pycache__", ".venv", ".next", ".gradle"];
/// A tree with nothing in it, which every Git knows: what a repository
/// without commits is compared with.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// A repository that is followed, for the Settings window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Followed {
    pub name: String,
    pub path: String,
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    pub today: Today,
    pub news: Vec<News>,
    pub repos: Vec<Followed>,
    /// No Git on this PC: no lines.
    pub no_git: bool,
}

/// What the person chose.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    /// The lines not committed yet too (the counter shows them).
    pub counter: bool,
    pub added: Vec<String>,
    pub removed: Vec<String>,
}

struct Shared {
    stop: Handle,
    wake: Handle,
    rest: AtomicBool,
}

impl Shared {
    fn new() -> Option<Arc<Self>> {
        let event = |stays| unsafe { CreateEventW(None, stays, false, None) }.ok().map(Handle);
        Some(Arc::new(Self { stop: event(true)?, wake: event(false)?, rest: AtomicBool::new(false) }))
    }
}

/// The watcher's thread; dropping this ends it.
pub struct CodeWatch(Arc<Shared>);

impl Drop for CodeWatch {
    fn drop(&mut self) {
        unsafe {
            let _ = SetEvent(self.0.stop.0);
        }
    }
}

impl CodeWatch {
    /// `generation` comes back with every report, as in `agent_activity`.
    pub fn start(generation: u32, choice: Choice, sink: EventSink) -> Option<Self> {
        let shared = Shared::new()?;
        let theirs = shared.clone();
        std::thread::Builder::new()
            .name("code-today".into())
            .spawn(move || Watcher::new(choice, Some(Roots::here()), crate::paths::code_today_path(), Git::find()).run(&theirs, |r| sink.send(AppEvent::Code(generation, Box::new(r)))))
            .ok()?;
        Some(Self(shared))
    }
    /// Nobody sees the counter (locked, screen off) or the battery is low:
    /// commits are still noticed, but uncommitted lines are not counted.
    pub fn rest(&self, on: bool) {
        if self.0.rest.swap(on, Ordering::Relaxed) && !on {
            self.nudge();
        }
    }
    /// Look at the clock: a new day may have begun.
    pub fn nudge(&self) {
        unsafe {
            let _ = SetEvent(self.0.wake.0);
        }
    }
}

// ------------------------------------------------------------- repositories

/// Where a repository keeps itself and, unless it is a bare one, its main
/// working folder.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Place {
    common: PathBuf,
    main: Option<PathBuf>,
}

/// `p` as Windows itself spells it, without `\\?\`: Git takes no such paths.
fn plain(p: &Path) -> Option<PathBuf> {
    let p = std::fs::canonicalize(p).ok()?;
    let s = p.to_str()?;
    Some(match s.strip_prefix(r"\\?\UNC\") {
        Some(rest) => format!(r"\\{rest}").into(),
        None => s.strip_prefix(r"\\?\").unwrap_or(s).into(),
    })
}

/// The repository `path` is in; `path` need not exist (any more).
fn find(path: &Path) -> Option<Place> {
    path.ancestors().find_map(here)
}

/// The repository `p` is in or, when it holds several, all of them.
fn places_in(p: &Path) -> Vec<Place> {
    if let Some(place) = find(p) {
        return vec![place];
    }
    let inside = std::fs::read_dir(long(p)).into_iter().flatten().flatten();
    inside.filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).take(500).filter_map(|e| here(&p.join(e.file_name()))).collect()
}

/// Settings' "Add folder…": Windows' own picker, then the repositories in
/// what was picked.
pub fn pick(sink: EventSink) {
    let started = std::thread::Builder::new().name("code-folder".into()).spawn({
        let sink = sink.clone();
        move || {
            let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
            let picked = super::phone_folder::pick(sink.hwnd());
            if com.is_ok() {
                unsafe { CoUninitialize() };
            }
            let found = picked.map(|p| places_in(Path::new(&p)).iter().map(|x| x.shown().to_string_lossy().into_owned()).collect());
            sink.send(AppEvent::CodeFolder(found));
        }
    });
    if started.is_err() {
        sink.send(AppEvent::CodeFolder(None));
    }
}

/// The repository right in the folder `dir`.
fn here(dir: &Path) -> Option<Place> {
    let git = |d: &Path| long(&d.join("HEAD")).is_file() && long(&d.join("objects")).is_dir();
    let dot = dir.join(".git");
    let kind = std::fs::metadata(long(&dot)).ok();
    if kind.as_ref().is_some_and(|m| m.is_dir()) {
        return git(&dot).then(|| Some(Place { common: plain(&dot)?, main: plain(dir) }))?;
    }
    if kind.is_none() {
        return git(dir).then(|| Some(Place { common: plain(dir)?, main: None }))?;
    }
    // A linked working folder or a submodule: a file that says where.
    let own = dir.join(first_line(&dot)?.strip_prefix("gitdir:")?.trim());
    match first_line(&own.join("commondir")) {
        Some(c) => {
            let common = plain(&own.join(c.trim()))?;
            let main = common.file_name().is_some_and(|n| n == ".git").then(|| common.parent().map(PathBuf::from)).flatten();
            git(&common).then_some(Place { common, main })
        }
        None => git(&own).then(|| Some(Place { common: plain(&own)?, main: plain(dir) }))?,
    }
}

fn first_line(file: &Path) -> Option<String> {
    let mut s = String::new();
    std::fs::File::open(long(file)).ok()?.take(8192).read_to_string(&mut s).ok()?;
    s.lines().next().map(String::from)
}

impl Place {
    /// What the person sees and chooses it by.
    fn shown(&self) -> &Path {
        self.main.as_deref().unwrap_or(&self.common)
    }
    fn name(&self) -> String {
        let n = self.shown().file_name().unwrap_or(self.shown().as_os_str()).to_string_lossy();
        n.strip_suffix(".git").unwrap_or(&n).to_string()
    }
}

/// A folder as a number, the same however it is spelled.
fn key(p: &Path) -> u64 {
    // Kept on disk for a day at most, so the std hasher's keys (fixed) do.
    #[allow(deprecated)]
    let mut h = std::hash::SipHasher::new();
    p.to_string_lossy().trim_end_matches('\\').to_lowercase().hash(&mut h);
    h.finish()
}

/// How far a journal has been read.
#[derive(Default)]
struct Journal {
    at: u64,
    /// The bytes before that: still there, or it was written anew.
    tail: Vec<u8>,
}

impl Journal {
    /// The rows since the last time, none older than `since`. A journal that
    /// was cut short or rewritten is read again from the day's start.
    fn read(&mut self, path: &Path, since: i64) -> Vec<Entry> {
        self.try_read(path, since).unwrap_or_default()
    }
    fn try_read(&mut self, path: &Path, since: i64) -> std::io::Result<Vec<Entry>> {
        let mut f = std::fs::File::open(long(path))?;
        let len = f.metadata()?.len();
        let mut part = |from: u64, to: u64| -> std::io::Result<Vec<u8>> {
            f.seek(SeekFrom::Start(from))?;
            let mut b = Vec::new();
            (&mut f).take(to - from).read_to_end(&mut b)?;
            Ok(b)
        };
        let go_on = self.at > 0 && len >= self.at && part(self.at - self.tail.len() as u64, self.at)? == self.tail;
        let mut bytes;
        if go_on {
            bytes = part(self.at, len)?;
        } else {
            // From the end back, until the rows are yesterday's.
            let mut back = 64 * 1024;
            loop {
                let from = len.saturating_sub(back);
                bytes = part(from, len)?;
                if from == 0 {
                    break;
                }
                let start = bytes.iter().position(|b| *b == b'\n').map_or(bytes.len(), |i| i + 1);
                bytes.drain(..start);
                if bytes.split(|b| *b == b'\n').find_map(entry).is_some_and(|e| e.at < since) {
                    break;
                }
                back *= 4;
            }
        }
        // A row still being written is left for the next time.
        let whole = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        let end = len - (bytes.len() - whole) as u64;
        bytes.truncate(whole);
        if !(go_on && whole == 0) {
            self.at = end;
            self.tail = part(end.saturating_sub(120), end)?;
        }
        Ok(bytes.split(|b| *b == b'\n').filter_map(entry).filter(|e| e.at >= since).collect())
    }
}

/// A working folder.
struct Tree {
    root: PathBuf,
    /// Where its HEAD is.
    git: PathBuf,
    lines: Lines,
    /// Changed at first and last, since it was counted.
    dirty: Option<(Instant, Instant)>,
    /// A commit: count again soon.
    soon: bool,
    ran: Option<(Instant, Duration)>,
}

struct Repo {
    place: Place,
    key: u64,
    trees: Vec<Tree>,
    journals: HashMap<PathBuf, Journal>,
    /// Journals that changed; None: any of them may have.
    changed: Option<HashSet<PathBuf>>,
    look: bool,
    /// Read once before: what comes now is news.
    known: bool,
    /// The last push there was a picture for.
    told: Option<usize>,
    /// The person's own addresses, as numbers.
    me: Option<Vec<u64>>,
    asked: HashSet<String>,
    /// `-c` settings that keep the repository's own filters from running;
    /// None when that can't be told, and then no files are read by Git.
    calm: Option<Vec<String>>,
}

/// A watched folder, and whose it is.
struct Watched {
    folder: Folder,
    repo: usize,
    /// When to ask for the next notice; None: already asked.
    again: Option<Instant>,
}

#[derive(PartialEq, Eq)]
enum Part {
    Journal,
    Noise,
    Work,
}

/// What a changed file under a watched folder means.
fn part(rest: &Path, inside_git: bool) -> Part {
    let is = |c: Component, n: &str| c.as_os_str().eq_ignore_ascii_case(n);
    let first = rest.components().next();
    if inside_git || first.is_some_and(|c| is(c, ".git")) {
        let journal = rest.components().any(|c| is(c, "logs")) && !rest.components().any(|c| is(c, "heads"));
        return if journal { Part::Journal } else { Part::Noise };
    }
    if rest.components().any(|c| NOISE.iter().any(|n| is(c, n))) {
        Part::Noise
    } else {
        Part::Work
    }
}

// ------------------------------------------------------------------- the day

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    /// Unix time of its midnight.
    day: i64,
    repos: BTreeMap<u64, Day>,
}

fn unix() -> i64 {
    crate::clock::unix_now()
}

fn midnight() -> i64 {
    midnight_before(unix())
}

/// When the local day that `now` is in began: the same for all of that day,
/// also when the clocks change in it. (The time is read once: two readings
/// with a second turning in between would look like a new day, and what was
/// done last would be news again.)
fn midnight_before(now: i64) -> i64 {
    use crate::clock::{day_start_unix, local_at};
    let today = local_at(now);
    let start = day_start_unix(&today, now);
    let there = local_at(start);
    let off = start - day_start_unix(&there, start);
    if there.day == today.day { start - off } else { start + 86_400 - off }
}

/// What the second thread found: whose lines, how many, and how long it took.
type Counted = (usize, PathBuf, Option<Lines>, Duration);

struct Watcher {
    choice: Choice,
    roots: Option<Roots>,
    store: PathBuf,
    git: Option<Git>,
    repos: Vec<Repo>,
    watched: Vec<Watched>,
    kept: Kept,
    /// Rows from here on are news, in a repository just found.
    born: i64,
    looked: i64,
    /// Folders without a repository: not asked about again for a while.
    nowhere: HashMap<PathBuf, Instant>,
    /// How far each of the tools' logs was read.
    logs: HashMap<PathBuf, u64>,
    /// Until when the total of lines stays as it was, and that total.
    hold: Option<Instant>,
    lines: Lines,
    /// The store as it is on disk.
    saved: Vec<u8>,
    done: Arc<Mutex<Option<Counted>>>,
    counting: bool,
    /// Temporary folders of tools and tests are no projects.
    temp: Option<PathBuf>,
}

impl Watcher {
    fn new(choice: Choice, roots: Option<Roots>, store: PathBuf, git: Option<Git>) -> Self {
        let kept: Kept = std::fs::read(&store).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let now = unix();
        Self {
            choice,
            roots,
            store,
            git,
            repos: Vec::new(),
            watched: Vec::new(),
            kept,
            born: now,
            looked: now,
            nowhere: HashMap::new(),
            logs: HashMap::new(),
            hold: None,
            lines: Lines::default(),
            saved: Vec::new(),
            done: Arc::default(),
            counting: false,
            temp: plain(&std::env::temp_dir()),
        }
    }

    /// Watch until `stop` is set, telling `emit` whenever something changed.
    fn run(mut self, shared: &Arc<Shared>, mut emit: impl FnMut(Report)) {
        unsafe {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
        }
        self.new_day();
        let mut logs: Vec<Folder> =
            self.roots.iter().flat_map(|r| [&r.projects, &r.codex]).filter_map(|p| Folder::open(p, true, NAMES)).collect();
        let mut logs_ready = vec![true; logs.len()];
        let mut logs_due: Option<Instant> = None;
        let mut logs_read = Instant::now();
        let mut grown: Option<HashSet<PathBuf>> = Some(HashSet::new());

        for p in self.choice.added.clone() {
            self.add(Path::new(&p));
        }
        self.read_logs(None);
        let mut due: Option<Instant> = None;
        let mut told: Option<(Today, Vec<Followed>)> = None;
        self.look_all();
        loop {
            // What there is to do now.
            let at = Instant::now();
            let mut news = Vec::new();
            if self.kept.day != midnight() {
                self.new_day();
                due = Some(at);
            }
            if told.is_none() || due.is_some_and(|t| at >= t) {
                due = None;
                news = self.look();
            }
            self.take_counted();
            if !shared.rest.load(Ordering::Relaxed) {
                self.count(shared);
            }
            let (today, repos) = (self.today(), self.followed());
            if !news.is_empty() || told.as_ref().is_none_or(|(t, r)| *t != today || *r != repos) {
                told = Some((today, repos.clone()));
                emit(Report { today, news, repos, no_git: self.git.is_none() });
            }

            // Sleep until there is more.
            let rest = shared.rest.load(Ordering::Relaxed);
            let count = if rest || self.counting || !self.counts() { None } else { self.repos.iter().flat_map(|r| &r.trees).filter_map(ready).min() };
            let again = self.watched.iter().filter_map(|w| w.again).min();
            let wake = [due, logs_due, count, again, self.hold].into_iter().flatten().min();
            let wait = wake.map_or(INFINITE, |t| t.saturating_duration_since(Instant::now()).as_millis().min(3_600_000) as u32 + 1);
            let mut handles: Vec<HANDLE> = vec![shared.stop.0, shared.wake.0];
            let mut whose = Vec::new();
            for (i, w) in self.watched.iter().enumerate().filter(|(_, w)| w.again.is_none()) {
                handles.push(w.folder.event.0);
                whose.push(Ok(i));
            }
            for (i, f) in logs.iter().enumerate().filter(|(i, _)| logs_ready[*i]) {
                handles.push(f.event.0);
                whose.push(Err(i));
            }
            let got = unsafe { WaitForMultipleObjects(&handles, false, wait) };
            let i = got.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
            if i == 0 || (got != WAIT_TIMEOUT && i >= handles.len()) {
                return;
            }
            let at = Instant::now();
            for w in self.watched.iter_mut().filter(|w| w.again.is_some_and(|t| at >= t)) {
                w.again = None;
                if !w.folder.arm() {
                    // Gone: its event says so at once.
                    unsafe {
                        let _ = SetEvent(w.folder.event.0);
                    }
                }
            }
            if got != WAIT_TIMEOUT && i >= 2 {
                match whose[i - 2] {
                    Ok(w) => {
                        if self.noticed(w, at) {
                            due.get_or_insert(at + GATHER);
                        }
                    }
                    Err(l) => {
                        match logs[l].take() {
                            Ok(paths) => {
                                if let Some(g) = &mut grown {
                                    g.extend(paths.into_iter().filter(|p| p.extension() == Some(OsStr::new("jsonl"))));
                                }
                            }
                            Err(_) => grown = None,
                        }
                        logs_ready[l] = false;
                        if grown.as_ref().is_none_or(|g| !g.is_empty()) {
                            logs_due.get_or_insert((at + LOGS_SOON).max(logs_read + LOGS_EVERY));
                        } else {
                            logs_ready[l] = logs[l].arm();
                        }
                    }
                }
            }
            if logs_due.is_some_and(|t| at >= t) {
                logs_due = None;
                for (f, ready) in logs.iter_mut().zip(&mut logs_ready).filter(|(_, r)| !**r) {
                    *ready = f.arm();
                }
                if self.read_logs(grown.replace(HashSet::new())) {
                    due = Some(at);
                }
                logs_read = Instant::now();
            }
        }
    }

    /// A new day (or the first look): nothing of the last one counts.
    fn new_day(&mut self) {
        let day = midnight();
        if self.kept.day == day {
            return;
        }
        // Rows between the last look and now are still news.
        self.born = self.looked;
        self.kept = Kept { day, repos: BTreeMap::new() };
        self.hold = None;
        self.lines = Lines::default();
        for r in &mut self.repos {
            r.journals.clear();
            r.asked.clear();
            r.told = None;
            r.known = false;
        }
        self.look_all();
        let now = Instant::now();
        for t in self.repos.iter_mut().flat_map(|r| &mut r.trees) {
            t.lines = Lines::default();
            t.dirty = Some((now, now));
        }
    }

    fn look_all(&mut self) {
        for r in &mut self.repos {
            r.look = true;
            r.changed = None;
        }
    }

    // ---------------------------------------------------- finding repositories

    /// Follow the repository `p` is in or, when it holds several, all of them.
    fn add(&mut self, p: &Path) -> bool {
        places_in(p).into_iter().fold(false, |any, place| self.follow(place) || any)
    }

    /// Start to follow a repository; false when it is already, or may not be.
    fn follow(&mut self, place: Place) -> bool {
        let k = key(place.shown());
        if let Some(r) = self.repos.iter().position(|r| r.key == k && r.trees.is_empty() && r.place.main.is_some()) {
            // It was away (moved, deleted) and is back.
            self.trees(r);
            (self.repos[r].look, self.repos[r].changed) = (true, None);
            return true;
        }
        if self.repos.len() >= MOST_REPOS || self.repos.iter().any(|r| r.key == k) || self.choice.removed.iter().any(|r| key(Path::new(r)) == k) {
            return false;
        }
        self.repos.push(Repo {
            place,
            key: k,
            trees: Vec::new(),
            journals: HashMap::new(),
            changed: None,
            look: true,
            known: false,
            told: None,
            me: None,
            asked: HashSet::new(),
            calm: None,
        });
        self.trees(self.repos.len() - 1);
        true
    }

    /// Find the repository's working folders, and watch those that are new.
    fn trees(&mut self, r: usize) {
        let repo = &self.repos[r];
        let (common, main) = (repo.place.common.clone(), repo.place.main.clone());
        let mut found: Vec<(PathBuf, PathBuf)> = main.into_iter().map(|m| (m, common.clone())).collect();
        for e in std::fs::read_dir(long(&common.join("worktrees"))).into_iter().flatten().flatten() {
            let git = common.join("worktrees").join(e.file_name());
            // It names the `.git` file in the working folder.
            let root = first_line(&git.join("gitdir")).and_then(|l| plain(&git.join(l.trim())))
                .and_then(|p| p.parent().map(PathBuf::from));
            found.extend(root.map(|root| (root, git)));
        }
        let now = Instant::now();
        for (root, git) in found {
            if self.repos[r].trees.iter().any(|t| t.root == root) {
                continue;
            }
            self.watch(r, &root);
            self.repos[r].trees.push(Tree { root, git, lines: Lines::default(), dirty: Some((now, now)), soon: false, ran: None });
        }
        // The journals are in none of them: a bare repository, a submodule.
        if !self.repos[r].trees.iter().any(|t| common.starts_with(&t.root)) {
            self.watch(r, &common);
        }
    }

    fn watch(&mut self, repo: usize, root: &Path) {
        // Everything on the PC happens in a home folder or a drive: there
        // only `.git` is watched, and lines are counted after commits.
        let home = std::env::var_os("USERPROFILE").and_then(|h| plain(Path::new(&h)));
        let wide = root.parent().is_none() || home.is_some_and(|h| h.starts_with(root));
        let path = long(&if wide { root.join(".git") } else { root.to_path_buf() });
        if self.watched.len() < MOST_WATCHED && !self.watched.iter().any(|w| w.folder.path == path) {
            if let Some(folder) = Folder::open(&path, true, NAMES) {
                self.watched.push(Watched { folder, repo, again: None });
            }
        }
    }

    /// Read where Claude Code and Codex worked from their logs: the ones
    /// named, or all of the last days. True when that led to a repository.
    fn read_logs(&mut self, named: Option<HashSet<PathBuf>>) -> bool {
        let Some(roots) = &self.roots else { return false };
        let files: Vec<PathBuf> = named.map(|n| n.into_iter().collect()).unwrap_or_else(|| {
            let mut all = Vec::new();
            logs_in(&roots.projects, &mut all);
            logs_in(&roots.codex, &mut all);
            all.retain(|(t, _)| t.elapsed().map_or(true, |d| d.as_secs() < LOG_DAYS * 86_400));
            all.sort_by_key(|(t, _)| std::cmp::Reverse(*t));
            all.into_iter().take(LOGS).map(|(_, p)| p).collect()
        });
        let mut paths = HashSet::new();
        for file in files {
            let read = || -> std::io::Result<(Vec<u8>, u64)> {
                let mut f = std::fs::File::open(&file)?;
                let len = f.metadata()?.len();
                let from = self.logs.get(&file).copied().filter(|a| *a <= len).unwrap_or(0).max(len.saturating_sub(LOG_TAIL));
                f.seek(SeekFrom::Start(from))?;
                let mut b = Vec::new();
                f.take(LOG_TAIL).read_to_end(&mut b)?;
                let whole = b.iter().rposition(|c| *c == b'\n').map_or(0, |i| i + 1);
                b.truncate(whole);
                Ok((b, from + whole as u64))
            };
            let Ok((bytes, at)) = read() else { continue };
            bytes.split(|b| *b == b'\n').for_each(|row| paths.extend(places(row)));
            self.logs.insert(file, at);
        }
        let mut any = false;
        for p in paths {
            any |= self.worked_in(Path::new(&p));
        }
        any
    }

    /// A tool worked in `p`: follow its repository, if it is one's own.
    fn worked_in(&mut self, p: &Path) -> bool {
        let Ok(p) = std::path::absolute(p) else { return false };
        // A folder known to have none answers for everything in it.
        let now = Instant::now();
        self.nowhere.retain(|_, t| *t > now);
        let start = if p.extension().is_some() { p.parent().unwrap_or(&p) } else { &p };
        if self.nowhere.contains_key(start) || self.repos.iter().flat_map(|r| &r.trees).any(|t| start.starts_with(&t.root) && start.ancestors().take_while(|a| **a != *t.root).all(|a| !long(&a.join(".git")).exists())) {
            return false;
        }
        let place = find(start).filter(|pl| {
            let s = pl.shown();
            !self.temp.as_ref().is_some_and(|t| s.starts_with(t)) && !s.starts_with(r"\\") && !s.to_string_lossy().contains(r"\.claude\plugins\")
        });
        match place {
            Some(place) => self.follow(place),
            None => {
                self.nowhere.insert(start.to_path_buf(), now + Duration::from_secs(600));
                false
            }
        }
    }

    // ------------------------------------------------------------- the journals

    /// A watched folder has a notice; true when it may be about a journal.
    fn noticed(&mut self, w: usize, at: Instant) -> bool {
        let Watched { folder, repo, .. } = &mut self.watched[w];
        let r = *repo;
        let got = folder.take();
        let base = folder.path.clone();
        if got == Err(true) || !base.exists() {
            // Deleted or moved away. What was done there today still counts.
            self.watched.remove(w);
            self.repos[r].trees.retain(|t| !long(&t.root).starts_with(&base));
            return false;
        }
        let repo = &mut self.repos[r];
        let inside = base == long(&repo.place.common) || base.ends_with(".git");
        let (mut journal, mut work) = (false, false);
        match got {
            Ok(paths) => {
                for p in paths {
                    match part(p.strip_prefix(&base).unwrap_or(&p), inside) {
                        Part::Journal => {
                            journal = true;
                            if let Some(c) = &mut repo.changed {
                                c.insert(p);
                            }
                        }
                        Part::Work => work = true,
                        Part::Noise => {}
                    }
                }
            }
            // Too many to name: anything may have happened.
            Err(_) => {
                repo.changed = None;
                (journal, work) = (true, true);
            }
        }
        if work {
            if let Some(t) = repo.trees.iter_mut().find(|t| long(&t.root) == base) {
                t.dirty = Some((t.dirty.map_or(at, |d| d.0), at));
            }
        }
        repo.look |= journal;
        self.watched[w].again = Some(if journal && !work { at } else { at + BREATHER });
        journal
    }

    /// Read what is new in the journals; what there is to show, in order.
    fn look(&mut self) -> Vec<News> {
        let mut all: Vec<(i64, News)> = Vec::new();
        let mut any = false;
        for r in 0..self.repos.len() {
            if std::mem::take(&mut self.repos[r].look) {
                any = true;
                all.extend(self.look_at(r));
            }
        }
        self.looked = unix();
        if any {
            self.keep();
        }
        all.sort_by_key(|n| n.0);
        all.into_iter().map(|n| n.1).collect()
    }

    fn look_at(&mut self, r: usize) -> Vec<(i64, News)> {
        let since = self.kept.day;
        let changed = std::mem::replace(&mut self.repos[r].changed, Some(HashSet::new()));
        // A working folder that has just been made has a journal of its own.
        let linked = long(&self.repos[r].place.common.join("worktrees"));
        let new = |p: &PathBuf| p.starts_with(&linked) && !self.repos[r].trees.iter().any(|t| *p == long(&t.git.join(r"logs\HEAD")));
        if changed.as_ref().is_none_or(|c| c.iter().any(new)) {
            self.trees(r);
        }
        let repo = &mut self.repos[r];
        let remotes = long(&repo.place.common.join(r"logs\refs\remotes"));
        let heads: Vec<PathBuf> = repo.trees.iter().map(|t| &t.git).chain([&repo.place.common]).map(|g| long(&g.join(r"logs\HEAD"))).collect::<HashSet<_>>().into_iter().collect();
        let files = match changed {
            Some(c) => c.into_iter().filter(|p| p.starts_with(&remotes) || heads.contains(p)).collect(),
            None => {
                let mut all = heads.clone();
                files_in(&remotes, since, &mut all);
                all
            }
        };
        // Heads first: a push of today's commits is counted by them.
        let mut rows: Vec<(bool, i64, String, Entry)> = Vec::new();
        for p in files {
            let head = heads.contains(&p);
            let branch = p.strip_prefix(&remotes).map(|b| b.to_string_lossy().replace('\\', "/")).unwrap_or_default();
            let new = repo.journals.entry(p.clone()).or_default().read(&p, since);
            if head && !new.is_empty() {
                let now = Instant::now();
                if let Some(t) = repo.trees.iter_mut().find(|t| p == long(&t.git.join(r"logs\HEAD"))) {
                    t.dirty.get_or_insert((now, now));
                    t.soon = true;
                }
            }
            rows.extend(new.into_iter().map(|e| (!head, e.at, branch.clone(), e)));
        }
        rows.sort_by_key(|r| (r.0, r.1));

        let day = self.kept.repos.entry(repo.key).or_default();
        let (known, born) = (repo.known, self.born);
        repo.known = true;
        let mut steps: Vec<(i64, Step)> = Vec::new();
        let mut pushes: BTreeMap<usize, (i64, Vec<(String, String, String)>)> = BTreeMap::new();
        for (remote, at, branch, e) in &rows {
            let step = if *remote { day.remote(branch, e) } else { day.head(e) };
            let live = known || *at >= born;
            match step {
                Some(Step::Push { push, old, new }) => {
                    if live && repo.told.is_none_or(|t| push > t) {
                        pushes.entry(push).or_insert((*at, Vec::new())).1.push((branch.clone(), old, new));
                    } else {
                        repo.told = Some(repo.told.map_or(push, |t| t.max(push)));
                    }
                }
                Some(s) if live => steps.push((*at, s)),
                _ => {}
            }
        }
        let undone = rows.iter().any(|r| r.3.kind == poni_core::code_today::Kind::Reset);
        if rows.is_empty() {
            return Vec::new();
        }
        self.ask(r, undone);
        // Until the working folder is counted again its lines are there twice
        // (or, taken back, not at all).
        if self.counts() && self.repos[r].trees.iter().any(|t| t.soon) {
            self.hold.get_or_insert(Instant::now() + HOLD);
        }

        let name = self.repos[r].place.name();
        let day = self.kept.repos.entry(self.repos[r].key).or_default();
        let news = |what, commits: Option<u32>, lines| News { what, repo: name.clone(), commits: commits.filter(|n| *n > 0), lines };
        let mut out = Vec::new();
        for (at, s) in steps {
            out.push((at, match s {
                Step::Commit { id, amended } => {
                    // Amended again meanwhile: the last one has the lines.
                    let lines = day.commit(&id).and_then(|c| c.lines);
                    news(if amended { What::Amend } else { What::Commit }, Some(1), lines)
                }
                Step::Pull { old, new, merge } => {
                    let n = self.git.as_ref().and_then(|g| between(g, self.repos[r].place.shown(), &[new.clone(), format!("^{old}")]));
                    news(What::Pull, n.map(|n| n.saturating_sub(merge.into())), None)
                }
                Step::Push { .. } => continue,
            }));
        }
        for (push, (at, refs)) in pushes {
            self.repos[r].told = Some(push);
            let n = match &self.git {
                Some(g) => between(g, self.repos[r].place.shown(), &pushed(&refs)),
                None => match &refs[..] {
                    [(_, old, new)] => day.between(old, new),
                    _ => None,
                },
            };
            out.push((at, news(What::Push, n, None)));
        }
        out
    }

    /// Ask Git for the lines and authors of commits that haven't any yet.
    fn ask(&mut self, r: usize, undone: bool) {
        let Some(git) = &self.git else { return };
        let repo = &mut self.repos[r];
        let dir = repo.place.shown().to_path_buf();
        let day = self.kept.repos.entry(repo.key).or_default();
        if undone {
            // Taken back here, but still on another branch: it counts.
            for c in day.commits.iter_mut().filter(|c| c.undone) {
                let args = ["for-each-ref", "--count=1", "--format=x", &format!("--contains={}", c.id)];
                if git.ask(&dir, args, Pace::Soon).is_ok_and(|o| !o.is_empty()) {
                    c.undone = false;
                }
            }
        }
        let ids: Vec<String> = day.commits.iter().filter(|c| c.lines.is_none() && !repo.asked.contains(&c.id)).map(|c| c.id.clone()).collect();
        if ids.is_empty() {
            return;
        }
        let me = repo.me.get_or_insert_with(|| {
            let mine = git.ask(&dir, ["config", "user.email"], Pace::Soon).unwrap_or_default();
            let mine = String::from_utf8_lossy(&mine).trim().to_string();
            if mine.is_empty() { Vec::new() } else { vec![who(&mine)] }
        });
        for some in ids.chunks(300) {
            let args = ["log", "--no-walk=unsorted", "--numstat", "-M", "--no-ext-diff", "--no-textconv", "--no-color", "--format=%x01%H%x1f%ae"];
            let answer = git.ask(&dir, args.iter().copied().chain(some.iter().map(String::as_str)).chain(["--"]), Pace::Soon);
            if answer != Err(Failed::Lost) {
                repo.asked.extend(some.iter().cloned());
            }
            for (id, author, lines) in commit_lines(&answer.unwrap_or_default()) {
                let Some(c) = day.commit(&id) else { continue };
                // Made here, but someone else's work (picked, a mailed patch).
                c.foreign = author != c.who && !me.contains(&author);
                c.lines = Some(lines);
                if let Some(over) = c.over.clone() {
                    let args = ["diff", "--numstat", "-z", "-M", "--no-ext-diff", "--no-textconv", &over, &id, "--"];
                    if let Ok(o) = git.ask(&dir, args, Pace::Soon) {
                        c.lines = Some(sum(file_lines(&o).into_iter().map(|f| f.1)));
                    }
                }
            }
        }
    }

    // ---------------------------------------------------------------- the lines

    fn today(&mut self) -> Today {
        let mut all = Today::default();
        let gone = |k: &u64| self.choice.removed.iter().any(|r| key(Path::new(r)) == *k);
        for (_, d) in self.kept.repos.iter().filter(|(k, _)| !gone(k)) {
            all += d.totals();
        }
        all.lines += sum(self.repos.iter().flat_map(|r| &r.trees).map(|t| t.lines));
        if self.hold.is_some() {
            all.lines = self.lines;
        }
        self.lines = all.lines;
        all
    }

    /// Whether uncommitted lines are counted at all.
    fn counts(&self) -> bool {
        self.choice.counter && self.git.is_some()
    }

    fn followed(&self) -> Vec<Followed> {
        self.repos.iter().filter(|r| r.place.shown().exists()).map(|r| Followed { name: r.place.name(), path: r.place.shown().to_string_lossy().into_owned() }).collect()
    }

    /// Start to count the lines of the folder that waits longest.
    fn count(&mut self, shared: &Arc<Shared>) {
        let Some(git) = self.git.clone().filter(|_| self.choice.counter && !self.counting) else { return };
        let now = Instant::now();
        let next = self.repos.iter().enumerate().flat_map(|(r, repo)| repo.trees.iter().enumerate().map(move |(t, tree)| (ready(tree), r, t)));
        let Some((_, r, t)) = next.filter_map(|(at, r, t)| Some((at.filter(|at| *at <= now)?, r, t))).min() else { return };
        let repo = &mut self.repos[r];
        let dir = repo.place.shown().to_path_buf();
        let calm = repo.calm.get_or_insert_with(|| calm(&git, &dir)).clone();
        let tree = &mut repo.trees[t];
        (tree.dirty, tree.soon) = (None, false);
        let (root, since, done, shared) = (tree.root.clone(), self.kept.day, self.done.clone(), shared.clone());
        let started = std::thread::Builder::new().name("code-lines".into()).spawn(move || {
            // Processor time, not the clock's: on a busy PC this waits.
            let mut cost = Duration::ZERO;
            let lines = uncommitted(&git, &root, &calm, since, &mut cost);
            *done.lock().unwrap_or_else(|e| e.into_inner()) = Some((r, root, lines, cost));
            unsafe {
                let _ = SetEvent(shared.wake.0);
            }
        });
        self.counting = started.is_ok();
    }

    fn take_counted(&mut self) {
        let done = self.done.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some((r, root, lines, took)) = done {
            self.counting = false;
            if let Some(t) = self.repos[r].trees.iter_mut().find(|t| t.root == root) {
                t.ran = Some((Instant::now(), took));
                match lines {
                    Some(l) => t.lines = l,
                    // Not told (locked, the PC too busy): what was known
                    // stays, and it is asked again in some minutes.
                    None if t.root.exists() => {
                        let now = Instant::now();
                        t.dirty = t.dirty.or(Some((now, now)));
                        t.ran = Some((now, took.max(FAILED)));
                    }
                    None => {}
                }
            }
        }
        let waiting = self.counting || self.repos.iter().any(|r| r.trees.iter().any(|t| t.soon));
        if self.hold.is_some_and(|h| !waiting || Instant::now() >= h) {
            self.hold = None;
        }
    }

    fn keep(&mut self) {
        let Ok(now) = serde_json::to_vec(&self.kept) else { return };
        if now != self.saved && poni_core::store::write_bytes_atomic(&self.store, &now).is_ok() {
            self.saved = now;
        }
    }
}

/// When a folder's lines may be counted again; None: nothing changed.
fn ready(t: &Tree) -> Option<Instant> {
    let (first, last) = t.dirty?;
    let Some((ran, took)) = t.ran else { return Some(first) };
    if t.soon {
        return Some((ran + took * 10).max(last));
    }
    Some((last + QUIET).min(first + PATIENCE).max(ran + EVERY.max(took * SHARE)))
}

fn sum(all: impl Iterator<Item = Lines>) -> Lines {
    all.fold(Lines::default(), |mut a, l| {
        a += l;
        a
    })
}

/// Journals of a remote's branches that were written since then.
fn files_in(dir: &Path, since: i64, out: &mut Vec<PathBuf>) {
    let day = SystemTime::UNIX_EPOCH + Duration::from_secs(since.max(0) as u64);
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        match e.metadata() {
            Ok(m) if m.is_dir() => files_in(&e.path(), since, out),
            Ok(m) if m.modified().map_or(true, |t| t >= day) => out.push(e.path()),
            _ => {}
        }
    }
}

fn between(git: &Git, dir: &Path, what: &[String]) -> Option<u32> {
    let out = git.ask(dir, ["rev-list", "--count"].into_iter().chain(what.iter().map(String::as_str)).chain(["--"]), Pace::Soon).ok()?;
    std::str::from_utf8(&out).ok()?.trim().parse().ok()
}

/// What to count for a push: the commits its branches have now and hadn't.
/// For a new branch: the ones no other branch there had.
fn pushed(refs: &[(String, String, String)]) -> Vec<String> {
    let mut args: Vec<String> = refs.iter().filter(|r| !nothing(&r.2)).map(|r| r.2.clone()).collect();
    args.push("--not".into());
    args.extend(refs.iter().filter(|r| !nothing(&r.1)).map(|r| r.1.clone()));
    if refs.iter().any(|r| nothing(&r.1)) {
        let remote = refs[0].0.split('/').next().unwrap_or("").to_string();
        // Its HEAD is only another name for one of them.
        args.push(format!("--exclude={remote}/HEAD"));
        args.extend(refs.iter().map(|r| format!("--exclude={}", r.0)));
        args.push(format!("--remotes={remote}"));
    }
    args
}

/// Git runs the programs a repository names as filters (Git LFS) to compare
/// files, and those write: every one that is set is set to nothing.
fn calm(git: &Git, dir: &Path) -> Vec<String> {
    let out = git.ask(dir, ["config", "--name-only", "--get-regexp", r"^filter\."], Pace::Soon).unwrap_or_default();
    let mut all = Vec::new();
    for name in String::from_utf8_lossy(&out).lines().filter_map(|l| l.rsplit_once('.').map(|(f, _)| f.to_string())).collect::<HashSet<_>>() {
        for (what, value) in [("clean", ""), ("smudge", ""), ("process", ""), ("required", "false")] {
            all.extend(["-c".to_string(), format!("{name}.{what}={value}")]);
        }
    }
    all
}

/// The lines of a working folder that aren't committed yet, in files that
/// changed since `since`: what was left lying there last week is not today's.
fn uncommitted(git: &Git, root: &Path, calm: &[String], since: i64, cost: &mut Duration) -> Option<Lines> {
    // The name of a filter could hold a "=": it can't be set like this then.
    if calm.iter().any(|c| c.matches('=').count() > 1) {
        return None;
    }
    let mut ask = |args: &[&str]| git.ask_at(root, calm.iter().map(String::as_str).chain(args.iter().copied()), Pace::Idle, cost);
    let mut diff = |to| ask(&["diff", "--numstat", "-z", "-M", "--no-relative", "--no-ext-diff", "--no-textconv", "--ignore-submodules=all", to, "--"]);
    let out = match diff("HEAD") {
        Err(Failed::Refused) => diff(EMPTY_TREE),
        r => r,
    };
    let day = SystemTime::UNIX_EPOCH + Duration::from_secs(since.max(0) as u64);
    let new = |p: &Path| std::fs::metadata(long(p)).and_then(|m| m.modified()).ok().map(|t| t >= day);
    let mut all = Lines::default();
    for (name, lines) in file_lines(&out.ok()?) {
        let p = root.join(name.replace('/', "\\"));
        // A deleted file: its folder tells when.
        if p.ancestors().take_while(|a| a.starts_with(root)).find_map(new).unwrap_or(false) {
            all += lines;
        }
    }
    let files = ask(&["ls-files", "--others", "--exclude-standard", "-z"]).unwrap_or_default();
    for name in files.split(|b| *b == 0).filter(|n| !n.is_empty()).take(NEW_FILES) {
        let p = long(&root.join(String::from_utf8_lossy(name).replace('/', "\\")));
        let Ok(m) = std::fs::symlink_metadata(&p) else { continue };
        if m.is_file() && m.len() <= NEW_FILE && m.modified().is_ok_and(|t| t >= day) {
            all.added += std::fs::read(&p).ok().and_then(|b| text_lines(&b)).unwrap_or(0);
        }
    }
    Some(all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    use std::sync::mpsc::{channel, Receiver};

    fn git() -> Option<Git> {
        let g = Git::find();
        if g.is_none() {
            println!("no Git on this PC: skipped");
        }
        g
    }

    /// Folders of the test's own, gone when it ends.
    struct Temp(PathBuf, u32);
    impl Temp {
        fn new(name: &str) -> Self {
            let base = std::env::var_os("NOTCHERA_TEST_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
            let dir = base.join(format!("notchera-code-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(plain(&dir).unwrap(), 0)
        }
        fn path(&self, p: &str) -> PathBuf {
            self.0.join(p)
        }
        /// Run the real Git, away from this PC's own settings.
        fn git(&self, dir: &str, args: &[&str]) {
            use std::os::windows::process::CommandExt;
            let exe = Git::find().unwrap().exe().to_path_buf();
            let o = Command::new(exe)
                .args(["-c", "user.name=Someone", "-c", "user.email=one@example.com", "-c", "init.defaultBranch=main", "-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
                .arg("-C")
                .arg(self.path(dir))
                .args(args)
                .env("GIT_CONFIG_GLOBAL", self.path("none"))
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_TERMINAL_PROMPT", "0")
                // A release test has no console to share: each would open one.
                .creation_flags(windows::Win32::System::Threading::CREATE_NO_WINDOW.0)
                .output()
                .unwrap();
            assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
        }
        fn write(&self, file: &str, lines: usize) {
            std::fs::write(self.path(file), "a line\n".repeat(lines)).unwrap();
        }
        /// A repository with one commit, which an `origin` next to it has too.
        fn repo(&self, name: &str) {
            for (d, args) in [(name, &["init"][..]), ("origin.git", &["init", "--bare"])] {
                std::fs::create_dir_all(self.path(d)).unwrap();
                self.git(d, args);
            }
            self.commit(name, "first", 1);
            self.git(name, &["remote", "add", "origin", "../origin.git"]);
            self.git(name, &["push", "-u", "origin", "main"]);
        }
        fn commit(&self, dir: &str, file: &str, lines: usize) {
            self.write(&format!("{dir}/{file}"), lines);
            self.git(dir, &["add", "-A"]);
            self.git(dir, &["commit", "-m", file]);
        }
        fn choice(&self, repos: &[&str]) -> Choice {
            Choice { counter: true, added: repos.iter().map(|r| self.path(r).to_string_lossy().into_owned()).collect(), removed: Vec::new() }
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    struct Running {
        shared: Arc<Shared>,
        rx: Receiver<Report>,
        thread: Option<std::thread::JoinHandle<()>>,
        last: Report,
        news: Vec<News>,
    }
    impl Running {
        fn start(t: &Temp, choice: Choice, git: Option<Git>, roots: Option<Roots>) -> Self {
            // Git's times are whole seconds: what was done before is older.
            std::thread::sleep(Duration::from_millis(1100));
            let shared = Shared::new().unwrap();
            let (theirs, (tx, rx), store) = (shared.clone(), channel(), t.path("store.json"));
            let thread = std::thread::spawn(move || {
                Watcher::new(choice, roots, store, git).run(&theirs, |r| {
                    let _ = tx.send(r);
                })
            });
            Self { shared, rx, thread: Some(thread), last: Report::default(), news: Vec::new() }
        }
        /// Reports until one fits.
        fn until(&mut self, what: &str, fits: impl Fn(&Report, &[News]) -> bool) -> &Report {
            let end = Instant::now() + Duration::from_secs(25);
            while !fits(&self.last, &self.news) {
                match self.rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
                    Ok(r) => {
                        self.news.extend(r.news.iter().cloned());
                        self.last = r;
                    }
                    Err(_) => panic!("{what}: {:?}, {:?}", self.last.today, self.news),
                }
            }
            &self.last
        }
        fn news(&mut self, n: usize) -> News {
            self.until("news", |_, all| all.len() >= n);
            self.news[n - 1].clone()
        }
    }
    impl Drop for Running {
        fn drop(&mut self) {
            unsafe { SetEvent(self.shared.stop.0).unwrap() };
            let _ = self.thread.take().unwrap().join();
        }
    }
    fn l(added: u64, removed: u64) -> Lines {
        Lines { added, removed }
    }

    #[test]
    fn a_day_has_one_beginning() {
        // Every hour of a year, so also the days the clocks change.
        let first = midnight_before(1_798_546_013);
        for now in (0..366 * 24).map(|h| first + h * 3600 + 1799) {
            let (day, at) = (midnight_before(now), crate::clock::local_at(now));
            let there = crate::clock::local_at(day);
            assert_eq!((there.year, there.month, there.day), (at.year, at.month, at.day), "{now}");
            assert!(day <= now && midnight_before(day) == day, "{now}");
            assert_ne!(crate::clock::local_at(day - 1).day, at.day, "{now}");
        }
    }

    #[test]
    fn a_day_with_a_real_git() {
        let Some(g) = git() else { return };
        let t = Temp::new("day");
        t.repo("app");
        let mut w = Running::start(&t, t.choice(&["app"]), Some(g.clone()), None);
        // What was there before is counted, without a picture.
        w.until("the start", |r, _| r.today == Today { commits: 1, pushes: 1, pulls: 0, lines: l(1, 0) });
        assert!(w.news.is_empty());
        assert_eq!(w.last.repos.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["app"]);

        // A commit: its lines; the working folder has none left over.
        t.commit("app", "second", 12);
        assert_eq!(w.news(1), News { what: What::Commit, repo: "app".into(), commits: Some(1), lines: Some(l(12, 0)) });
        w.until("a commit", |r, _| r.today.commits == 2 && r.today.lines == l(13, 0));
        t.git("app", &["commit", "--amend", "-m", "again"]);
        assert_eq!(w.news(2).what, What::Amend);
        assert_eq!(w.last.today.commits, 2);

        // Two branches in one push are one push, its commits counted once.
        t.commit("app", "third", 2);
        t.git("app", &["branch", "other"]);
        t.git("app", &["push", "origin", "main", "other"]);
        assert_eq!(w.news(4), News { what: What::Push, repo: "app".into(), commits: Some(2), lines: None });
        w.until("a push", |r, _| r.today.pushes == 2);

        // A new branch with one commit no other branch there has.
        t.git("app", &["switch", "-c", "topic"]);
        t.commit("app", "fourth", 1);
        // (Two pushes within one second could be one.)
        std::thread::sleep(Duration::from_millis(1100));
        t.git("app", &["push", "origin", "topic"]);
        assert_eq!((w.news(6).what, w.news(6).commits), (What::Push, Some(1)));

        // Someone else pushes; pulling it is no commit of ours.
        t.git("app", &["switch", "main"]);
        t.git(".", &["clone", "origin.git", "theirs"]);
        t.commit("theirs", "a", 5);
        t.commit("theirs", "b", 5);
        t.git("theirs", &["push"]);
        t.git("app", &["pull"]);
        assert_eq!(w.news(7), News { what: What::Pull, repo: "app".into(), commits: Some(2), lines: None });
        let before = w.until("a pull", |r, _| r.today.pulls == 1).today;
        assert_eq!((before.commits, before.pushes), (4, 3));

        // Up to date: nothing happened, and a fetch isn't a pull.
        t.git("app", &["pull"]);
        t.git("app", &["fetch"]);
        // A working folder of its own; the commit there counts for the project.
        t.git("app", &["worktree", "add", "-b", "side", "../side"]);
        t.commit("side", "fifth", 3);
        let n = w.news(8);
        assert_eq!((n.what, n.repo.as_str(), n.lines), (What::Commit, "app", Some(l(3, 0))));
        // Taken along by another working folder: the same commit still.
        t.git("app", &["merge", "side"]);
        t.git("app", &["cherry-pick", "topic"]);
        w.news(9);
        assert_eq!(w.last.today.commits, 6);
        // A rebase makes no commits.
        t.git("side", &["rebase", "main"]);
        // Nothing holds the folders: Git can take one away, and it still counts.
        t.git("app", &["worktree", "remove", "../side"]);
        std::fs::rename(t.path("app"), t.path("moved")).unwrap();
        std::fs::rename(t.path("moved"), t.path("app")).unwrap();
        std::thread::sleep(Duration::from_millis(600));
        let today = w.until("the end", |r, _| r.today.lines == l(20, 0)).today;
        assert_eq!((today.commits, w.news.len()), (6, 9), "{:?}", w.news);
        drop(w);

        // Started again: the same day, no pictures.
        let mut w = Running::start(&t, t.choice(&["app"]), Some(g.clone()), None);
        w.until("after a restart", |r, _| r.today == today);
        assert!(w.news.is_empty());
        drop(w);
        // Even with its journals gone.
        std::fs::remove_dir_all(t.path(r"app\.git\logs")).unwrap();
        let mut w = Running::start(&t, t.choice(&["app"]), Some(g), None);
        w.until("without journals", |r, _| r.today == today);
        drop(w);
        // Taken off the list: no longer counted.
        let mut c = t.choice(&[]);
        c.removed = vec![t.path("app").to_string_lossy().into_owned()];
        let mut w = Running::start(&t, c, None, None);
        assert!(!w.until("taken off", |r, _| r.no_git).today.any());
    }

    #[test]
    fn lines_not_committed_yet_are_todays_and_only_todays() {
        let Some(g) = git() else { return };
        let t = Temp::new("lines");
        t.repo("app");
        t.commit("app", "old", 4);
        // Changed long ago, and left so.
        t.write("app/old", 90);
        let long_ago = SystemTime::now() - Duration::from_secs(3 * 86_400);
        std::fs::File::options().write(true).open(t.path(r"app\old")).unwrap().set_modified(long_ago).unwrap();
        std::fs::write(t.path(r"app\pic.bin"), [0u8; 500]).unwrap();
        std::fs::write(t.path(r"app\.gitignore"), "build\n").unwrap();
        std::fs::create_dir(t.path(r"app\build")).unwrap();
        t.write("app/build/x", 700);
        // A filter that would leave a trace if it ran.
        std::fs::write(t.path(r"app\.gitattributes"), "* filter=bad\n").unwrap();
        t.git("app", &["config", "filter.bad.clean", "touch ../ran; cat"]);
        t.git("app", &["config", "filter.bad.required", "true"]);
        let index = std::fs::read(t.path(r"app\.git\index")).unwrap();

        let mut w = Running::start(&t, t.choice(&["app"]), Some(g), None);
        // Two commits (1 + 4), .gitignore and .gitattributes.
        w.until("the start", |r, _| r.today.lines == l(7, 0));
        t.write("app/first", 3);
        w.until("an edit", |r, _| r.today.lines == l(9, 0));
        assert!(!t.path("ran").exists(), "a filter of the repository ran");
        assert_eq!(std::fs::read(t.path(r"app\.git\index")).unwrap(), index, "Git's index was written");
        // Committed: the same lines, never twice.
        t.git("app", &["-c", "filter.bad.clean=cat", "commit", "-m", "x", "first"]);
        w.news(1);
        w.until("a commit", |r, _| r.today.commits == 3 && r.today.lines == l(9, 0));
        while let Ok(r) = w.rx.recv_timeout(Duration::from_millis(1500)) {
            assert_eq!(r.today.lines, l(9, 0));
        }
        // Someone else's work brought in: shown, not counted.
        t.git("app", &["-c", "filter.bad.clean=cat", "commit", "--allow-empty", "--author", "Two <two@example.com>", "-m", "theirs"]);
        w.news(2);
        assert_eq!(w.last.today.commits, 3);
        // Taken back.
        t.git("app", &["reset", "--soft", "HEAD~2"]);
        w.until("a reset", |r, _| r.today.commits == 2 && r.today.lines == l(9, 0));
    }

    #[test]
    fn without_git_things_still_happen() {
        if git().is_none() {
            return;
        }
        let t = Temp::new("bare");
        t.repo("app");
        let mut w = Running::start(&t, t.choice(&["app"]), None, None);
        w.until("the start", |r, _| r.today.commits == 1 && r.no_git);
        t.commit("app", "a", 2);
        assert_eq!(w.news(1), News { what: What::Commit, repo: "app".into(), commits: Some(1), lines: None });
        t.commit("app", "b", 2);
        t.git("app", &["push"]);
        assert_eq!((w.news(3).what, w.news(3).commits), (What::Push, Some(2)));
    }

    #[test]
    fn projects_are_found_in_the_tools_logs() {
        if git().is_none() {
            return;
        }
        let t = Temp::new("found");
        t.repo("app");
        std::fs::create_dir_all(t.path(r"app\src\deep")).unwrap();
        std::fs::create_dir_all(t.path(r"claude\projects\p")).unwrap();
        std::fs::create_dir_all(t.path(r"codex\sessions")).unwrap();
        let mut w = Watcher::new(Choice::default(), Some(Roots::at(&t.path("claude"), &t.path("codex"))), t.path("store.json"), None);
        w.temp = None;
        assert!(!w.read_logs(None));
        let row = |p: &str| format!("{}\n", serde_json::json!({"type": "user", "cwd": t.path(p)}));
        let log = long(&t.path(r"claude\projects\p\s.jsonl"));
        std::fs::write(&log, row("claude") + &row(r"app\src\deep")).unwrap();
        assert!(w.read_logs(Some([log.clone()].into())));
        assert_eq!(w.followed(), [Followed { name: "app".into(), path: t.path("app").to_string_lossy().into_owned() }]);
        // Once is enough; one that was taken off stays off.
        assert!(!w.read_logs(None));
        let mut w = Watcher::new(Choice { removed: vec![t.path("app").to_string_lossy().to_uppercase()], ..Default::default() }, w.roots.take(), t.path("store.json"), None);
        w.temp = None;
        assert!(!w.read_logs(None) && w.repos.is_empty());
        // A folder of projects brings them all.
        let mut w = Watcher::new(Choice::default(), None, t.path("store.json"), None);
        assert!(w.add(&t.0));
        assert_eq!(w.followed().len(), 2, "app and origin.git");
    }

    #[test]
    fn a_journal_is_read_on_and_after_it_was_cut() {
        let t = Temp::new("journal");
        let p = t.path("HEAD");
        let row = |n: u32, at: i64| format!("{:040x} {:040x} A <a@b> {at} +0000\tcommit: x\n", n, n + 1);
        let old: String = (0..2000).map(|n| row(n, 100)).collect();
        std::fs::write(&p, old.clone() + &row(5000, 900) + "0000").unwrap();
        let mut j = Journal::default();
        assert_eq!(j.read(&p, 500).len(), 1);
        assert_eq!(j.read(&p, 500).len(), 0);
        // The half row is whole now.
        std::fs::write(&p, old + &row(5000, 900) + &row(5001, 901)).unwrap();
        assert_eq!(j.read(&p, 500).iter().map(|e| e.at).collect::<Vec<_>>(), [901]);
        std::fs::write(&p, row(5001, 901) + &row(5002, 902)).unwrap();
        assert_eq!(j.read(&p, 500).len(), 2, "rewritten: all of the day");
        std::fs::write(&p, "").unwrap();
        assert_eq!(j.read(&p, 500).len(), 0);
        std::fs::remove_file(&p).unwrap();
        assert_eq!(j.read(&p, 500).len(), 0);
    }

    /// What the watcher costs: at the start, at rest, and while a build
    /// writes thousands of files. With NOTCHERA_CODE_LIVE on this PC's own
    /// projects (read only); prints numbers, nothing else of them.
    #[test]
    #[ignore = "a measurement"]
    fn cost() {
        use windows::Win32::System::WindowsProgramming::QueryThreadCycleTime;
        let Some(g) = git() else { return };
        let t = Temp::new("cost");
        t.repo("app");
        std::fs::create_dir(t.path(r"app\target")).unwrap();
        let live = std::env::var_os("NOTCHERA_CODE_LIVE").is_some();
        let shared = Shared::new().unwrap();
        let (theirs, choice, store) = (shared.clone(), t.choice(&["app"]), t.path("store.json"));
        let (tx, rx) = channel();
        let (id, their_id) = channel();
        let t0 = Instant::now();
        let thread = std::thread::spawn(move || {
            let _ = id.send(unsafe { windows::Win32::System::Threading::GetCurrentThreadId() });
            let mut w = Watcher::new(choice, live.then(Roots::here), store, Some(g));
            w.temp = w.temp.filter(|_| live);
            w.run(&theirs, |r| {
                let _ = tx.send(r);
            })
        });
        let handle = unsafe { windows::Win32::System::Threading::OpenThread(windows::Win32::System::Threading::THREAD_QUERY_LIMITED_INFORMATION, false, their_id.recv().unwrap()) }.unwrap();
        let handle = Handle(handle);
        let cycles = || {
            let mut c = 0;
            let _ = unsafe { QueryThreadCycleTime(handle.0, &mut c) };
            c as f64 / 1e6
        };
        let first = rx.recv_timeout(Duration::from_secs(60)).unwrap();
        println!("first report after {:.2} s: {} repositories, {:?}; {:.0} M cycles", t0.elapsed().as_secs_f64(), first.repos.len(), first.today, cycles());
        std::thread::sleep(Duration::from_secs(20));
        let last = rx.try_iter().last();
        println!("after 20 s: {:?}; {:.0} M cycles", last.map(|r| (r.repos.len(), r.today)), cycles());
        let (a, at) = (cycles(), Instant::now());
        std::thread::sleep(Duration::from_secs(10));
        println!("at rest {:.0} s: {:.3} M cycles", at.elapsed().as_secs_f64(), cycles() - a);
        let (a, at) = (cycles(), Instant::now());
        for n in 0..20_000 {
            std::fs::write(t.path(&format!(r"app\target\file-with-a-long-name-{n}")), "x").unwrap();
        }
        println!("20000 files in {:.1} s: {:.1} M cycles", at.elapsed().as_secs_f64(), cycles() - a);
        unsafe { SetEvent(shared.stop.0).unwrap() };
        thread.join().unwrap();
    }

    #[test]
    fn what_a_changed_file_means() {
        for (p, inside, want) in [
            (r".git\logs\HEAD", false, Part::Journal),
            (r".git\logs\refs\remotes\origin\main", false, Part::Journal),
            (r".git\worktrees\x\logs\HEAD", false, Part::Journal),
            (r".git\logs\refs\heads\main", false, Part::Noise),
            (r".git\index", false, Part::Noise),
            (r"logs\HEAD", true, Part::Journal),
            (r"logs\HEAD", false, Part::Work),
            (r"src\a.rs", false, Part::Work),
            (r"target\debug\a", false, Part::Noise),
            (r"web\node_modules\a\b.js", false, Part::Noise),
        ] {
            assert!(part(Path::new(p), inside) == want, "{p}");
        }
    }
}
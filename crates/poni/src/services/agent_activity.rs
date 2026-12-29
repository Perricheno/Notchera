//! Who is working now: follows the logs Claude Code and Codex write anyway
//! and tells the island what `poni_core::agent_activity` makes of them.
//! Nothing of theirs is changed, locked or sent anywhere, no text is kept,
//! and nothing of it goes into Notchera's log.
//!
//! One thread, there only while the mark is switched on and somebody is at
//! the PC ([`AgentWatch`] ends it). It sleeps until Windows reports a change
//! in the tools' folders or the end of one of their processes, then reads
//! what was added to the files named. The one thing it polls: a log that a
//! program keeps open ([`POLL`]).
//!
//! While the AI page is open it also tells what each agent is doing
//! ([`live`]): asked for by [`AgentWatch::detail`], forgotten when the page
//! closes.

#[path = "agent_live.rs"]
mod live;

use crate::events::{AppEvent, EventSink};
use poni_core::agent_activity::{codex_thread, marks, running, Agent, Follow, Kind, Live, Marks, Running, Session, TOOL_SILENCE_S};
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, BOOL, FILETIME, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadDirectoryChangesW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_FILE_NAME,
    FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
use windows::Win32::System::Threading::{
    CreateEventW, GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, SetEvent, WaitForMultipleObjects, WaitForSingleObject, INFINITE,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

/// Changes come in bursts (a row, its file's time, the next row): they are
/// read together, this long after the first.
const GATHER: Duration = Duration::from_millis(120);
/// Windows reports nothing for a file that its writer keeps open, however
/// much it adds. Codex does that at times, so while it runs, the size of its
/// newest logs is looked at this often. Short enough to look prompt.
const POLL: Duration = Duration::from_secs(3);
/// The same while the AI page shows what the agents do.
const POLL_LIVE: Duration = Duration::from_millis(500);
/// How many of them.
const POLLED: usize = 8;
/// The list of processes is not taken more often than this.
const PROCESSES_EVERY: Duration = Duration::from_secs(2);
/// A log that couldn't be opened (a virus scanner has it) is tried again.
const RETRY: Duration = Duration::from_millis(500);
const RETRIES: u8 = 4;
/// Processes watched for their end (Windows waits for 64 things at most).
const MOST_PROCESSES: usize = 48;
/// Windows' buffer for the names of changed files.
const NAMES: usize = 64 * 1024;

/// A Windows handle, closed when dropped.
struct Handle(HANDLE);
// Kernel objects: any thread may signal and wait for them.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// The watcher's thread; dropping this ends it.
pub struct AgentWatch(Arc<Handle>, Arc<live::Ask>);

impl Drop for AgentWatch {
    fn drop(&mut self) {
        unsafe {
            let _ = SetEvent(self.0 .0);
        }
    }
}

impl AgentWatch {
    /// `generation` comes back with every report, so what a thread that is
    /// ending still says can be told apart.
    pub fn start(generation: u32, sink: EventSink) -> Option<Self> {
        let stop = Arc::new(Handle(unsafe { CreateEventW(None, true, false, None).ok()? }));
        let ask = Arc::new(live::Ask::new()?);
        let (theirs, asked) = (stop.clone(), ask.clone());
        let send = move |r| {
            sink.send(match r {
                live::Report::Marks(m, _) => AppEvent::Agents(generation, m),
                live::Report::Panels(p) => AppEvent::AgentLive(generation, p),
            })
        };
        std::thread::Builder::new().name("agent-activity".into()).spawn(move || Watcher::new(Roots::here()).follow(&theirs, &asked, send)).ok()?;
        Some(Self(stop, ask))
    }

    /// Tell what each agent does (the AI page is open), or stop and forget it.
    pub fn detail(&self, on: bool) {
        self.1.set(on);
    }
}

/// The folders the tools write to.
struct Roots {
    projects: PathBuf,
    running: PathBuf,
    codex: PathBuf,
}

impl Roots {
    fn here() -> Self {
        let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default();
        let or_home = |var: &str, name: &str| std::env::var_os(var).filter(|v| !v.is_empty()).map_or_else(|| home.join(name), PathBuf::from);
        Self::at(&or_home("CLAUDE_CONFIG_DIR", ".claude"), &or_home("CODEX_HOME", ".codex"))
    }
    fn at(claude: &Path, codex: &Path) -> Self {
        let (claude, codex) = (long(claude), long(codex));
        Self { projects: claude.join("projects"), running: claude.join("sessions"), codex: codex.join("sessions") }
    }
}

/// `p` in the form Windows takes at any length (`\\?\C:\...`): Claude Code
/// names a project's folder after its whole path, so its logs easily pass
/// the 260 characters where plain paths end, and are silently missing there.
fn long(p: &Path) -> PathBuf {
    // Absolute, and with backslashes only: Windows changes nothing in this form.
    let p = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let s = p.as_os_str().to_string_lossy();
    if s.starts_with(r"\\?\") || s.starts_with(r"\\.\") {
        return p;
    }
    let mut out = OsString::from(if s.starts_with(r"\\") { r"\\?\UNC\" } else { r"\\?\" });
    if s.starts_with(r"\\") {
        out.push(OsString::from_wide(&p.as_os_str().encode_wide().skip(2).collect::<Vec<_>>()));
    } else {
        out.push(&p);
    }
    out.into()
}

fn now() -> f64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

// ------------------------------------------------------------------- folders

/// Windows' notices about one folder.
struct Folder {
    path: PathBuf,
    deep: bool,
    dir: Handle,
    event: Handle,
    // Both are written by Windows while a request is out: they stay put.
    io: Box<OVERLAPPED>,
    names: Box<[u32]>,
}

impl Folder {
    fn open(path: &Path, deep: bool) -> Option<Self> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let dir = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                FILE_LIST_DIRECTORY.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                None,
            )
        };
        let dir = Handle(dir.ok()?);
        let event = Handle(unsafe { CreateEventW(None, true, false, None).ok()? });
        let io = Box::new(OVERLAPPED { hEvent: event.0, ..Default::default() });
        let mut f = Self { path: path.to_path_buf(), deep, dir, event, io, names: vec![0u32; NAMES / 4].into_boxed_slice() };
        f.arm().then_some(f)
    }

    fn arm(&mut self) -> bool {
        let what = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE;
        unsafe { ReadDirectoryChangesW(self.dir.0, self.names.as_mut_ptr().cast(), NAMES as u32, BOOL::from(self.deep), what, None, Some(&mut *self.io), None) }.is_ok()
    }

    /// The files that changed, `Err(false)` when there were too many to name
    /// and `Err(true)` when the folder is gone.
    fn changed(&mut self) -> Result<Vec<PathBuf>, bool> {
        let mut bytes = 0;
        let got = unsafe { GetOverlappedResult(self.dir.0, &*self.io, &mut bytes, false) };
        let mut out = Vec::new();
        if got.is_ok() {
            // FILE_NOTIFY_INFORMATION: next entry's offset, action, the
            // name's length in bytes, the name.
            // (The last name can end halfway through a word.)
            let words = &self.names[..(bytes as usize).div_ceil(4).min(self.names.len())];
            let mut at = 0;
            while let Some(&[next, _, len]) = words.get(at..at + 3) {
                let name = words[at + 3..].iter().flat_map(|w| [*w as u16, (*w >> 16) as u16]).take(len as usize / 2).collect::<Vec<_>>();
                out.push(self.path.join(OsString::from_wide(&name)));
                if next == 0 {
                    break;
                }
                at += next as usize / 4;
            }
        }
        if got.is_err() || !self.arm() {
            return Err(true);
        }
        if out.is_empty() {
            return Err(false);
        }
        Ok(out)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        // Windows must be done with the buffer before it is freed.
        unsafe {
            if CancelIoEx(self.dir.0, Some(&*self.io)).is_ok() {
                let mut n = 0;
                let _ = GetOverlappedResult(self.dir.0, &*self.io, &mut n, true);
            }
        }
    }
}

// ----------------------------------------------------------------- processes

struct Process {
    handle: Handle,
    pid: u32,
    /// Its start in 100 ns ticks since 1601.
    started: u64,
}

impl Process {
    fn open(pid: u32) -> Option<Self> {
        let handle = Handle(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, false, pid).ok()? });
        let (mut start, mut a, mut b, mut c) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        unsafe { GetProcessTimes(handle.0, &mut start, &mut a, &mut b, &mut c).ok()? };
        let started = u64::from(start.dwHighDateTime) << 32 | u64::from(start.dwLowDateTime);
        Some(Self { handle, pid, started }).filter(Self::runs)
    }
    fn runs(&self) -> bool {
        unsafe { WaitForSingleObject(self.handle.0, 0) == WAIT_TIMEOUT }
    }
    fn unix_start(&self) -> f64 {
        self.started as f64 / 1e7 - 11_644_473_600.0
    }
    /// The Claude desktop app's own processes share Claude Code's name but
    /// are not it (the Claude Code it runs is a program of its own elsewhere).
    fn is_claude_app(&self) -> bool {
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        if unsafe { QueryFullProcessImageNameW(self.handle.0, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n) }.is_err() {
            return true;
        }
        let path = String::from_utf16_lossy(&buf[..n as usize]).to_ascii_lowercase();
        path.contains(r"\windowsapps\") || path.contains(r"\anthropicclaude\")
    }
}

/// Every process called `claude.exe` or `codex.exe`: (whose, its id, its parent's).
fn listed() -> Vec<(Agent, u32, u32)> {
    let mut out = Vec::new();
    let Ok(snap) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else { return out };
    let snap = Handle(snap);
    let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    let mut more = unsafe { Process32FirstW(snap.0, &mut e) }.is_ok();
    while more {
        let n = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(e.szExeFile.len());
        let name = String::from_utf16_lossy(&e.szExeFile[..n]);
        for (agent, exe) in [(Agent::Claude, "claude.exe"), (Agent::Codex, "codex.exe")] {
            if name.eq_ignore_ascii_case(exe) {
                out.push((agent, e.th32ProcessID, e.th32ParentProcessID));
            }
        }
        more = unsafe { Process32NextW(snap.0, &mut e) }.is_ok();
    }
    out
}

// ------------------------------------------------------------------- watcher

struct Log {
    follow: Follow,
    agent: Agent,
    /// Claude's session or Codex's thread.
    session: String,
    sub: bool,
    len: u64,
    /// Its folder and name, while the AI page shows them.
    who: Option<live::Name>,
}

struct Watcher {
    roots: Roots,
    logs: HashMap<PathBuf, Log>,
    /// Codex's subagents: thread to the thread that started it.
    parents: HashMap<String, String>,
    /// Sessions Claude Code itself lists, with their live process.
    sessions: Vec<(Running, Process)>,
    /// The tools' other processes.
    others: Vec<(Agent, Process)>,
    processes_at: Option<Instant>,
    /// What the agents do is kept and told ([`live`]).
    detail: bool,
}

impl Watcher {
    fn new(roots: Roots) -> Self {
        Self { roots, logs: HashMap::new(), parents: HashMap::new(), sessions: Vec::new(), others: Vec::new(), processes_at: None, detail: false }
    }

    /// Watch until `stop` is set, telling `emit` whenever the marks change,
    /// with how long after the newest row was written (seconds), and, while
    /// `ask` wants it, whenever an agent does something else.
    fn follow(mut self, stop: &Handle, ask: &live::Ask, mut emit: impl FnMut(live::Report)) {
        // Folders first, then what is in them: nothing falls between.
        // One that isn't there yet (the tool was never used) is looked for
        // again the next time the watcher starts.
        let mut folders: Vec<Folder> =
            [(&self.roots.projects, true), (&self.roots.running, false), (&self.roots.codex, true)].into_iter().filter_map(|(p, deep)| Folder::open(p, deep)).collect();
        if folders.is_empty() {
            return;
        }
        self.read_sessions();
        self.read_processes();
        self.scan();

        let (mut dirty, mut tries) = (HashSet::<PathBuf>::new(), 0u8);
        let mut due: Option<Instant> = None;
        let mut polled = Instant::now();
        let mut shown = Marks::default();
        let mut wrote: Option<f64> = None;
        let mut told: Option<Vec<poni_core::agent_live::Panel>> = None;
        loop {
            if self.detail != ask.wanted() {
                self.set_detail(!self.detail);
                told = None;
            }
            let (m, mut next) = self.marks(now());
            if m != shown {
                shown = m;
                emit(live::Report::Marks(m, wrote.map(|w| now() - w)));
            }
            if self.detail {
                let (panels, until) = self.panels(now());
                next = [next, until].into_iter().flatten().reduce(f64::min);
                if told.as_ref() != Some(&panels) {
                    emit(live::Report::Panels(panels.clone()));
                    told = Some(panels);
                }
            }
            let poll = self.others.iter().any(|(a, _)| *a == Agent::Codex).then(|| polled + if self.detail { POLL_LIVE } else { POLL });
            let wake = [due, poll, next.map(|t| Instant::now() + Duration::from_secs_f64((t - now()).max(0.0) + 0.02))].into_iter().flatten().min();
            // (Rounded up: a wait ending a little early would come back at once, over and over.)
            let wait = wake.map_or(INFINITE, |t| t.saturating_duration_since(Instant::now()).as_millis().min(3_600_000) as u32 + 1);
            let processes = self.sessions.iter().map(|(_, p)| p).chain(self.others.iter().map(|(_, p)| p)).map(|p| p.handle.0).take(MOST_PROCESSES);
            let handles: Vec<HANDLE> = [stop.0, ask.event()].into_iter().chain(folders.iter().map(|f| f.event.0)).chain(processes).collect();
            let got = unsafe { WaitForMultipleObjects(&handles, false, wait) };
            let i = got.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
            if i == 0 || (got != WAIT_TIMEOUT && i >= handles.len()) {
                return;
            }
            // (The page opened or closed: the top of the loop sees to it.)
            if i == 1 {
                continue;
            }
            if got != WAIT_TIMEOUT && i > folders.len() + 1 {
                // A process ended: what it was doing ended with it.
                self.read_sessions();
                self.read_processes();
                continue;
            }
            if got != WAIT_TIMEOUT {
                match folders[i - 2].changed() {
                    Ok(paths) => dirty.extend(paths),
                    Err(false) => self.scan(),
                    Err(true) => {
                        folders.remove(i - 2);
                    }
                }
                due.get_or_insert(Instant::now() + GATHER);
            }
            let at = Instant::now();
            if poll.is_some_and(|t| at >= t) {
                polled = at;
                dirty.extend(self.grown());
                if !dirty.is_empty() {
                    due.get_or_insert(at);
                }
            }
            if due.is_some_and(|t| at >= t) {
                due = None;
                let mut again = HashSet::new();
                let mut listed = false;
                for path in dirty.drain() {
                    if path.parent() == Some(&self.roots.running) {
                        listed = true;
                    } else if !self.look(&path) {
                        again.insert(path);
                    } else if let Some(l) = self.logs.get(&path) {
                        wrote = Some(l.follow.track.last());
                        #[cfg(test)]
                        println!("read a row {:.2} s after its time", now() - l.follow.track.last());
                    }
                }
                if listed {
                    self.read_sessions();
                }
                tries = if again.is_empty() { 0 } else { tries + 1 };
                if tries > 0 && tries <= RETRIES {
                    dirty = again;
                    due = Some(at + RETRY);
                }
                self.find_writers();
            }
        }
    }

    /// Read what's new in one file; false to try again shortly.
    fn look(&mut self, path: &Path) -> bool {
        if path.extension() != Some(OsStr::new("jsonl")) {
            self.renamed(path);
            return true;
        }
        // Rust opens files shared for reading, writing and deleting: the
        // tools are never in the way of this, nor this of them.
        let mut f = match std::fs::File::open(path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.logs.remove(path);
                return true;
            }
            Err(_) => return false,
        };
        let Ok(len) = f.metadata().map(|m| m.len()) else { return false };
        if !self.logs.contains_key(path) {
            let Some(log) = self.log(path, &mut f) else { return true };
            self.logs.insert(path.to_path_buf(), log);
        }
        let Some(log) = self.logs.get_mut(path) else { return true };
        log.len = len;
        let read = log.follow.update(&mut f, len).is_ok();
        if self.detail && log.follow.feed.is_none() {
            let _ = log.follow.detail(&mut f);
        }
        read
    }

    /// Whose log `path` is. None for another file, or a Codex log whose
    /// first row isn't all there yet (its next change brings it back).
    fn log(&mut self, path: &Path, f: &mut std::fs::File) -> Option<Log> {
        let new = |kind, agent, session, sub| Some(Log { follow: Follow::new(kind), agent, session, sub, len: 0, who: None });
        if let Ok(rest) = path.strip_prefix(&self.roots.projects) {
            // <project>/<session>.jsonl, <project>/<session>/subagents/**/agent-*.jsonl
            let parts: Vec<_> = rest.iter().map(|p| p.to_string_lossy()).collect();
            return match parts.as_slice() {
                [_, file] => new(Kind::Claude, Agent::Claude, file.trim_end_matches(".jsonl").to_string(), false),
                [_, session, dir, .., file] if dir == "subagents" && file.starts_with("agent-") => new(Kind::ClaudeSub, Agent::Claude, session.to_string(), true),
                _ => None,
            };
        }
        path.strip_prefix(&self.roots.codex).ok()?;
        // The first row carries Codex's instructions too: tens of kilobytes.
        let mut head = Vec::new();
        f.take(1 << 20).read_to_end(&mut head).ok()?;
        let (thread, parent) = codex_thread(head.split(|b| *b == b'\n').next()?)?;
        let sub = parent.is_some();
        if let Some(p) = parent {
            self.parents.insert(thread.clone(), p);
        }
        new(Kind::Codex, Agent::Codex, thread, sub)
    }

    /// Everything written lately, once at the start (and when Windows had
    /// too many changes to name). An older turn wouldn't be believed anyway.
    fn scan(&mut self) {
        let mut found = Vec::new();
        for root in [&self.roots.projects, &self.roots.codex] {
            let mut all = Vec::new();
            logs_in(root, &mut all);
            all.sort_by_key(|(t, _)| std::cmp::Reverse(*t));
            // A log kept open has an old time in its folder: take Codex's
            // newest whatever their time.
            let keep = if *root == self.roots.codex { POLLED } else { 0 };
            let recent = |t: SystemTime| t.elapsed().map_or(true, |d| d.as_secs_f64() < TOOL_SILENCE_S);
            found.extend(all.into_iter().enumerate().filter(|(i, (t, _))| *i < keep || recent(*t)).map(|(_, (_, p))| p));
        }
        for p in found {
            self.look(&p);
        }
        self.find_writers();
    }

    /// Codex's newest logs that have grown since they were read ([`POLL`]).
    fn grown(&self) -> Vec<PathBuf> {
        let mut logs: Vec<_> = self.logs.iter().filter(|(_, l)| l.agent == Agent::Codex).collect();
        logs.sort_by(|a, b| b.1.follow.track.last().total_cmp(&a.1.follow.track.last()));
        // Asked of the open file: the folder's copy of its size is stale.
        let len = |p: &Path| std::fs::File::open(p).and_then(|f| f.metadata()).ok().map(|m| m.len());
        logs.into_iter().take(POLLED).filter(|(p, l)| len(p).is_some_and(|n| n != l.len)).map(|(p, _)| p.clone()).collect()
    }

    /// Claude Code's own list of what runs. Only its `<pid>.json` files: the
    /// others there are keys.
    fn read_sessions(&mut self) {
        self.sessions.clear();
        let Ok(dir) = std::fs::read_dir(&self.roots.running) else { return };
        for e in dir.flatten() {
            let path = e.path();
            let named = path.file_stem().and_then(OsStr::to_str).is_some_and(|s| s.parse::<u32>().is_ok());
            if !named || path.extension() != Some(OsStr::new("json")) {
                continue;
            }
            let Some(r) = std::fs::read(&path).ok().and_then(|b| running(&b)) else { continue };
            // A crash leaves the file: its process must run, and be the same one.
            let Some(p) = Process::open(r.pid) else { continue };
            if r.started.is_none_or(|s| s.abs_diff(p.started) < 10_000_000) {
                self.sessions.push((r, p));
            }
        }
    }

    fn read_processes(&mut self) {
        self.processes_at = Some(Instant::now());
        let own = |pid: u32| self.sessions.iter().any(|(_, p)| p.pid == pid);
        self.others = listed()
            .into_iter()
            // Claude Code starts helpers under its own name.
            .filter(|(a, pid, parent)| *a == Agent::Codex || !(own(*pid) || own(*parent)))
            .filter_map(|(a, pid, _)| Some((a, Process::open(pid)?)))
            .filter(|(a, p)| *a == Agent::Codex || !p.is_claude_app())
            .collect();
    }

    /// A log is written by a process not known yet: look for it.
    fn find_writers(&mut self) {
        let at = now();
        let missing = self.logs.values().any(|l| {
            let last = l.follow.track.last();
            at - last < 60.0
                && match self.live(l.agent, &l.session) {
                    Live::Own(_) => false,
                    Live::Tool(since) => since > last,
                    Live::Gone => true,
                }
        });
        if missing && self.processes_at.is_none_or(|t| t.elapsed() >= PROCESSES_EVERY) {
            self.read_sessions();
            self.read_processes();
        }
    }

    fn live(&self, agent: Agent, session: &str) -> Live {
        if agent == Agent::Claude {
            if let Some((r, _)) = self.sessions.iter().find(|(r, _)| r.session == session) {
                return Live::Own(r.status);
            }
        }
        self.others.iter().filter(|(a, _)| *a == agent).map(|(_, p)| p.unix_start()).reduce(f64::min).map_or(Live::Gone, Live::Tool)
    }

    /// The session a log counts for: a Codex subagent's is its parent's.
    fn root<'a>(&'a self, session: &'a str) -> &'a str {
        let mut s = session;
        // Bounded: a log can say anything, a circle too.
        for _ in 0..8 {
            match self.parents.get(s) {
                Some(p) => s = p,
                None => break,
            }
        }
        s
    }

    fn marks(&self, now: f64) -> (Marks, Option<f64>) {
        let mut by: HashMap<(Agent, &str), Session> = HashMap::new();
        for l in self.logs.values() {
            let id = if l.agent == Agent::Codex { self.root(&l.session) } else { l.session.as_str() };
            let s = by.entry((l.agent, id)).or_insert_with(|| Session { agent: l.agent, main: None, subs: Vec::new(), live: self.live(l.agent, id) });
            if l.sub {
                s.subs.push(&l.follow.track);
            } else {
                s.main = Some(&l.follow.track);
            }
        }
        for (r, _) in &self.sessions {
            by.entry((Agent::Claude, &r.session)).or_insert_with(|| Session { agent: Agent::Claude, main: None, subs: Vec::new(), live: Live::Own(r.status) });
        }
        marks(&by.into_values().collect::<Vec<_>>(), now)
    }
}

/// Every log under `dir` with the time in its folder entry. Links are not
/// followed.
fn logs_in(dir: &Path, out: &mut Vec<(SystemTime, PathBuf)>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let Ok(kind) = e.file_type() else { continue };
        let path = e.path();
        if kind.is_dir() {
            logs_in(&path, out);
        } else if kind.is_file() && path.extension() == Some(OsStr::new("jsonl")) {
            if let Some(t) = e.metadata().ok().and_then(|m| m.modified().ok()) {
                out.push((t, path));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use poni_core::agent_activity::{Mark, State};
    use std::io::Write;
    use std::sync::mpsc::{channel, Receiver};

    /// Folders of the test's own, gone when it ends.
    struct Temp(PathBuf);
    impl Temp {
        fn new(name: &str) -> Self {
            let dir = long(&std::env::temp_dir().join(format!("notchera-agents-{name}-{}", std::process::id())));
            let _ = std::fs::remove_dir_all(&dir);
            for d in ["claude/projects", "claude/sessions", "codex/sessions"] {
                std::fs::create_dir_all(dir.join(d.replace('/', "\\"))).unwrap();
            }
            Self(dir)
        }
        fn roots(&self) -> Roots {
            Roots::at(&self.0.join("claude"), &self.0.join("codex"))
        }
        /// This test's own process, listed as a Claude Code session.
        fn list(&self, session: &str, status: &str) {
            let p = Process::open(std::process::id()).unwrap();
            let json = format!(r#"{{"pid":{},"sessionId":"{session}","procStart":"{}","status":"{status}"}}"#, p.pid, p.started);
            std::fs::write(self.roots().running.join(format!("{}.json", p.pid)), json).unwrap();
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn stamp(at: f64) -> String {
        let (y, m, d) = poni_core::datetime::civil_from_days((at / 86_400.0) as i64);
        let s = at % 86_400.0;
        format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:06.3}Z", (s / 3600.0) as u32, (s / 60.0) as u32 % 60, s % 60.0)
    }
    fn prompt() -> String {
        format!("{{\"type\":\"user\",\"timestamp\":\"{}\",\"message\":{{\"content\":\"sample\"}}}}\n", stamp(now()))
    }
    fn end() -> String {
        format!("{{\"type\":\"assistant\",\"timestamp\":\"{}\",\"message\":{{\"stop_reason\":\"end_turn\",\"content\":[]}}}}\n", stamp(now()))
    }
    const WORKING: Option<Mark> = Some(Mark { state: State::Working, count: 1 });

    struct Running(Arc<Handle>, Receiver<Marks>, Option<std::thread::JoinHandle<()>>);
    impl Running {
        fn start(roots: Roots) -> Self {
            let stop = Arc::new(Handle(unsafe { CreateEventW(None, true, false, None).unwrap() }));
            let (theirs, (tx, rx)) = (stop.clone(), channel());
            let t = std::thread::spawn(move || {
                Watcher::new(roots).follow(&theirs, &live::Ask::new().unwrap(), |r| {
                    if let live::Report::Marks(m, _) = r {
                        let _ = tx.send(m);
                    }
                })
            });
            Self(stop, rx, Some(t))
        }
        fn next(&self) -> Option<Mark> {
            self.1.recv_timeout(Duration::from_secs(10)).expect("a report").claude
        }
    }
    impl Drop for Running {
        fn drop(&mut self) {
            unsafe { SetEvent(self.0 .0).unwrap() };
            let _ = self.2.take().unwrap().join();
        }
    }

    #[test]
    fn any_path_becomes_a_long_one() {
        assert_eq!(long(Path::new(r"C:\Users\x/.claude")), Path::new(r"\\?\C:\Users\x\.claude"));
        assert_eq!(long(Path::new(r"\\server\share\a")), Path::new(r"\\?\UNC\server\share\a"));
        assert_eq!(long(Path::new(r"\\?\C:\a")), Path::new(r"\\?\C:\a"));
    }

    #[test]
    fn a_session_past_260_characters_is_seen_from_start_to_end() {
        let t = Temp::new("long");
        let project = t.roots().projects.join("p".repeat(200));
        let sub = project.join("session-a").join("subagents");
        std::fs::create_dir_all(&sub).unwrap();
        let log = project.join("session-a.jsonl");
        let agent = sub.join("agent-1.jsonl");
        assert!(agent.as_os_str().len() > 264, "{}", agent.as_os_str().len());
        std::fs::write(&log, prompt()).unwrap();
        // Found at the start, though its session says it is idle: a subagent.
        t.list("session-a", "idle");
        std::fs::write(&agent, prompt()).unwrap();
        let w = Running::start(t.roots());
        assert_eq!(w.next(), WORKING);
        // Then by Windows' notices.
        let mut f = std::fs::OpenOptions::new().append(true).open(&agent).unwrap();
        f.write_all(end().as_bytes()).unwrap();
        drop(f);
        assert_eq!(w.next(), None);
        let mut f = std::fs::OpenOptions::new().append(true).open(&log).unwrap();
        f.write_all(end().as_bytes()).unwrap();
        drop(f);
        assert_eq!(w.next().map(|m| m.state), Some(State::Finished));
        // The session's own word.
        t.list("session-a", "busy");
        assert_eq!(w.next(), WORKING);
        t.list("session-a", "waiting");
        assert_eq!(w.next().map(|m| m.state), Some(State::Waiting));
        // Closed: gone at once.
        std::fs::remove_file(t.roots().running.join(format!("{}.json", std::process::id()))).unwrap();
        assert_ne!(w.next(), WORKING);
    }

    #[test]
    fn a_changed_files_name_arrives_whole_whatever_its_length() {
        let t = Temp::new("names");
        let dir = t.roots().projects;
        let mut f = Folder::open(&dir, true).unwrap();
        for name in ["a.jsonl", "ab.jsonl", "abc.jsonl", "abcd.jsonl"] {
            std::fs::write(dir.join(name), "x").unwrap();
            assert_eq!(unsafe { WaitForSingleObject(f.event.0, 5000) }, WAIT_OBJECT_0);
            // Every notice of this file, the late ones too.
            while unsafe { WaitForSingleObject(f.event.0, 200) } == WAIT_OBJECT_0 {
                let got = f.changed().unwrap();
                assert!(got.iter().all(|p| *p == dir.join(name)), "{name}: {got:?}");
            }
        }
    }

    #[test]
    fn a_session_whose_process_is_gone_is_not_working() {
        let t = Temp::new("crash");
        // Its file is left behind, naming a process that started at another time.
        let json = format!(r#"{{"pid":{},"sessionId":"s","procStart":"1","status":"busy"}}"#, std::process::id());
        std::fs::write(t.roots().running.join(format!("{}.json", std::process::id())), json).unwrap();
        let mut w = Watcher::new(t.roots());
        w.read_sessions();
        assert_eq!(w.marks(now()).0, Marks::default());
    }

    #[test]
    fn a_codex_log_kept_open_is_seen_to_grow() {
        let t = Temp::new("open");
        let day = t.roots().codex.join("2026");
        std::fs::create_dir_all(&day).unwrap();
        let path = day.join("rollout-1.jsonl");
        let mut f = std::fs::File::create(&path).unwrap();
        let row = |kind: &str, payload: &str| format!("{{\"timestamp\":\"{}\",\"type\":\"{kind}\",\"payload\":{payload}}}\n", stamp(now()));
        f.write_all(row("session_meta", "{\"id\":\"a\"}").as_bytes()).unwrap();
        let mut w = Watcher::new(t.roots());
        w.scan();
        assert!(w.grown().is_empty());
        f.write_all(row("event_msg", "{\"type\":\"task_started\"}").as_bytes()).unwrap();
        assert_eq!(w.grown(), [path.clone()]);
        assert!(w.look(&path) && w.grown().is_empty());
        w.others = vec![(Agent::Codex, Process::open(std::process::id()).unwrap())];
        assert_eq!(w.marks(now()).0.codex, WORKING);
        // A subagent's thread is its parent's session.
        let sub = day.join("rollout-2.jsonl");
        std::fs::write(&sub, row("session_meta", "{\"id\":\"b\",\"parent_thread_id\":\"a\"}") + &row("event_msg", "{\"type\":\"task_started\"}")).unwrap();
        w.look(&sub);
        assert_eq!(w.marks(now()).0.codex, WORKING);
        // Archived (moved away): forgotten.
        drop(f);
        std::fs::remove_file(&path).unwrap();
        w.look(&path);
        assert_eq!(w.logs.len(), 1);
    }

    fn call(id: &str, tool: &str, input: &str) -> String {
        format!("{{\"type\":\"assistant\",\"timestamp\":\"{}\",\"cwd\":\"C:\\\\code\\\\kite\",\"message\":{{\"content\":[{{\"type\":\"tool_use\",\"id\":\"{id}\",\"name\":\"{tool}\",\"input\":{input}}}]}}}}\n", stamp(now()))
    }

    #[test]
    fn what_the_agents_do_is_told_only_while_asked_for() {
        use poni_core::agent_live::{Act, Mood};
        let t = Temp::new("live");
        let project = t.roots().projects.join("p");
        let subs = project.join("s").join("subagents");
        std::fs::create_dir_all(&subs).unwrap();
        let log = project.join("s.jsonl");
        std::fs::write(&log, prompt() + &call("a", "Read", r#"{"file_path":"C:\\code\\kite\\mail.rs"}"#)).unwrap();
        std::fs::write(subs.join("agent-1.meta.json"), r#"{"agentType":"Explore","description":"Find the parser"}"#).unwrap();
        std::fs::write(subs.join("agent-1.jsonl"), prompt() + &call("b", "Bash", r#"{"command":"cargo test"}"#)).unwrap();
        t.list("s", "busy");
        let stop = Arc::new(Handle(unsafe { CreateEventW(None, true, false, None).unwrap() }));
        let ask = Arc::new(live::Ask::new().unwrap());
        let (tx, rx) = channel();
        let (theirs, asked, roots) = (stop.clone(), ask.clone(), t.roots());
        let thread = std::thread::spawn(move || {
            Watcher::new(roots).follow(&theirs, &asked, |r| {
                if let live::Report::Panels(p) = r {
                    let _ = tx.send(p);
                }
            })
        });
        // Not asked: nothing of it is told.
        assert!(rx.recv_timeout(Duration::from_millis(400)).is_err());
        ask.set(true);
        let p = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!((p.len(), p[0].name.as_str(), p[0].mood, p[0].now[0].what.as_str()), (1, "kite", Mood::Working, "mail.rs"));
        let sub = &p[0].subs[0];
        assert_eq!((sub.name.as_str(), sub.about.as_str(), sub.now[0].act, sub.now[0].what.as_str()), ("Explore", "Find the parser", Act::Run, "cargo test"));
        // Something new, soon after it is written.
        let at = Instant::now();
        std::fs::OpenOptions::new().append(true).open(&log).unwrap().write_all(call("c", "Edit", r#"{"file_path":"/x/app.rs","old_string":"a","new_string":"b"}"#).as_bytes()).unwrap();
        let p = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(p[0].now.len(), 2);
        assert!(at.elapsed() < Duration::from_secs(2), "{:?}", at.elapsed());
        // Its own file says the subagent is done.
        std::fs::write(subs.join("agent-1.meta.json"), r#"{"agentType":"Explore","description":"Find the parser","finished":true}"#).unwrap();
        let p = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(p[0].subs[0].mood, Mood::Finished(_)));
        // The page closed: silence again.
        ask.set(false);
        std::thread::sleep(Duration::from_millis(300));
        while rx.try_recv().is_ok() {}
        std::fs::OpenOptions::new().append(true).open(&log).unwrap().write_all(call("d", "Glob", "{}").as_bytes()).unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(600)).is_err());
        unsafe { SetEvent(stop.0).unwrap() };
        thread.join().unwrap();
    }

    /// The real logs as the AI page would show them, for NOTCHERA_AGENTS_S
    /// seconds: prints kinds of actions, counts, delays and the thread's
    /// cost, never a name or a word of theirs.
    #[test]
    #[ignore = "reads this PC's own logs"]
    fn live_page() {
        use poni_core::agent_live::Panel;
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::System::WindowsProgramming::QueryThreadCycleTime;
        let secs = std::env::var("NOTCHERA_AGENTS_S").ok().and_then(|s| s.parse().ok()).unwrap_or(20);
        let half = Duration::from_secs(secs);
        let stop = Arc::new(Handle(unsafe { CreateEventW(None, true, false, None).unwrap() }));
        let ask = Arc::new(live::Ask::new().unwrap());
        let (theirs, asked) = (stop.clone(), ask.clone());
        let thread = std::thread::spawn(move || {
            // From an action's own time to its telling, and from the write
            // that told of it (the newest log's) to the same.
            let (mut opened, mut seen, mut late, mut wrote, mut reports) = (0.0, HashSet::new(), Vec::new(), Vec::new(), 0);
            let roots = Roots::here();
            Watcher::new(Roots::here()).follow(&theirs, &asked, |r| {
                let live::Report::Panels(p) = r else { return };
                let at = now();
                if opened == 0.0 {
                    opened = at;
                }
                reports += 1;
                let all: Vec<&Panel> = p.iter().flat_map(|p| std::iter::once(p).chain(&p.subs)).collect();
                let mut new = false;
                for s in all.iter().flat_map(|p| p.now.iter().chain(&p.done)).filter(|s| s.key > 100) {
                    let t = s.ended.unwrap_or(s.began);
                    if seen.insert((s.key, s.ended.is_some())) && t > opened {
                        late.push(at - t);
                        new = true;
                    }
                }
                if new {
                    let mut dirs = vec![roots.projects.clone()];
                    let mut newest = 0.0f64;
                    while let Some(d) = dirs.pop() {
                        for e in std::fs::read_dir(long(&d)).into_iter().flatten().flatten() {
                            let Ok(m) = e.metadata() else { continue };
                            if m.is_dir() {
                                dirs.push(e.path());
                            } else if e.path().extension().is_some_and(|x| x == "jsonl") {
                                newest = newest.max(m.modified().unwrap().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs_f64());
                            }
                        }
                    }
                    wrote.push(at - newest);
                }
                for p in &all {
                    let acts = |v: &[poni_core::agent_live::Step]| v.iter().map(|s| format!("{:?}/{:?}", s.act, s.how)).collect::<Vec<_>>().join(" ");
                    println!("  {:?} working {} subs {} now [{}] done [{}]", p.agent, p.mood.active(), p.subs.len(), acts(&p.now), acts(&p.done));
                }
                println!("--");
            });
            let told = |mut v: Vec<f64>| {
                v.sort_by(f64::total_cmp);
                let at = |q: f64| v.get(((v.len().max(1) - 1) as f64 * q) as usize).copied().unwrap_or(f64::NAN);
                format!("{} seen after median {:.2} s, 90% {:.2} s, worst {:.2} s", v.len(), at(0.5), at(0.9), at(1.0))
            };
            println!("{reports} reports; from the action: {}; from the write: {}", told(late), told(wrote));
        });
        let handle = HANDLE(thread.as_raw_handle());
        let cycles = || {
            let mut c = 0;
            unsafe { QueryThreadCycleTime(handle, &mut c).unwrap() };
            c
        };
        let settle = Duration::from_secs(2);
        std::thread::sleep(settle);
        let a = cycles();
        std::thread::sleep(half);
        let b = cycles();
        ask.set(true);
        std::thread::sleep(settle);
        let c = cycles();
        std::thread::sleep(half);
        let d = cycles();
        unsafe { SetEvent(stop.0).unwrap() };
        thread.join().unwrap();
        println!("cycles: start {a}, closed for {secs} s {}, opening {}, open for {secs} s {} (the test's own folder walks too)", b - a, c - b, d - c);
    }

    /// The real logs, read only, for NOTCHERA_AGENTS_S seconds: prints states,
    /// delays and the thread's cost, nothing of what the logs hold.
    #[test]
    #[ignore = "reads this PC's own logs"]
    fn live() {
        use windows::Win32::System::Threading::GetThreadTimes;
        use windows::Win32::System::WindowsProgramming::QueryThreadCycleTime;
        let secs = std::env::var("NOTCHERA_AGENTS_S").ok().and_then(|s| s.parse().ok()).unwrap_or(20);
        let stop = Arc::new(Handle(unsafe { CreateEventW(None, true, false, None).unwrap() }));
        let (theirs, t0) = (stop.clone(), Instant::now());
        let thread = std::thread::spawn(move || {
            let me = unsafe { windows::Win32::System::Threading::GetCurrentThread() };
            let cycles = || {
                let mut c = 0;
                let _ = unsafe { QueryThreadCycleTime(me, &mut c) };
                c
            };
            let mut first = 0;
            Watcher::new(Roots::here()).follow(&theirs, &live::Ask::new().unwrap(), |r| {
                let live::Report::Marks(m, delay) = r else { return };
                if first == 0 {
                    first = cycles();
                }
                println!("{:6.2} s: {m:?}, newest row {delay:.2?} s old", t0.elapsed().as_secs_f64());
            });
            let (mut a, mut b, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
            let _ = unsafe { GetThreadTimes(me, &mut a, &mut b, &mut k, &mut u) };
            println!("start {first} cycles, then {} cycles; kernel {} ms, user {} ms", cycles() - first, k.dwLowDateTime / 10_000, u.dwLowDateTime / 10_000);
        });
        std::thread::sleep(Duration::from_secs(secs));
        unsafe { SetEvent(stop.0).unwrap() };
        thread.join().unwrap();
    }
}

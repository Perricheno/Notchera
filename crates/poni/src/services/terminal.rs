//! The Terminal page's shell: PowerShell in a Windows pseudo console (ConPTY),
//! its screen kept by a `vt100` parser.
//!
//! Nothing starts until the page first asks ([`ensure_started`]). A reader
//! thread feeds the parser and asks for a frame ([`crate::events::wake_ui`]),
//! a writer thread sends input (so a stuck program can never freeze the
//! island), a waiter notices the shell exiting. All three sleep in the kernel
//! while nothing happens. The shell's whole process tree sits in a job that is
//! closed with it, and with poni.exe, so no shell is ever left behind.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows::Win32::Storage::FileSystem::{ReadFile, WriteFile};
use windows::Win32::System::Console::{ClosePseudoConsole, CreatePseudoConsole, ResizePseudoConsole, COORD, HPCON};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows::Win32::System::Pipes::CreatePipe;
use windows::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, GetExitCodeProcess, InitializeProcThreadAttributeList, ResumeThread,
    TerminateProcess, UpdateProcThreadAttribute, WaitForSingleObject, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT,
    EXTENDED_STARTUPINFO_PRESENT, INFINITE, LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_INFORMATION,
    PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, STARTF_USESTDHANDLES, STARTUPINFOEXW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE};

/// Lines kept above the screen.
const SCROLLBACK: usize = 3000;
/// A new grid size is applied once it has held this long.
const RESIZE_SETTLE_S: f64 = 0.15;
/// Largest paste.
const MAX_PASTE: usize = 256 * 1024;
/// Input waiting for a program that isn't reading it: no more than this.
const MAX_QUEUED: usize = 1024 * 1024;
/// How long a paste that would run lines waits to be pressed again, and how
/// long "input was dropped" shows.
const ASK_S: f64 = 4.0;

// ---------------------------------------------------------------- key encoding

/// The bytes a key press sends to the program, or `None` when the key is left
/// for `WM_CHAR` (ordinary typing, AltGr) or for Windows (Alt+F4).
pub fn encode_key(vk: u16, ctrl: bool, shift: bool, alt: bool, app_cursor: bool) -> Option<Vec<u8>> {
    let m = 1 + shift as u8 + 2 * alt as u8 + 4 * ctrl as u8;
    // CSI <letter> keys: arrows, Home, End.
    let letter = |c: char| {
        if m > 1 {
            format!("\x1b[1;{m}{c}")
        } else if app_cursor {
            format!("\x1bO{c}")
        } else {
            format!("\x1b[{c}")
        }
        .into_bytes()
    };
    // CSI <number> ~ keys.
    let tilde = |n: u8| if m > 1 { format!("\x1b[{n};{m}~") } else { format!("\x1b[{n}~") }.into_bytes();
    let is_letter = (u16::from(b'A')..=u16::from(b'Z')).contains(&vk);
    let is_digit = (u16::from(b'0')..=u16::from(b'9')).contains(&vk);
    let key = VIRTUAL_KEY(vk);
    Some(match key {
        VK_UP => letter('A'),
        VK_DOWN => letter('B'),
        VK_RIGHT => letter('C'),
        VK_LEFT => letter('D'),
        VK_HOME => letter('H'),
        VK_END => letter('F'),
        VK_INSERT => tilde(2),
        VK_DELETE => tilde(3),
        VK_PRIOR => tilde(5),
        VK_NEXT => tilde(6),
        VK_F4 if alt && !ctrl => return None,
        _ if (VK_F1.0..=VK_F4.0).contains(&vk) => {
            let c = (b'P' + (vk - VK_F1.0) as u8) as char;
            if m > 1 { format!("\x1b[1;{m}{c}") } else { format!("\x1bO{c}") }.into_bytes()
        }
        _ if (VK_F5.0..=VK_F12.0).contains(&vk) => tilde([15, 17, 18, 19, 20, 21, 23, 24][(vk - VK_F5.0) as usize]),
        VK_TAB if shift => b"\x1b[Z".to_vec(),
        VK_TAB => b"\t".to_vec(),
        // Shift+Enter (and Alt+Enter) is a new line in Claude Code.
        VK_RETURN if shift || alt => b"\x1b\r".to_vec(),
        VK_RETURN if ctrl => b"\n".to_vec(),
        VK_RETURN => b"\r".to_vec(),
        VK_BACK if ctrl => vec![0x08],
        VK_BACK if alt => b"\x1b\x7f".to_vec(),
        VK_BACK => vec![0x7f],
        VK_ESCAPE => vec![0x1b],
        VK_SPACE if ctrl && !alt => vec![0],
        // By key, not character, so Ctrl+C works in any keyboard layout.
        _ if is_letter && ctrl && !alt => vec![(vk - u16::from(b'A') + 1) as u8],
        // Alt+letter or digit: an Escape before the character.
        _ if alt && !ctrl && (is_letter || is_digit) => {
            let c = vk as u8;
            vec![0x1b, if shift { c } else { c.to_ascii_lowercase() }]
        }
        _ => return None,
    })
}

/// Pasted text as a terminal sends it: line breaks become Enter, wrapped in
/// bracketed-paste marks when the program asked for them.
pub fn encode_paste(text: &str, bracketed: bool) -> Vec<u8> {
    let mut t = text.replace("\r\n", "\r").replace('\n', "\r");
    // Nothing pasted may end the bracket early or smuggle in control keys.
    t.retain(|c| !c.is_control() || c == '\r' || c == '\t');
    if bracketed {
        format!("\x1b[200~{t}\x1b[201~").into_bytes()
    } else {
        t.into_bytes()
    }
}

// ---------------------------------------------------------------- terminal queries

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Query {
    Status,
    Cursor,
    Attributes,
    SecondaryAttributes,
    Foreground,
    Background,
}

/// Picks out the questions a program waits for an answer to, across reads.
#[derive(Default)]
struct Scanner {
    state: u8,
    seq: Vec<u8>,
}

impl Scanner {
    fn feed(&mut self, b: u8) -> Option<Query> {
        const ESC: u8 = 1;
        const CSI: u8 = 2;
        const OSC: u8 = 3;
        if b == 0x1b {
            // Also the start of an OSC's ESC \ terminator.
            let q = if self.state == OSC { self.osc() } else { None };
            self.state = ESC;
            self.seq.clear();
            return q;
        }
        match self.state {
            ESC => {
                self.state = match b {
                    b'[' => CSI,
                    b']' => OSC,
                    _ => 0,
                };
            }
            CSI => {
                if (0x40..=0x7e).contains(&b) {
                    self.state = 0;
                    return match (self.seq.as_slice(), b) {
                        (b"5", b'n') => Some(Query::Status),
                        (b"6", b'n') => Some(Query::Cursor),
                        (b"" | b"0", b'c') => Some(Query::Attributes),
                        (b">" | b">0", b'c') => Some(Query::SecondaryAttributes),
                        _ => None,
                    };
                }
                self.push(b);
            }
            OSC => {
                if b == 0x07 {
                    self.state = 0;
                    return self.osc();
                }
                self.push(b);
            }
            _ => {}
        }
        None
    }

    fn push(&mut self, b: u8) {
        if self.seq.len() < 32 {
            self.seq.push(b);
        } else {
            self.state = 0;
        }
    }

    fn osc(&self) -> Option<Query> {
        match self.seq.as_slice() {
            b"10;?" => Some(Query::Foreground),
            b"11;?" => Some(Query::Background),
            _ => None,
        }
    }
}

fn reply(q: Query, screen: &vt100::Screen) -> Vec<u8> {
    match q {
        Query::Status => b"\x1b[0n".to_vec(),
        Query::Cursor => {
            let (r, c) = screen.cursor_position();
            format!("\x1b[{};{}R", r + 1, c + 1).into_bytes()
        }
        Query::Attributes => b"\x1b[?62;22c".to_vec(),
        Query::SecondaryAttributes => b"\x1b[>0;10;1c".to_vec(),
        Query::Foreground => b"\x1b]10;rgb:e6e6/e6e6/e6e6\x1b\\".to_vec(),
        Query::Background => b"\x1b]11;rgb:0000/0000/0000\x1b\\".to_vec(),
    }
}

/// Feed `data` to the parser, answering queries with the cursor where it was
/// when each was asked.
fn feed(parser: &mut vt100::Parser, scanner: &mut Scanner, data: &[u8], mut answer: impl FnMut(Vec<u8>)) {
    let mut done = 0;
    for (i, &b) in data.iter().enumerate() {
        if let Some(q) = scanner.feed(b) {
            parser.process(&data[done..=i]);
            done = i + 1;
            answer(reply(q, parser.screen()));
        }
    }
    parser.process(&data[done..]);
}

// ---------------------------------------------------------------- session

struct Shared {
    parser: Mutex<vt100::Parser>,
    /// The shell's exit code, -1 while it runs.
    exit: AtomicI64,
    /// Bytes handed to the writer and not yet written.
    queued: AtomicUsize,
}

/// Hand `bytes` to the writer without waiting. False, and nothing sent, when
/// too much is already waiting.
fn enqueue(queued: &AtomicUsize, input: &Sender<Vec<u8>>, bytes: Vec<u8>) -> bool {
    let n = bytes.len();
    let room = queued.try_update(Ordering::AcqRel, Ordering::Acquire, |q| q.checked_add(n).filter(|&all| all <= MAX_QUEUED));
    room.is_ok() && input.send(bytes).is_ok()
}

impl Shared {
    fn parser(&self) -> MutexGuard<'_, vt100::Parser> {
        self.parser.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// A handle that moves to the one thread that uses and closes it.
struct Owned(HANDLE);
unsafe impl Send for Owned {}
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

struct Session {
    shared: Arc<Shared>,
    input: Sender<Vec<u8>>,
    console: HPCON,
    job: Owned,
    size: (u16, u16),
    /// Nothing typed or pasted since it started: surely at its prompt.
    untouched: bool,
}

impl Session {
    fn spawn(command_line: &str, dir: Option<&Path>, rows: u16, cols: u16) -> windows::core::Result<Session> {
        unsafe {
            let (mut in_read, mut in_write) = (HANDLE::default(), HANDLE::default());
            CreatePipe(&mut in_read, &mut in_write, None, 0)?;
            let (in_read, in_write) = (Owned(in_read), Owned(in_write));
            let (mut out_read, mut out_write) = (HANDLE::default(), HANDLE::default());
            CreatePipe(&mut out_read, &mut out_write, None, 0)?;
            let (out_read, out_write) = (Owned(out_read), Owned(out_write));
            let job = Owned(CreateJobObjectW(None, PCWSTR::null())?);
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                &limits as *const _ as *const c_void,
                std::mem::size_of_val(&limits) as u32,
            )?;
            let console = CreatePseudoConsole(COORD { X: cols as i16, Y: rows as i16 }, in_read.0, out_write.0, 0)?;
            // The pseudo console holds its own copies of these ends.
            drop((in_read, out_write));

            // Reading before the process starts, so closing the console never
            // blocks on unread output.
            let shared = Arc::new(Shared { parser: Mutex::new(vt100::Parser::new(rows, cols, SCROLLBACK)), exit: AtomicI64::new(-1), queued: AtomicUsize::new(0) });
            let (tx, rx) = channel::<Vec<u8>>();
            read_thread(out_read, shared.clone(), tx.clone());
            write_thread(in_write, rx, shared.clone());

            // From here `session`'s drop closes the console and the job.
            let session = Session { shared, input: tx, console, job, size: (rows, cols), untouched: true };
            let process = start_process(console, command_line, dir, session.job.0)?;
            wait_thread(process, session.shared.clone());
            Ok(session)
        }
    }

    fn send(&self, bytes: Vec<u8>) -> bool {
        enqueue(&self.shared.queued, &self.input, bytes)
    }

    fn resize(&mut self, rows: u16, cols: u16) {
        self.size = (rows, cols);
        self.shared.parser().screen_mut().set_size(rows, cols);
        unsafe {
            if let Err(e) = ResizePseudoConsole(self.console, COORD { X: cols as i16, Y: rows as i16 }) {
                crate::pwarn!("terminal: resize failed ({e})");
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        unsafe {
            let _ = TerminateJobObject(self.job.0, 0);
        }
        // Closing the console can block for a while on older Windows: wait a
        // moment on another thread, never longer.
        let console = self.console.0;
        let (done_tx, done_rx) = channel::<()>();
        std::thread::spawn(move || {
            unsafe { ClosePseudoConsole(HPCON(console)) };
            let _ = done_tx.send(());
        });
        let _ = done_rx.recv_timeout(Duration::from_millis(500));
    }
}

fn read_thread(output: Owned, shared: Arc<Shared>, replies: Sender<Vec<u8>>) {
    std::thread::spawn(move || {
        let output = output;
        let mut scanner = Scanner::default();
        let mut buf = vec![0u8; 16 * 1024];
        loop {
            let mut n = 0u32;
            // Fails once the pseudo console closes.
            if unsafe { ReadFile(output.0, Some(&mut buf), Some(&mut n), None) }.is_err() || n == 0 {
                break;
            }
            feed(&mut shared.parser(), &mut scanner, &buf[..n as usize], |r| {
                enqueue(&shared.queued, &replies, r);
            });
            crate::events::wake_ui();
        }
    });
}

fn write_thread(input: Owned, rx: Receiver<Vec<u8>>, shared: Arc<Shared>) {
    std::thread::spawn(move || {
        let input = input;
        // Ends when the session and the reader let go of their senders.
        while let Ok(bytes) = rx.recv() {
            let mut rest = &bytes[..];
            while !rest.is_empty() {
                let mut n = 0u32;
                if unsafe { WriteFile(input.0, Some(rest), Some(&mut n), None) }.is_err() || n == 0 {
                    return;
                }
                rest = &rest[n as usize..];
            }
            shared.queued.fetch_sub(bytes.len(), Ordering::AcqRel);
        }
    });
}

fn wait_thread(process: Owned, shared: Arc<Shared>) {
    std::thread::spawn(move || {
        let process = process;
        let mut code = 0u32;
        unsafe {
            WaitForSingleObject(process.0, INFINITE);
            let _ = GetExitCodeProcess(process.0, &mut code);
        }
        shared.exit.store(i64::from(code), Ordering::Release);
        crate::events::wake_ui();
    });
}

/// Our environment plus the terminal's variables, as `CreateProcessW` wants it.
fn environment_block() -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    let set = [("TERM", "xterm-256color"), ("COLORTERM", "truecolor")];
    let mut block = Vec::new();
    for (k, v) in std::env::vars_os() {
        if set.iter().any(|(name, _)| k.eq_ignore_ascii_case(name)) {
            continue;
        }
        block.extend(k.encode_wide());
        block.push(u16::from(b'='));
        block.extend(v.encode_wide());
        block.push(0);
    }
    for (k, v) in set {
        block.extend(format!("{k}={v}").encode_utf16());
        block.push(0);
    }
    block.push(0);
    block
}

/// Start `command_line` attached to `console`, inside `job`.
unsafe fn start_process(console: HPCON, command_line: &str, dir: Option<&Path>, job: HANDLE) -> windows::core::Result<Owned> {
    let mut size = 0usize;
    // The first call only reports the size.
    let _ = InitializeProcThreadAttributeList(LPPROC_THREAD_ATTRIBUTE_LIST::default(), 1, 0, &mut size);
    let mut storage = vec![0usize; size.div_ceil(std::mem::size_of::<usize>()).max(1)];
    let list = LPPROC_THREAD_ATTRIBUTE_LIST(storage.as_mut_ptr().cast());
    InitializeProcThreadAttributeList(list, 1, 0, &mut size)?;

    let mut si = STARTUPINFOEXW::default();
    si.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
    // With no handles named, a parent whose own output is redirected would
    // hand it to the child instead of the pseudo console.
    si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    si.lpAttributeList = list;

    let mut cmd: Vec<u16> = command_line.encode_utf16().chain(Some(0)).collect();
    let env = environment_block();
    let dir: Option<Vec<u16>> = dir.map(|d| d.to_string_lossy().encode_utf16().chain(Some(0)).collect());
    let mut pi = PROCESS_INFORMATION::default();
    let made = UpdateProcThreadAttribute(
        list,
        0,
        PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
        Some(console.0 as *const c_void),
        std::mem::size_of::<HPCON>(),
        None,
        None,
    )
    .and_then(|()| {
        CreateProcessW(
            PCWSTR::null(),
            PWSTR(cmd.as_mut_ptr()),
            None,
            None,
            false,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | CREATE_SUSPENDED,
            Some(env.as_ptr().cast()),
            dir.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
            &si.StartupInfo,
            &mut pi,
        )
    });
    DeleteProcThreadAttributeList(list);
    made?;
    let process = Owned(pi.hProcess);
    let thread = Owned(pi.hThread);
    // In the job before its first instruction, so its children are too.
    if let Err(e) = AssignProcessToJobObject(job, process.0) {
        let _ = TerminateProcess(process.0, 1);
        return Err(e);
    }
    ResumeThread(thread.0);
    Ok(process)
}

// ---------------------------------------------------------------- what to run

fn on_path(names: &[&str]) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .filter(|d| !d.as_os_str().is_empty())
        .flat_map(|d| names.iter().map(move |n| d.join(n)))
        .find(|p| p.is_file())
}

/// PowerShell 7 if installed, else Windows PowerShell.
fn shell() -> PathBuf {
    if let Some(p) = on_path(&["pwsh.exe"]) {
        return p;
    }
    if let Some(p) = std::env::var_os("ProgramFiles").map(|d| PathBuf::from(d).join(r"PowerShell\7\pwsh.exe")) {
        if p.is_file() {
            return p;
        }
    }
    let root = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    root.join(r"System32\WindowsPowerShell\v1.0\powershell.exe")
}

/// What to type at the prompt to start Claude Code, if it is installed.
fn claude_command() -> Option<String> {
    if on_path(&["claude.exe", "claude.cmd", "claude.bat", "claude.ps1"]).is_some() {
        return Some("claude".into());
    }
    let local = PathBuf::from(std::env::var_os("USERPROFILE")?).join(r".local\bin\claude.exe");
    local.is_file().then(|| format!("& '{}'", local.to_string_lossy().replace('\'', "''")))
}

// ---------------------------------------------------------------- the page's session (UI thread)

/// Selected cells of the screen as shown, and their text when selected.
#[derive(Clone, Debug)]
pub struct Selection {
    from: (u16, u16),
    to: (u16, u16),
    text: String,
}

impl Selection {
    /// Start and end in reading order (both included), as (row, column).
    pub fn ordered(&self) -> ((u16, u16), (u16, u16)) {
        if self.from <= self.to {
            (self.from, self.to)
        } else {
            (self.to, self.from)
        }
    }
}

/// The text of the cells `from..=to`, a line per row (wrapped rows joined).
fn text_between(screen: &vt100::Screen, from: (u16, u16), to: (u16, u16)) -> String {
    let (rows, cols) = screen.size();
    let mut out = String::new();
    for row in from.0..=to.0.min(rows.saturating_sub(1)) {
        let start = if row == from.0 { from.1 } else { 0 };
        let end = if row == to.0 { to.1.saturating_add(1) } else { cols };
        let mut line = String::new();
        for col in start..end.min(cols) {
            let Some(cell) = screen.cell(row, col) else { continue };
            if cell.is_wide_continuation() {
                continue;
            }
            line.push_str(if cell.has_contents() { cell.contents() } else { " " });
        }
        let wrapped = screen.row_wrapped(row);
        out.push_str(if wrapped { &line } else { line.trim_end() });
        if row != to.0 && !wrapped {
            out.push('\n');
        }
    }
    out
}

thread_local! {
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
    /// The self-test: invented output on a screen with no shell behind it.
    static DEMO: RefCell<Option<vt100::Parser>> = const { RefCell::new(None) };
    static SELECTION: RefCell<Option<Selection>> = const { RefCell::new(None) };
    static ERROR: RefCell<Option<String>> = const { RefCell::new(None) };
    /// A grid size waiting to settle: (rows, cols, due).
    static PENDING: Cell<Option<(u16, u16, f64)>> = const { Cell::new(None) };
    /// The grid the page last drew: (rows, cols).
    static SIZE: Cell<(u16, u16)> = const { Cell::new((24, 100)) };
    static CLIP_WINDOW: Cell<isize> = const { Cell::new(0) };
    /// A paste waiting to be asked for again, and until when.
    static ASKING: RefCell<Option<(String, f64)>> = const { RefCell::new(None) };
    /// Input was dropped: said until then.
    static DROPPED: Cell<f64> = const { Cell::new(0.0) };
}

fn with_session<R>(f: impl FnOnce(&mut Session) -> R) -> Option<R> {
    SESSION.with(|s| s.borrow_mut().as_mut().map(f))
}

/// Self-test: show `output` as if a shell had written it. From the first call
/// on no shell starts; `fresh` clears the screen.
pub fn demo(output: &[u8], fresh: bool) {
    let (rows, cols) = SIZE.get();
    DEMO.with(|d| {
        let mut d = d.borrow_mut();
        if fresh {
            *d = None;
        }
        d.get_or_insert_with(|| vt100::Parser::new(rows, cols, 0)).process(output);
    });
}

fn start(rows: u16, cols: u16) {
    PENDING.set(None);
    SELECTION.set(None);
    let shell = shell();
    let dir = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let made = Session::spawn(&format!("\"{}\" -NoLogo", shell.display()), dir.as_deref(), rows, cols);
    let (session, error) = match made {
        Ok(s) => (Some(s), None),
        Err(e) => {
            crate::pwarn!("terminal: couldn't start {} ({e})", shell.display());
            (None, Some(format!("Couldn't start PowerShell: {}", e.message())))
        }
    };
    SESSION.set(session);
    ERROR.set(error);
}

/// Called as the page draws: starts the shell the first time, and applies a
/// new grid size once it has held for a moment.
pub fn ensure_started(rows: u16, cols: u16, now: f64) {
    SIZE.set((rows, cols));
    let demo = DEMO.with(|d| d.borrow_mut().as_mut().map(|p| p.screen_mut().set_size(rows, cols)).is_some());
    if demo {
        return;
    }
    let Some(size) = SESSION.with(|s| s.borrow().as_ref().map(|s| s.size)) else {
        // After a failure only Restart tries again.
        if ERROR.with(|e| e.borrow().is_none()) {
            start(rows, cols);
        }
        return;
    };
    if size == (rows, cols) {
        PENDING.set(None);
        return;
    }
    match PENDING.get() {
        Some((r, c, due)) if (r, c) == (rows, cols) => {
            if now >= due {
                PENDING.set(None);
                SELECTION.set(None);
                with_session(|s| s.resize(rows, cols));
            }
        }
        _ => PENDING.set(Some((rows, cols, now + RESIZE_SETTLE_S))),
    }
}

/// When a waiting resize is due.
pub fn resize_due() -> Option<f64> {
    PENDING.get().map(|p| p.2)
}

/// A new shell in place of the current one.
pub fn restart() {
    drop(SESSION.take());
    ERROR.set(None);
    let (rows, cols) = SIZE.get();
    start(rows, cols);
}

/// Close the shell and everything it started. Safe to call twice.
pub fn shutdown() {
    drop(SESSION.try_with(|s| s.borrow_mut().take()).ok().flatten());
}

pub fn error() -> Option<String> {
    ERROR.with(|e| e.borrow().clone())
}

/// The shell's exit code once it has ended.
pub fn exit_code() -> Option<u32> {
    with_session(|s| u32::try_from(s.shared.exit.load(Ordering::Acquire)).ok()).flatten()
}

/// Look at the screen (scrolled as the user left it). Keep `f` short: output
/// waits meanwhile.
pub fn with_screen<R>(f: impl FnOnce(&vt100::Screen) -> R) -> Option<R> {
    if DEMO.with(|d| d.borrow().is_some()) {
        return DEMO.with(|d| d.borrow().as_ref().map(|p| f(p.screen())));
    }
    with_session(|s| f(s.shared.parser().screen()))
}

pub fn selection() -> Option<Selection> {
    SELECTION.with(|s| s.borrow().clone())
}

pub fn clear_selection() {
    SELECTION.set(None);
}

/// Select the cells between two points of the shown screen (a mouse drag).
pub fn select(from: (u16, u16), to: (u16, u16)) {
    let mut sel = Selection { from, to, text: String::new() };
    let (a, b) = sel.ordered();
    sel.text = with_screen(|s| text_between(s, a, b)).unwrap_or_default();
    SELECTION.set(Some(sel));
}

fn clipboard_window() -> HWND {
    // The clipboard only takes text from a window: a hidden message-only one.
    let have = CLIP_WINDOW.get();
    if have != 0 {
        return HWND(have as *mut c_void);
    }
    let made = unsafe {
        CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, HWND_MESSAGE, None, None, None)
    };
    let h = made.unwrap_or_default();
    CLIP_WINDOW.set(h.0 as isize);
    h
}

/// Copy the selection (or, with none, the whole screen).
pub fn copy() {
    let text = match selection() {
        Some(s) => s.text,
        None => with_screen(|s| s.contents().trim_end().to_string()).unwrap_or_default(),
    };
    if !text.is_empty() {
        super::clipboard::set_text(clipboard_window(), &text);
    }
    SELECTION.set(None);
}

pub fn paste() {
    let Some(mut text) = super::clipboard::read_text(clipboard_window()) else { return };
    if text.len() > MAX_PASTE {
        let mut cut = MAX_PASTE;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
    }
    let bracketed = with_screen(|s| s.bracketed_paste()).unwrap_or(false);
    let send = ASKING.with(|a| paste_now(&text, bracketed, &mut a.borrow_mut(), crate::clock::mono()));
    if send {
        type_bytes(encode_paste(&text, bracketed));
    } else {
        crate::events::wake_ui();
    }
}

/// Without bracketed paste every line break is Enter, so text with one runs as
/// it lands: it goes only when the same paste is asked for a second time.
fn paste_now(text: &str, bracketed: bool, asking: &mut Option<(String, f64)>, now: f64) -> bool {
    let runs = !bracketed && text.contains(['\n', '\r']);
    let again = asking.as_ref().is_some_and(|(t, until)| t == text && now < *until);
    *asking = (runs && !again).then(|| (text.to_string(), now + ASK_S));
    !runs || again
}

/// What to say under the screen about input, and until when.
pub fn input_note(now: f64) -> Option<(String, f64)> {
    let asking = ASKING.with(|a| {
        a.borrow().as_ref().filter(|(_, until)| now < *until).map(|(t, until)| {
            let lines = t.trim_end().lines().count().max(1);
            let what = if lines == 1 { "1 line runs".to_string() } else { format!("{lines} lines run") };
            (format!("{what} as soon as pasted  \u{b7}  Paste again to go on"), *until)
        })
    });
    let dropped = DROPPED.get();
    asking.or_else(|| (now < dropped).then(|| ("The program isn't reading: input was dropped".to_string(), dropped)))
}

/// Send input as if typed: the view returns to the newest line.
pub fn type_bytes(bytes: Vec<u8>) {
    SELECTION.set(None);
    ASKING.set(None);
    with_session(|s| {
        s.shared.parser().screen_mut().set_scrollback(0);
        s.untouched = false;
        if !s.send(bytes) {
            DROPPED.set(crate::clock::mono() + ASK_S);
        }
    });
    crate::events::wake_ui();
}

/// Send a named key (the on-screen Esc, Tab, arrows, Enter, Ctrl+C).
pub fn tap(vk: u16, ctrl: bool) {
    let app_cursor = with_screen(|s| s.application_cursor()).unwrap_or(false);
    if let Some(bytes) = encode_key(vk, ctrl, false, false, app_cursor) {
        type_bytes(bytes);
    }
}

/// What the Claude button does about the shell there is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Claude {
    /// At its prompt for sure: type there.
    Type,
    /// A new shell first.
    Fresh,
    /// It may be running something: ending it takes a second click.
    Ask,
}

fn claude_plan(running: bool, untouched: bool, confirmed: bool) -> Claude {
    match (running, untouched, confirmed) {
        (true, true, _) => Claude::Type,
        (true, false, false) => Claude::Ask,
        _ => Claude::Fresh,
    }
}

/// Type `claude` and Enter, only ever at a prompt: in an untouched shell, or
/// else in a new one. `Ok(false)`: it needs `confirmed` to end the shell that
/// is there. `Err` says why not.
pub fn run_claude(confirmed: bool) -> Result<bool, &'static str> {
    let cmd = claude_command().ok_or("Claude Code (claude) wasn't found on PATH or in .local\\bin")?;
    let untouched = with_session(|s| s.untouched).unwrap_or(false);
    match claude_plan(exit_code().is_none() && error().is_none(), untouched, confirmed) {
        Claude::Ask => return Ok(false),
        Claude::Fresh => restart(),
        Claude::Type => {}
    }
    type_bytes(format!("{cmd}\r").into_bytes());
    Ok(true)
}
/// Lines scrolled back (positive `lines` goes further back).
fn scroll_history(lines: i32) {
    SELECTION.set(None);
    with_session(|s| {
        let mut p = s.shared.parser();
        let at = p.screen().scrollback() as i64;
        p.screen_mut().set_scrollback((at + i64::from(lines)).max(0) as usize);
    });
    crate::events::wake_ui();
}

/// The wheel over the grid at `cell` (row, column), `notches` away from the
/// user: to the program if it watches the mouse or fills the screen, else
/// through the history.
pub fn wheel(notches: f32, cell: (u16, u16)) {
    let steps = (notches.abs().ceil() as i32).clamp(1, 10);
    let up = notches > 0.0;
    let Some((mouse, sgr, alt, app_cursor)) = with_screen(|s| {
        (
            s.mouse_protocol_mode() != vt100::MouseProtocolMode::None,
            s.mouse_protocol_encoding() == vt100::MouseProtocolEncoding::Sgr,
            s.alternate_screen(),
            s.application_cursor(),
        )
    }) else {
        return;
    };
    if mouse {
        let button = if up { 64u8 } else { 65 };
        let (row, col) = (cell.0 + 1, cell.1 + 1);
        let one = if sgr {
            format!("\x1b[<{button};{col};{row}M").into_bytes()
        } else {
            vec![0x1b, b'[', b'M', 32 + button, (32 + col.min(95)) as u8, (32 + row.min(95)) as u8]
        };
        with_session(|s| s.send(one.repeat(steps as usize)));
    } else if alt {
        let key = if up { VK_UP } else { VK_DOWN };
        if let Some(bytes) = encode_key(key.0, false, false, false, app_cursor) {
            with_session(|s| s.send(bytes.repeat(steps as usize * 3)));
        }
    } else {
        scroll_history(if up { steps * 3 } else { -steps * 3 });
    }
}

/// A key press while the terminal has the keyboard. True = consumed (the app
/// then drops the character the key would have typed).
pub fn on_key(vk: u16, ctrl: bool, shift: bool, alt: bool) -> bool {
    let key = VIRTUAL_KEY(vk);
    let ch = |c: u8| vk == u16::from(c);
    // Paste.
    if (ctrl && !alt && ch(b'V')) || (shift && !ctrl && !alt && key == VK_INSERT) {
        paste();
        return true;
    }
    // Copy; plain Ctrl+C copies only when something is selected.
    if ctrl && !alt && (key == VK_INSERT || (ch(b'C') && (shift || selection().is_some()))) {
        copy();
        crate::events::wake_ui();
        return true;
    }
    if shift && !ctrl && !alt && (key == VK_PRIOR || key == VK_NEXT) {
        let page = i32::from(SIZE.get().0.saturating_sub(1).max(1));
        scroll_history(if key == VK_PRIOR { page } else { -page });
        return true;
    }
    if key == VK_RETURN && (exit_code().is_some() || error().is_some()) {
        restart();
        crate::events::wake_ui();
        return true;
    }
    let app_cursor = with_screen(|s| s.application_cursor()).unwrap_or(false);
    let Some(bytes) = encode_key(vk, ctrl, shift, alt, app_cursor) else { return false };
    type_bytes(bytes);
    true
}

/// A typed character while the terminal has the keyboard.
pub fn on_char(c: char) {
    let mut buf = [0u8; 4];
    type_bytes(c.encode_utf8(&mut buf).as_bytes().to_vec());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn key(vk: VIRTUAL_KEY, ctrl: bool, shift: bool, alt: bool) -> Vec<u8> {
        encode_key(vk.0, ctrl, shift, alt, false).unwrap_or_default()
    }

    fn letter(c: u8, ctrl: bool, shift: bool, alt: bool) -> Option<Vec<u8>> {
        encode_key(u16::from(c), ctrl, shift, alt, false)
    }

    #[test]
    fn navigation_keys() {
        assert_eq!(key(VK_UP, false, false, false), b"\x1b[A");
        assert_eq!(encode_key(VK_UP.0, false, false, false, true).unwrap(), b"\x1bOA");
        assert_eq!(key(VK_LEFT, true, false, false), b"\x1b[1;5D");
        assert_eq!(key(VK_HOME, false, false, false), b"\x1b[H");
        assert_eq!(key(VK_END, false, true, false), b"\x1b[1;2F");
        assert_eq!(key(VK_PRIOR, false, false, false), b"\x1b[5~");
        assert_eq!(key(VK_NEXT, false, false, false), b"\x1b[6~");
        assert_eq!(key(VK_INSERT, false, false, false), b"\x1b[2~");
        assert_eq!(key(VK_DELETE, true, false, false), b"\x1b[3;5~");
        assert_eq!(key(VK_F1, false, false, false), b"\x1bOP");
        assert_eq!(key(VK_F4, false, false, false), b"\x1bOS");
        assert_eq!(key(VK_F5, false, false, false), b"\x1b[15~");
        assert_eq!(key(VK_F12, false, false, false), b"\x1b[24~");
        assert_eq!(encode_key(VK_F4.0, false, false, true, false), None, "Alt+F4 stays Windows'");
    }

    #[test]
    fn editing_keys() {
        assert_eq!(key(VK_TAB, false, false, false), b"\t");
        assert_eq!(key(VK_TAB, false, true, false), b"\x1b[Z");
        assert_eq!(key(VK_RETURN, false, false, false), b"\r");
        assert_eq!(key(VK_RETURN, false, true, false), b"\x1b\r");
        assert_eq!(key(VK_BACK, false, false, false), [0x7f]);
        assert_eq!(key(VK_ESCAPE, false, false, false), [0x1b]);
        assert_eq!(letter(b'C', true, false, false), Some(vec![3]));
        assert_eq!(letter(b'B', false, false, true), Some(b"\x1bb".to_vec()));
        assert_eq!(letter(b'A', false, false, false), None, "typing comes as characters");
        assert_eq!(letter(b'E', true, false, true), None, "AltGr types characters");
    }

    #[test]
    fn paste_keeps_lines_and_brackets() {
        assert_eq!(encode_paste("a\r\nb\nc", false), b"a\rb\rc");
        assert_eq!(encode_paste("x\x1b[201~y", true), b"\x1b[200~x[201~y\x1b[201~");
    }

    #[test]
    fn a_paste_that_would_run_lines_is_asked_about_first() {
        let mut asking = None;
        assert!(paste_now("ls", false, &mut asking, 0.0));
        assert!(paste_now("a\nb", true, &mut asking, 0.0), "the program takes it as a block");
        assert!(!paste_now("rm x\n", false, &mut asking, 0.0), "a trailing newline runs it");
        assert!(!paste_now("other\nthing", false, &mut asking, 1.0), "not what was asked about");
        assert!(paste_now("other\nthing", false, &mut asking, 2.0));
        assert!(asking.is_none() && !paste_now("other\nthing", false, &mut asking, 3.0), "once per yes");
        assert!(!paste_now("other\nthing", false, &mut asking, 60.0), "the yes came too late");
    }

    #[test]
    fn claude_only_goes_to_a_prompt() {
        assert_eq!(claude_plan(true, true, false), Claude::Type);
        assert_eq!(claude_plan(true, false, false), Claude::Ask, "it may be in an editor or a remote shell");
        assert_eq!(claude_plan(true, false, true), Claude::Fresh);
        assert_eq!(claude_plan(false, false, false), Claude::Fresh);
    }

    #[test]
    fn input_nobody_reads_stops_piling_up() {
        let (tx, rx) = channel::<Vec<u8>>();
        let queued = AtomicUsize::new(0);
        let taken = (0..100).filter(|_| enqueue(&queued, &tx, vec![0; MAX_PASTE])).count();
        assert_eq!(taken, MAX_QUEUED / MAX_PASTE);
        assert_eq!(rx.try_iter().map(|b| b.len()).sum::<usize>(), MAX_QUEUED);
    }

    #[test]
    fn queries_are_answered_across_reads() {
        let mut p = vt100::Parser::new(10, 40, 0);
        let mut s = Scanner::default();
        let mut replies = Vec::new();
        for chunk in [&b"ab\x1b["[..], b"6n\x1b[c", b"\x1b]11;?\x1b\\"] {
            feed(&mut p, &mut s, chunk, |r| replies.push(r));
        }
        assert_eq!(replies.len(), 3);
        assert_eq!(replies[0], b"\x1b[1;3R");
        assert_eq!(replies[1], b"\x1b[?62;22c");
        assert!(replies[2].starts_with(b"\x1b]11;rgb:"));
    }

    #[test]
    fn selected_text_skips_wide_halves_and_trailing_blanks() {
        let mut p = vt100::Parser::new(4, 20, 0);
        p.process("Привет 世界\r\nsecond".as_bytes());
        assert_eq!(text_between(p.screen(), (0, 0), (1, 19)), "Привет 世界\nsecond");
    }

    /// A real pseudo console: type a command and find its output on screen.
    #[test]
    fn conpty_round_trip() {
        let session = Session::spawn("cmd.exe /d /q /k", None, 24, 80).expect("cmd.exe in a pseudo console");
        session.send(b"set OYZ=oyz\r".to_vec());
        session.send("echo %OYZ%-Привет-%TERM%\r".as_bytes().to_vec());
        let want = "oyz-Привет-xterm-256color";
        let start = Instant::now();
        loop {
            let text = session.shared.parser().screen().contents();
            if text.contains(want) {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "no output; screen:\n{text}");
            std::thread::sleep(Duration::from_millis(30));
        }
        session.send(b"exit 7\r".to_vec());
        while session.shared.exit.load(Ordering::Acquire) < 0 {
            assert!(start.elapsed() < Duration::from_secs(30), "shell didn't exit");
            std::thread::sleep(Duration::from_millis(30));
        }
        assert_eq!(session.shared.exit.load(Ordering::Acquire), 7);
        let closing = Instant::now();
        drop(session);
        assert!(closing.elapsed() < Duration::from_secs(5));
    }
}

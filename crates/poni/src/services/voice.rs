//! Dictation's thread: opens the microphone for as long as the person
//! dictates, hands the audio to the `notchera-voice` helper (a separate
//! program, `voice/` in the repo) and puts the text it returns where the
//! person was.
//!
//! Nothing runs at rest: the thread and the helper start with the first
//! dictation, stay for [`WARM_S`] so the next one starts at once, then both
//! end.

use super::voice_insert::{Inserted, Target};
use poni_core::addons::AddonFile;
use poni_core::voice::{self, Hotkey, Mode, Reply, Request, Silence, MAX_SECS, PROTOCOL, WARM_S, WAV_MOST_BYTES};
use std::any::Any;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const RATE: f64 = poni_core::meeting::RATE as f64;
/// While listening: how often the held key and the limits are looked at.
const TICK: Duration = Duration::from_millis(30);
/// The level meter's updates.
const LEVEL_EVERY: Duration = Duration::from_millis(66);
/// The helper must have its models loaded by then.
const LOAD_MOST: Duration = Duration::from_secs(40);
/// The least it gets to answer after the audio ends.
const ANSWER_LEAST: Duration = Duration::from_secs(20);

pub const GONE: &str = "The dictation program stopped unexpectedly.";
pub const SILENT: &str = "The dictation program didn't answer.";
pub const NOTHING: &str = "Didn't hear any words.";
pub const DAMAGED: &str = "The speech model is damaged. Switch Dictation off and on to download it again.";
pub const MISSING: &str = "notchera-voice.exe isn't beside Notchera, so dictation can't run.";
pub const WRONG: &str = "notchera-voice.exe isn't the one this version of Notchera was built with.";

/// A model file and the pin it must match.
#[derive(Clone, Debug)]
pub struct Model {
    pub path: PathBuf,
    pub pin: AddonFile,
}

/// What the helper runs on.
#[derive(Clone, Debug)]
pub struct Setup {
    pub asr: Model,
    pub vad: Model,
    pub lid: Model,
    pub lang: String,
}

#[derive(Clone, Debug)]
pub enum Source {
    Mic {
        id: String,
        mode: Mode,
        /// Started by this key (None: the page's button, which is a tap).
        key: Option<Hotkey>,
        /// Type it where the person was (else it is only copied).
        insert: bool,
        /// The island's window, for the clipboard.
        owner: isize,
    },
    File(PathBuf),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Listening,
    /// The meter, 0..1.
    Level(f32),
    /// The words so far (`progress`: of a file).
    Partial { text: String, progress: Option<f32> },
    Finishing,
    /// `typed`: put where the person was; else `note` says why not (None:
    /// copying only, or a file).
    Done { text: String, typed: Option<Inserted>, note: Option<&'static str>, from_file: bool },
    Failed(String),
    /// Cancelled.
    Idle,
    Undone(bool),
}

pub type Report = Arc<dyn Fn(Event) + Send + Sync>;

enum Msg {
    Start(Box<(Setup, Source)>),
    Stop,
    Cancel,
    Undo(Inserted),
    Quit,
    Pcm(Result<Vec<i16>, &'static str>),
    /// A line from the helper of this generation; None: it closed its output.
    Line(u32, Option<String>),
}

/// The helper running: its stdin, and whatever ends it when dropped.
pub struct Proc {
    pub input: Box<dyn Write + Send>,
    pub guard: Box<dyn Any + Send>,
}

/// What the thread needs of the PC (the tests bring their own).
pub trait Platform: Send + 'static {
    /// Check the helper and the models, and start the helper; `line` gets its
    /// output, then None.
    fn start(&mut self, setup: &Setup, line: Box<dyn FnMut(Option<String>) + Send>) -> Result<Proc, &'static str>;
    fn open_mic(&mut self, id: &str, heard: Box<dyn FnMut(Result<Vec<i16>, &'static str>) + Send>) -> Result<Box<dyn Any + Send>, &'static str>;
    fn target(&mut self) -> Target;
    fn insert(&mut self, text: &str, target: Target, owner: isize) -> Result<Inserted, &'static str>;
    fn undo(&mut self, done: Inserted) -> bool;
    fn key_held(&mut self, key: Hotkey) -> bool;
}

/// The app's end of the thread.
pub struct Dictation {
    slot: Arc<Mutex<Option<Sender<Msg>>>>,
    report: Report,
    platform: Arc<dyn Fn() -> Box<dyn Platform> + Send + Sync>,
}

impl Dictation {
    pub fn new(report: Report) -> Dictation {
        Dictation::on(report, Arc::new(|| Box::new(Windows) as Box<dyn Platform>))
    }

    fn on(report: Report, platform: Arc<dyn Fn() -> Box<dyn Platform> + Send + Sync>) -> Dictation {
        Dictation { slot: Arc::default(), report, platform }
    }

    pub fn start(&self, setup: Setup, source: Source) {
        self.send(Msg::Start(Box::new((setup, source))), true);
    }

    /// The person is done speaking.
    pub fn stop(&self) {
        self.send(Msg::Stop, false);
    }

    pub fn cancel(&self) {
        self.send(Msg::Cancel, false);
    }

    pub fn undo(&self, done: Inserted) {
        self.send(Msg::Undo(done), true);
    }

    /// End the helper now (dictation switched off, or the app closing).
    pub fn quit(&self) {
        self.send(Msg::Quit, false);
    }

    /// Hand `msg` to the thread, starting one when there is none and `start`.
    fn send(&self, msg: Msg, start: bool) {
        let mut slot = self.slot.lock().unwrap_or_else(|p| p.into_inner());
        let msg = match slot.as_ref() {
            Some(tx) => match tx.send(msg) {
                Ok(()) => return,
                Err(e) => e.0,
            },
            None => msg,
        };
        if !start {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let _ = tx.send(msg);
        let (shared, report, platform, back) = (self.slot.clone(), self.report.clone(), self.platform.clone(), tx.clone());
        match std::thread::Builder::new().name("notchera-voice".into()).spawn(move || Worker::new(platform(), report, back).run(&rx, &shared)) {
            Ok(_) => *slot = Some(tx),
            Err(e) => {
                crate::pwarn!("dictation: no thread ({e})");
                (self.report)(Event::Failed("Dictation couldn't start.".into()));
            }
        }
    }
}

impl Drop for Dictation {
    fn drop(&mut self) {
        self.quit();
    }
}

struct Helper {
    to_helper: Sender<Vec<u8>>,
    _guard: Box<dyn Any + Send>,
    generation: u32,
    /// The pack it loaded.
    asr: PathBuf,
    loaded: bool,
    started: Instant,
    /// Cancelled recordings it hasn't answered yet: what it says until then
    /// belongs to them.
    stale: u32,
}

struct Listen {
    _mic: Box<dyn Any + Send>,
    key: Option<Hotkey>,
    mode: Mode,
    /// Tapped: it goes on until the next tap, or quiet.
    latched: bool,
    silence: Silence,
}

struct Take {
    /// Present while the microphone is open.
    listen: Option<Listen>,
    started: Instant,
    samples: u64,
    target: Target,
    insert: bool,
    owner: isize,
    from_file: bool,
    shown: String,
    level_at: Option<Instant>,
    /// When the helper must have answered by.
    deadline: Option<Instant>,
    allowance: Duration,
}

struct Worker {
    platform: Box<dyn Platform>,
    report: Report,
    back: Sender<Msg>,
    helper: Option<Helper>,
    take: Option<Take>,
    generation: u32,
}

impl Worker {
    fn new(platform: Box<dyn Platform>, report: Report, back: Sender<Msg>) -> Worker {
        Worker { platform, report, back, helper: None, take: None, generation: 0 }
    }

    fn run(mut self, rx: &Receiver<Msg>, slot: &Mutex<Option<Sender<Msg>>>) {
        let mut idle_since = Instant::now();
        loop {
            let wait = match &self.take {
                Some(_) => TICK,
                None if self.helper.is_some() => Duration::from_secs(WARM_S).saturating_sub(idle_since.elapsed()),
                None => Duration::ZERO,
            };
            match rx.recv_timeout(wait) {
                Ok(Msg::Quit) => break,
                Ok(msg) => self.on(msg),
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) if self.take.is_none() => {
                    // Warm long enough. Nothing can be sent while the slot is held.
                    let mut s = slot.lock().unwrap_or_else(|p| p.into_inner());
                    match rx.try_recv() {
                        Ok(msg) => {
                            drop(s);
                            self.on(msg);
                        }
                        Err(_) => {
                            *s = None;
                            break;
                        }
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            self.tick();
            if self.take.is_some() {
                idle_since = Instant::now();
            }
        }
        self.take = None;
        if let Some(h) = self.helper.take() {
            let _ = h.to_helper.send(Request::Quit.bytes());
        }
    }

    fn say(&self, e: Event) {
        (self.report)(e);
    }

    fn send(&self, r: Request) {
        if let Some(h) = &self.helper {
            // A closed pipe shows as the helper's output ending.
            let _ = h.to_helper.send(r.bytes());
        }
    }

    /// The take failed; the helper is ended with it.
    fn fail(&mut self, why: impl Into<String>) {
        let why = why.into();
        crate::pwarn!("dictation: {why}");
        self.take = None;
        self.helper = None;
        self.say(Event::Failed(why));
    }

    fn on(&mut self, msg: Msg) {
        match msg {
            Msg::Start(start) => {
                if self.take.is_none() {
                    let (setup, source) = *start;
                    self.begin(&setup, source);
                }
            }
            Msg::Stop => self.stop(),
            Msg::Cancel => self.cancel(),
            Msg::Undo(done) => {
                let ok = self.platform.undo(done);
                self.say(Event::Undone(ok));
            }
            Msg::Pcm(pcm) => self.heard(pcm),
            Msg::Line(generation, line) => {
                if self.helper.as_ref().is_some_and(|h| h.generation == generation) {
                    match line {
                        Some(l) => self.reply(&l),
                        None if self.take.is_some() => self.fail(GONE),
                        None => self.helper = None,
                    }
                }
            }
            Msg::Quit => {}
        }
    }

    /// Start the helper with `setup`'s pack, unless it is running with it.
    fn ready(&mut self, setup: &Setup) -> Result<(), &'static str> {
        if self.helper.as_ref().is_some_and(|h| h.asr == setup.asr.path) {
            return Ok(());
        }
        self.helper = None;
        self.generation += 1;
        let (generation, back) = (self.generation, self.back.clone());
        let proc = self.platform.start(setup, Box::new(move |line| drop(back.send(Msg::Line(generation, line)))))?;
        let (to_helper, queue) = mpsc::channel::<Vec<u8>>();
        let mut input = proc.input;
        // Writing may block while the helper is busy; this thread mustn't.
        std::thread::Builder::new()
            .name("notchera-voice-in".into())
            .spawn(move || {
                while let Ok(bytes) = queue.recv() {
                    if input.write_all(&bytes).and_then(|()| input.flush()).is_err() {
                        break;
                    }
                }
            })
            .map_err(|_| GONE)?;
        self.helper = Some(Helper { to_helper, _guard: proc.guard, generation, asr: setup.asr.path.clone(), loaded: false, started: Instant::now(), stale: 0 });
        let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
        let text = |p: &PathBuf| p.to_string_lossy().into_owned();
        self.send(Request::Load { asr: &text(&setup.asr.path), vad: &text(&setup.vad.path), lid: &text(&setup.lid.path), threads: (cores / 2).clamp(1, 4) });
        Ok(())
    }

    fn begin(&mut self, setup: &Setup, source: Source) {
        let mut take = Take {
            listen: None,
            started: Instant::now(),
            samples: 0,
            target: Target::default(),
            insert: false,
            owner: 0,
            from_file: false,
            shown: String::new(),
            level_at: None,
            deadline: None,
            allowance: ANSWER_LEAST,
        };
        match source {
            Source::Mic { id, mode, key, insert, owner } => {
                take.target = self.platform.target();
                take.insert = insert;
                take.owner = owner;
                // The microphone first: what is said while the model loads waits in line.
                let back = self.back.clone();
                let mic = match self.platform.open_mic(&id, Box::new(move |pcm| drop(back.send(Msg::Pcm(pcm))))) {
                    Ok(m) => m,
                    Err(why) => return self.say(Event::Failed(why.into())),
                };
                take.listen = Some(Listen { _mic: mic, key, mode, latched: key.is_none(), silence: Silence::default() });
                self.say(Event::Listening);
                if let Err(why) = self.ready(setup) {
                    drop(take);
                    return self.fail(why);
                }
                self.send(Request::Begin { lang: &setup.lang, live: true });
                self.take = Some(take);
            }
            Source::File(path) => {
                let read = std::fs::metadata(&path)
                    .ok()
                    .filter(|m| m.is_file() && m.len() <= WAV_MOST_BYTES)
                    .ok_or("That file can't be read, or is over 200 MB.")
                    .and_then(|_| std::fs::read(&path).map_err(|_| "That file can't be read."))
                    .and_then(|b| voice::wav_samples(&b));
                let pcm = match read {
                    Ok(p) => p,
                    Err(why) => return self.say(Event::Failed(why.into())),
                };
                take.from_file = true;
                take.samples = pcm.len() as u64;
                self.say(Event::Finishing);
                if let Err(why) = self.ready(setup) {
                    return self.fail(why);
                }
                self.send(Request::Begin { lang: &setup.lang, live: false });
                for block in pcm.chunks(RATE as usize) {
                    self.send(Request::Audio(block));
                }
                self.take = Some(take);
                self.end_audio();
            }
        }
    }

    fn end_audio(&mut self) {
        let Some(take) = self.take.as_mut() else { return };
        take.allowance = ANSWER_LEAST + Duration::from_secs_f64(take.samples as f64 / RATE * 1.5);
        take.deadline = Some(Instant::now() + take.allowance);
        self.send(Request::End);
    }

    fn stop(&mut self) {
        match self.take.as_mut() {
            Some(take) if take.listen.is_some() => {
                // Closes the microphone before anything else.
                take.listen = None;
                self.say(Event::Finishing);
                self.end_audio();
            }
            _ => {}
        }
    }

    fn cancel(&mut self) {
        let Some(take) = self.take.take() else { return };
        if take.listen.is_some() {
            drop(take);
            self.send(Request::Cancel);
            if let Some(h) = self.helper.as_mut() {
                h.stale += 1;
            }
        } else {
            // In the middle of the full pass: it only stops by being ended.
            self.helper = None;
        }
        self.say(Event::Idle);
    }

    fn heard(&mut self, pcm: Result<Vec<i16>, &'static str>) {
        let Some(take) = self.take.as_mut() else { return };
        let Some(listen) = take.listen.as_mut() else { return };
        let pcm = match pcm {
            Ok(p) => p,
            // What was said before the microphone went is still used.
            Err(why) => {
                crate::pwarn!("dictation: {why}");
                return self.stop();
            }
        };
        let room = ((MAX_SECS * RATE) as u64).saturating_sub(take.samples) as usize;
        let pcm = &pcm[..pcm.len().min(room)];
        take.samples += pcm.len() as u64;
        let loud = voice::loudness(pcm);
        let quiet = listen.silence.take(loud, pcm.len() as f64 / RATE) && listen.latched;
        let level = take.level_at.is_none_or(|t| t.elapsed() >= LEVEL_EVERY);
        if level {
            take.level_at = Some(Instant::now());
        }
        let full = pcm.len() == room;
        self.send(Request::Audio(pcm));
        if level {
            self.say(Event::Level(voice::meter(loud)));
        }
        if quiet || full {
            self.stop();
        }
    }

    fn tick(&mut self) {
        let Some(take) = self.take.as_mut() else { return };
        if let Some(listen) = take.listen.as_mut() {
            if let Some(key) = listen.key.filter(|_| !listen.latched) {
                if !self.platform.key_held(key) {
                    if listen.mode.stops_on_release(take.started.elapsed().as_secs_f64()) {
                        return self.stop();
                    }
                    listen.latched = true;
                }
            }
            if take.started.elapsed().as_secs_f64() > MAX_SECS {
                return self.stop();
            }
        }
        let now = Instant::now();
        if take.deadline.is_some_and(|d| now >= d) || self.helper.as_ref().is_some_and(|h| !h.loaded && h.started.elapsed() > LOAD_MOST) {
            self.fail(SILENT);
        }
    }

    fn reply(&mut self, line: &str) {
        let Some(r) = voice::reply(line) else {
            return self.fail("The dictation program answered nonsense.");
        };
        let Some(h) = self.helper.as_mut() else { return };
        match r {
            Reply::Hello { protocol } if protocol != PROTOCOL => return self.fail(WRONG),
            Reply::Hello { .. } => return,
            Reply::Loaded => {
                h.loaded = true;
                // The answer's time counts from the model being there.
                if let Some(t) = self.take.as_mut() {
                    t.deadline = t.deadline.map(|_| Instant::now() + t.allowance);
                }
                return;
            }
            Reply::Cancelled => {
                h.stale = h.stale.saturating_sub(1);
                return;
            }
            _ if h.stale > 0 => return,
            _ => {}
        }
        match r {
            Reply::Error(why) => {
                crate::pwarn!("dictation: the helper says: {why}");
                self.fail("The speech model couldn't do that.");
            }
            Reply::Partial { text, progress } => {
                let Some(take) = self.take.as_mut() else { return };
                if text != take.shown {
                    if let Some(l) = take.listen.as_mut() {
                        l.silence.heard_words();
                    }
                    take.shown = text.clone();
                }
                // A long file answers piece by piece.
                take.deadline = take.deadline.map(|_| Instant::now() + take.allowance);
                self.say(Event::Partial { text, progress });
            }
            Reply::Final { text, .. } => {
                if self.take.as_ref().is_some_and(|t| t.listen.is_none()) {
                    let take = self.take.take().expect("just looked");
                    self.finished(&take, text);
                }
            }
            _ => {}
        }
    }

    fn finished(&mut self, take: &Take, text: String) {
        if text.is_empty() {
            return self.say(Event::Failed(NOTHING.into()));
        }
        let (mut typed, mut note) = (None, None);
        if take.insert && !take.from_file {
            match self.platform.insert(&text, take.target, take.owner) {
                Ok(done) => typed = Some(done),
                Err(why) => note = Some(why),
            }
        }
        self.say(Event::Done { text, typed, note, from_file: take.from_file });
    }
}

// ---------------------------------------------------------------- the PC

pub const HELPER: &str = "notchera-voice.exe";

/// Release builds may pin the helper they ship with: its SHA-256, given at
/// build time. Without it (building from source), the file beside the app is
/// trusted as the app itself is.
const HELPER_SHA256: Option<&str> = option_env!("NOTCHERA_VOICE_SHA256");

/// The helper is only ever the file beside this program: no search path, no
/// setting and no environment variable names another.
pub fn helper_path() -> Option<PathBuf> {
    let path = std::env::current_exe().ok()?.parent()?.join(HELPER);
    std::fs::symlink_metadata(&path).ok().filter(|m| m.is_file()).map(|_| path)
}

/// Opened so that nobody can write or swap it until the handle goes, and
/// checked against the pin when the build has one.
fn hold_checked(path: &std::path::Path) -> Result<std::fs::File, &'static str> {
    use std::os::windows::fs::OpenOptionsExt;
    // FILE_SHARE_READ alone: no writing, renaming or deleting meanwhile.
    let mut file = std::fs::OpenOptions::new().read(true).share_mode(1).open(path).map_err(|_| MISSING)?;
    if let Some(pin) = HELPER_SHA256 {
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).map_err(|_| MISSING)?;
        if !poni_core::sha256::hex(&poni_core::sha256::sha256(&bytes)).eq_ignore_ascii_case(pin) {
            return Err(WRONG);
        }
    }
    Ok(file)
}

struct Child {
    child: std::process::Child,
    job: windows::Win32::Foundation::HANDLE,
}

// SAFETY: a job handle may be used and closed from any thread.
unsafe impl Send for Child {}

impl Drop for Child {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.job);
        }
    }
}

/// A job that ends the helper with the app, however the app ends.
fn job_for(child: &std::process::Child) -> windows::core::Result<windows::Win32::Foundation::HANDLE> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    unsafe {
        let job = CreateJobObjectW(None, windows::core::PCWSTR::null())?;
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
        let set = SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(), std::mem::size_of_val(&limits) as u32)
            .and_then(|()| AssignProcessToJobObject(job, HANDLE(child.as_raw_handle())));
        if let Err(e) = set {
            let _ = CloseHandle(job);
            return Err(e);
        }
        Ok(job)
    }
}

/// Start the program at `path` with its stdin and stdout ours.
fn spawn(path: &std::path::Path, mut line: Box<dyn FnMut(Option<String>) + Send>) -> Result<Proc, &'static str> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let failed = |e: &dyn std::fmt::Display| {
        crate::pwarn!("dictation: the helper didn't start ({e})");
        GONE
    };
    let mut child = Command::new(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| failed(&e))?;
    let job = match job_for(&child) {
        Ok(j) => j,
        Err(e) => {
            let _ = child.kill();
            return Err(failed(&e));
        }
    };
    let (input, output) = (child.stdin.take(), child.stdout.take());
    let guard = Child { child, job };
    let (Some(input), Some(output)) = (input, output) else { return Err(GONE) };
    std::thread::Builder::new()
        .name("notchera-voice-out".into())
        .spawn(move || read_lines(output, &mut line))
        .map_err(|e| failed(&e))?;
    Ok(Proc { input: Box::new(input), guard: Box::new(guard) })
}

/// Each line of `output`, none longer than the protocol allows, then None.
fn read_lines(output: impl Read, line: &mut dyn FnMut(Option<String>)) {
    let mut output = BufReader::new(output);
    loop {
        let mut buf = Vec::new();
        let got: io::Result<usize> = output.by_ref().take(voice::REPLY_MOST as u64).read_until(b'\n', &mut buf);
        match got {
            Ok(n) if n > 0 && buf.ends_with(b"\n") => line(Some(String::from_utf8_lossy(&buf).into_owned())),
            _ => break,
        }
    }
    line(None);
}

struct Windows;

impl Platform for Windows {
    fn start(&mut self, setup: &Setup, line: Box<dyn FnMut(Option<String>) + Send>) -> Result<Proc, &'static str> {
        let path = helper_path().ok_or(MISSING)?;
        let _held = hold_checked(&path)?;
        // Read in full each time the helper starts: a changed model is refused.
        for m in [&setup.asr, &setup.vad, &setup.lid] {
            if !std::fs::File::open(&m.path).is_ok_and(|f| m.pin.matches_read(f)) {
                crate::pwarn!("dictation: {} is missing or changed", m.pin.name);
                return Err(DAMAGED);
            }
        }
        spawn(&path, line)
    }

    fn open_mic(&mut self, id: &str, heard: Box<dyn FnMut(Result<Vec<i16>, &'static str>) + Send>) -> Result<Box<dyn Any + Send>, &'static str> {
        super::voice_mic::Capture::open(id, heard).map(|c| Box::new(c) as Box<dyn Any + Send>)
    }

    fn target(&mut self) -> Target {
        super::voice_insert::target()
    }

    fn insert(&mut self, text: &str, target: Target, owner: isize) -> Result<Inserted, &'static str> {
        super::voice_insert::insert(text, target, owner)
    }

    fn undo(&mut self, done: Inserted) -> bool {
        super::voice_insert::undo(done)
    }

    fn key_held(&mut self, key: Hotkey) -> bool {
        super::voice_insert::key_held(key.keys().3)
    }
}

#[cfg(test)]
#[path = "voice_tests.rs"]
mod tests;

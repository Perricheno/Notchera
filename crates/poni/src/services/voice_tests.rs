//! The dictation thread against a fake helper on real pipes and a fake PC: no
//! microphone is opened and nothing is typed. The last test runs the real
//! helper and model on WAV files, when given them.

use super::*;
use poni_core::voice::Chord;
use poni_core::voice::DEFAULT_PACK_FILE;
use std::io::{BufRead, Write};

/// How the fake helper behaves.
#[derive(Clone, Copy, PartialEq)]
enum Act {
    Answers,
    /// Exits on the first audio.
    Crashes,
    /// Says something that isn't the protocol.
    Babbles,
}

#[derive(Default)]
struct Seen {
    started: u32,
    commands: Vec<String>,
    typed: Vec<String>,
    mic_open: bool,
    held: bool,
    refuse: Option<&'static str>,
}

struct Fake {
    act: Act,
    seen: Arc<Mutex<Seen>>,
    /// What the microphone hands over, a block at a time.
    blocks: Vec<Vec<i16>>,
}

struct MicOpen(Arc<Mutex<Seen>>);

impl Drop for MicOpen {
    fn drop(&mut self) {
        self.0.lock().unwrap().mic_open = false;
    }
}

fn helper(act: Act, input: std::io::PipeReader, mut out: std::io::PipeWriter, seen: Arc<Mutex<Seen>>) {
    let mut input = BufReader::new(input);
    let say = |out: &mut std::io::PipeWriter, s: &str| drop(writeln!(out, "{s}"));
    say(&mut out, r#"{"event":"hello","protocol":1}"#);
    loop {
        let mut line = String::new();
        if input.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let v: serde_json::Value = serde_json::from_str(&line).expect("the app writes JSON lines");
        let cmd = v["cmd"].as_str().unwrap().to_string();
        if let Some(n) = v["bytes"].as_u64() {
            let mut raw = vec![0; n as usize];
            input.read_exact(&mut raw).unwrap();
        }
        seen.lock().unwrap().commands.push(cmd.clone());
        match cmd.as_str() {
            "load" => say(&mut out, r#"{"event":"loaded","langs":["en"],"ms":1}"#),
            "audio" if act == Act::Crashes => return,
            "audio" if act == Act::Babbles => say(&mut out, "panic: oh no"),
            "audio" => say(&mut out, r#"{"event":"partial","text":"hello"}"#),
            "end" => say(&mut out, "{\"event\":\"final\",\"text\":\"Hello,\\nworld.\",\"lang\":\"en\"}"),
            "cancel" => say(&mut out, r#"{"event":"cancelled"}"#),
            "quit" => return,
            _ => {}
        }
    }
}

impl Platform for Fake {
    fn start(&mut self, _: &Setup, mut line: Box<dyn FnMut(Option<String>) + Send>) -> Result<Proc, &'static str> {
        self.seen.lock().unwrap().started += 1;
        let (to_helper_r, to_helper_w) = std::io::pipe().unwrap();
        let (from_r, from_w) = std::io::pipe().unwrap();
        let (act, seen) = (self.act, self.seen.clone());
        std::thread::spawn(move || helper(act, to_helper_r, from_w, seen));
        std::thread::spawn(move || read_lines(from_r, &mut line));
        Ok(Proc { input: Box::new(to_helper_w), guard: Box::new(()) })
    }

    fn open_mic(&mut self, _: &str, mut heard: Box<dyn FnMut(Result<Vec<i16>, &'static str>) + Send>) -> Result<Box<dyn Any + Send>, &'static str> {
        self.seen.lock().unwrap().mic_open = true;
        let blocks = self.blocks.clone();
        std::thread::spawn(move || {
            for b in blocks {
                heard(Ok(b));
                std::thread::sleep(Duration::from_millis(10));
            }
        });
        Ok(Box::new(MicOpen(self.seen.clone())))
    }

    fn target(&mut self) -> Target {
        Target { window: 7, focus: 7 }
    }

    fn insert(&mut self, text: &str, target: Target, _: isize) -> Result<Inserted, &'static str> {
        let mut s = self.seen.lock().unwrap();
        if let Some(why) = s.refuse {
            return Err(why);
        }
        s.typed.push(text.to_string());
        Ok(Inserted { target, typed: text.chars().count() })
    }

    fn undo(&mut self, _: Inserted) -> bool {
        self.seen.lock().unwrap().typed.pop().is_some()
    }

    fn key_held(&mut self, _: Chord) -> bool {
        self.seen.lock().unwrap().held
    }
}

fn setup() -> Setup {
    let m = |n: &str| Model { path: PathBuf::from(n), pin: DEFAULT_PACK_FILE };
    Setup { asr: m("asr"), vad: m("vad"), lid: m("lid"), lang: "auto".into() }
}

fn mic(key: Option<Chord>, insert: bool) -> Source {
    Source::Mic { id: String::new(), mode: Mode::HoldOrTap, key, insert, owner: 0 }
}

/// A dictation on the fake PC; `loud` blocks of speech.
fn dictation(act: Act, loud: usize) -> (Dictation, Receiver<Event>, Arc<Mutex<Seen>>) {
    let seen = Arc::new(Mutex::new(Seen::default()));
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let s = seen.clone();
    let platform = move || Box::new(Fake { act, seen: s.clone(), blocks: vec![vec![8000; 1600]; loud] }) as Box<dyn Platform>;
    let d = Dictation::on(Arc::new(move |e| drop(tx.lock().unwrap().send(e))), Arc::new(platform));
    (d, rx, seen)
}

/// Events until `last` is true of one.
fn until(rx: &Receiver<Event>, last: impl Fn(&Event) -> bool) -> Vec<Event> {
    let mut all = Vec::new();
    loop {
        let e = rx.recv_timeout(Duration::from_secs(10)).unwrap_or_else(|_| panic!("no such event after {all:?}"));
        let done = last(&e);
        all.push(e);
        if done {
            return all;
        }
    }
}

fn done(e: &Event) -> bool {
    matches!(e, Event::Done { .. } | Event::Failed(_))
}

fn partial(e: &Event) -> bool {
    matches!(e, Event::Partial { .. })
}

#[test]
fn speaks_stops_and_types_one_line() {
    let (d, rx, seen) = dictation(Act::Answers, 3);
    d.start(setup(), mic(None, true));
    let first = until(&rx, partial);
    assert_eq!(first[0], Event::Listening);
    assert!(seen.lock().unwrap().mic_open);
    d.stop();
    let all = until(&rx, done);
    assert!(all.contains(&Event::Finishing));
    let Some(Event::Done { text, typed: Some(typed), note: None, from_file: false }) = all.last() else { panic!("{all:?}") };
    assert_eq!(text, "Hello, world.", "the helper's newline never reaches another app");
    assert!(!seen.lock().unwrap().mic_open);
    assert_eq!(seen.lock().unwrap().typed, ["Hello, world."]);
    d.undo(*typed);
    assert_eq!(until(&rx, |e| matches!(e, Event::Undone(_))).pop(), Some(Event::Undone(true)));
    // The helper stays for the next one.
    d.start(setup(), mic(None, false));
    until(&rx, partial);
    d.stop();
    let all = until(&rx, done);
    assert!(matches!(all.last(), Some(Event::Done { typed: None, note: None, .. })), "copy only: {all:?}");
    let s = seen.lock().unwrap();
    assert_eq!(s.started, 1);
    assert_eq!(s.commands.iter().filter(|c| *c == "load").count(), 1);
}

#[test]
fn a_held_key_stops_when_let_go() {
    let (d, rx, seen) = dictation(Act::Answers, 100);
    seen.lock().unwrap().held = true;
    d.start(setup(), mic(Some(Chord::AUTO[0]), true));
    until(&rx, partial);
    std::thread::sleep(Duration::from_millis(450));
    seen.lock().unwrap().held = false;
    until(&rx, done);
    assert_eq!(seen.lock().unwrap().typed.len(), 1);
}

#[test]
fn a_tap_keeps_listening() {
    let (d, rx, seen) = dictation(Act::Answers, 5);
    d.start(setup(), mic(Some(Chord::AUTO[3]), true));
    until(&rx, partial);
    std::thread::sleep(Duration::from_millis(300));
    assert!(seen.lock().unwrap().mic_open, "let go at once: still listening");
    d.stop();
    until(&rx, done);
}

#[test]
fn cancel_closes_the_microphone_and_the_next_one_works() {
    let (d, rx, seen) = dictation(Act::Answers, 3);
    d.start(setup(), mic(None, true));
    until(&rx, partial);
    d.cancel();
    until(&rx, |e| *e == Event::Idle);
    assert!(!seen.lock().unwrap().mic_open);
    assert!(seen.lock().unwrap().typed.is_empty());
    d.start(setup(), mic(None, true));
    until(&rx, partial);
    d.stop();
    until(&rx, done);
    assert_eq!(seen.lock().unwrap().typed.len(), 1);
}

#[test]
fn a_crash_or_nonsense_is_said_plainly_and_recovered_from() {
    for act in [Act::Crashes, Act::Babbles] {
        let (d, rx, seen) = dictation(act, 3);
        d.start(setup(), mic(None, true));
        let all = until(&rx, done);
        assert!(matches!(all.last(), Some(Event::Failed(_))), "{all:?}");
        assert!(!seen.lock().unwrap().mic_open);
        d.start(setup(), mic(None, true));
        until(&rx, done);
        assert_eq!(seen.lock().unwrap().started, 2, "a fresh helper");
    }
}

#[test]
fn what_cant_be_typed_is_kept_with_the_reason() {
    let (d, rx, seen) = dictation(Act::Answers, 3);
    seen.lock().unwrap().refuse = Some(super::super::voice_insert::PASSWORD);
    d.start(setup(), mic(None, true));
    until(&rx, partial);
    d.stop();
    let all = until(&rx, done);
    assert!(matches!(all.last(), Some(Event::Done { typed: None, note: Some(n), .. }) if n.contains("password")), "{all:?}");
}

#[test]
fn a_long_silence_stops_a_tapped_one() {
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let seen = Arc::new(Mutex::new(Seen::default()));
    let s = seen.clone();
    // Twelve seconds of nothing, handed over quickly.
    let platform = move || Box::new(Fake { act: Act::Answers, seen: s.clone(), blocks: vec![vec![0; 16000]; 12] }) as Box<dyn Platform>;
    let d = Dictation::on(Arc::new(move |e| drop(tx.lock().unwrap().send(e))), Arc::new(platform));
    d.start(setup(), mic(None, true));
    until(&rx, done);
    assert!(!seen.lock().unwrap().mic_open);
}

#[test]
fn a_wav_file_is_transcribed_and_never_typed() {
    let dir = std::env::temp_dir().join(format!("notchera-voice-wav-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.wav");
    let mut wav = poni_core::meeting::wav_header(16_000, 1, 16, 32_000).to_vec();
    wav.extend(vec![0; 32_000]);
    std::fs::write(&path, wav).unwrap();
    let (d, rx, seen) = dictation(Act::Answers, 0);
    d.start(setup(), Source::File(path));
    let all = until(&rx, done);
    assert!(matches!(all.last(), Some(Event::Done { from_file: true, typed: None, .. })), "{all:?}");
    assert!(seen.lock().unwrap().typed.is_empty());
    d.start(setup(), Source::File(dir.join("gone.wav")));
    assert!(matches!(until(&rx, done).last(), Some(Event::Failed(_))));
    let _ = std::fs::remove_dir_all(dir);
}

// ---------------------------------------------------------------- the real thing

/// The real helper, fed a WAV as if it were the microphone, at its pace.
struct Real {
    exe: PathBuf,
    pcm: Vec<i16>,
    pid: Arc<Mutex<u32>>,
}

impl Platform for Real {
    fn start(&mut self, _: &Setup, mut line: Box<dyn FnMut(Option<String>) + Send>) -> Result<Proc, &'static str> {
        let timed = move |l: Option<String>| {
            if let Some(l) = l.as_deref().filter(|l| l.contains("\"loaded\"")) {
                println!("  helper: {}", l.trim());
            }
            line(l)
        };
        let p = spawn(&self.exe, Box::new(timed))?;
        *self.pid.lock().unwrap() = p.guard.downcast_ref::<Child>().map_or(0, |c| c.child.id());
        Ok(p)
    }

    fn open_mic(&mut self, _: &str, mut heard: Box<dyn FnMut(Result<Vec<i16>, &'static str>) + Send>) -> Result<Box<dyn Any + Send>, &'static str> {
        let pcm = self.pcm.clone();
        std::thread::spawn(move || {
            let t0 = Instant::now();
            for (i, b) in pcm.chunks(1600).enumerate() {
                std::thread::sleep(Duration::from_millis(100 * i as u64).saturating_sub(t0.elapsed()));
                heard(Ok(b.to_vec()));
            }
        });
        Ok(Box::new(()))
    }

    fn target(&mut self) -> Target {
        Target::default()
    }

    fn insert(&mut self, _: &str, _: Target, _: isize) -> Result<Inserted, &'static str> {
        panic!("the real test only copies")
    }

    fn undo(&mut self, _: Inserted) -> bool {
        false
    }

    fn key_held(&mut self, _: Chord) -> bool {
        false
    }
}

/// (peak working set, private bytes' peak) of a process, in MB.
fn memory(pid: u32) -> (f64, f64) {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return (0.0, 0.0) };
        let mut c = PROCESS_MEMORY_COUNTERS::default();
        let _ = GetProcessMemoryInfo(p, &mut c, std::mem::size_of_val(&c) as u32);
        let _ = windows::Win32::Foundation::CloseHandle(p);
        (c.PeakWorkingSetSize as f64 / 1e6, c.PeakPagefileUsage as f64 / 1e6)
    }
}

/// `NOTCHERA_VOICE_EXE`: the built helper. `NOTCHERA_VOICE_MODELS`: a folder
/// with the three model files. `NOTCHERA_VOICE_WAVS`: a folder of WAVs, each
/// with a `.txt` of what is said. Prints the transcripts and the numbers.
/// Opens no microphone and types nothing.
#[test]
#[ignore = "needs the helper, the models and WAV files"]
fn real_helper_and_model() {
    let var = |n: &str| PathBuf::from(std::env::var(n).unwrap_or_else(|_| panic!("{n} isn't set")));
    let (exe, models, wavs) = (var("NOTCHERA_VOICE_EXE"), var("NOTCHERA_VOICE_MODELS"), var("NOTCHERA_VOICE_WAVS"));
    let model = |pin: AddonFile| {
        let path = models.join(pin.name);
        assert!(pin.matches_read(std::fs::File::open(&path).unwrap()), "{} isn't the pinned file", pin.name);
        Model { path, pin }
    };
    let real = Setup { asr: model(DEFAULT_PACK_FILE), vad: model(voice::VAD_FILE), lid: model(voice::LID_FILE), lang: "auto".into() };
    let mut files: Vec<PathBuf> = std::fs::read_dir(&wavs).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "wav")).collect();
    files.sort();
    let pid = Arc::new(Mutex::new(0));
    for live in [false, true] {
        for path in &files {
            let pcm = voice::wav_samples(&std::fs::read(path).unwrap()).unwrap();
            let secs = pcm.len() as f64 / RATE;
            let said = std::fs::read_to_string(path.with_extension("txt")).unwrap_or_default();
            let (tx, rx) = mpsc::channel();
            let tx = Mutex::new(tx);
            let (e, p, audio) = (exe.clone(), pid.clone(), pcm.clone());
            let platform = move || Box::new(Real { exe: e.clone(), pcm: audio.clone(), pid: p.clone() }) as Box<dyn Platform>;
            let d = Dictation::on(Arc::new(move |e| drop(tx.lock().unwrap().send(e))), Arc::new(platform));
            let started = Instant::now();
            let source = if live { mic(None, false) } else { Source::File(path.clone()) };
            d.start(real.clone(), source);
            let (mut first, mut partials, mut ended, mut finished) = (None, 0, false, None);
            let text = loop {
                // Live: stop once the whole file has been handed over.
                if live && !ended && started.elapsed().as_secs_f64() > secs + 0.3 {
                    ended = true;
                    finished = Some(Instant::now());
                    d.stop();
                }
                match rx.recv_timeout(Duration::from_millis(20)) {
                    Ok(Event::Partial { .. }) => {
                        partials += 1;
                        first.get_or_insert(started.elapsed().as_secs_f64());
                    }
                    Ok(Event::Done { text, .. }) => break text,
                    Ok(Event::Failed(why)) => panic!("{why}"),
                    _ => assert!(started.elapsed() < Duration::from_secs(120), "no answer"),
                }
            };
            let (ws, private) = memory(*pid.lock().unwrap());
            let name = path.file_stem().unwrap().to_string_lossy().into_owned();
            if live {
                println!(
                    "{name} live: {secs:.1} s of audio, first words after {:.1} s, {partials} updates, result {:.2} s after stopping\n  said:  {said}\n  heard: {text}",
                    first.unwrap_or(0.0),
                    finished.map_or(0.0, |f| f.elapsed().as_secs_f64())
                );
            } else {
                let t = started.elapsed().as_secs_f64();
                println!("{name} file: {secs:.1} s of audio in {t:.2} s with loading ({:.1}x real time), peak memory {ws:.0} MB (private {private:.0} MB)\n  said:  {said}\n  heard: {text}", secs / t);
            }
            drop(d);
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

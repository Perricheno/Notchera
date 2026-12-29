// SPDX-License-Identifier: GPL-3.0-or-later
//! `notchera-voice`: speech recognition (tinyasr) as a child process. The
//! protocol is in README.md: JSON lines, with raw audio after `audio` lines.

use serde_json::{json, Value};
use std::io::{self, BufRead, Read, Write};
use std::time::Instant;
use tinyasr::{lid, Event, Files, Models, Options, Session, Transcription, Word, DEFAULT_BEAM, SAMPLE_RATE};

const PROTOCOL: u32 = 1;
/// The longest line accepted, and the largest audio block and recording.
const MAX_LINE: u64 = 16 * 1024;
const MAX_BLOCK: usize = 16 * 1024 * 1024;
const MAX_SAMPLES: usize = SAMPLE_RATE as usize * 60 * 60;
/// The largest a model may unpack to.
const MAX_MODEL: u64 = 256 * 1024 * 1024;
/// With `auto`, this much speech is heard before the language is chosen and
/// live text starts, and this much audio at the most.
const DETECT_SPEECH_S: f32 = 1.2;
const DETECT_MOST_S: f32 = 4.0;

#[derive(Debug, PartialEq)]
enum Request {
    Load { asr: String, vad: String, lid: String, threads: usize },
    Begin { lang: String, live: bool },
    Audio(Vec<f32>),
    End,
    Cancel,
    Quit,
}

/// The next request; `Ok(None)` at the end of stdin. An unreadable line is
/// `Err`: after it nothing can be trusted to be a line, so the helper exits.
fn read_request(input: &mut impl BufRead) -> io::Result<Option<Request>> {
    let bad = |what: &str| io::Error::new(io::ErrorKind::InvalidData, what.to_string());
    let mut line = String::new();
    if input.by_ref().take(MAX_LINE).read_line(&mut line)? == 0 {
        return Ok(None);
    }
    if !line.ends_with('\n') {
        return Err(bad("a line too long or cut off"));
    }
    let v: Value = serde_json::from_str(line.trim()).map_err(|_| bad("not a JSON line"))?;
    let text = |key: &str| v[key].as_str().unwrap_or_default().to_string();
    Ok(Some(match v["cmd"].as_str() {
        Some("load") => Request::Load { asr: text("asr"), vad: text("vad"), lid: text("lid"), threads: v["threads"].as_u64().unwrap_or(2).clamp(1, 16) as usize },
        Some("begin") => Request::Begin { lang: text("lang"), live: v["live"].as_bool().unwrap_or(true) },
        Some("audio") => {
            let n = v["bytes"].as_u64().ok_or_else(|| bad("audio without a size"))? as usize;
            if n > MAX_BLOCK || n % 2 != 0 {
                return Err(bad("an audio block of an impossible size"));
            }
            let mut raw = vec![0u8; n];
            input.read_exact(&mut raw)?;
            Request::Audio(raw.chunks_exact(2).map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0).collect())
        }
        Some("end") => Request::End,
        Some("cancel") => Request::Cancel,
        Some("quit") => Request::Quit,
        _ => return Err(bad("an unknown command")),
    }))
}

fn send(out: &mut impl Write, v: Value) -> io::Result<()> {
    writeln!(out, "{v}")?;
    out.flush()
}

fn failed(out: &mut impl Write, message: impl std::fmt::Display) -> io::Result<()> {
    send(out, json!({ "event": "error", "message": message.to_string() }))
}

/// Words as text: a space between them unless the word joins the one before.
fn text_of<'a>(words: impl IntoIterator<Item = &'a Word>) -> String {
    let mut s = String::new();
    for w in words {
        if !s.is_empty() && !w.join {
            s.push(' ');
        }
        s.push_str(&w.text);
    }
    s
}

fn unpack(path: &str) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("cannot open a model file ({e})"))?;
    let mut data = Vec::new();
    flate2::read::GzDecoder::new(io::BufReader::new(file)).take(MAX_MODEL + 1).read_to_end(&mut data).map_err(|e| format!("a model file is damaged ({e})"))?;
    if data.len() as u64 > MAX_MODEL {
        return Err("a model file is too large".into());
    }
    Ok(data)
}

struct Engine {
    models: Models,
    lid: Option<lid::Model>,
}

impl Engine {
    fn load(asr: &str, vad: &str, lid_path: &str, threads: usize) -> Result<Engine, String> {
        let vad = unpack(vad)?;
        let mut models = Models::load(Files { asr: &unpack(asr)?, vad: &vad }).map_err(str::to_string)?;
        models.set_threads(threads);
        let lid = if lid_path.is_empty() {
            None
        } else {
            let mut m = lid::Model::from_bytes(&unpack(lid_path)?).map_err(str::to_string)?;
            m.set_vad(&vad).map_err(str::to_string)?;
            m.set_threads(threads);
            Some(m)
        };
        Ok(Engine { models, lid })
    }

    /// The language to recognize `audio` in: the one asked for, or, for
    /// `auto`, the likeliest of the pack's (its first without a detector).
    fn language(&self, asked: &str, audio: &[f32]) -> String {
        if asked != "auto" && !asked.is_empty() {
            return asked.to_string();
        }
        let langs = self.models.langs();
        let first = || langs.first().map_or_else(String::new, |l| l.to_string());
        match &self.lid {
            Some(lid) if langs.len() > 1 => lid.detect(audio, &langs).map_or_else(first, |(l, _)| l),
            _ => first(),
        }
    }

    /// Whether enough has been heard to choose a language.
    fn enough_to_detect(&self, audio: &[f32]) -> bool {
        let secs = audio.len() as f32 / SAMPLE_RATE as f32;
        secs >= DETECT_MOST_S
            || (secs >= DETECT_SPEECH_S && self.lid.as_ref().and_then(|l| l.speech(audio)).is_none_or(|s| s.len() as f32 >= DETECT_SPEECH_S * SAMPLE_RATE as f32))
    }
}

/// The live pass of one recording.
struct Live<'m> {
    session: Session<'m>,
    committed: Vec<Word>,
    open: Vec<Word>,
    shown: String,
}

impl<'m> Live<'m> {
    fn new(models: &'m Models, lang: &str) -> Result<Live<'m>, String> {
        Ok(Live { session: Session::new(models, lang, Options::default())?, committed: Vec::new(), open: Vec::new(), shown: String::new() })
    }

    fn take(&mut self, events: Vec<Event>, out: &mut impl Write) -> io::Result<()> {
        for e in events {
            match e {
                Event::Commit(words) => {
                    self.committed.extend(words);
                    self.open.clear();
                }
                Event::Replace(words) => self.committed = words,
                Event::Partial { mut open, tail } => {
                    open.extend(tail);
                    self.open = open;
                }
                Event::Eou { .. } => {}
            }
        }
        let text = text_of(self.committed.iter().chain(&self.open));
        if text != self.shown {
            self.shown = text;
            send(out, json!({ "event": "partial", "text": self.shown }))?;
        }
        Ok(())
    }
}

/// One recording, from `begin` to its `final`. False: stdin ended or `quit`.
fn recording(engine: &Engine, asked: &str, live: bool, input: &mut impl BufRead, out: &mut impl Write) -> io::Result<bool> {
    let mut audio: Vec<f32> = Vec::new();
    let mut session: Option<Live> = None;
    // Kept after the first failure, so it is said once.
    let mut broken = false;
    loop {
        match read_request(input)? {
            None | Some(Request::Quit) => return Ok(false),
            Some(Request::Cancel) => {
                send(out, json!({ "event": "cancelled" }))?;
                return Ok(true);
            }
            Some(Request::End) => break,
            Some(Request::Audio(block)) => {
                if broken || audio.len() + block.len() > MAX_SAMPLES {
                    continue;
                }
                audio.extend_from_slice(&block);
                if !live {
                    continue;
                }
                let new = if session.is_some() {
                    &block[..]
                } else if asked != "auto" || engine.enough_to_detect(&audio) {
                    match Live::new(&engine.models, &engine.language(asked, &audio)) {
                        Ok(s) => session = Some(s),
                        Err(e) => {
                            broken = true;
                            failed(out, e)?;
                            continue;
                        }
                    }
                    &audio[..]
                } else {
                    continue;
                };
                if let Some(s) = session.as_mut() {
                    let events = s.session.push(new);
                    s.take(events, out)?;
                }
            }
            Some(Request::Load { .. } | Request::Begin { .. }) => failed(out, "a recording is already under way")?,
        }
    }
    if broken {
        return Ok(true);
    }
    let started = Instant::now();
    let lang = engine.language(asked, &audio);
    let audio_s = audio.len() as f32 / SAMPLE_RATE as f32;
    let mut pass = match Transcription::new(&engine.models, &lang, DEFAULT_BEAM) {
        Ok(p) => p,
        Err(e) => {
            failed(out, e)?;
            return Ok(true);
        }
    };
    let mut words: Vec<Word> = Vec::new();
    // Fed a minute at a time, so a long file says how far it is.
    let mut chunks = audio.chunks(SAMPLE_RATE as usize * 60).peekable();
    while let Some(chunk) = chunks.next() {
        pass.push(chunk);
        if chunks.peek().is_none() {
            pass.finish();
        }
        while let Some(piece) = pass.next() {
            words.extend(piece);
            if !live {
                let progress = (pass.position() / audio_s.max(0.1)).clamp(0.0, 1.0);
                send(out, json!({ "event": "partial", "text": text_of(&words), "progress": progress }))?;
            }
        }
    }
    let mut text = text_of(&words);
    // Should the second pass hear nothing, the live pass's words stand.
    if text.is_empty() {
        if let Some(s) = session.as_mut() {
            let events = s.session.finish();
            s.take(events, &mut io::sink())?;
            text = s.shown.clone();
        }
    }
    send(out, json!({ "event": "final", "text": text, "lang": lang, "audio_s": audio_s, "ms": started.elapsed().as_millis() as u64 }))?;
    Ok(true)
}

fn serve(input: &mut impl BufRead, out: &mut impl Write) -> io::Result<()> {
    send(out, json!({ "event": "hello", "protocol": PROTOCOL }))?;
    let mut engine: Option<Engine> = None;
    loop {
        match read_request(input)? {
            None | Some(Request::Quit) => return Ok(()),
            Some(Request::Load { asr, vad, lid, threads }) => {
                let started = Instant::now();
                // The old models go before the new ones load.
                engine = None;
                match Engine::load(&asr, &vad, &lid, threads) {
                    Ok(e) => {
                        send(out, json!({ "event": "loaded", "langs": e.models.langs(), "ms": started.elapsed().as_millis() as u64 }))?;
                        engine = Some(e);
                    }
                    Err(e) => failed(out, e)?,
                }
            }
            Some(Request::Begin { lang, live }) => match &engine {
                Some(e) => {
                    if !recording(e, &lang, live, input, out)? {
                        return Ok(());
                    }
                }
                None => failed(out, "no models are loaded")?,
            },
            // Left over from a recording that was refused.
            Some(Request::Audio(_) | Request::End) => {}
            Some(Request::Cancel) => send(out, json!({ "event": "cancelled" }))?,
        }
    }
}

fn main() {
    let (stdin, stdout) = (io::stdin(), io::stdout());
    if let Err(e) = serve(&mut io::BufReader::new(stdin.lock()), &mut stdout.lock()) {
        eprintln!("notchera-voice: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn requests(bytes: &[u8]) -> io::Result<Vec<Request>> {
        let mut input = bytes;
        let mut all = Vec::new();
        while let Some(r) = read_request(&mut input)? {
            all.push(r);
        }
        Ok(all)
    }

    #[test]
    fn lines_and_the_audio_after_them() {
        let mut bytes = b"{\"cmd\":\"begin\",\"lang\":\"auto\",\"live\":true}\n{\"cmd\":\"audio\",\"bytes\":4}\n".to_vec();
        bytes.extend([0x00, 0x40, 0x00, 0xC0]);
        bytes.extend(b"{\"cmd\":\"end\"}\n");
        assert_eq!(requests(&bytes).unwrap(), [Request::Begin { lang: "auto".into(), live: true }, Request::Audio(vec![0.5, -0.5]), Request::End]);
    }

    #[test]
    fn garbage_and_impossible_sizes_end_it() {
        for bad in ["hello\n", "{\"cmd\":\"dance\"}\n", "{\"cmd\":\"audio\",\"bytes\":3}\n", "{\"cmd\":\"audio\",\"bytes\":999999999}\n", "{\"cmd\":\"audio\",\"bytes\":8}\nab", "{\"cmd\":\"end\"}"] {
            assert!(requests(bad.as_bytes()).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn without_models_it_says_so_and_stays() {
        let mut out = Vec::new();
        let input = b"{\"cmd\":\"begin\",\"lang\":\"ru\"}\n{\"cmd\":\"load\",\"asr\":\"nowhere\",\"vad\":\"nowhere\"}\n{\"cmd\":\"cancel\"}\n{\"cmd\":\"quit\"}\n";
        serve(&mut &input[..], &mut out).unwrap();
        let out = String::from_utf8(out).unwrap();
        let events: Vec<Value> = out.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        let kinds: Vec<&str> = events.iter().map(|e| e["event"].as_str().unwrap()).collect();
        assert_eq!(kinds, ["hello", "error", "error", "cancelled"]);
        assert_eq!(events[0]["protocol"], 1);
    }

    #[test]
    fn joined_words_have_no_space() {
        let w = |t: &str, join| Word { text: t.into(), start: 0.0, end: 0.0, join };
        assert_eq!(text_of(&[w("a", false), w("b", false), w("c", true)]), "a bc");
    }
}

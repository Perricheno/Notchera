//! Dictation, the part without Windows: its settings, the language packs, the
//! messages exchanged with the `notchera-voice` helper (`voice/README.md`),
//! the hotkey's hold-or-tap rule, the stop on silence, WAV files and the
//! history. The recognizer is a separate program under its own licence; this
//! module only speaks its protocol.

use crate::addons::{AddonFile, DICTATION};
use crate::meeting::{Downmix, SampleFormat, RATE};
use serde::{Deserialize, Serialize};

/// The longest dictation.
pub const MAX_SECS: f64 = 5.0 * 60.0;
/// A press shorter than this is a tap (start, and tap again to stop); a
/// longer one is held to talk.
pub const HOLD_S: f64 = 0.35;
/// Tapped: stop after this much quiet once something was said.
pub const SILENCE_S: f64 = 4.0;
/// Tapped: stop if nothing at all is said for this long.
pub const NOTHING_S: f64 = 10.0;
/// How long the card after a dictation stays.
pub const CARD_S: f64 = 6.0;
/// The helper stays loaded this long after the last dictation, then exits.
pub const WARM_S: u64 = 120;
/// Longer text is pasted rather than typed.
pub const TYPE_MOST: usize = 200;
/// The history keeps this many.
pub const HISTORY_MOST: usize = 50;
/// The helper's protocol this app speaks.
pub const PROTOCOL: u64 = 1;
/// The largest WAV file transcribed.
pub const WAV_MOST_BYTES: u64 = 200 * 1024 * 1024;

// ---------------------------------------------------------------- settings

/// A shortcut: its modifiers and one Windows virtual key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Chord {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    pub key: u16,
}

const VK_TAB: u16 = 0x09;
const VK_RETURN: u16 = 0x0D;
const VK_PAUSE: u16 = 0x13;
const VK_ESCAPE: u16 = 0x1B;
const VK_SPACE: u16 = 0x20;
const VK_DELETE: u16 = 0x2E;
const VK_F1: u16 = 0x70;
const VK_F4: u16 = 0x73;
const VK_F9: u16 = 0x78;
const VK_F24: u16 = 0x87;
const VK_SCROLL: u16 = 0x91;

impl Chord {
    const fn new(ctrl: bool, alt: bool, shift: bool, key: u16) -> Chord {
        Chord { ctrl, alt, shift, win: false, key }
    }

    /// Tried in this order while the person hasn't pressed one of their own;
    /// the first that nothing else has is used. None is a Windows shortcut, a
    /// character on an AltGr layout, or the quick-entry key of Claude
    /// (Ctrl+Alt+Space), ChatGPT (Alt+Space) or 1Password (Ctrl+Shift+Space).
    /// Letting go of Alt+Shift or Ctrl+Shift can switch the keyboard layout,
    /// so the ones holding neither pair come first.
    pub const AUTO: [Chord; 5] = [
        Chord::new(true, true, false, VK_RETURN),
        Chord::new(true, true, false, VK_F9),
        Chord::new(false, false, false, VK_F9),
        Chord::new(false, true, true, VK_SPACE),
        Chord::new(true, true, true, VK_SPACE),
    ];

    /// The key's name, for the keys that can be part of a shortcut.
    fn key_name(key: u16) -> Option<String> {
        let fixed = match key {
            0x08 => "Backspace",
            VK_TAB => "Tab",
            0x0D => "Enter",
            VK_PAUSE => "Pause",
            VK_ESCAPE => "Esc",
            VK_SPACE => "Space",
            0x21 => "Page Up",
            0x22 => "Page Down",
            0x23 => "End",
            0x24 => "Home",
            0x25 => "Left",
            0x26 => "Up",
            0x27 => "Right",
            0x28 => "Down",
            0x2D => "Insert",
            VK_DELETE => "Delete",
            0x6A => "Num *",
            0x6B => "Num +",
            0x6D => "Num -",
            0x6E => "Num .",
            0x6F => "Num /",
            VK_SCROLL => "Scroll Lock",
            0xBA => ";",
            0xBB => "=",
            0xBC => ",",
            0xBD => "-",
            0xBE => ".",
            0xBF => "/",
            0xC0 => "`",
            0xDB => "[",
            0xDC | 0xE2 => "\\",
            0xDD => "]",
            0xDE => "'",
            0x30..=0x39 | 0x41..=0x5A => return Some(char::from(key as u8).to_string()),
            0x60..=0x69 => return Some(format!("Num {}", key - 0x60)),
            VK_F1..=VK_F24 => return Some(format!("F{}", key - VK_F1 + 1)),
            _ => return None,
        };
        Some(fixed.to_string())
    }

    pub fn label(self) -> String {
        let mut out = String::new();
        for (held, name) in [(self.ctrl, "Ctrl+"), (self.alt, "Alt+"), (self.shift, "Shift+"), (self.win, "Win+")] {
            if held {
                out.push_str(name);
            }
        }
        out + &Self::key_name(self.key).unwrap_or_else(|| format!("key {}", self.key))
    }

    /// Why the person can't have this one, in a few words.
    pub fn refusal(self) -> Option<&'static str> {
        const TYPING: &str = "That gets in the way of typing. Add Ctrl+Shift or Alt+Shift.";
        let function = (VK_F1..=VK_F24).contains(&self.key);
        let types = matches!(self.key, 0x30..=0x39 | 0x41..=0x5A | 0x60..=0x6F | 0xBA..=0xC0 | 0xDB..=0xE2);
        if Self::key_name(self.key).is_none() {
            return Some("That key can't be used.");
        }
        if self.win {
            return Some("Windows keeps the Windows key for itself.");
        }
        if self.key == VK_ESCAPE {
            return Some("Esc cancels dictation.");
        }
        if self.key == VK_TAB || (self.alt && self.key == VK_F4) || (self.ctrl && self.alt && self.key == VK_DELETE) {
            return Some("Windows uses that one.");
        }
        // F12 is the debugger's; F1, F5 and F11 are Help, Reload and Full screen.
        if function && !self.ctrl && !self.alt && !self.shift && matches!(self.key - VK_F1 + 1, 1 | 5 | 11 | 12) {
            return Some("Apps need that key. Add Ctrl or Alt.");
        }
        if function || (!self.ctrl && !self.alt && !self.shift && matches!(self.key, VK_PAUSE | VK_SCROLL)) {
            return None;
        }
        if !self.ctrl && !self.alt {
            return Some(TYPING);
        }
        // AltGr is Ctrl+Alt, with Shift for the capitals.
        if self.ctrl && self.alt && types {
            return Some("Ctrl+Alt types characters on some keyboards (AltGr).");
        }
        if !(self.shift || (self.ctrl && self.alt)) {
            return Some("Apps use that one. Add Shift.");
        }
        // Show over games, and the Script page.
        if self.alt && self.shift && !self.ctrl && matches!(self.key, 0x46 | 0x53) {
            return Some("Notchera already uses that one.");
        }
        None
    }

    /// A shortcut as versions that only had a list saved it. Ctrl+Alt+Space
    /// was what everyone got, so it doesn't count as chosen.
    fn from_list(name: &str) -> Option<Chord> {
        Some(match name {
            "CtrlShiftSpace" => Chord::new(true, false, true, VK_SPACE),
            "CtrlAltD" => Chord::new(true, true, false, b'D' as u16),
            "AltShiftD" => Chord::new(false, true, true, b'D' as u16),
            "F8" => Chord::new(false, false, false, 0x77),
            "F9" => Chord::new(false, false, false, 0x78),
            _ => return None,
        })
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    #[default]
    HoldOrTap,
    Hold,
    Tap,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::HoldOrTap, Mode::Hold, Mode::Tap];

    pub fn label(self) -> &'static str {
        match self {
            Mode::HoldOrTap => "Hold or tap",
            Mode::Hold => "Hold to talk",
            Mode::Tap => "Tap to start and stop",
        }
    }

    /// What letting the key go after `held` seconds does: true stops, false
    /// keeps listening (until the next tap).
    pub fn stops_on_release(self, held: f64) -> bool {
        match self {
            Mode::HoldOrTap => held >= HOLD_S,
            Mode::Hold => true,
            Mode::Tap => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceSettings {
    /// The shortcut the person pressed; None: the first free of
    /// [`Chord::AUTO`].
    pub shortcut: Option<Chord>,
    /// From versions with a list to choose from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hotkey: Option<String>,
    pub mode: Mode,
    /// A language pack's id ([`PACKS`]).
    pub pack: String,
    /// One of the pack's languages, or "auto".
    pub lang: String,
    /// The microphone's Windows id; empty: the default one.
    pub mic: String,
    /// Put the text where the person was; off: only copy it.
    pub insert: bool,
    /// Keep the last dictations, sealed, on this PC.
    pub history: bool,
}

impl Default for VoiceSettings {
    fn default() -> Self {
        VoiceSettings { shortcut: None, hotkey: None, mode: Mode::default(), pack: PACKS[0].id.to_string(), lang: AUTO.to_string(), mic: String::new(), insert: true, history: false }
    }
}

pub const AUTO: &str = "auto";

impl VoiceSettings {
    /// The shortcut the person chose, if they did.
    pub fn chosen(&self) -> Option<Chord> {
        self.shortcut.or_else(|| self.hotkey.as_deref().and_then(Chord::from_list))
    }

    /// Choose one, or (None) leave it to the app.
    pub fn choose(&mut self, shortcut: Option<Chord>) {
        self.shortcut = shortcut;
        self.hotkey = None;
    }

    pub fn pack(&self) -> &'static Pack {
        PACKS.iter().find(|p| p.id == self.pack).unwrap_or(&PACKS[0])
    }

    /// The language to ask for: the chosen one if the pack has it.
    pub fn language(&self) -> &str {
        if self.pack().langs.iter().any(|(code, _)| *code == self.lang) {
            &self.lang
        } else {
            AUTO
        }
    }

    /// The next of "auto" and the pack's languages.
    pub fn next_language(&self) -> String {
        let all: Vec<&str> = std::iter::once(AUTO).chain(self.pack().langs.iter().map(|(c, _)| *c)).collect();
        let at = all.iter().position(|c| *c == self.language()).unwrap_or(0);
        all[(at + 1) % all.len()].to_string()
    }

    pub fn language_label(&self) -> &'static str {
        self.pack().langs.iter().find(|(c, _)| *c == self.language()).map_or("Auto", |(_, name)| name)
    }
}

// ---------------------------------------------------------------- language packs

/// A recognizer for a few languages, downloaded when first chosen.
#[derive(Debug, PartialEq)]
pub struct Pack {
    pub id: &'static str,
    pub title: &'static str,
    /// (code, name) as the model names them.
    pub langs: &'static [(&'static str, &'static str)],
    pub file: AddonFile,
}

/// The pinned revision of https://huggingface.co/TelegramMessenger/TinyASR.
macro_rules! model_url {
    ($name:literal) => {
        concat!("https://huggingface.co/TelegramMessenger/TinyASR/resolve/fd84d0d9d53869464859e521b7e783ddae89f056/models/", $name)
    };
}

macro_rules! model_file {
    ($name:literal, $size:literal, $sha:literal) => {
        AddonFile { name: $name, size: $size, sha256: $sha, url: Some(model_url!($name)) }
    };
}

/// Silero VAD (MIT) and tinylid, which every pack uses.
pub const VAD_FILE: AddonFile = model_file!("silero_vad.onnx.gz", 1_936_861, "4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13");
pub const LID_FILE: AddonFile = model_file!("tinylid.bin.gz", 3_877_996, "40237963d6012b31ac8a62a3efe887f0a1a1a07ed6dd99bf0b3e48b739029876");
/// The pack that comes with switching dictation on.
pub const DEFAULT_PACK_FILE: AddonFile = model_file!("en-ru-uk.tzf.gz", 33_400_935, "5215d4e6c90b9c119f1267862d83833ba5b6ea9c28c5df4ebefe4265e26f2f53");

pub const PACKS: &[Pack] = &[
    Pack { id: "en-ru-uk", title: "Russian, English, Ukrainian", langs: &[("ru", "Russian"), ("en", "English"), ("uk", "Ukrainian")], file: DEFAULT_PACK_FILE },
    Pack { id: "kk-ky", title: "Kazakh, Kyrgyz", langs: &[("kk", "Kazakh"), ("ky", "Kyrgyz")], file: model_file!("kk-ky.tzf.gz", 37_766_858, "9af0bc3bb49824d7c5e02a9f81118b19d5d8984af75479a8ab18e8e0ccc7bd12") },
    Pack { id: "tr-az", title: "Turkish, Azerbaijani", langs: &[("tr", "Turkish"), ("az", "Azerbaijani")], file: model_file!("tr-az.tzf.gz", 31_313_496, "8c24de3262e4615cb0734a32be7ebf9e48eaddf60d9a9bfd4f95d16bb0691a78") },
    Pack { id: "uz", title: "Uzbek", langs: &[("uz", "Uzbek")], file: model_file!("uz.tzf.gz", 34_192_838, "28593eb4d94907077162a508c3953913e25ee1ae7e1c49888812e86e4a955546") },
    Pack { id: "tg", title: "Tajik", langs: &[("tg", "Tajik")], file: model_file!("tg.tzf.gz", 36_742_394, "362f72d70df36b7c7dfeb78b440165d2c3035468dcb39eed0997aa371ebe2f69") },
    Pack { id: "tt-ba", title: "Tatar, Bashkir", langs: &[("tt", "Tatar"), ("ba", "Bashkir")], file: model_file!("tt-ba.tzf.gz", 37_754_681, "3417ec872ce7cd9fff0935534a01d788d05b66d5c3e1b6c84f2b46d020442052") },
    Pack { id: "en-es-it-pt", title: "English, Spanish, Italian, Portuguese", langs: &[("en", "English"), ("es", "Spanish"), ("it", "Italian"), ("pt", "Portuguese")], file: model_file!("en-es-it-pt.tzf.gz", 32_201_841, "7f2dcfcf16abd076769291aff538afa48ae08697c1ec69b90c7b9896f28b2e20") },
    Pack { id: "fr-de", title: "French, German", langs: &[("fr", "French"), ("de", "German")], file: model_file!("fr-de.tzf.gz", 32_274_593, "bad824503ae2250abab9004e36e863746e540209e01200a2294314e185a6b226") },
];

/// The pack after `id`.
pub fn next_pack(id: &str) -> &'static Pack {
    let at = PACKS.iter().position(|p| p.id == id).unwrap_or(0);
    &PACKS[(at + 1) % PACKS.len()]
}

/// Whether `file` comes with the add-on itself (the others are fetched when
/// their pack is chosen).
pub fn comes_with_add_on(file: &AddonFile) -> bool {
    DICTATION.files.iter().any(|f| f.name == file.name)
}

// ---------------------------------------------------------------- the helper's protocol

/// A line to the helper. `Audio`'s bytes follow its line.
#[derive(Debug, PartialEq)]
pub enum Request<'a> {
    Load { asr: &'a str, vad: &'a str, lid: &'a str, threads: usize },
    Begin { lang: &'a str, live: bool },
    Audio(&'a [i16]),
    End,
    Cancel,
    Quit,
}

impl Request<'_> {
    pub fn bytes(&self) -> Vec<u8> {
        use serde_json::json;
        let line = match self {
            Request::Load { asr, vad, lid, threads } => json!({ "cmd": "load", "asr": asr, "vad": vad, "lid": lid, "threads": threads }),
            Request::Begin { lang, live } => json!({ "cmd": "begin", "lang": lang, "live": live }),
            Request::Audio(pcm) => json!({ "cmd": "audio", "bytes": pcm.len() * 2 }),
            Request::End => json!({ "cmd": "end" }),
            Request::Cancel => json!({ "cmd": "cancel" }),
            Request::Quit => json!({ "cmd": "quit" }),
        };
        let mut out = line.to_string().into_bytes();
        out.push(b'\n');
        if let Request::Audio(pcm) = self {
            out.extend(pcm.iter().flat_map(|s| s.to_le_bytes()));
        }
        out
    }
}

/// A line from the helper.
#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    Hello { protocol: u64 },
    Loaded,
    Partial { text: String, progress: Option<f32> },
    Final { text: String, lang: String },
    Cancelled,
    Error(String),
}

/// The most of a line, or of a text, taken from the helper.
pub const REPLY_MOST: usize = 1024 * 1024;

pub fn reply(line: &str) -> Option<Reply> {
    if line.len() > REPLY_MOST {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
    let text = |key: &str| clean(v[key].as_str().unwrap_or_default());
    Some(match v["event"].as_str()? {
        "hello" => Reply::Hello { protocol: v["protocol"].as_u64()? },
        "loaded" => Reply::Loaded,
        "partial" => Reply::Partial { text: text("text"), progress: v["progress"].as_f64().map(|p| p.clamp(0.0, 1.0) as f32) },
        "final" => Reply::Final { text: text("text"), lang: text("lang") },
        "cancelled" => Reply::Cancelled,
        "error" => Reply::Error(text("message")),
        _ => return None,
    })
}

/// Text as it may be shown and typed: one line, no control characters (a
/// newline or a tab typed into another app presses its buttons).
pub fn clean(text: &str) -> String {
    let spaced: String = text.chars().map(|c| if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') { ' ' } else { c }).collect();
    spaced.split_whitespace().collect::<Vec<_>>().join(" ")
}

// ---------------------------------------------------------------- loudness and silence

/// The loudness of a block, 0..1 (root mean square).
pub fn loudness(pcm: &[i16]) -> f32 {
    if pcm.is_empty() {
        return 0.0;
    }
    let sum: f64 = pcm.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    ((sum / pcm.len() as f64).sqrt() / 32768.0) as f32
}

/// The level meter's height for a loudness: speech spans most of it.
pub fn meter(loudness: f32) -> f32 {
    // -55 dB and below is empty, -10 dB is full.
    let db = 20.0 * loudness.max(1e-6).log10();
    ((db + 55.0) / 45.0).clamp(0.0, 1.0)
}

/// Tells a tapped dictation when to stop by itself.
#[derive(Clone, Debug)]
pub struct Silence {
    /// The room's own noise, followed slowly upwards and at once downwards.
    floor: f32,
    said: bool,
    quiet_s: f64,
}

impl Default for Silence {
    fn default() -> Self {
        Silence { floor: 0.02, said: false, quiet_s: 0.0 }
    }
}

impl Silence {
    /// Take `secs` of audio this loud. True: stop now.
    pub fn take(&mut self, loudness: f32, secs: f64) -> bool {
        self.floor = if loudness < self.floor { loudness } else { self.floor + (loudness - self.floor) * (secs as f32 * 0.05).min(1.0) };
        if loudness > (self.floor * 3.0).max(0.008) {
            self.said = true;
            self.quiet_s = 0.0;
        } else {
            self.quiet_s += secs;
        }
        self.quiet_s >= if self.said { SILENCE_S } else { NOTHING_S }
    }

    /// New words came: that was speech, however quiet.
    pub fn heard_words(&mut self) {
        self.said = true;
        self.quiet_s = 0.0;
    }
}

// ---------------------------------------------------------------- WAV files

/// A WAV file as 16 kHz mono. `Err` says why not, for the page.
pub fn wav_samples(bytes: &[u8]) -> Result<Vec<i16>, &'static str> {
    const NOT_WAV: &str = "That isn't a WAV file.";
    const FORMAT: &str = "That WAV file's format can't be read (use PCM or float).";
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(NOT_WAV);
    }
    let (mut at, mut fmt, mut data) = (12usize, None, None);
    while at + 8 <= bytes.len() {
        let size = u32::from_le_bytes([bytes[at + 4], bytes[at + 5], bytes[at + 6], bytes[at + 7]]) as usize;
        let body = &bytes[at + 8..(at + 8).saturating_add(size).min(bytes.len())];
        match &bytes[at..at + 4] {
            b"fmt " => fmt = Some(body),
            b"data" => data = Some(body),
            _ => {}
        }
        at = at.saturating_add(8).saturating_add(size).saturating_add(size & 1);
    }
    let (Some(fmt), Some(data)) = (fmt, data) else { return Err(NOT_WAV) };
    if fmt.len() < 16 {
        return Err(NOT_WAV);
    }
    let u16_at = |i: usize| u16::from_le_bytes([fmt[i], fmt[i + 1]]);
    let mut tag = u16_at(0);
    // WAVE_FORMAT_EXTENSIBLE: the real tag starts the sub-format.
    if tag == 0xFFFE && fmt.len() >= 26 {
        tag = u16_at(24);
    }
    let (channels, bits) = (u16_at(2), u16_at(14));
    let rate = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]);
    let format = match (tag, bits) {
        (1, 16) => SampleFormat::I16,
        (1, 24) => SampleFormat::I24,
        (1, 32) => SampleFormat::I32,
        (3, 32) => SampleFormat::F32,
        _ => return Err(FORMAT),
    };
    if !(1..=16).contains(&channels) || !(8_000..=192_000).contains(&rate) {
        return Err(FORMAT);
    }
    // Recorded at the recognizer's own rate and shape: taken as it is.
    if rate == RATE && channels == 1 && format == SampleFormat::I16 {
        return Ok(data.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect());
    }
    let block = format.bytes() * channels as usize;
    let mut out = Vec::with_capacity(data.len() / block * RATE as usize / rate as usize + 16);
    Downmix::new(rate, channels, format).push(&data[..data.len() / block * block], &mut out);
    Ok(out)
}

// ---------------------------------------------------------------- history

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub text: String,
    /// Unix seconds.
    pub at: u64,
}

/// The last dictations, newest first.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct History(pub Vec<Entry>);

impl History {
    pub fn add(&mut self, text: &str, at: u64) {
        self.0.insert(0, Entry { text: text.to_string(), at });
        self.0.truncate(HISTORY_MOST);
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    pub fn from_json(s: &str) -> History {
        let mut h: History = serde_json::from_str(s).unwrap_or_default();
        h.0.truncate(HISTORY_MOST);
        h
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_pinned_and_the_add_on_has_the_default_pack() {
        assert!(PACKS.iter().all(|p| p.file.pinned()), "{:?}", PACKS.iter().filter(|p| !p.file.pinned()).map(|p| p.id).collect::<Vec<_>>());
        assert!(VAD_FILE.pinned() && LID_FILE.pinned());
        for f in [PACKS[0].file, VAD_FILE, LID_FILE] {
            assert!(comes_with_add_on(&f), "{}", f.name);
            assert!(f.url.unwrap().ends_with(f.name));
        }
        assert!(!comes_with_add_on(&PACKS[1].file));
    }

    #[test]
    fn settings_read_back_and_pick_languages() {
        let mut v: VoiceSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(v, VoiceSettings::default());
        assert!(v.insert && !v.history);
        assert_eq!(v.language(), AUTO);
        v.lang = v.next_language();
        assert_eq!((v.language(), v.language_label()), ("ru", "Russian"));
        v.pack = "kk-ky".into();
        assert_eq!(v.language(), AUTO, "the pack hasn't Russian");
        v.pack = "gone".into();
        assert_eq!(v.pack().id, "en-ru-uk");
    }

    #[test]
    fn shortcuts_left_to_the_app_are_usable_and_clash_with_no_one() {
        for c in Chord::AUTO {
            assert_eq!(c.refusal(), None, "{}", c.label());
        }
        // No Alt+Shift or Ctrl+Shift pair to switch the layout with.
        assert!(Chord::AUTO[..3].iter().all(|c| !(c.shift && (c.alt || c.ctrl))));
        let labels: Vec<String> = Chord::AUTO.iter().map(|c| c.label()).collect();
        assert_eq!(labels, ["Ctrl+Alt+Enter", "Ctrl+Alt+F9", "F9", "Alt+Shift+Space", "Ctrl+Alt+Shift+Space"]);
    }

    #[test]
    fn unusable_shortcuts_are_refused() {
        let c = |ctrl, alt, shift, win, key| Chord { ctrl, alt, shift, win, key };
        let refused = [
            c(false, false, false, false, b'A' as u16),
            c(false, false, true, false, b'A' as u16),
            c(true, false, false, false, b'C' as u16),
            c(false, true, false, false, 0x20),
            c(true, true, false, false, b'Q' as u16),
            c(true, true, true, false, b'A' as u16),
            c(false, true, false, false, 0x73),
            c(true, true, false, false, 0x2E),
            c(true, false, true, false, 0x1B),
            c(false, true, false, false, 0x09),
            c(false, false, false, true, b'H' as u16),
            c(false, false, false, false, 0x74),
            c(false, true, true, false, b'S' as u16),
            c(true, false, true, false, 0x10),
        ];
        for r in refused {
            assert!(r.refusal().is_some(), "{}", r.label());
        }
        for ok in [c(true, false, true, false, b'K' as u16), c(true, true, false, false, 0x20), c(false, false, false, false, 0x78), c(false, false, false, false, 0x13)] {
            assert_eq!(ok.refusal(), None, "{}", ok.label());
        }
    }

    #[test]
    fn a_chosen_shortcut_stays_chosen() {
        let old = |s: &str| serde_json::from_str::<VoiceSettings>(s).unwrap();
        assert_eq!(old("{\"hotkey\":\"CtrlAltSpace\"}").chosen(), None, "what everyone got");
        assert_eq!(old("{\"hotkey\":\"F9\"}").chosen().unwrap().label(), "F9");
        let mut v = old("{\"hotkey\":\"F9\"}");
        v.choose(Some(Chord::AUTO[2]));
        let back = old(&serde_json::to_string(&v).unwrap());
        assert_eq!((back.chosen(), back.hotkey), (Some(Chord::AUTO[2]), None));
    }

    #[test]
    fn hold_or_tap() {
        assert!(!Mode::HoldOrTap.stops_on_release(0.1));
        assert!(Mode::HoldOrTap.stops_on_release(1.0));
        assert!(Mode::Hold.stops_on_release(0.1));
        assert!(!Mode::Tap.stops_on_release(9.0));
    }

    #[test]
    fn requests_are_lines_and_audio_follows() {
        assert_eq!(Request::End.bytes(), b"{\"cmd\":\"end\"}\n");
        let a = Request::Audio(&[1, -1]).bytes();
        assert_eq!(&a[a.len() - 4..], [1, 0, 255, 255]);
        assert!(a.starts_with(b"{\"bytes\":4,\"cmd\":\"audio\"}\n"), "{a:?}");
        let load = String::from_utf8(Request::Load { asr: "C:\\m\\a.gz", vad: "v", lid: "", threads: 2 }.bytes()).unwrap();
        assert!(load.contains("C:\\\\m\\\\a.gz"), "{load}");
    }

    #[test]
    fn replies_are_read_and_cleaned() {
        assert_eq!(reply("{\"event\":\"hello\",\"protocol\":1}"), Some(Reply::Hello { protocol: 1 }));
        assert_eq!(reply("{\"event\":\"final\",\"text\":\" a\\nb\\tc \",\"lang\":\"ru\"}"), Some(Reply::Final { text: "a b c".into(), lang: "ru".into() }));
        assert_eq!(reply("{\"event\":\"partial\",\"text\":\"x\",\"progress\":7}"), Some(Reply::Partial { text: "x".into(), progress: Some(1.0) }));
        assert_eq!(reply("nonsense"), None);
        assert_eq!(reply("{\"event\":\"dance\"}"), None);
    }

    #[test]
    fn silence_stops_after_speech_or_after_nothing() {
        let mut s = Silence::default();
        let run = |s: &mut Silence, level: f32, secs: f64| (0..(secs * 10.0) as usize).any(|_| s.take(level, 0.1));
        assert!(!run(&mut s, 0.002, NOTHING_S - 1.0));
        assert!(run(&mut s, 0.002, 2.0), "nothing said at all");
        let mut s = Silence::default();
        assert!(!run(&mut s, 0.002, 1.0));
        assert!(!run(&mut s, 0.2, 2.0));
        assert!(!run(&mut s, 0.002, SILENCE_S - 0.5));
        assert!(run(&mut s, 0.002, 1.0), "quiet after speech");
        assert!(meter(0.0) == 0.0 && meter(1.0) == 1.0 && meter(0.05) > 0.4);
    }

    #[test]
    fn wav_files_become_16k_mono() {
        let mut file = crate::meeting::wav_header(RATE, 1, 16, 4).to_vec();
        file.extend([1, 0, 2, 0]);
        assert_eq!(wav_samples(&file).unwrap(), [1, 2]);
        let mut stereo = crate::meeting::wav_header(48_000, 2, 16, 48_000 * 4).to_vec();
        stereo.extend(vec![0u8; 48_000 * 4]);
        let out = wav_samples(&stereo).unwrap();
        assert!((15_990..=16_010).contains(&out.len()), "{}", out.len());
        assert!(wav_samples(b"RIFFxxxxWAVE").is_err());
        assert!(wav_samples(b"not a wav").is_err());
        // A size that lies doesn't read past the end.
        let mut cut = crate::meeting::wav_header(RATE, 1, 16, 2).to_vec();
        cut[40..44].copy_from_slice(&(u32::MAX - 1).to_le_bytes());
        cut.extend([1, 0]);
        assert_eq!(wav_samples(&cut).unwrap(), [1]);
    }

    #[test]
    fn history_keeps_the_newest_fifty() {
        let mut h = History::default();
        for i in 0..60 {
            h.add(&i.to_string(), i);
        }
        assert_eq!((h.0.len(), h.0[0].text.as_str()), (HISTORY_MOST, "59"));
        assert_eq!(History::from_json(&h.to_json()), h);
        assert_eq!(History::from_json("broken"), History::default());
    }
}

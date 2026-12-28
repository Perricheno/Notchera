//! Clipboard history: what is kept, for how long, and what is never kept.
//!
//! Pure bookkeeping. `services::cliphistory` (Windows) reads the clipboard,
//! seals the content on disk and writes it back.

use crate::datetime::{civil_from_days, days_from_civil, LocalDateTime, MONTH_SHORT};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::Arc;

/// A single copy bigger than this is skipped.
pub const MAX_ITEM_BYTES: u64 = 50 * 1024 * 1024;
/// How much of a text stays in memory for the row and for search.
pub const PREVIEW_CHARS: usize = 600;
/// The limits the person can pick (items, megabytes).
pub const ITEM_STEPS: [u32; 6] = [100, 500, 1000, 2000, 5000, 10_000];
pub const MB_STEPS: [u32; 6] = [100, 500, 1024, 2048, 5120, 10_240];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Keep {
    Day,
    Week,
    #[default]
    Month,
    Forever,
}

impl Keep {
    pub const ALL: [Keep; 4] = [Keep::Day, Keep::Week, Keep::Month, Keep::Forever];

    pub fn seconds(self) -> Option<i64> {
        match self {
            Keep::Day => Some(86_400),
            Keep::Week => Some(7 * 86_400),
            Keep::Month => Some(30 * 86_400),
            Keep::Forever => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Keep::Day => "1 day",
            Keep::Week => "1 week",
            Keep::Month => "1 month",
            Keep::Forever => "Forever",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// The person pressed "Turn on". Off until then: nothing listens.
    pub on: bool,
    pub paused: bool,
    pub max_items: u32,
    pub max_mb: u32,
    pub keep: Keep,
    /// Program file names whose copies are never kept, lower case.
    pub ignored: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config { on: false, paused: false, max_items: 1000, max_mb: 1024, keep: Keep::Month, ignored: Vec::new() }
    }
}

impl Config {
    pub fn sanitized(mut self) -> Self {
        self.max_items = self.max_items.clamp(ITEM_STEPS[0], ITEM_STEPS[ITEM_STEPS.len() - 1]);
        self.max_mb = self.max_mb.clamp(MB_STEPS[0], MB_STEPS[MB_STEPS.len() - 1]);
        for e in &mut self.ignored {
            *e = e.to_lowercase();
        }
        self
    }

    pub fn max_bytes(&self) -> u64 {
        u64::from(self.max_mb) * 1024 * 1024
    }

    /// New copies are being kept.
    pub fn recording(&self) -> bool {
        self.on && !self.paused
    }

    pub fn ignores(&self, exe: &str) -> bool {
        !exe.is_empty() && self.ignored.iter().any(|e| e.eq_ignore_ascii_case(exe))
    }
}

/// The marks password managers and others put on a copy to keep it out of
/// histories. `can_include` is `CanIncludeInClipboardHistory`: absent, or
/// present with its DWORD value (`None` when unreadable).
pub fn is_private(excluded_from_monitors: bool, viewer_ignore: bool, can_include: Option<Option<u32>>) -> bool {
    excluded_from_monitors || viewer_ignore || matches!(can_include, Some(v) if v.unwrap_or(0) == 0)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    #[default]
    Text,
    Image,
    Files,
}

/// One kept copy: what the list shows. The content itself stays on disk.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Meta {
    pub id: u64,
    pub kind: Kind,
    /// When it was last copied (unix seconds).
    pub used: i64,
    pub pinned: bool,
    /// Of the content, to know the same copy again.
    pub hash: String,
    /// Bytes on disk.
    pub bytes: u64,
    /// The program it was copied from: its name, file name and path.
    pub app: String,
    pub exe: String,
    pub path: String,
    /// The start of a text.
    pub preview: String,
    /// The paths of a file list (never the files' contents).
    pub files: Vec<String>,
    /// A picture's pixels.
    pub width: u32,
    pub height: u32,
}

impl Meta {
    /// The address, when a text is nothing but a web link.
    pub fn link(&self) -> Option<&str> {
        (self.kind == Kind::Text).then(|| link_of(&self.preview)).flatten()
    }
}

/// The history, the latest copy first.
#[derive(Clone, Debug, Default)]
pub struct History {
    pub items: Arc<Vec<Arc<Meta>>>,
}

impl History {
    pub fn from_items(mut items: Vec<Meta>) -> Self {
        items.sort_by(|a, b| b.used.cmp(&a.used).then(b.id.cmp(&a.id)));
        History { items: Arc::new(items.into_iter().map(Arc::new).collect()) }
    }

    pub fn get(&self, id: u64) -> Option<&Arc<Meta>> {
        self.items.iter().find(|m| m.id == id)
    }

    /// Put `meta` first. The same content already kept leaves the list (its
    /// pin moves to the new one); its id is returned to delete its files.
    pub fn add(&mut self, mut meta: Meta) -> Option<u64> {
        let items = Arc::make_mut(&mut self.items);
        let old = items.iter().position(|m| m.hash == meta.hash && m.kind == meta.kind).map(|i| items.remove(i));
        if let Some(o) = &old {
            meta.pinned |= o.pinned;
        }
        items.insert(0, Arc::new(meta));
        old.map(|o| o.id)
    }

    /// Change one entry; true if it exists.
    fn edit(&mut self, id: u64, f: impl FnOnce(&mut Meta)) -> bool {
        let Some(i) = self.items.iter().position(|m| m.id == id) else { return false };
        f(Arc::make_mut(&mut Arc::make_mut(&mut self.items)[i]));
        true
    }

    /// Used again: it goes to the top.
    pub fn touch(&mut self, id: u64, now: i64) -> bool {
        if !self.edit(id, |m| m.used = now) {
            return false;
        }
        let items = Arc::make_mut(&mut self.items);
        if let Some(i) = items.iter().position(|m| m.id == id) {
            let m = items.remove(i);
            items.insert(0, m);
        }
        true
    }

    pub fn set_pinned(&mut self, id: u64, pinned: bool) -> bool {
        self.edit(id, |m| m.pinned = pinned)
    }

    pub fn remove(&mut self, id: u64) -> bool {
        let n = self.items.len();
        Arc::make_mut(&mut self.items).retain(|m| m.id != id);
        self.items.len() != n
    }

    /// Everything but the pinned entries goes; returns what left.
    pub fn clear_unpinned(&mut self) -> Vec<u64> {
        let gone = self.items.iter().filter(|m| !m.pinned).map(|m| m.id).collect();
        Arc::make_mut(&mut self.items).retain(|m| m.pinned);
        gone
    }

    pub fn total_bytes(&self) -> u64 {
        self.items.iter().map(|m| m.bytes).sum()
    }

    /// Drop what is too old, then the oldest until the count and size fit.
    /// Pinned entries stay; so does the latest copy, however full the pins are.
    pub fn enforce(&mut self, c: &Config, now: i64) -> Vec<u64> {
        let oldest = c.keep.seconds().map(|s| now - s);
        let mut count = self.items.len();
        let mut bytes = self.total_bytes();
        let mut gone = Vec::new();
        for (i, m) in self.items.iter().enumerate().rev() {
            if m.pinned {
                continue;
            }
            let expired = oldest.is_some_and(|t| m.used < t);
            let over = i > 0 && (count > c.max_items as usize || bytes > c.max_bytes());
            if expired || over {
                gone.push(m.id);
                count -= 1;
                bytes = bytes.saturating_sub(m.bytes);
            }
        }
        if !gone.is_empty() {
            let set: std::collections::HashSet<u64> = gone.iter().copied().collect();
            Arc::make_mut(&mut self.items).retain(|m| !set.contains(&m.id));
        }
        gone
    }
}

// ------------------------------------------------------------------ content

/// A format kept from one copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// UTF-8.
    Text = 1,
    /// The `HTML Format` bytes as they came.
    Html = 2,
    Rtf = 3,
    Png = 4,
    /// A `BITMAPINFO` and its pixels.
    Dib = 5,
    /// Paths, UTF-8, one per NUL.
    Files = 6,
}

impl Part {
    fn from_tag(t: u8) -> Option<Part> {
        [Part::Text, Part::Html, Part::Rtf, Part::Png, Part::Dib, Part::Files].into_iter().find(|p| *p as u8 == t)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Payload {
    pub parts: Vec<(Part, Vec<u8>)>,
}

const MAGIC: &[u8; 4] = b"NCP1";

impl Payload {
    pub fn get(&self, p: Part) -> Option<&[u8]> {
        self.parts.iter().find(|(k, _)| *k == p).map(|(_, d)| d.as_slice())
    }

    pub fn size(&self) -> u64 {
        self.parts.iter().map(|(_, d)| d.len() as u64).sum()
    }

    pub fn files(&self) -> Vec<String> {
        let Some(d) = self.get(Part::Files) else { return Vec::new() };
        d.split(|&b| b == 0).filter(|s| !s.is_empty()).map(|s| String::from_utf8_lossy(s).into_owned()).collect()
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.size() as usize + 8 + 9 * self.parts.len());
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&(self.parts.len() as u32).to_le_bytes());
        for (p, d) in &self.parts {
            out.push(*p as u8);
            out.extend_from_slice(&(d.len() as u64).to_le_bytes());
            out.extend_from_slice(d);
        }
        out
    }

    /// `None` for anything that isn't exactly what [`Payload::encode`] writes.
    pub fn decode(bytes: &[u8]) -> Option<Payload> {
        let mut rest = bytes.strip_prefix(MAGIC.as_slice())?;
        let n = u32::from_le_bytes(take(&mut rest, 4)?.try_into().ok()?);
        let mut parts = Vec::new();
        for _ in 0..n {
            let tag = Part::from_tag(take(&mut rest, 1)?[0])?;
            let len = u64::from_le_bytes(take(&mut rest, 8)?.try_into().ok()?);
            parts.push((tag, take(&mut rest, usize::try_from(len).ok()?)?.to_vec()));
        }
        rest.is_empty().then_some(Payload { parts })
    }

    /// Text is the same copy whatever formatting came along; a picture or a
    /// file list is its bytes.
    pub fn hash(&self) -> String {
        let main = [Part::Files, Part::Text, Part::Png, Part::Dib].into_iter().find_map(|p| self.get(p).map(|d| (p, d)));
        let mut h = Sha256::new();
        if let Some((p, d)) = main {
            h.update([p as u8]);
            h.update(d);
        }
        h.finalize().iter().map(|b| format!("{b:02x}")).collect()
    }
}

fn take<'a>(rest: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    if n > rest.len() {
        return None;
    }
    let (a, b) = rest.split_at(n);
    *rest = b;
    Some(a)
}

fn le32(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?))
}

/// A DIB's width and height in pixels.
pub fn dib_size(dib: &[u8]) -> Option<(u32, u32)> {
    let w = le32(dib, 4)? as i32;
    let h = le32(dib, 8)? as i32;
    (w > 0 && h != 0).then_some((w as u32, h.unsigned_abs()))
}

/// The DIB as a `.bmp` file, which image decoders read.
pub fn dib_to_bmp(dib: &[u8]) -> Option<Vec<u8>> {
    let header = le32(dib, 0)?;
    if !matches!(header, 40 | 52 | 56 | 108 | 124) {
        return None;
    }
    let bits = u16::from_le_bytes(dib.get(14..16)?.try_into().ok()?);
    let compression = le32(dib, 16)?;
    let used = le32(dib, 32)?;
    let colors = match (used, bits) {
        (0, 1..=8) => 1u32 << bits,
        (n, _) => n,
    };
    // A plain header keeps its colour masks after itself.
    let masks = match (header, compression) {
        (40, 3) => 12,
        (40, 6) => 16,
        _ => 0,
    };
    let offset = 14u64 + u64::from(header) + masks + u64::from(colors) * 4;
    let len = 14u64 + dib.len() as u64;
    if offset > len || len > u64::from(u32::MAX) {
        return None;
    }
    let mut out = Vec::with_capacity(len as usize);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&(len as u32).to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&(offset as u32).to_le_bytes());
    out.extend_from_slice(dib);
    Some(out)
}

/// A PNG's width and height in pixels.
pub fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") || png.get(12..16)? != b"IHDR" {
        return None;
    }
    let be = |at: usize| Some(u32::from_be_bytes(png.get(at..at + 4)?.try_into().ok()?));
    Some((be(16)?, be(20)?))
}

// ------------------------------------------------------------------ words

/// The web address a text is, if it is nothing else.
pub fn link_of(text: &str) -> Option<&str> {
    let t = text.trim();
    let rest = ["https://", "http://"].into_iter().find_map(|s| t.get(..s.len()).filter(|h| h.eq_ignore_ascii_case(s)).map(|_| &t[s.len()..]))?;
    let ok = !rest.is_empty() && !rest.starts_with('/') && t.chars().count() < PREVIEW_CHARS && !t.chars().any(|c| c.is_whitespace() || c.is_control() || c == '"');
    ok.then_some(t)
}

/// One line of at most [`PREVIEW_CHARS`] characters.
pub fn preview_of(text: &str) -> String {
    let mut out = String::new();
    let (mut n, mut gap) = (0, false);
    for c in text.chars() {
        if c.is_whitespace() || c.is_control() {
            gap = n > 0;
            continue;
        }
        if n + usize::from(gap) >= PREVIEW_CHARS {
            break;
        }
        if gap {
            out.push(' ');
            n += 1;
            gap = false;
        }
        out.push(c);
        n += 1;
    }
    out
}

pub fn file_name(path: &str) -> &str {
    let t = path.trim_end_matches(['\\', '/']);
    let name = t.rsplit(['\\', '/']).next().unwrap_or(t);
    if name.is_empty() {
        path
    } else {
        name
    }
}

/// "report.pdf" or "report.pdf and 2 more".
pub fn files_title(files: &[String]) -> String {
    match files {
        [] => "No files".into(),
        [one] => file_name(one).to_string(),
        [first, rest @ ..] => format!("{} and {} more", file_name(first), rest.len()),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    Text,
    Pictures,
    Files,
    Pinned,
}

impl Filter {
    pub const ALL: [Filter; 5] = [Filter::All, Filter::Text, Filter::Pictures, Filter::Files, Filter::Pinned];

    pub fn name(self) -> &'static str {
        match self {
            Filter::All => "All",
            Filter::Text => "Text",
            Filter::Pictures => "Pictures",
            Filter::Files => "Files",
            Filter::Pinned => "Pinned",
        }
    }
}

/// Whether `m` shows under `filter` with `query` (already lower case) typed.
pub fn matches(m: &Meta, filter: Filter, query: &str) -> bool {
    let kind = match filter {
        Filter::All => true,
        Filter::Text => m.kind == Kind::Text,
        Filter::Pictures => m.kind == Kind::Image,
        Filter::Files => m.kind == Kind::Files,
        Filter::Pinned => m.pinned,
    };
    let has = |s: &str| s.to_lowercase().contains(query);
    kind && (query.is_empty() || has(&m.preview) || has(&m.app) || m.files.iter().any(|f| has(f)))
}

/// "Just now", "5 min ago", "Yesterday", "12 Dec".
pub fn ago(then: i64, now: i64, local: &LocalDateTime) -> String {
    let age = (now - then).max(0);
    match age {
        0..=59 => return "Just now".into(),
        60..=3599 => return format!("{} min ago", age / 60),
        3600..=86_399 => return format!("{} h ago", age / 3600),
        _ => {}
    }
    let wall = days_from_civil(local.year, local.month, local.day) * 86_400
        + i64::from(local.hour) * 3600
        + i64::from(local.minute) * 60
        + i64::from(local.second);
    let day = (then + wall - now).div_euclid(86_400);
    let days = wall.div_euclid(86_400) - day;
    match days {
        ..=1 => "Yesterday".into(),
        2..=6 => format!("{days} days ago"),
        _ => {
            let (_, m, d) = civil_from_days(day);
            format!("{d} {}", MONTH_SHORT[usize::from(m.clamp(1, 12) - 1)])
        }
    }
}

/// "860 B", "12 KB", "3.4 MB", "1.2 GB".
pub fn size_text(bytes: u64) -> String {
    const K: f64 = 1024.0;
    let b = bytes as f64;
    if b < K {
        format!("{bytes} B")
    } else if b < K * K {
        format!("{:.0} KB", b / K)
    } else if b < K * K * K {
        let v = b / (K * K);
        if v < 10.0 {
            format!("{v:.1} MB")
        } else {
            format!("{v:.0} MB")
        }
    } else {
        format!("{:.1} GB", b / (K * K * K))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;

    fn meta(id: u64, hash: &str, used: i64) -> Meta {
        Meta { id, hash: hash.into(), used, bytes: 100, preview: hash.into(), ..Meta::default() }
    }

    fn ids(h: &History) -> Vec<u64> {
        h.items.iter().map(|m| m.id).collect()
    }

    #[test]
    fn the_same_copy_again_moves_to_the_top_and_keeps_its_pin() {
        let mut h = History::default();
        assert_eq!(h.add(meta(1, "a", 1)), None);
        assert_eq!(h.add(meta(2, "b", 2)), None);
        h.set_pinned(1, true);
        assert_eq!(h.add(meta(3, "a", 3)), Some(1));
        assert_eq!(ids(&h), [3, 2]);
        assert!(h.get(3).unwrap().pinned);
        // The same bytes of another kind are another entry.
        assert_eq!(h.add(Meta { kind: Kind::Image, ..meta(4, "b", 4) }), None);
        assert!(h.touch(2, 9));
        assert_eq!(ids(&h), [2, 4, 3]);
    }

    #[test]
    fn text_is_the_same_whatever_its_formatting() {
        let plain = Payload { parts: vec![(Part::Text, b"hi".to_vec())] };
        let rich = Payload { parts: vec![(Part::Text, b"hi".to_vec()), (Part::Html, b"<b>hi</b>".to_vec())] };
        assert_eq!(plain.hash(), rich.hash());
        assert_ne!(plain.hash(), Payload { parts: vec![(Part::Text, b"ho".to_vec())] }.hash());
    }

    #[test]
    fn the_oldest_unpinned_go_first() {
        let config = Config { max_items: 3, keep: Keep::Forever, ..Config::default() };
        let mut h = History::default();
        for i in 1..=5 {
            h.add(meta(i, &i.to_string(), NOW + i as i64));
        }
        h.set_pinned(1, true);
        assert_eq!(h.enforce(&config, NOW + 10), [2, 3]);
        assert_eq!(ids(&h), [5, 4, 1]);
    }

    #[test]
    fn size_limit_drops_old_entries_but_never_the_latest() {
        let config = Config { max_mb: 100, keep: Keep::Forever, ..Config::default() };
        let mut h = History::default();
        for i in 1..=3 {
            h.add(Meta { bytes: 45 * 1024 * 1024, ..meta(i, &i.to_string(), i as i64) });
        }
        assert_eq!(h.enforce(&config, NOW), [1]);
        // Pins alone fill the limit: the new copy still stays.
        h.set_pinned(2, true);
        h.set_pinned(3, true);
        h.add(Meta { bytes: 45 * 1024 * 1024, ..meta(4, "d", 4) });
        assert!(h.enforce(&config, NOW).is_empty());
    }

    #[test]
    fn retention_drops_what_is_too_old_unless_pinned() {
        let mut h = History::default();
        h.add(meta(1, "old", NOW - 40 * 86_400));
        h.add(meta(2, "week", NOW - 10 * 86_400));
        h.add(meta(3, "pinned", NOW - 90 * 86_400));
        h.add(meta(4, "new", NOW - 60));
        h.set_pinned(3, true);
        let month = Config::default();
        assert_eq!(h.enforce(&month, NOW), [1]);
        assert_eq!(h.enforce(&Config { keep: Keep::Week, ..month.clone() }, NOW), [2]);
        assert!(h.enforce(&Config { keep: Keep::Day, ..month }, NOW).is_empty());
        assert_eq!(ids(&h), [4, 3]);
    }

    #[test]
    fn clearing_keeps_pins() {
        let mut h = History::from_items(vec![meta(1, "a", 1), Meta { pinned: true, ..meta(2, "b", 2) }, meta(3, "c", 3)]);
        assert_eq!(h.clear_unpinned(), [3, 1]);
        assert_eq!(ids(&h), [2]);
        assert!(h.remove(2) && !h.remove(2));
    }

    #[test]
    fn marked_copies_are_never_kept() {
        assert!(!is_private(false, false, None));
        assert!(!is_private(false, false, Some(Some(1))));
        assert!(is_private(true, false, None));
        assert!(is_private(false, true, None));
        assert!(is_private(false, false, Some(Some(0))));
        assert!(is_private(false, false, Some(None)));
    }

    #[test]
    fn ignored_apps_and_defaults() {
        let c = Config { ignored: vec!["KeePass.exe".into()], max_items: 7, max_mb: 999_999, ..Config::default() }.sanitized();
        assert!(c.ignores("keepass.exe") && !c.ignores("code.exe") && !c.ignores(""));
        assert_eq!((c.max_items, c.max_mb), (100, 10_240));
        let d: Config = serde_json::from_str("{}").unwrap();
        assert!(!d.on && !d.recording());
        assert_eq!((d.max_items, d.max_mb, d.keep), (1000, 1024, Keep::Month));
    }

    #[test]
    fn payloads_round_trip_and_damage_is_refused() {
        let p = Payload { parts: vec![(Part::Text, b"hello".to_vec()), (Part::Rtf, vec![0, 1, 2]), (Part::Files, b"C:\\a.txt\0D:\\b\0".to_vec())] };
        let bytes = p.encode();
        assert_eq!(Payload::decode(&bytes), Some(p.clone()));
        assert_eq!(p.files(), ["C:\\a.txt", "D:\\b"]);
        for cut in 0..bytes.len() {
            assert_eq!(Payload::decode(&bytes[..cut]), None, "cut at {cut}");
        }
        let mut huge = bytes.clone();
        huge[9..17].copy_from_slice(&u64::MAX.to_le_bytes());
        assert_eq!(Payload::decode(&huge), None);
        let mut tag = bytes;
        tag[8] = 99;
        assert_eq!(Payload::decode(&tag), None);
    }

    #[test]
    fn a_dib_becomes_a_bmp() {
        let mut dib = vec![0u8; 40 + 16];
        dib[0] = 40;
        dib[4] = 2;
        dib[8..12].copy_from_slice(&(-2i32).to_le_bytes());
        dib[12] = 1;
        dib[14] = 32;
        assert_eq!(dib_size(&dib), Some((2, 2)));
        let bmp = dib_to_bmp(&dib).unwrap();
        assert_eq!((&bmp[..2], bmp[10], bmp.len()), (&b"BM"[..], 54, 70));
        dib[16] = 3;
        assert_eq!(dib_to_bmp(&dib).unwrap()[10], 66);
        assert_eq!(dib_to_bmp(&dib[..20]), None);
        dib[0] = 7;
        assert_eq!(dib_to_bmp(&dib), None);
    }

    #[test]
    fn links_and_previews() {
        assert_eq!(link_of(" https://example.com/a?b=1 "), Some("https://example.com/a?b=1"));
        for not in ["example.com", "https://", "see https://example.com", "file:///c:/x", "https:///x", "привет"] {
            assert_eq!(link_of(not), None, "{not}");
        }
        assert_eq!(preview_of("  one\r\n\ttwo  three \n"), "one two three");
        assert_eq!(preview_of(&"é".repeat(2000)).chars().count(), PREVIEW_CHARS);
        assert_eq!(files_title(&["C:\\x\\a.pdf".into()]), "a.pdf");
        assert_eq!(files_title(&["C:\\x\\a.pdf".into(), "D:\\dir\\".into()]), "a.pdf and 1 more");
    }

    #[test]
    fn filters_and_search() {
        let text = Meta { preview: "Meet at Noon".into(), app: "Chrome".into(), ..Meta::default() };
        let files = Meta { kind: Kind::Files, files: vec!["C:\\Отчёт.pdf".into()], pinned: true, ..Meta::default() };
        assert!(matches(&text, Filter::All, "noon") && matches(&text, Filter::Text, "chrome"));
        assert!(!matches(&text, Filter::Pinned, "") && !matches(&text, Filter::Files, ""));
        assert!(matches(&files, Filter::Pinned, "отчёт") && matches(&files, Filter::Files, ".pdf"));
        assert!(!matches(&files, Filter::Pictures, ""));
    }

    #[test]
    fn times_and_sizes_in_words() {
        let local = LocalDateTime { year: 2027, month: 1, day: 15, hour: 13, minute: 0, second: 0 };
        assert_eq!(ago(NOW - 5, NOW, &local), "Just now");
        assert_eq!(ago(NOW - 300, NOW, &local), "5 min ago");
        assert_eq!(ago(NOW - 7200, NOW, &local), "2 h ago");
        assert_eq!(ago(NOW - 90_000, NOW, &local), "Yesterday");
        assert_eq!(ago(NOW - 3 * 86_400, NOW, &local), "3 days ago");
        assert_eq!(ago(NOW - 20 * 86_400, NOW, &local), "26 Dec");
        assert_eq!(size_text(12), "12 B");
        assert_eq!(size_text(3 * 1024 * 1024 + 500_000), "3.5 MB");
        assert_eq!(size_text(1024 * 1024 * 1024), "1.0 GB");
    }
}

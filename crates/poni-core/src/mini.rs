//! Mini notices: one line on the closed island for a moment ("Copied Text",
//! "Downloaded trip.zip", "EN \u{2192} RU").
//!
//! What is decided about them, without a window or a file: which one shows
//! and for how long ([`Queue`]), what it says ([`Mini::words`]), which file in
//! a folder has just arrived ([`Names`], [`Arriving`]), when the keyboard
//! layout or Caps Lock changed ([`Keys`]) and when an app counts as opened
//! ([`Apps`]). `services::mini` finds out, `mini_mark` draws.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};

/// Which of them show (Settings, Pop-ups).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MiniSettings {
    pub copied: bool,
    /// Off unless asked for: apps open all day long.
    pub opened: bool,
    pub screenshot: bool,
    pub downloaded: bool,
    pub usb: bool,
    pub layout: bool,
    pub caps: bool,
}

impl Default for MiniSettings {
    fn default() -> Self {
        Self { copied: true, opened: false, screenshot: true, downloaded: true, usb: true, layout: true, caps: true }
    }
}

impl MiniSettings {
    pub fn any(&self) -> bool {
        self.copied || self.opened || self.screenshot || self.downloaded || self.usb || self.layout || self.caps
    }

    /// `m` is switched on.
    pub fn wants(&self, m: &Mini) -> bool {
        match m {
            Mini::Copied(_) => self.copied,
            Mini::Opened { .. } => self.opened,
            Mini::Screenshot => self.screenshot,
            Mini::Downloaded { .. } => self.downloaded,
            Mini::Usb => self.usb,
            Mini::Layout { .. } => self.layout,
            Mini::Caps(_) => self.caps,
        }
    }
}

/// What kind of thing was copied; never what it says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Copied {
    Text,
    Link,
    Picture,
    Files(u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mini {
    Copied(Copied),
    /// An app that had no window has one; `path` is its program, for the icon.
    Opened { name: String, path: String },
    Screenshot,
    /// `count` more than 1: several arrived while they waited.
    Downloaded { name: String, count: u32 },
    Usb,
    /// The layouts' short names ("EN", "RU").
    Layout { from: String, to: String },
    Caps(bool),
}

/// The longest file or app name shown, in characters.
const NAME_MAX: usize = 32;

impl Mini {
    /// The bold word and the dimmer one after it. (A layout is drawn as two
    /// names with an arrow between.)
    pub fn words(&self) -> (String, String) {
        let files = |n: u32| if n == 1 { "File".to_string() } else { format!("{n} files") };
        let (a, b) = match self {
            Self::Copied(Copied::Text) => ("Copied", "Text".into()),
            Self::Copied(Copied::Link) => ("Copied", "Link".into()),
            Self::Copied(Copied::Picture) => ("Copied", "Picture".into()),
            Self::Copied(Copied::Files(n)) => ("Copied", files(*n)),
            Self::Opened { name, .. } => return (short_name(name), "Opened".into()),
            Self::Screenshot => ("Screenshot", "Saved".into()),
            Self::Downloaded { name, count: 0 | 1 } => ("Downloaded", short_name(name)),
            Self::Downloaded { count, .. } => ("Downloaded", files(*count)),
            Self::Usb => ("USB drive", "Connected".into()),
            Self::Layout { from, to } => return (from.clone(), to.clone()),
            Self::Caps(on) => ("Caps Lock", if *on { "On" } else { "Off" }.into()),
        };
        (a.into(), b)
    }

    /// Only the newest of these is true: it takes the place of the one before.
    fn replaces(&self, old: &Mini) -> bool {
        matches!((self, old), (Self::Copied(_), Self::Copied(_)) | (Self::Layout { .. }, Self::Layout { .. }) | (Self::Caps(_), Self::Caps(_)))
    }
}

/// A name for the island: one line, without signs that could turn it around
/// ("exe.txt"), cut in the middle so that a file's ending stays.
pub fn short_name(name: &str) -> String {
    let hidden = |c: char| c.is_control() || matches!(c, '\u{200e}' | '\u{200f}' | '\u{061c}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    let all: Vec<char> = name.trim().chars().filter(|c| !hidden(*c)).collect();
    if all.len() <= NAME_MAX {
        return all.into_iter().collect();
    }
    let ending = all.iter().rev().position(|c| *c == '.').map_or(0, |n| n + 1);
    // Its ending and a few letters before it.
    let tail = if ending <= 8 { ending + 4 } else { 6 };
    let head: String = all[..NAME_MAX - 1 - tail].iter().collect();
    let tail: String = all[all.len() - tail..].iter().collect();
    format!("{}\u{2026}{}", head.trim_end(), tail.trim_start())
}

// ------------------------------------------------------------------- the queue

/// How long one shows, and how long while more are waiting.
pub const STAY_S: f64 = 2.0;
const BUSY_S: f64 = 1.4;
/// Waited longer than this, it is old news.
const STALE_S: f64 = 5.0;
/// The most that wait; the oldest go first.
const MOST: usize = 4;
/// A screenshot is often copied and saved at once: these are one event.
const SAME_SHOT_S: f64 = 4.0;

/// Whether the closed island can show one now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Room {
    Free,
    /// Something more important has it for a moment: they wait.
    Taken,
    /// Nobody would see them, or they would be in the way: they are dropped.
    Closed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub mini: Mini,
    /// Since when, and until when.
    pub at: f64,
    pub until: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Queue {
    waiting: VecDeque<(Mini, f64)>,
    /// The last one stays here after its time, for its fade.
    card: Option<Shown>,
    showing: bool,
    /// The last screenshot saved.
    shot: Option<f64>,
}

impl Queue {
    pub fn showing(&self) -> bool {
        self.showing
    }

    pub fn card(&self) -> Option<&Shown> {
        self.card.as_ref()
    }

    pub fn clear(&mut self) {
        self.waiting.clear();
        self.showing = false;
    }

    fn put(&mut self, mini: Mini, now: f64) {
        self.card = Some(Shown { mini, at: now, until: now + STAY_S });
    }

    pub fn push(&mut self, mut m: Mini, now: f64) {
        const PICTURE: Mini = Mini::Copied(Copied::Picture);
        if m == PICTURE && self.shot.is_some_and(|t| now - t < SAME_SHOT_S) {
            return;
        }
        let live = self.showing && self.card.as_ref().is_some_and(|c| now < c.until);
        if m == Mini::Screenshot {
            self.shot = Some(now);
            self.waiting.retain(|w| w.0 != PICTURE);
            if live && self.card.as_ref().is_some_and(|c| c.mini == PICTURE && now - c.at < SAME_SHOT_S) {
                return self.put(m, now);
            }
        }
        if let Some(c) = self.card.as_mut().filter(|c| live && c.mini == m) {
            // Again the same: it only stays longer.
            c.until = now + STAY_S;
            self.waiting.retain(|w| !m.replaces(&w.0));
            return;
        }
        if let Some(i) = self.waiting.iter().position(|w| w.0 == m || m.replaces(&w.0)) {
            // From the layout before the one that never showed.
            if let (Mini::Layout { from, to }, Some((Mini::Layout { from: first, .. }, _))) = (&mut m, self.waiting.get(i)) {
                from.clone_from(first);
                if from == to {
                    self.waiting.remove(i);
                    return;
                }
            }
            self.waiting[i] = (m, now);
            return;
        }
        if let Mini::Downloaded { count, .. } = &m {
            if let Some((Mini::Downloaded { count: more, .. }, at)) = self.waiting.iter_mut().find(|w| matches!(w.0, Mini::Downloaded { .. })) {
                (*more, *at) = (*more + count, now);
                return;
            }
        }
        if live && self.waiting.is_empty() && self.card.as_ref().is_some_and(|c| m.replaces(&c.mini)) {
            return self.put(m, now);
        }
        self.waiting.push_back((m, now));
        while self.waiting.len() > MOST {
            self.waiting.pop_front();
        }
    }

    /// Each frame: the end of the one that shows, then the next one's turn.
    pub fn tick(&mut self, now: f64, room: Room) {
        if room == Room::Closed {
            return self.clear();
        }
        let long = if self.waiting.is_empty() { f64::INFINITY } else { BUSY_S };
        if room == Room::Taken || self.card.as_ref().is_none_or(|c| now >= c.until.min(c.at + long)) {
            self.showing = false;
        }
        self.waiting.retain(|w| now - w.1 < STALE_S);
        if room == Room::Free && !self.showing {
            if let Some((m, _)) = self.waiting.pop_front() {
                self.put(m, now);
                self.showing = true;
            }
        }
    }

    /// When to look again.
    pub fn next_wake(&self) -> Option<f64> {
        let c = self.card.as_ref().filter(|_| self.showing)?;
        Some(if self.waiting.is_empty() { c.until } else { c.until.min(c.at + BUSY_S) })
    }

    /// For the self-test's pictures: `m`, `age` seconds after it came.
    pub fn settle(m: Mini, now: f64, age: f64) -> Self {
        Self { card: Some(Shown { mini: m, at: now - age, until: now + 60.0 }), showing: true, ..Self::default() }
    }
}

// ----------------------------------------------------------------- the clipboard

/// The formats that matter on a clipboard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Formats {
    pub files: bool,
    pub text: bool,
    pub picture: bool,
}

/// Longer than this (UTF-16 units) it is no link, and isn't looked at.
pub const LINK_MAX: usize = 2000;

impl Formats {
    /// What was copied. `files` counts them; `text` reads it, when it is short
    /// enough to be a link (None: it is longer), and is asked for text only.
    pub fn kind(self, files: impl FnOnce() -> u32, text: impl FnOnce() -> Option<String>) -> Option<Copied> {
        if self.files {
            return Some(files()).filter(|n| *n > 0).map(Copied::Files);
        }
        if self.text {
            return match text() {
                Some(t) if t.trim().is_empty() => None,
                Some(t) if crate::cliphistory::link_of(&t).is_some() => Some(Copied::Link),
                _ => Some(Copied::Text),
            };
        }
        self.picture.then_some(Copied::Picture)
    }
}

// ----------------------------------------------------------------- the folders

/// A file still being written, or one no person asked for.
pub fn unfinished(name: &str) -> bool {
    const ENDINGS: [&str; 17] = [
        "crdownload", "part", "partial", "tmp", "temp", "download", "opdownload", "filepart", "aria2", "ytdl", "!ut", "!qb", "bc!", "td", "xltd", "dtapart", "lnk",
    ];
    let n = name.to_lowercase();
    n.starts_with('.') || n.starts_with('~') || matches!(n.as_str(), "desktop.ini" | "thumbs.db") || n.rsplit_once('.').is_some_and(|(_, e)| ENDINGS.contains(&e))
}

pub fn is_picture(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, e)| ["png", "jpg", "jpeg", "bmp", "gif", "webp", "jxr", "heic"].contains(&e.to_lowercase().as_str()))
}

/// What Windows says about one name in a folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Added,
    Removed,
    RenamedFrom,
    RenamedTo,
    Modified,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrival {
    /// Under its own name from the start: it may still be growing.
    Growing,
    /// It has just got its final name.
    Finished,
}

/// Programs save by putting a new file in the old one's place: gone for no
/// longer than this, it is the same file.
const BACK_S: f64 = 10.0;

/// The names in a folder, to tell a new file from one that only changed.
#[derive(Clone, Debug, Default)]
pub struct Names {
    /// Lower case; and when it went, if it did.
    known: HashMap<String, Option<f64>>,
    /// The first half of a rename: that name was one already here.
    from_known: bool,
}

impl Names {
    /// What is there already is no news.
    pub fn new(names: impl IntoIterator<Item = String>) -> Self {
        Self { known: names.into_iter().filter(|n| !unfinished(n)).map(|n| (n.to_lowercase(), None)).collect(), from_known: false }
    }

    /// `name` was told of, or needn't be.
    pub fn keep(&mut self, name: &str) {
        self.known.insert(name.to_lowercase(), None);
    }

    pub fn change(&mut self, what: Change, name: &str, now: f64) -> Option<Arrival> {
        self.known.retain(|_, gone| gone.is_none_or(|t| now - t < BACK_S));
        let key = name.to_lowercase();
        match what {
            Change::Modified => None,
            Change::Removed | Change::RenamedFrom => {
                let known = self.known.get_mut(&key).map(|gone| *gone = Some(now)).is_some();
                if what == Change::RenamedFrom {
                    self.from_known = known;
                }
                None
            }
            Change::Added | Change::RenamedTo => {
                let renamed = what == Change::RenamedTo;
                let old = std::mem::take(&mut self.from_known) && renamed;
                if unfinished(name) {
                    return None;
                }
                if old || self.known.contains_key(&key) {
                    self.known.insert(key, None);
                    return None;
                }
                Some(if renamed { Arrival::Finished } else { Arrival::Growing })
            }
        }
    }
}

/// Last written longer ago than this, a file wasn't made now: it was moved or
/// synced here.
const FRESH_S: f64 = 120.0;
const FIRST_LOOK_S: f64 = 0.3;
const LOOKS: u32 = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Wait,
    Tell,
    Drop,
}

/// A new file that is looked at until it stops growing.
#[derive(Clone, Debug, PartialEq)]
pub struct Arriving {
    pub name: String,
    how: Arrival,
    len: u64,
    looks: u32,
    /// When to look (again).
    pub next: f64,
}

impl Arriving {
    pub fn new(name: String, how: Arrival, now: f64) -> Self {
        Self { name, how, len: 0, looks: 0, next: now + FIRST_LOOK_S }
    }

    /// Its size and the seconds since it was last written, or None if it is
    /// gone.
    pub fn look(&mut self, seen: Option<(u64, f64)>, now: f64) -> Verdict {
        let Some((len, age)) = seen else { return Verdict::Drop };
        if age > FRESH_S {
            return Verdict::Drop;
        }
        if len > 0 && (self.how == Arrival::Finished || len == self.len) {
            return Verdict::Tell;
        }
        self.len = len;
        self.looks += 1;
        // Seldomer and seldomer: a big one takes minutes.
        self.next = now + (0.5 * f64::from(1u32 << (self.looks - 1).min(6))).min(20.0);
        if self.looks >= LOOKS {
            Verdict::Drop
        } else {
            Verdict::Wait
        }
    }
}

// ----------------------------------------------------------------- the keyboard

/// Back in a window this soon, it is still the same stay there (Windows' own
/// layout switcher comes to the front for a moment).
const AWAY_S: f64 = 3.0;

/// The keyboard as it was last seen.
#[derive(Clone, Debug, Default)]
pub struct Keys {
    /// The window typed into, its layout, and when that was seen.
    at: Option<(isize, u32, f64)>,
    before: Option<(isize, u32, f64)>,
    caps: Option<bool>,
}

impl Keys {
    /// What is found next is where it starts.
    pub fn forget(&mut self) {
        *self = Self::default();
    }

    /// The layout of the window typed into. Some(from, to) when the person
    /// changed it. Another window with another layout is no change: Windows
    /// can keep one for each.
    pub fn layout(&mut self, window: isize, layout: u32, now: f64) -> Option<(u32, u32)> {
        if layout == 0 || window == 0 {
            // (A console doesn't say.)
            (self.before, self.at) = (self.at.take().or(self.before), None);
            return None;
        }
        let was = match self.at {
            Some(a) if a.0 == window => Some(a.1),
            _ => {
                let back = self.before.filter(|b| b.0 == window && now - b.2 < AWAY_S).map(|b| b.1);
                self.before = self.at.or(self.before);
                back
            }
        };
        self.at = Some((window, layout, now));
        was.filter(|w| *w != layout).map(|w| (w, layout))
    }

    /// Caps Lock's light, when it changed.
    pub fn caps(&mut self, on: bool) -> Option<bool> {
        let was = self.caps.replace(on)?;
        (was != on).then_some(on)
    }
}

/// Short names of two languages ("en-US", "ru-RU"): EN and RU, with their
/// regions when the language is the same. None when nothing would differ.
pub fn layout_names(from: &str, to: &str) -> Option<(String, String)> {
    let first = |s: &str| s.split('-').next().unwrap_or(s).to_uppercase();
    if from.is_empty() || to.is_empty() || from.eq_ignore_ascii_case(to) {
        return None;
    }
    let (a, b) = (first(from), first(to));
    Some(if a == b { (from.to_uppercase(), to.to_uppercase()) } else { (a, b) })
}

// ----------------------------------------------------------------- drives and apps

/// `STORAGE_BUS_TYPE`'s USB.
const BUS_USB: i32 = 7;

/// A volume that has just come is on a USB drive. Windows doesn't always say
/// how it is attached (`bus`): then a removable one counts.
pub fn is_usb(removable: bool, bus: Option<i32>) -> bool {
    match bus {
        Some(b) if b > 0 => b == BUS_USB,
        _ => removable,
    }
}

/// Programs whose windows are a part of Windows or of another app: questions,
/// file pickers, error reports, script hosts. By file name, lower case.
pub fn helper_program(exe: &str) -> bool {
    const HELPERS: [&str; 18] = [
        "applicationframehost.exe", "backgroundtaskhost.exe", "consent.exe", "conhost.exe", "credentialuibroker.exe", "dllhost.exe", "filepicker.exe", "launchtm.exe",
        "msiexec.exe", "openwith.exe", "pickerhost.exe", "rundll32.exe", "runtimebroker.exe", "screenclippinghost.exe", "shellhost.exe", "sihost.exe", "svchost.exe", "werfault.exe",
    ];
    HELPERS.contains(&exe)
}

/// A splash screen gives way to the app's own window within this.
const STARTS_S: f64 = 15.0;

/// The apps that opened lately.
#[derive(Clone, Debug, Default)]
pub struct Apps {
    lately: HashMap<String, f64>,
}

impl Apps {
    /// `app` has a new window; `others`: it has another one already.
    pub fn opened(&mut self, app: &str, others: bool, now: f64) -> bool {
        self.lately.retain(|_, t| now - *t < STARTS_S);
        self.lately.insert(app.to_string(), now).is_none() && !others
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: Mini = Mini::Copied(Copied::Text);
    const PICTURE: Mini = Mini::Copied(Copied::Picture);

    fn shown(q: &Queue) -> Option<Mini> {
        q.card().filter(|_| q.showing()).map(|c| c.mini.clone())
    }
    fn file(name: &str) -> Mini {
        Mini::Downloaded { name: name.into(), count: 1 }
    }
    fn layout(from: &str, to: &str) -> Mini {
        Mini::Layout { from: from.into(), to: to.into() }
    }

    #[test]
    fn everything_is_on_but_opened_apps() {
        for json in ["{}", r#"{"copied":true}"#] {
            let s: MiniSettings = serde_json::from_str(json).unwrap();
            assert_eq!(s, MiniSettings::default());
        }
        let s = MiniSettings::default();
        assert!(!s.wants(&Mini::Opened { name: "Notes".into(), path: String::new() }));
        for m in [TEXT, Mini::Screenshot, file("a"), Mini::Usb, layout("EN", "RU"), Mini::Caps(true)] {
            assert!(s.wants(&m), "{m:?}");
        }
        let off = MiniSettings { copied: false, screenshot: false, downloaded: false, usb: false, layout: false, caps: false, opened: false };
        assert!(s.any() && !off.any());
    }

    #[test]
    fn it_says_what_happened_in_two_words() {
        let w = |m: Mini| {
            let (a, b) = m.words();
            format!("{a} {b}")
        };
        assert_eq!(w(TEXT), "Copied Text");
        assert_eq!(w(Mini::Copied(Copied::Files(1))), "Copied File");
        assert_eq!(w(Mini::Copied(Copied::Files(3))), "Copied 3 files");
        assert_eq!(w(Mini::Opened { name: "Notes".into(), path: String::new() }), "Notes Opened");
        assert_eq!(w(Mini::Screenshot), "Screenshot Saved");
        assert_eq!(w(file("trip.zip")), "Downloaded trip.zip");
        assert_eq!(w(Mini::Downloaded { name: "a".into(), count: 3 }), "Downloaded 3 files");
        assert_eq!(w(Mini::Usb), "USB drive Connected");
        assert_eq!(w(Mini::Caps(false)), "Caps Lock Off");
    }

    #[test]
    fn a_long_name_keeps_its_ending() {
        assert_eq!(short_name(" plan.pdf "), "plan.pdf");
        let s = short_name("a-very-long-name-for-a-file-that-goes-on-and-on-2027.tar.gz");
        assert_eq!(s.chars().count(), NAME_MAX);
        assert!(s.starts_with("a-very-long") && s.ends_with(".gz") && s.contains('\u{2026}'), "{s}");
        assert!(short_name(&"x".repeat(90)).chars().count() <= NAME_MAX);
        // It can't be turned around to look like another kind of file.
        assert_eq!(short_name("photo\u{202e}gpj.exe"), "photogpj.exe");
        assert_eq!(short_name("a\nb"), "ab");
    }

    #[test]
    fn one_at_a_time_each_for_its_moment() {
        let mut q = Queue::default();
        q.push(TEXT, 0.0);
        q.push(Mini::Usb, 0.0);
        q.tick(0.0, Room::Free);
        assert_eq!(shown(&q), Some(TEXT));
        assert_eq!(q.next_wake(), Some(BUSY_S), "shorter while another waits");
        q.tick(1.0, Room::Free);
        assert_eq!(shown(&q), Some(TEXT));
        q.tick(BUSY_S, Room::Free);
        assert_eq!(shown(&q), Some(Mini::Usb));
        assert_eq!(q.next_wake(), Some(BUSY_S + STAY_S));
        q.tick(BUSY_S + STAY_S, Room::Free);
        assert_eq!(shown(&q), None);
        assert_eq!(q.next_wake(), None, "nothing wakes the app after them");
        assert!(q.card().is_some(), "kept for its fade");
    }

    #[test]
    fn the_same_again_is_one_that_stays_longer() {
        let mut q = Queue::default();
        for i in 0..3 {
            q.push(TEXT, f64::from(i));
            q.tick(f64::from(i), Room::Free);
        }
        let c = q.card().unwrap();
        assert_eq!((c.at, c.until), (0.0, 2.0 + STAY_S), "it never starts anew");
        q.tick(2.0 + STAY_S, Room::Free);
        assert_eq!(shown(&q), None);
        // And while they wait.
        let mut q = Queue::default();
        q.push(Mini::Usb, 0.0);
        q.push(Mini::Usb, 0.1);
        assert_eq!(q.waiting.len(), 1);
    }

    #[test]
    fn the_newest_copy_layout_or_caps_lock_takes_the_olds_place() {
        let mut q = Queue::default();
        q.push(Mini::Caps(true), 0.0);
        q.tick(0.0, Room::Free);
        q.push(Mini::Caps(false), 0.5);
        assert_eq!(shown(&q), Some(Mini::Caps(false)));
        assert_eq!(q.next_wake(), Some(0.5 + STAY_S));
        // Waiting, EN to RU to DE is EN to DE, and back to EN is nothing.
        let mut q = Queue::default();
        q.push(layout("EN", "RU"), 0.0);
        q.push(layout("RU", "DE"), 0.1);
        assert_eq!(q.waiting[0].0, layout("EN", "DE"));
        q.push(layout("DE", "EN"), 0.2);
        assert!(q.waiting.is_empty());
    }

    #[test]
    fn a_screenshot_copied_and_saved_is_one() {
        // The picture first, already on the island.
        let mut q = Queue::default();
        q.push(PICTURE, 0.0);
        q.tick(0.0, Room::Free);
        q.push(Mini::Screenshot, 0.6);
        q.tick(0.6, Room::Free);
        assert_eq!(shown(&q), Some(Mini::Screenshot));
        assert!(q.waiting.is_empty());
        // Still waiting; and the file first.
        for order in [[PICTURE, Mini::Screenshot], [Mini::Screenshot, PICTURE]] {
            let mut q = Queue::default();
            for m in order {
                q.push(m, 0.0);
            }
            assert_eq!(q.waiting.len(), 1);
            assert_eq!(q.waiting[0].0, Mini::Screenshot);
        }
        // A picture copied later is its own.
        let mut q = Queue::default();
        q.push(Mini::Screenshot, 0.0);
        q.push(PICTURE, 0.0 + SAME_SHOT_S);
        assert_eq!(q.waiting.len(), 2);
    }

    #[test]
    fn downloads_that_wait_are_counted() {
        let mut q = Queue::default();
        q.push(file("a.zip"), 0.0);
        q.tick(0.0, Room::Free);
        for n in ["b.zip", "c.zip", "d.zip"] {
            q.push(file(n), 0.1);
        }
        q.tick(BUSY_S, Room::Free);
        assert_eq!(q.card().unwrap().mini.words().1, "3 files");
    }

    #[test]
    fn old_news_is_dropped() {
        let mut q = Queue::default();
        q.push(TEXT, 0.0);
        q.tick(1.0, Room::Taken);
        assert!(!q.showing());
        q.tick(STALE_S, Room::Free);
        assert_eq!(shown(&q), None);
        // It waits for what is more important only that long.
        q.push(TEXT, 10.0);
        q.tick(11.0, Room::Taken);
        q.tick(12.0, Room::Free);
        assert_eq!(shown(&q), Some(TEXT));
        // Something else takes the island.
        q.tick(12.5, Room::Taken);
        assert!(!q.showing());
        // Nobody can see it: gone, not kept for later.
        q.push(TEXT, 20.0);
        q.tick(20.0, Room::Closed);
        q.tick(20.1, Room::Free);
        assert_eq!(shown(&q), None);
    }

    #[test]
    fn only_so_many_wait() {
        let mut q = Queue::default();
        for i in 0..50 {
            q.push(Mini::Opened { name: format!("App {i}"), path: String::new() }, 0.0);
        }
        assert_eq!(q.waiting.len(), MOST);
        assert_eq!(q.waiting[MOST - 1].0.words().0, "App 49");
    }

    #[test]
    fn only_short_text_is_looked_at_and_only_for_a_link() {
        let all = Formats { files: true, text: true, picture: true };
        assert_eq!(all.kind(|| 3, || panic!("not read")), Some(Copied::Files(3)));
        assert_eq!(all.kind(|| 0, || None), None);
        let text = Formats { files: false, ..all };
        for (t, k) in [(Some("hello"), Some(Copied::Text)), (Some(" https://example.com/a "), Some(Copied::Link)), (Some("see https://example.com"), Some(Copied::Text)), (None, Some(Copied::Text)), (Some("  "), None)] {
            assert_eq!(text.kind(|| panic!("no files"), || t.map(Into::into)), k, "{t:?}");
        }
        let picture = Formats { picture: true, ..Default::default() };
        assert_eq!(picture.kind(|| panic!(), || panic!()), Some(Copied::Picture));
        assert_eq!(Formats::default().kind(|| 1, || None), None);
    }

    #[test]
    fn a_browsers_download_is_told_once_it_has_its_name() {
        let mut n = Names::new(["old.pdf".to_string()]);
        // Chrome and Edge.
        for (c, name, want) in [
            (Change::Added, "Unconfirmed 81.crdownload", None),
            (Change::Modified, "Unconfirmed 81.crdownload", None),
            (Change::RenamedFrom, "Unconfirmed 81.crdownload", None),
            (Change::RenamedTo, "trip.zip.crdownload", None),
            (Change::RenamedFrom, "trip.zip.crdownload", None),
            (Change::RenamedTo, "trip.zip", Some(Arrival::Finished)),
        ] {
            assert_eq!(n.change(c, name, 1.0), want, "{c:?} {name}");
        }
        n.keep("trip.zip");
        for c in [Change::Modified, Change::Added, Change::RenamedTo] {
            assert_eq!(n.change(c, "Trip.zip", 2.0), None);
        }
        // Firefox: an empty file with the final name, then the real one over it.
        assert_eq!(n.change(Change::Added, "map.png", 3.0), Some(Arrival::Growing));
        assert_eq!(n.change(Change::Added, "map.kQ2x.png.part", 3.0), None);
        n.change(Change::Removed, "map.png", 9.0);
        n.change(Change::RenamedFrom, "map.kQ2x.png.part", 9.0);
        assert_eq!(n.change(Change::RenamedTo, "map.png", 9.0), Some(Arrival::Finished));
    }

    #[test]
    fn a_file_that_only_changed_is_no_download() {
        let mut n = Names::new(["report.docx".to_string(), "notes.txt".to_string()]);
        // Saved by an editor: out of the way, and a new one in its place.
        assert_eq!(n.change(Change::RenamedFrom, "report.docx", 1.0), None);
        assert_eq!(n.change(Change::RenamedTo, "~WRL0003.tmp", 1.0), None);
        assert_eq!(n.change(Change::RenamedFrom, "~WRD0002.tmp", 1.1), None);
        assert_eq!(n.change(Change::RenamedTo, "report.docx", 1.1), None);
        // Renamed by the person.
        assert_eq!(n.change(Change::RenamedFrom, "notes.txt", 2.0), None);
        assert_eq!(n.change(Change::RenamedTo, "ideas.txt", 2.0), None);
        // Deleted, and downloaded again a while later.
        n.change(Change::Removed, "ideas.txt", 3.0);
        assert_eq!(n.change(Change::Added, "ideas.txt", 3.0 + BACK_S), Some(Arrival::Growing));
    }

    #[test]
    fn unfinished_and_hidden_names() {
        for n in ["a.zip.crdownload", "a.PART", "b.tmp", "~$plan.docx", ".sync", "desktop.ini", "c.!qB"] {
            assert!(unfinished(n), "{n}");
        }
        for n in ["a.zip", "part", "tmp.txt", "README"] {
            assert!(!unfinished(n), "{n}");
        }
        assert!(is_picture("Screenshot 2027.PNG") && !is_picture("a.mp4") && !is_picture("png"));
    }

    #[test]
    fn a_file_is_told_when_it_stops_growing() {
        let mut a = Arriving::new("a.iso".into(), Arrival::Growing, 0.0);
        assert_eq!(a.next, FIRST_LOOK_S);
        let mut now = a.next;
        for len in [0, 10, 500] {
            assert_eq!(a.look(Some((len, 0.1)), now), Verdict::Wait);
            assert!(a.next > now);
            now = a.next;
        }
        assert_eq!(a.look(Some((500, 1.0)), now), Verdict::Tell);
        // With its final name it is whole already.
        assert_eq!(Arriving::new("a".into(), Arrival::Finished, 0.0).look(Some((5, 0.0)), 1.0), Verdict::Tell);
        // Gone, or an old file moved here.
        assert_eq!(Arriving::new("a".into(), Arrival::Finished, 0.0).look(None, 1.0), Verdict::Drop);
        assert_eq!(Arriving::new("a".into(), Arrival::Finished, 0.0).look(Some((5, 9000.0)), 1.0), Verdict::Drop);
        // It isn't looked at for ever.
        let mut a = Arriving::new("a".into(), Arrival::Growing, 0.0);
        let looks = (0..100).take_while(|_| a.look(Some((0, 0.0)), 0.0) == Verdict::Wait).count();
        assert_eq!(looks as u32, LOOKS - 1);
    }

    #[test]
    fn a_layout_changes_only_where_the_person_types() {
        const EN: u32 = 0x409;
        const RU: u32 = 0x419;
        let mut k = Keys::default();
        assert_eq!(k.layout(1, EN, 0.0), None, "as it was found");
        assert_eq!(k.layout(1, EN, 1.0), None);
        assert_eq!(k.layout(1, RU, 2.0), Some((EN, RU)));
        // Another window, with a layout of its own.
        assert_eq!(k.layout(2, EN, 3.0), None);
        assert_eq!(k.layout(1, RU, 20.0), None);
        // Windows' switcher in front for a moment.
        assert_eq!(k.layout(9, RU, 21.0), None);
        assert_eq!(k.layout(1, EN, 21.5), Some((RU, EN)));
        // A console says nothing; later on it is another stay.
        assert_eq!(k.layout(3, 0, 22.0), None);
        assert_eq!(k.layout(1, RU, 60.0), None);
        k.forget();
        assert_eq!(k.layout(1, EN, 61.0), None);
    }

    #[test]
    fn caps_lock_is_told_when_it_changes() {
        let mut k = Keys::default();
        assert_eq!(k.caps(true), None, "it was on before");
        assert_eq!(k.caps(true), None);
        assert_eq!(k.caps(false), Some(false));
        assert_eq!(k.caps(true), Some(true));
    }

    #[test]
    fn layouts_have_short_names() {
        let n = |a, b| layout_names(a, b).map(|(a, b)| format!("{a} {b}"));
        assert_eq!(n("en-US", "ru-RU").as_deref(), Some("EN RU"));
        assert_eq!(n("en-US", "en-GB").as_deref(), Some("EN-US EN-GB"));
        assert_eq!(n("en-US", "en-US"), None);
        assert_eq!(n("", "en-US"), None);
    }

    #[test]
    fn usb_by_what_windows_says_of_the_drive() {
        assert!(is_usb(true, Some(7)) && is_usb(false, Some(7)), "a stick and a big disk");
        assert!(!is_usb(false, Some(17)) && !is_usb(true, Some(12)), "built in, and a card in its slot");
        assert!(is_usb(true, None) && !is_usb(false, None) && is_usb(true, Some(0)));
    }

    #[test]
    fn windows_own_helpers_are_no_apps() {
        assert!(helper_program("consent.exe") && helper_program("rundll32.exe"));
        assert!(!helper_program("notepad.exe") && !helper_program("explorer.exe"));
    }

    #[test]
    fn an_app_opens_once() {
        let mut a = Apps::default();
        assert!(a.opened("notes.exe", false, 0.0));
        assert!(!a.opened("notes.exe", false, 3.0), "its window after the splash screen");
        assert!(!a.opened("mail.exe", true, 3.0), "one more window of an open app");
        assert!(a.opened("notes.exe", false, 40.0));
    }
}

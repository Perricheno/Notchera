//! The person's own music files: what counts as one, search, and the queue
//! with shuffle and repeat. The app reads the folder and plays.

use serde::{Deserialize, Serialize};

/// File types offered to Windows' player (ogg needs Windows' Web Media
/// Extensions; a file it can't play says so).
pub const EXTENSIONS: [&str; 7] = ["mp3", "m4a", "aac", "flac", "wav", "ogg", "wma"];
/// The most files a folder's listing takes.
pub const MOST_TRACKS: usize = 3000;

pub fn is_audio(path: &str) -> bool {
    let name = file_name(path);
    name.rsplit_once('.').is_some_and(|(stem, e)| !stem.is_empty() && EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    pub path: String,
    pub title: String,
    pub artist: String,
    /// Whole seconds (0 = unknown).
    pub secs: u32,
}

impl Track {
    /// What a file without tags is called: its name, "Artist - Title" split.
    pub fn from_path(path: &str) -> Track {
        let name = file_name(path);
        let stem = name.rsplit_once('.').map_or(name, |(s, _)| s);
        let (artist, title) = match stem.split_once(" - ") {
            Some((a, t)) if !a.trim().is_empty() && !t.trim().is_empty() => (a.trim(), t.trim()),
            _ => ("", stem.trim()),
        };
        Track { path: path.into(), title: title.into(), artist: artist.into(), secs: 0 }
    }

    /// Every word of `query` is in the title, the artist or the file's name.
    pub fn matches(&self, query: &str) -> bool {
        let hay = format!("{}\n{}\n{}", self.title, self.artist, file_name(&self.path)).to_lowercase();
        query.to_lowercase().split_whitespace().all(|w| hay.contains(w))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

impl Repeat {
    pub fn next(self) -> Repeat {
        match self {
            Repeat::Off => Repeat::All,
            Repeat::All => Repeat::One,
            Repeat::One => Repeat::Off,
        }
    }
}

/// What plays and what comes after it: paths, in the list's order or shuffled.
#[derive(Clone, Debug, Default)]
pub struct Queue {
    /// As listed.
    listed: Vec<String>,
    /// As played.
    order: Vec<String>,
    at: usize,
    seed: u64,
}

impl Queue {
    /// Play `list`, starting at `start` (its first track when that's missing).
    pub fn start(&mut self, list: Vec<String>, start: &str, shuffle: bool, seed: u64) {
        self.seed = seed;
        self.listed = list;
        self.order = self.listed.clone();
        self.at = self.order.iter().position(|p| p == start).unwrap_or(0);
        if shuffle {
            self.shuffle();
        }
    }

    pub fn current(&self) -> Option<&str> {
        self.order.get(self.at).map(String::as_str)
    }

    /// The tracks after the current one.
    pub fn up_next(&self) -> &[String] {
        self.order.get(self.at + 1..).unwrap_or_default()
    }

    /// Play `path` right after the current one (and after others added so).
    pub fn play_next(&mut self, path: String) {
        let at = (self.at + 1).min(self.order.len());
        self.order.insert(at, path.clone());
        self.listed.push(path);
    }

    /// Turn shuffle on or off without leaving the current track.
    pub fn set_shuffle(&mut self, on: bool) {
        let cur = self.current().map(str::to_string);
        if on {
            self.shuffle();
        } else {
            self.order = self.listed.clone();
            self.at = cur.and_then(|c| self.order.iter().position(|p| *p == c)).unwrap_or(0);
        }
    }

    /// The current track first, the rest in a random order.
    fn shuffle(&mut self) {
        if self.at < self.order.len() {
            self.order.swap(0, self.at);
        }
        self.at = 0;
        let mut x = self.seed | 1;
        for i in (2..self.order.len()).rev() {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let j = 1 + (x % i as u64) as usize;
            self.order.swap(i, j);
        }
        self.seed = x;
    }

    /// Move on. `ended`: the track finished by itself (repeat one plays it
    /// again); otherwise the person pressed Next. `None`: the queue is over.
    pub fn advance(&mut self, repeat: Repeat, ended: bool) -> Option<&str> {
        if self.order.is_empty() {
            return None;
        }
        if !(ended && repeat == Repeat::One) {
            if self.at + 1 < self.order.len() {
                self.at += 1;
            } else if repeat == Repeat::Off && ended {
                return None;
            } else {
                self.at = 0;
            }
        }
        self.current()
    }

    pub fn back(&mut self) -> Option<&str> {
        if self.order.is_empty() {
            return None;
        }
        self.at = if self.at == 0 { self.order.len() - 1 } else { self.at - 1 };
        self.current()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(n: usize) -> Vec<String> {
        (0..n).map(|i| format!(r"C:\m\{i}.mp3")).collect()
    }

    #[test]
    fn audio_files_by_their_ending() {
        for p in [r"C:\a\B.MP3", "x/y.flac", "a.m4a", "a.b.ogg"] {
            assert!(is_audio(p), "{p}");
        }
        for p in [r"C:\a.mp3\x.txt", "mp3", ".mp3", "a.jpg", ""] {
            assert!(!is_audio(p), "{p}");
        }
    }

    #[test]
    fn a_file_without_tags_takes_its_name() {
        let t = Track::from_path(r"C:\m\The Lanterns - Paper Boats.mp3");
        assert_eq!((t.artist.as_str(), t.title.as_str()), ("The Lanterns", "Paper Boats"));
        let t = Track::from_path("/m/Evening.flac");
        assert_eq!((t.artist.as_str(), t.title.as_str()), ("", "Evening"));
        assert!(Track::from_path(r"C:\m\The Lanterns - Paper Boats.mp3").matches("boats lant"));
        assert!(!t.matches("morning"));
        assert!(t.matches(""));
    }

    #[test]
    fn the_queue_ends_repeats_and_goes_back() {
        let l = list(3);
        let mut q = Queue::default();
        q.start(l.clone(), &l[1], false, 1);
        assert_eq!(q.current(), Some(l[1].as_str()));
        assert_eq!(q.advance(Repeat::Off, true), Some(l[2].as_str()));
        assert_eq!(q.advance(Repeat::Off, true), None, "over");
        assert_eq!(q.current(), Some(l[2].as_str()));
        assert_eq!(q.advance(Repeat::One, true), Some(l[2].as_str()));
        assert_eq!(q.advance(Repeat::One, false), Some(l[0].as_str()), "Next leaves it");
        assert_eq!(q.back(), Some(l[2].as_str()));
        assert_eq!(q.advance(Repeat::All, true), Some(l[0].as_str()));
        let mut empty = Queue::default();
        assert!(empty.advance(Repeat::All, true).is_none() && empty.back().is_none());
    }

    #[test]
    fn shuffle_keeps_the_current_track_and_every_other_once() {
        let l = list(20);
        let mut q = Queue::default();
        q.start(l.clone(), &l[7], true, 42);
        assert_eq!(q.current(), Some(l[7].as_str()));
        assert!(q.up_next() != &l[8..] && q.up_next().len() == 19);
        let mut seen: Vec<String> = q.up_next().to_vec();
        seen.push(l[7].clone());
        seen.sort();
        let mut all = l.clone();
        all.sort();
        assert_eq!(seen, all);
        q.advance(Repeat::Off, false);
        let cur = q.current().unwrap().to_string();
        q.set_shuffle(false);
        assert_eq!(q.current(), Some(cur.as_str()));
        let i = l.iter().position(|p| *p == cur).unwrap();
        assert_eq!(q.up_next(), &l[i + 1..]);
        q.play_next("z.mp3".into());
        assert_eq!(q.up_next()[0], "z.mp3");
    }
}

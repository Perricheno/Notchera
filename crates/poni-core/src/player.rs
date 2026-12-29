//! The island's own player: radio, ambient sounds and the person's music.
//! Everything it decides is here; the app draws it, and does the [`Act`]s
//! with Windows' player and audio.

use crate::ambient::{self, Sound};
use crate::discover::{Catalogue, Feed, Song};
use crate::music::{Queue, Repeat, Track, MOST_TRACKS};
use crate::radio::{self, Mood, Station};
use serde::{Deserialize, Serialize};

/// Which part of the Music page shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    /// What Windows says is playing (the page as it always was).
    #[default]
    Now,
    /// Songs from open catalogues (Audius).
    Discover,
    Radio,
    Sounds,
    Mine,
}

impl View {
    pub const ALL: [View; 5] = [View::Now, View::Discover, View::Radio, View::Sounds, View::Mine];

    pub fn label(self) -> &'static str {
        match self {
            View::Now => "Now playing",
            View::Discover => "Discover",
            View::Radio => "Radio",
            View::Sounds => "Sounds",
            View::Mine => "My music",
        }
    }
}

/// What is kept between runs (in the store). Which sounds are on is not:
/// nothing starts by itself.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlayerStore {
    pub favourites: Vec<Station>,
    pub last_station: Option<Station>,
    /// Radio's and the music's own volume, 0..1.
    pub volume: f32,
    /// Each sound's slider, in [`Sound::ALL`]'s order.
    pub levels: Vec<f32>,
    pub master: f32,
    /// The folder the person picked ("" = none yet).
    pub music_folder: String,
    /// Files dropped on the page.
    pub dropped: Vec<String>,
    pub shuffle: bool,
    pub repeat: Repeat,
    /// Songs liked in Discover, the newest first.
    pub liked: Vec<Song>,
    /// The trending genre last looked at (a place in `discover::GENRES`).
    pub genre: usize,
}

impl Default for PlayerStore {
    fn default() -> Self {
        Self {
            favourites: Vec::new(),
            last_station: None,
            volume: 0.7,
            levels: Vec::new(),
            master: 0.7,
            music_folder: String::new(),
            dropped: Vec::new(),
            shuffle: false,
            repeat: Repeat::Off,
            liked: Vec::new(),
            genre: 0,
        }
    }
}

/// A sound's level before the person moved its slider.
pub const DEFAULT_LEVEL: f32 = 0.6;
const MOST_FAVOURITES: usize = 100;
const MOST_LIKED: usize = 500;

impl PlayerStore {
    pub fn level(&self, s: Sound) -> f32 {
        self.levels.get(s.index()).copied().filter(|l| l.is_finite()).map_or(DEFAULT_LEVEL, |l| l.clamp(0.0, 1.0))
    }

    fn set_level(&mut self, s: Sound, v: f32) {
        self.levels.resize(self.levels.len().max(ambient::COUNT), DEFAULT_LEVEL);
        self.levels[s.index()] = v;
    }

    pub fn is_liked(&self, id: &str) -> bool {
        self.liked.iter().any(|s| s.id == id)
    }

    pub fn is_favourite(&self, id: &str) -> bool {
        self.favourites.iter().any(|s| s.id == id)
    }
}

/// Where playback stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Connecting,
    Playing,
    Paused,
    /// No internet connection.
    Offline,
    /// The station's server didn't answer, or stopped answering.
    NotAnswering,
    /// Windows can't play this file.
    Unplayable,
}

impl Phase {
    pub fn failed(self) -> bool {
        matches!(self, Phase::Offline | Phase::NotAnswering | Phase::Unplayable)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Radio(Station),
    File(Track),
    Song(Song),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Playing {
    /// Tells this item's reports from an earlier one's.
    pub id: u64,
    pub source: Source,
    pub phase: Phase,
    /// Where the file is (seconds) when `at` (the app's clock) was read.
    pub position: f64,
    pub duration: f64,
    pub at: f64,
    /// The song on air, when Windows' player reports one ("" otherwise).
    pub live_title: String,
    /// The player was let go after a long pause: Play opens it anew.
    pub released: bool,
}

impl Playing {
    pub fn station(&self) -> Option<&Station> {
        match &self.source {
            Source::Radio(s) => Some(s),
            Source::File(_) | Source::Song(_) => None,
        }
    }

    pub fn track(&self) -> Option<&Track> {
        match &self.source {
            Source::File(t) => Some(t),
            Source::Radio(_) | Source::Song(_) => None,
        }
    }

    pub fn song(&self) -> Option<&Song> {
        match &self.source {
            Source::Song(s) => Some(s),
            _ => None,
        }
    }

    pub fn position_at(&self, now: f64) -> f64 {
        let p = self.position + if self.phase == Phase::Playing { (now - self.at).max(0.0) } else { 0.0 };
        if self.duration > 0.0 {
            p.clamp(0.0, self.duration)
        } else {
            p.max(0.0)
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Search {
    #[default]
    Idle,
    Searching(String),
    Found(String, Vec<Station>),
    Failed(String, String),
}

/// Discover's list: what was asked for and what came.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Discover {
    #[default]
    Idle,
    Loading(Feed),
    Shown(Feed, Vec<Song>),
    Failed(Feed, String),
}

impl Discover {
    pub fn feed(&self) -> Option<&Feed> {
        match self {
            Discover::Idle => None,
            Discover::Loading(f) | Discover::Shown(f, _) | Discover::Failed(f, _) => Some(f),
        }
    }
}

/// The player while the app runs.
#[derive(Clone, Debug, Default)]
pub struct PlayerState {
    pub now: Option<Playing>,
    pub sounds_on: [bool; ambient::COUNT],
    /// The sleep timer's end (the app's clock).
    pub sleep_until: Option<f64>,
    pub search: Search,
    /// The stations next and previous go through.
    pub stations: Vec<Station>,
    pub library: Vec<Track>,
    pub scanning: bool,
    /// The folder `library` was read from, once read.
    pub scanned: Option<String>,
    pub queue: Queue,
    /// Discover's one answer, kept while the page is open.
    pub discover: Discover,
    /// The catalogue songs the queue's keys stand for.
    pub queued: Vec<Song>,
    /// Files in a row Windows couldn't play (stops a folder of them).
    bad_files: u32,
    ids: u64,
}

impl PlayerState {
    pub fn sounds_playing(&self) -> usize {
        self.sounds_on.iter().filter(|o| **o).count()
    }

    /// The radio or a file is making sound, or about to.
    pub fn playing(&self) -> bool {
        self.now.as_ref().is_some_and(|p| matches!(p.phase, Phase::Playing | Phase::Connecting))
    }

    pub fn track(&self, path: &str) -> Track {
        self.library.iter().find(|t| t.path == path).cloned().unwrap_or_else(|| Track::from_path(path))
    }
}

/// What the page asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum PlayerCmd {
    /// Play a station; next and previous then go through `list`.
    Station(Station, Vec<Station>),
    /// Play or pause (or try again after a failure).
    Toggle,
    Next,
    Prev,
    Stop,
    Seek(f64),
    Volume(f32),
    Favourite(Station),
    /// Ask a catalogue (once: the same question again is answered from
    /// what is shown).
    Discover(Feed),
    /// Play a song; the queue is the list it was picked from.
    Song(Song, Vec<Song>),
    SongNext(Song),
    Like(Song),
    Search(String),
    ClearSearch,
    Sound(Sound),
    Level(Sound, f32),
    Master(f32),
    Scene(usize),
    SoundsOff,
    /// Minutes, or `None` to switch the timer off.
    Sleep(Option<u32>),
    /// Play a file; the queue is the list it was picked from.
    Track(String, Vec<String>),
    PlayNext(String),
    Shuffle,
    Repeat,
    /// "Choose folder…".
    PickFolder,
    /// "Use my Music folder".
    MusicFolder,
    /// Read the chosen folder if it hasn't been.
    Load,
    /// Read it again.
    Rescan,
}

/// What Windows' side reports back.
#[derive(Clone, Debug, PartialEq)]
pub enum PlayerEvent {
    State { id: u64, phase: Phase, position: f64, duration: f64 },
    Title { id: u64, title: String },
    Ended { id: u64 },
    /// The media keys (or Windows' own controls) asked.
    Next,
    Prev,
    /// The player was let go after a long pause.
    Released { id: u64 },
    /// The sleep timer ran out.
    Slept,
    Found { query: String, got: Result<Vec<Station>, String> },
    /// A catalogue answered.
    Feed { feed: Feed, got: Result<Vec<Song>, String> },
    /// The folder picker or the Music folder (`None`: cancelled).
    Folder(Option<String>),
    /// The folder's files, read on a worker.
    Tracks { folder: String, tracks: Vec<Track> },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: u64,
    /// A web address, or a file's path.
    pub url: String,
    pub file: bool,
    /// A live stream: it has no length, and a long pause leaves it stale.
    pub live: bool,
    /// A picture's web address, for Windows' media controls ("" = none).
    pub art: String,
    pub title: String,
    pub artist: String,
}

/// What the app must now do.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Open(Item, f32),
    Play,
    Pause,
    /// Close the player altogether.
    Close,
    Seek(f64),
    Volume(f32),
    /// The sounds' levels (0 = off) and master volume.
    Mix([f32; ambient::COUNT], f32),
    /// Seconds to the sleep timer's end, for the player and the sounds.
    Sleep(Option<f64>),
    Search(String),
    Fetch(Catalogue, Feed),
    PickFolder,
    MusicFolder,
    Scan(String),
    Save,
}

impl PlayerState {
    fn open(&mut self, source: Source, store: &PlayerStore, now: f64, acts: &mut Vec<Act>) {
        self.ids += 1;
        let id = self.ids;
        let item = match &source {
            Source::Radio(s) => Item { id, url: s.url.clone(), file: false, live: true, art: String::new(), title: s.name.clone(), artist: s.about.clone() },
            Source::File(t) => Item { id, url: t.path.clone(), file: true, live: false, art: String::new(), title: t.title.clone(), artist: t.artist.clone() },
            Source::Song(s) => Item {
                id,
                url: s.catalogue.stream_url(&s.id).unwrap_or_default(),
                file: false,
                live: false,
                art: s.artwork.clone(),
                title: s.title.clone(),
                // Windows' own controls, and the island, credit the catalogue.
                artist: format!("{} \u{b7} {}", s.artist, s.catalogue.name()),
            },
        };
        let duration = match &source {
            Source::File(t) => f64::from(t.secs),
            Source::Song(s) => f64::from(s.secs),
            Source::Radio(_) => 0.0,
        };
        self.now = Some(Playing { id: self.ids, source, phase: Phase::Connecting, position: 0.0, duration, at: now, live_title: String::new(), released: false });
        acts.push(Act::Open(item, store.volume));
        if let Some(until) = self.sleep_until {
            acts.push(Act::Sleep(Some((until - now).max(0.0))));
        }
    }

    fn station(&mut self, s: Station, store: &mut PlayerStore, now: f64, acts: &mut Vec<Act>) {
        store.last_station = Some(s.clone());
        self.open(Source::Radio(s), store, now, acts);
        acts.push(Act::Save);
    }

    fn file(&mut self, key: &str, store: &PlayerStore, now: f64, acts: &mut Vec<Act>) {
        if Catalogue::of_key(key).is_some() {
            if let Some(s) = self.queued.iter().find(|s| s.id == key).cloned() {
                self.open(Source::Song(s), store, now, acts);
            }
        } else {
            let t = self.track(key);
            self.open(Source::File(t), store, now, acts);
        }
    }

    /// The next or previous station or file.
    fn step(&mut self, forward: bool, ended: bool, store: &mut PlayerStore, now: f64, acts: &mut Vec<Act>) {
        let Some(p) = &self.now else { return };
        match p.source.clone() {
            Source::Radio(s) => {
                if let Some(to) = radio::step(&self.stations, &s.id, forward).cloned() {
                    self.station(to, store, now, acts);
                }
            }
            Source::File(_) | Source::Song(_) => {
                let to = if forward { self.queue.advance(store.repeat, ended) } else { self.queue.back() };
                match to.map(str::to_string) {
                    Some(path) => self.file(&path, store, now, acts),
                    None => {
                        if let Some(p) = &mut self.now {
                            p.phase = Phase::Paused;
                            p.position = 0.0;
                            p.released = true;
                        }
                        acts.push(Act::Close);
                    }
                }
            }
        }
    }

    fn mix(&self, store: &PlayerStore) -> Act {
        let mut l = [0.0; ambient::COUNT];
        for (i, s) in Sound::ALL.into_iter().enumerate() {
            if self.sounds_on[i] {
                l[i] = store.level(s);
            }
        }
        Act::Mix(l, store.master)
    }

    fn mix_changed(&mut self, store: &PlayerStore, now: f64, acts: &mut Vec<Act>) {
        acts.push(self.mix(store));
        if let Some(until) = self.sleep_until {
            acts.push(Act::Sleep(Some((until - now).max(0.0))));
        }
    }

    /// Do what the page asked. `now` is the app's clock in seconds.
    pub fn command(&mut self, cmd: PlayerCmd, store: &mut PlayerStore, now: f64) -> Vec<Act> {
        let mut acts = Vec::new();
        let unit = |v: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        match cmd {
            PlayerCmd::Station(s, list) => {
                self.stations = list;
                self.station(s, store, now, &mut acts);
            }
            PlayerCmd::Toggle => match &self.now {
                Some(p) if p.phase.failed() || p.released => {
                    let source = p.source.clone();
                    self.open(source, store, now, &mut acts);
                }
                Some(p) if p.phase == Phase::Paused => {
                    // A live stream is joined again, not resumed where it
                    // stopped.
                    if let Source::Radio(s) = p.source.clone() {
                        self.open(Source::Radio(s), store, now, &mut acts);
                    } else {
                        acts.push(Act::Play);
                    }
                }
                Some(_) => acts.push(Act::Pause),
                None => {
                    if let Some(s) = store.last_station.clone() {
                        if self.stations.is_empty() {
                            self.stations = radio::builtin(&s.id).map_or_else(|| store.favourites.clone(), |b| radio::of_mood(b.moods[0]));
                        }
                        self.station(s, store, now, &mut acts);
                    }
                }
            },
            PlayerCmd::Next => self.step(true, false, store, now, &mut acts),
            PlayerCmd::Prev => {
                // Well into a file, Previous starts it again, as players do.
                let restart = self.now.as_ref().is_some_and(|p| p.station().is_none() && !p.released && p.position_at(now) > 3.0);
                if restart {
                    acts.extend(self.command(PlayerCmd::Seek(0.0), store, now));
                } else {
                    self.step(false, false, store, now, &mut acts);
                }
            }
            PlayerCmd::Stop => {
                if self.now.take().is_some() {
                    acts.push(Act::Close);
                }
            }
            PlayerCmd::Seek(t) => {
                if let Some(p) = &mut self.now {
                    if p.station().is_none() && !p.released && t.is_finite() {
                        p.position = t.clamp(0.0, p.duration.max(0.0));
                        p.at = now;
                        acts.push(Act::Seek(p.position));
                    }
                }
            }
            PlayerCmd::Volume(v) => {
                store.volume = unit(v);
                acts.push(Act::Volume(store.volume));
                acts.push(Act::Save);
            }
            PlayerCmd::Favourite(s) => {
                if store.is_favourite(&s.id) {
                    store.favourites.retain(|f| f.id != s.id);
                } else if store.favourites.len() < MOST_FAVOURITES {
                    store.favourites.push(s);
                }
                acts.push(Act::Save);
            }
            PlayerCmd::Discover(feed) => {
                if let Feed::Trending(g) = feed {
                    if store.genre != g {
                        store.genre = g;
                        acts.push(Act::Save);
                    }
                }
                let have = matches!(&self.discover, Discover::Loading(f) | Discover::Shown(f, _) if *f == feed);
                if !have && !matches!(&feed, Feed::Search(q) if q.trim().is_empty()) {
                    self.discover = Discover::Loading(feed.clone());
                    acts.push(Act::Fetch(Catalogue::Audius, feed));
                }
            }
            PlayerCmd::Song(song, list) => {
                self.bad_files = 0;
                let keys = list.iter().map(|s| s.id.clone()).collect();
                self.queued = list;
                if !self.queued.iter().any(|s| s.id == song.id) {
                    self.queued.push(song.clone());
                }
                self.queue.start(keys, &song.id, store.shuffle, now.to_bits());
                self.file(&song.id, store, now, &mut acts);
            }
            PlayerCmd::SongNext(song) => {
                let key = song.id.clone();
                self.queued.retain(|s| s.id != key);
                self.queued.push(song);
                acts.extend(self.command(PlayerCmd::PlayNext(key), store, now));
            }
            PlayerCmd::Like(song) => {
                if store.is_liked(&song.id) {
                    store.liked.retain(|s| s.id != song.id);
                } else {
                    store.liked.insert(0, song);
                    store.liked.truncate(MOST_LIKED);
                }
                acts.push(Act::Save);
            }
            PlayerCmd::Search(q) => {
                let q = q.trim().to_string();
                if !q.is_empty() {
                    self.search = Search::Searching(q.clone());
                    acts.push(Act::Search(q));
                }
            }
            PlayerCmd::ClearSearch => self.search = Search::Idle,
            PlayerCmd::Sound(s) => {
                let i = s.index();
                self.sounds_on[i] = !self.sounds_on[i];
                // Switched on at a slider left at nothing: give it a level.
                if self.sounds_on[i] && store.level(s) <= 0.02 {
                    store.set_level(s, DEFAULT_LEVEL);
                    acts.push(Act::Save);
                }
                self.mix_changed(store, now, &mut acts);
            }
            PlayerCmd::Level(s, v) => {
                store.set_level(s, unit(v));
                acts.push(Act::Save);
                if self.sounds_on[s.index()] {
                    self.mix_changed(store, now, &mut acts);
                }
            }
            PlayerCmd::Master(v) => {
                store.master = unit(v);
                acts.push(Act::Save);
                if self.sounds_playing() > 0 {
                    self.mix_changed(store, now, &mut acts);
                }
            }
            PlayerCmd::Scene(i) => {
                if let Some(scene) = ambient::SCENES.get(i) {
                    self.sounds_on = [false; ambient::COUNT];
                    for &(s, level) in scene.parts {
                        self.sounds_on[s.index()] = true;
                        store.set_level(s, level);
                    }
                    acts.push(Act::Save);
                    self.mix_changed(store, now, &mut acts);
                }
            }
            PlayerCmd::SoundsOff => {
                self.sounds_on = [false; ambient::COUNT];
                acts.push(self.mix(store));
                if !self.playing() {
                    self.sleep_until = None;
                }
            }
            PlayerCmd::Sleep(min) => {
                self.sleep_until = min.map(|m| now + f64::from(m) * 60.0);
                acts.push(Act::Sleep(min.map(|m| f64::from(m) * 60.0)));
            }
            PlayerCmd::Track(path, list) => {
                self.bad_files = 0;
                self.queue.start(list, &path, store.shuffle, now.to_bits());
                self.file(&path, store, now, &mut acts);
            }
            PlayerCmd::PlayNext(path) => {
                if self.now.as_ref().is_some_and(|p| p.station().is_none()) {
                    self.queue.play_next(path);
                } else {
                    self.queue.start(vec![path.clone()], &path, false, 1);
                    self.file(&path, store, now, &mut acts);
                }
            }
            PlayerCmd::Shuffle => {
                store.shuffle = !store.shuffle;
                self.queue.set_shuffle(store.shuffle);
                acts.push(Act::Save);
            }
            PlayerCmd::Repeat => {
                store.repeat = store.repeat.next();
                acts.push(Act::Save);
            }
            PlayerCmd::PickFolder => acts.push(Act::PickFolder),
            PlayerCmd::MusicFolder => acts.push(Act::MusicFolder),
            PlayerCmd::Load | PlayerCmd::Rescan => {
                let folder = &store.music_folder;
                let fresh = cmd == PlayerCmd::Rescan || self.scanned.as_ref() != Some(folder);
                if !folder.is_empty() && !self.scanning && fresh {
                    self.scanning = true;
                    acts.push(Act::Scan(folder.clone()));
                }
            }
        }
        acts
    }

    /// Take a report from Windows' side.
    pub fn event(&mut self, ev: PlayerEvent, store: &mut PlayerStore, now: f64) -> Vec<Act> {
        let mut acts = Vec::new();
        let current = |p: &Option<Playing>, id: u64| p.as_ref().is_some_and(|p| p.id == id);
        match ev {
            PlayerEvent::State { id, phase, position, duration } => {
                if current(&self.now, id) {
                    let p = self.now.as_mut().expect("checked");
                    p.phase = phase;
                    p.position = position.max(0.0);
                    p.at = now;
                    if duration > 0.0 && p.station().is_none() {
                        p.duration = duration;
                    }
                    if phase == Phase::Playing {
                        self.bad_files = 0;
                    }
                    // A catalogue song its server won't give is skipped too.
                    if phase == Phase::Unplayable || (phase == Phase::NotAnswering && p.song().is_some()) {
                        self.bad_files += 1;
                        // Skip it, unless several in a row can't be played.
                        if self.bad_files < 4 && !self.queue.up_next().is_empty() {
                            self.step(true, false, store, now, &mut acts);
                        }
                    }
                }
            }
            PlayerEvent::Title { id, title } => {
                if current(&self.now, id) {
                    self.now.as_mut().expect("checked").live_title = title;
                }
            }
            PlayerEvent::Ended { id } => {
                if current(&self.now, id) {
                    if self.now.as_ref().is_some_and(|p| p.station().is_some()) {
                        // A live stream that "ends" has been cut off.
                        self.now.as_mut().expect("checked").phase = Phase::NotAnswering;
                        acts.push(Act::Close);
                    } else {
                        self.step(true, true, store, now, &mut acts);
                    }
                }
            }
            PlayerEvent::Next => self.step(true, false, store, now, &mut acts),
            PlayerEvent::Prev => self.step(false, false, store, now, &mut acts),
            PlayerEvent::Released { id } => {
                if current(&self.now, id) {
                    let p = self.now.as_mut().expect("checked");
                    p.released = true;
                    if !p.phase.failed() {
                        p.phase = Phase::Paused;
                    }
                }
            }
            PlayerEvent::Slept => {
                self.sleep_until = None;
                self.sounds_on = [false; ambient::COUNT];
                acts.push(self.mix(store));
                if self.playing() {
                    acts.push(Act::Pause);
                }
            }
            PlayerEvent::Found { query, got } => {
                // An answer to a search since replaced is dropped.
                if self.search == Search::Searching(query.clone()) {
                    self.search = match got {
                        Ok(list) => Search::Found(query, list),
                        Err(e) => Search::Failed(query, e),
                    };
                }
            }
            PlayerEvent::Feed { feed, got } => {
                // An answer to a question since replaced is dropped.
                if self.discover == Discover::Loading(feed.clone()) {
                    self.discover = match got {
                        Ok(songs) => Discover::Shown(feed, songs),
                        Err(e) => Discover::Failed(feed, e),
                    };
                }
            }
            PlayerEvent::Folder(Some(folder)) => {
                store.music_folder = folder.clone();
                self.library.clear();
                self.scanned = None;
                self.scanning = true;
                acts.push(Act::Save);
                acts.push(Act::Scan(folder));
            }
            PlayerEvent::Folder(None) => {}
            PlayerEvent::Tracks { folder, mut tracks } => {
                if folder == store.music_folder {
                    self.scanning = false;
                    tracks.truncate(MOST_TRACKS);
                    self.library = tracks;
                    self.scanned = Some(folder);
                }
            }
        }
        acts
    }

    /// The island closed: the catalogue's list is let go. What plays goes on.
    pub fn page_closed(&mut self) {
        self.discover = Discover::Idle;
    }

    /// Files dropped on the My music page. Returns how many were taken.
    pub fn dropped(&mut self, paths: &[String], store: &mut PlayerStore) -> usize {
        let mut n = 0;
        for p in paths.iter().filter(|p| crate::music::is_audio(p)) {
            if !store.dropped.iter().any(|d| d == p) {
                store.dropped.insert(n, p.clone());
                n += 1;
            }
        }
        store.dropped.truncate(MOST_TRACKS);
        n
    }

    /// What the My music list shows: the dropped files, then the folder's,
    /// narrowed by `query`.
    pub fn listing(&self, store: &PlayerStore, query: &str) -> Vec<Track> {
        let dropped = store.dropped.iter().filter(|d| !self.library.iter().any(|t| t.path == **d)).map(|d| Track::from_path(d));
        dropped.chain(self.library.iter().cloned()).filter(|t| t.matches(query)).collect()
    }

    /// The stations of a chip (`None` = favourites).
    pub fn chip(&self, mood: Option<Mood>, store: &PlayerStore) -> Vec<Station> {
        match mood {
            Some(m) => radio::of_mood(m),
            None => store.favourites.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jazz() -> (PlayerState, PlayerStore, Vec<Station>) {
        (PlayerState::default(), PlayerStore::default(), radio::of_mood(Mood::Jazz))
    }

    fn opened(acts: &[Act]) -> &Item {
        acts.iter().find_map(|a| if let Act::Open(i, _) = a { Some(i) } else { None }).expect("opens")
    }

    fn song(n: u32) -> Song {
        Song { id: format!("audius:{n}"), title: format!("Song {n}"), artist: "Mira Holt".into(), secs: 200, ..Default::default() }
    }

    #[test]
    fn discover_asks_once_and_plays_its_songs_as_a_queue() {
        let (mut p, mut s) = (PlayerState::default(), PlayerStore::default());
        let feed = Feed::Trending(1);
        assert_eq!(p.command(PlayerCmd::Discover(feed.clone()), &mut s, 0.0), [Act::Save, Act::Fetch(Catalogue::Audius, feed.clone())]);
        // Again while it loads, and after it came: no second request.
        assert_eq!(p.command(PlayerCmd::Discover(feed.clone()), &mut s, 0.0), []);
        let list = vec![song(1), song(2), song(3)];
        p.event(PlayerEvent::Feed { feed: feed.clone(), got: Ok(list.clone()) }, &mut s, 1.0);
        assert_eq!(p.command(PlayerCmd::Discover(feed.clone()), &mut s, 2.0), []);

        let acts = p.command(PlayerCmd::Song(list[0].clone(), list.clone()), &mut s, 3.0);
        let item = opened(&acts);
        assert_eq!(item.url, "https://api.audius.co/v1/tracks/1/stream?app_name=Notchera");
        assert_eq!((item.file, item.live, item.artist.as_str()), (false, false, "Mira Holt \u{b7} Audius"));
        // The list goes: the queue still knows its songs.
        p.page_closed();
        assert_eq!(p.discover, Discover::Idle);
        let id = p.now.as_ref().unwrap().id;
        assert!(opened(&p.event(PlayerEvent::Ended { id }, &mut s, 4.0)).url.contains("/2/"));
        // One its server won't give is skipped.
        let id = p.now.as_ref().unwrap().id;
        let acts = p.event(PlayerEvent::State { id, phase: Phase::NotAnswering, position: 0.0, duration: 0.0 }, &mut s, 5.0);
        assert!(opened(&acts).url.contains("/3/"));
        // Offline skips nothing.
        let id = p.now.as_ref().unwrap().id;
        assert_eq!(p.event(PlayerEvent::State { id, phase: Phase::Offline, position: 0.0, duration: 0.0 }, &mut s, 6.0), []);
    }

    #[test]
    fn a_failed_question_can_be_asked_again_and_likes_are_kept() {
        let (mut p, mut s) = (PlayerState::default(), PlayerStore::default());
        let feed = Feed::Search("ferry".into());
        p.command(PlayerCmd::Discover(feed.clone()), &mut s, 0.0);
        p.event(PlayerEvent::Feed { feed: feed.clone(), got: Err("no".into()) }, &mut s, 1.0);
        assert_eq!(p.command(PlayerCmd::Discover(feed.clone()), &mut s, 2.0), [Act::Fetch(Catalogue::Audius, feed)]);
        p.command(PlayerCmd::Like(song(1)), &mut s, 3.0);
        p.command(PlayerCmd::Like(song(2)), &mut s, 3.0);
        assert_eq!(s.liked, [song(2), song(1)]);
        p.command(PlayerCmd::Like(song(2)), &mut s, 3.0);
        assert_eq!(s.liked, [song(1)]);
        let back: PlayerStore = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn a_station_plays_is_remembered_and_steps() {
        let (mut p, mut s, list) = jazz();
        let acts = p.command(PlayerCmd::Station(list[0].clone(), list.clone()), &mut s, 1.0);
        assert_eq!(opened(&acts).url, list[0].url);
        assert_eq!(s.last_station.as_ref(), Some(&list[0]));
        let id = p.now.as_ref().unwrap().id;
        assert_eq!(p.now.as_ref().unwrap().phase, Phase::Connecting);
        p.event(PlayerEvent::State { id, phase: Phase::Playing, position: 0.0, duration: 0.0 }, &mut s, 2.0);
        assert_eq!(p.command(PlayerCmd::Toggle, &mut s, 3.0), [Act::Pause]);
        // A media key: the next station of the list.
        let acts = p.event(PlayerEvent::Next, &mut s, 4.0);
        assert_eq!(opened(&acts).url, list[1].url);
        // A late report of the station before changes nothing.
        p.event(PlayerEvent::State { id, phase: Phase::NotAnswering, position: 0.0, duration: 0.0 }, &mut s, 5.0);
        assert_eq!(p.now.as_ref().unwrap().phase, Phase::Connecting);
    }

    #[test]
    fn a_paused_or_failed_stream_is_joined_anew() {
        let (mut p, mut s, list) = jazz();
        p.command(PlayerCmd::Station(list[0].clone(), list.clone()), &mut s, 1.0);
        for phase in [Phase::Paused, Phase::Offline, Phase::NotAnswering] {
            let id = p.now.as_ref().unwrap().id;
            p.event(PlayerEvent::State { id, phase, position: 0.0, duration: 0.0 }, &mut s, 2.0);
            let acts = p.command(PlayerCmd::Toggle, &mut s, 3.0);
            assert_eq!(opened(&acts).url, list[0].url, "{phase:?}");
        }
        // Stop closes the player; Play then takes up the last station.
        assert_eq!(p.command(PlayerCmd::Stop, &mut s, 4.0), [Act::Close]);
        assert!(p.command(PlayerCmd::Stop, &mut s, 4.0).is_empty());
        assert_eq!(opened(&p.command(PlayerCmd::Toggle, &mut s, 5.0)).url, list[0].url);
    }

    #[test]
    fn nothing_to_play_does_nothing() {
        let (mut p, mut s, _) = jazz();
        for c in [PlayerCmd::Toggle, PlayerCmd::Next, PlayerCmd::Prev, PlayerCmd::Seek(3.0), PlayerCmd::Load, PlayerCmd::Search("  ".into())] {
            assert!(p.command(c, &mut s, 1.0).is_empty());
        }
    }

    #[test]
    fn files_play_through_the_queue() {
        let (mut p, mut s, _) = jazz();
        let l: Vec<String> = ["a.mp3", "b.mp3"].iter().map(|x| x.to_string()).collect();
        let acts = p.command(PlayerCmd::Track("a.mp3".into(), l.clone()), &mut s, 1.0);
        assert!(opened(&acts).file);
        let id = p.now.as_ref().unwrap().id;
        p.event(PlayerEvent::State { id, phase: Phase::Playing, position: 0.0, duration: 100.0 }, &mut s, 2.0);
        assert_eq!(p.now.as_ref().unwrap().position_at(12.0), 10.0);
        assert_eq!(p.command(PlayerCmd::Prev, &mut s, 12.0), [Act::Seek(0.0)], "well into it: from the start");
        let acts = p.event(PlayerEvent::Ended { id }, &mut s, 20.0);
        assert_eq!(opened(&acts).url, "b.mp3");
        let id = p.now.as_ref().unwrap().id;
        assert_eq!(p.event(PlayerEvent::Ended { id }, &mut s, 30.0), [Act::Close], "the queue is over");
        assert!(p.now.as_ref().unwrap().released && !p.playing());
        assert_eq!(opened(&p.command(PlayerCmd::Toggle, &mut s, 31.0)).url, "b.mp3");
    }

    #[test]
    fn unplayable_files_are_skipped_but_not_forever() {
        let (mut p, mut s, _) = jazz();
        s.repeat = Repeat::All;
        let l: Vec<String> = (0..10).map(|i| format!("{i}.ogg")).collect();
        p.command(PlayerCmd::Track(l[0].clone(), l.clone()), &mut s, 1.0);
        let mut opens = 0;
        for _ in 0..10 {
            let id = p.now.as_ref().unwrap().id;
            opens += p.event(PlayerEvent::State { id, phase: Phase::Unplayable, position: 0.0, duration: 0.0 }, &mut s, 2.0).len().min(1);
        }
        assert_eq!(opens, 3);
    }

    #[test]
    fn sounds_mix_scenes_and_sleep() {
        let (mut p, mut s, _) = jazz();
        let acts = p.command(PlayerCmd::Sound(Sound::Rain), &mut s, 1.0);
        let Some(Act::Mix(l, m)) = acts.last() else { panic!("{acts:?}") };
        assert_eq!((l[Sound::Rain.index()], l[Sound::Sea.index()], *m), (DEFAULT_LEVEL, 0.0, 0.7));
        assert!(!p.command(PlayerCmd::Level(Sound::Sea, 0.4), &mut s, 1.0).iter().any(|a| matches!(a, Act::Mix(..))), "it is off");
        p.command(PlayerCmd::Scene(0), &mut s, 1.0);
        assert_eq!(p.sounds_playing(), 2);
        assert_eq!(p.command(PlayerCmd::Sleep(Some(30)), &mut s, 100.0), [Act::Sleep(Some(1800.0))]);
        // A change keeps the timer's end.
        assert!(p.command(PlayerCmd::Sound(Sound::Sea), &mut s, 700.0).contains(&Act::Sleep(Some(1200.0))));
        p.event(PlayerEvent::Slept, &mut s, 1900.0);
        assert_eq!((p.sounds_playing(), p.sleep_until), (0, None));
        assert_eq!(s.level(Sound::Sea), 0.4);
    }

    #[test]
    fn favourites_search_and_folder() {
        let (mut p, mut s, list) = jazz();
        p.command(PlayerCmd::Favourite(list[0].clone()), &mut s, 1.0);
        assert!(s.is_favourite(&list[0].id));
        assert_eq!(p.chip(None, &s), [list[0].clone()]);
        p.command(PlayerCmd::Favourite(list[0].clone()), &mut s, 1.0);
        assert!(s.favourites.is_empty());

        assert_eq!(p.command(PlayerCmd::Search(" owl ".into()), &mut s, 1.0), [Act::Search("owl".into())]);
        p.command(PlayerCmd::Search("fox".into()), &mut s, 1.0);
        p.event(PlayerEvent::Found { query: "owl".into(), got: Ok(vec![]) }, &mut s, 2.0);
        assert_eq!(p.search, Search::Searching("fox".into()));
        p.event(PlayerEvent::Found { query: "fox".into(), got: Err("x".into()) }, &mut s, 2.0);
        assert!(matches!(p.search, Search::Failed(..)));

        let acts = p.event(PlayerEvent::Folder(Some(r"C:\Music".into())), &mut s, 2.0);
        assert!(acts.contains(&Act::Scan(r"C:\Music".into())));
        assert!(p.command(PlayerCmd::Load, &mut s, 2.0).is_empty(), "one scan at a time");
        p.event(PlayerEvent::Tracks { folder: r"C:\Music".into(), tracks: vec![Track::from_path(r"C:\Music\b.mp3")] }, &mut s, 3.0);
        assert!(p.command(PlayerCmd::Load, &mut s, 3.0).is_empty(), "already read");
        assert_eq!(p.command(PlayerCmd::Rescan, &mut s, 3.0).len(), 1);
        assert_eq!(p.dropped(&["a.mp3".into(), "note.txt".into(), "a.mp3".into()], &mut s), 1);
        assert_eq!(p.listing(&s, "").len(), 2);
        assert_eq!(p.listing(&s, "b").len(), 1);
    }

    #[test]
    fn an_old_store_still_loads() {
        let old: crate::store::Store = crate::store::parse_json(r#"{"version":1,"last_page":"media"}"#).unwrap();
        assert_eq!(old.player, PlayerStore::default());
        let part: PlayerStore = serde_json::from_str(r#"{"volume":0.2,"new_thing":1}"#).unwrap();
        assert_eq!((part.volume, part.master, part.level(Sound::Fan)), (0.2, 0.7, DEFAULT_LEVEL));
    }
}

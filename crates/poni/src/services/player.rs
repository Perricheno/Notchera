//! The island's own radio and music, played by Windows' `MediaPlayer`, so no
//! browser runs for it. Windows lists it among its media sessions by itself:
//! the Now playing page, the closed island and the media keys follow it the
//! way they follow any other player.
//!
//! One thread owns the player. It exists only from the first Play until the
//! player is closed (Stop, or a long pause), and sleeps between Windows'
//! reports.

use crate::events::{AppEvent, EventSink};
use poni_core::ambient::SLEEP_FADE_S;
use poni_core::player::{Item, Phase, PlayerEvent};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use windows::core::{IInspectable, HSTRING};
use windows::Foundation::{TimeSpan, TypedEventHandler, Uri};
use windows::Media::Core::MediaSource;
use windows::Media::MediaPlaybackType;
use windows::Media::Playback::{
    MediaCommandEnablingRule, MediaPlaybackCommandManager, MediaPlaybackCommandManagerNextReceivedEventArgs,
    MediaPlaybackCommandManagerPreviousReceivedEventArgs, MediaPlaybackItem, MediaPlaybackSession, MediaPlaybackState, MediaPlayer,
    MediaPlayerAudioCategory, MediaPlayerFailedEventArgs,
};
use windows::Networking::Connectivity::NetworkInformation;
use windows::Storage::FileProperties::ThumbnailMode;
use windows::Storage::StorageFile;
use windows::Storage::Streams::RandomAccessStreamReference;
use windows::Win32::System::Com::CoIncrementMTAUsage;

/// A station that hasn't started by now isn't going to (the same for one that
/// stalls and doesn't come back).
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// A paused player is let go after this, with its thread: a paused live
/// stream is stale at once, a paused file is likely to be taken up again.
const RADIO_PAUSE_KEPT: Duration = Duration::from_secs(2 * 60);
const FILE_PAUSE_KEPT: Duration = Duration::from_secs(15 * 60);
/// The sleep timer's fade moves the volume this often.
const FADE_STEP: Duration = Duration::from_millis(250);
const TICKS_PER_S: f64 = 10_000_000.0;

pub enum Cmd {
    Open(Item, f32),
    Play,
    Pause,
    Close,
    Seek(f64),
    Volume(f32),
    /// Seconds to the sleep timer's end.
    Sleep(Option<f64>),
}

enum Msg {
    Cmd(Cmd),
    /// Windows reported a change (state, position, length).
    Changed,
    Failed,
    Ended(u64),
    Next,
    Prev,
    Quit(Sender<()>),
}

type Slot = Arc<Mutex<Option<Sender<Msg>>>>;

fn lock(s: &Slot) -> std::sync::MutexGuard<'_, Option<Sender<Msg>>> {
    s.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct PlayerService {
    sink: EventSink,
    slot: Slot,
}

impl PlayerService {
    pub fn new(sink: EventSink) -> Self {
        Self { sink, slot: Slot::default() }
    }

    /// Never blocks. Only Open starts the thread: there is nothing to tell a
    /// player that isn't there.
    pub fn send(&self, cmd: Cmd) {
        let mut slot = lock(&self.slot);
        if let Some(tx) = slot.as_ref() {
            let _ = tx.send(Msg::Cmd(cmd));
            return;
        }
        if !matches!(cmd, Cmd::Open(..)) {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let _ = tx.send(Msg::Cmd(cmd));
        let (sink, again, shared) = (self.sink.clone(), tx.clone(), self.slot.clone());
        match std::thread::Builder::new().name("poni-player".into()).spawn(move || run(sink, again, rx, shared)) {
            Ok(_) => *slot = Some(tx),
            Err(e) => pwarn!("player: no thread ({e})"),
        }
    }
}

impl Drop for PlayerService {
    /// Quitting: the player closes before the app goes, if Windows lets it
    /// within a second.
    fn drop(&mut self) {
        let (done, wait) = mpsc::channel();
        if lock(&self.slot).as_ref().is_some_and(|tx| tx.send(Msg::Quit(done)).is_ok()) {
            let _ = wait.recv_timeout(Duration::from_secs(1));
        }
    }
}

struct Player {
    player: MediaPlayer,
    session: MediaPlaybackSession,
}

impl Player {
    fn new(tx: &Sender<Msg>) -> windows::core::Result<Self> {
        let player = MediaPlayer::new()?;
        #[cfg(test)]
        if live::QUIET.load(std::sync::atomic::Ordering::Relaxed) {
            // Tests are heard by nobody and shown nowhere.
            player.SetIsMuted(true)?;
            player.CommandManager()?.SetIsEnabled(false)?;
        }
        let _ = player.SetAudioCategory(MediaPlayerAudioCategory::Media);
        let session = player.PlaybackSession()?;
        let changed = |tx: &Sender<Msg>| {
            let tx = Mutex::new(tx.clone());
            TypedEventHandler::<MediaPlaybackSession, IInspectable>::new(move |_, _| {
                let _ = tx.lock().unwrap_or_else(PoisonError::into_inner).send(Msg::Changed);
                Ok(())
            })
        };
        session.PlaybackStateChanged(&changed(tx))?;
        session.NaturalDurationChanged(&changed(tx))?;
        session.SeekCompleted(&changed(tx))?;
        let failed = Mutex::new(tx.clone());
        player.MediaFailed(&TypedEventHandler::<MediaPlayer, MediaPlayerFailedEventArgs>::new(move |_, args| {
            if let Some(a) = args {
                pwarn!("player: {:?} ({:?})", a.ErrorMessage().unwrap_or_default().to_string(), a.ExtendedErrorCode());
            }
            let _ = failed.lock().unwrap_or_else(PoisonError::into_inner).send(Msg::Failed);
            Ok(())
        }))?;
        // Next and previous are the app's to decide: always offered to
        // Windows, and passed on.
        let commands = player.CommandManager()?;
        commands.NextBehavior()?.SetEnablingRule(MediaCommandEnablingRule::Always)?;
        commands.PreviousBehavior()?.SetEnablingRule(MediaCommandEnablingRule::Always)?;
        let next = Mutex::new(tx.clone());
        commands.NextReceived(&TypedEventHandler::<MediaPlaybackCommandManager, MediaPlaybackCommandManagerNextReceivedEventArgs>::new(
            move |_, args| {
                if let Some(a) = args {
                    a.SetHandled(true)?;
                }
                let _ = next.lock().unwrap_or_else(PoisonError::into_inner).send(Msg::Next);
                Ok(())
            },
        ))?;
        let prev = Mutex::new(tx.clone());
        commands.PreviousReceived(&TypedEventHandler::<MediaPlaybackCommandManager, MediaPlaybackCommandManagerPreviousReceivedEventArgs>::new(
            move |_, args| {
                if let Some(a) = args {
                    a.SetHandled(true)?;
                }
                let _ = prev.lock().unwrap_or_else(PoisonError::into_inner).send(Msg::Prev);
                Ok(())
            },
        ))?;
        Ok(Self { player, session })
    }

    fn open(&self, item: &Item, tx: &Sender<Msg>) -> windows::core::Result<()> {
        let mut thumb = None;
        let source = if item.file {
            let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(item.url.as_str()))?.get()?;
            thumb = file
                .GetThumbnailAsyncOverloadDefaultSizeDefaultOptions(ThumbnailMode::MusicView)
                .and_then(|op| op.get())
                .and_then(|t| RandomAccessStreamReference::CreateFromStream(&t))
                .ok();
            MediaSource::CreateFromStorageFile(&file)?
        } else {
            MediaSource::CreateFromUri(&Uri::CreateUri(&HSTRING::from(item.url.as_str()))?)?
        };
        if !item.art.is_empty() {
            thumb = Uri::CreateUri(&HSTRING::from(item.art.as_str())).and_then(|u| RandomAccessStreamReference::CreateFromUri(&u)).ok();
        }
        let playback = MediaPlaybackItem::Create(&source)?;
        // What Windows (and so the island) shows for it.
        let shown = playback.GetDisplayProperties()?;
        shown.SetType(MediaPlaybackType::Music)?;
        let music = shown.MusicProperties()?;
        music.SetTitle(&HSTRING::from(item.title.as_str()))?;
        music.SetArtist(&HSTRING::from(item.artist.as_str()))?;
        if let Some(t) = thumb {
            let _ = shown.SetThumbnail(&t);
        }
        playback.ApplyDisplayProperties(&shown)?;
        // The end is told per item, so a late one can't skip the next.
        let ended = Mutex::new(tx.clone());
        let id = item.id;
        let token = self.player.MediaEnded(&TypedEventHandler::<MediaPlayer, IInspectable>::new(move |_, _| {
            let _ = ended.lock().unwrap_or_else(PoisonError::into_inner).send(Msg::Ended(id));
            Ok(())
        }))?;
        if let Some(old) = ENDED.with(|e| e.replace(Some(token))) {
            let _ = self.player.RemoveMediaEnded(old);
        }
        self.player.SetSource(&playback)?;
        self.player.Play()
    }

    fn position(&self) -> f64 {
        self.session.Position().map_or(0.0, |t| t.Duration as f64 / TICKS_PER_S)
    }

    fn duration(&self) -> f64 {
        // Live streams report no length, or an endless one.
        let s = self.session.NaturalDuration().map_or(0.0, |t| t.Duration as f64 / TICKS_PER_S);
        if s.is_finite() && s < 7.0 * 24.0 * 3600.0 {
            s
        } else {
            0.0
        }
    }
}

thread_local! {
    static ENDED: std::cell::Cell<Option<windows::Foundation::EventRegistrationToken>> = const { std::cell::Cell::new(None) };
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.player.Pause();
        let _ = self.player.Close();
        ENDED.with(|e| e.set(None));
    }
}

fn online() -> bool {
    use windows::Networking::Connectivity::NetworkConnectivityLevel as Level;
    NetworkInformation::GetInternetConnectionProfile()
        .and_then(|p| p.GetNetworkConnectivityLevel())
        .is_ok_and(|l| l == Level::InternetAccess || l == Level::ConstrainedInternetAccess)
}

struct State {
    sink: EventSink,
    player: Option<Player>,
    id: u64,
    file: bool,
    live: bool,
    volume: f32,
    /// Give up on the stream at this moment unless it plays by then.
    give_up: Option<Instant>,
    /// Let the paused player go at this moment.
    release: Option<Instant>,
    sleep: Option<Instant>,
    failed: bool,
}

impl State {
    fn report(&self, ev: PlayerEvent) {
        self.sink.send(AppEvent::Player(ev));
    }

    fn fail(&mut self) {
        let phase = if self.file {
            Phase::Unplayable
        } else if online() {
            Phase::NotAnswering
        } else {
            Phase::Offline
        };
        self.failed = true;
        self.give_up = None;
        self.player = None;
        self.report(PlayerEvent::State { id: self.id, phase, position: 0.0, duration: 0.0 });
    }

    fn changed(&mut self) {
        let Some(p) = &self.player else { return };
        let state = p.session.PlaybackState().unwrap_or(MediaPlaybackState::None);
        let phase = match state {
            MediaPlaybackState::Playing => Phase::Playing,
            MediaPlaybackState::Paused => Phase::Paused,
            _ => Phase::Connecting,
        };
        let (position, duration) = (p.position(), p.duration());
        match phase {
            Phase::Playing => {
                self.give_up = None;
                self.release = None;
            }
            Phase::Paused => {
                self.give_up = None;
                let kept = if self.live { RADIO_PAUSE_KEPT } else { FILE_PAUSE_KEPT };
                self.release.get_or_insert_with(|| Instant::now() + kept);
            }
            _ => {
                if !self.file {
                    self.give_up.get_or_insert_with(|| Instant::now() + CONNECT_TIMEOUT);
                }
            }
        }
        self.report(PlayerEvent::State { id: self.id, phase, position, duration });
    }

    fn command(&mut self, cmd: Cmd, tx: &Sender<Msg>) {
        match cmd {
            Cmd::Open(item, volume) => {
                (self.id, self.file, self.live, self.volume, self.failed) = (item.id, item.file, item.live, volume, false);
                self.release = None;
                self.give_up = (!item.file).then(|| Instant::now() + CONNECT_TIMEOUT);
                if !item.file && !online() {
                    return self.fail();
                }
                if self.player.is_none() {
                    match Player::new(tx) {
                        Ok(p) => self.player = Some(p),
                        Err(e) => {
                            pwarn!("player: unavailable ({e})");
                            return self.fail();
                        }
                    }
                }
                let p = self.player.as_ref().expect("made above");
                let _ = p.player.SetVolume(f64::from(volume));
                if let Err(e) = p.open(&item, tx) {
                    pwarn!("player: could not open ({e})");
                    self.fail();
                }
            }
            Cmd::Play => {
                if let Some(p) = &self.player {
                    let _ = p.player.Play();
                }
            }
            Cmd::Pause => {
                if let Some(p) = &self.player {
                    let _ = p.player.Pause();
                }
            }
            Cmd::Close => {
                self.player = None;
                self.give_up = None;
                self.release = None;
            }
            Cmd::Seek(s) => {
                if let Some(p) = &self.player {
                    let _ = p.session.SetPosition(TimeSpan { Duration: (s * TICKS_PER_S) as i64 });
                }
            }
            Cmd::Volume(v) => {
                self.volume = v;
                if let Some(p) = &self.player {
                    let _ = p.player.SetVolume(f64::from(v));
                }
            }
            Cmd::Sleep(left) => {
                self.sleep = left.map(|s| Instant::now() + Duration::from_secs_f64(s.max(0.0)));
                if self.sleep.is_none() {
                    self.command(Cmd::Volume(self.volume), tx);
                }
            }
        }
    }

    /// The soonest thing to wake for.
    fn deadline(&self) -> Option<Instant> {
        let fade = self.sleep.map(|end| {
            let starts = end.checked_sub(Duration::from_secs_f64(SLEEP_FADE_S)).unwrap_or(end);
            starts.max(Instant::now() + FADE_STEP).min(end)
        });
        [self.give_up, self.release, fade].into_iter().flatten().min()
    }

    fn due(&mut self) {
        let now = Instant::now();
        if let Some(end) = self.sleep {
            let left = end.saturating_duration_since(now).as_secs_f64();
            if let Some(p) = &self.player {
                if left < SLEEP_FADE_S {
                    let _ = p.player.SetVolume(f64::from(self.volume) * left / SLEEP_FADE_S);
                }
            }
            if left <= 0.0 {
                self.sleep = None;
                if let Some(p) = &self.player {
                    let _ = p.player.Pause();
                    let _ = p.player.SetVolume(f64::from(self.volume));
                }
                self.report(PlayerEvent::Slept);
            }
        }
        if self.give_up.is_some_and(|t| t <= now) {
            self.fail();
        }
        if self.release.is_some_and(|t| t <= now) {
            self.release = None;
            self.player = None;
            self.report(PlayerEvent::Released { id: self.id });
        }
    }
}

fn run(sink: EventSink, tx: Sender<Msg>, rx: Receiver<Msg>, slot: Slot) {
    keep_mta();
    let mut s = State { sink, player: None, id: 0, file: false, live: false, volume: 0.7, give_up: None, release: None, sleep: None, failed: false };
    let mut quit = None;
    'run: loop {
        let msg = match s.deadline() {
            Some(at) => rx.recv_timeout(at.saturating_duration_since(Instant::now())),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match msg {
            Ok(Msg::Cmd(c)) => s.command(c, &tx),
            Ok(Msg::Changed) if !s.failed => s.changed(),
            Ok(Msg::Failed) if s.player.is_some() => s.fail(),
            Ok(Msg::Ended(id)) if id == s.id => s.report(PlayerEvent::Ended { id }),
            Ok(Msg::Next) => s.report(PlayerEvent::Next),
            Ok(Msg::Prev) => s.report(PlayerEvent::Prev),
            Ok(Msg::Changed | Msg::Failed | Msg::Ended(_)) => {}
            Ok(Msg::Quit(done)) => {
                quit = Some(done);
                break 'run;
            }
            Err(RecvTimeoutError::Timeout) => s.due(),
            Err(RecvTimeoutError::Disconnected) => break 'run,
        }
        // No player left: the thread goes, unless more is already waiting.
        while s.player.is_none() {
            let mut held = lock(&slot);
            match rx.try_recv() {
                Ok(Msg::Cmd(c)) => {
                    drop(held);
                    s.command(c, &tx);
                }
                Ok(Msg::Quit(done)) => {
                    quit = Some(done);
                    break 'run;
                }
                // Reports of the player that is gone.
                Ok(_) => {}
                Err(_) => {
                    *held = None;
                    break 'run;
                }
            }
        }
    }
    drop(s);
    if let Some(done) = quit {
        let _ = done.send(());
    }
}

/// The multithreaded apartment is kept for the rest of the run once a player
/// thread has used it. WinRT objects and `windows`' cached factories outlive
/// the short-lived threads here; if the last one left the apartment, the next
/// call into Windows would fail.
pub(super) fn keep_mta() {
    static KEPT: std::sync::Once = std::sync::Once::new();
    KEPT.call_once(|| {
        if let Err(e) = unsafe { CoIncrementMTAUsage() } {
            pwarn!("player: no COM apartment ({e})");
        }
    });
}

/// Against Windows' real player, by hand (they use the network and take a
/// while): `cargo test -p poni --release player::live -- --ignored
/// --nocapture --test-threads=1`. Muted and kept out of the system's media
/// controls, so nothing is heard or shown.
#[cfg(test)]
pub(super) mod live {
    use super::*;
    use crate::events::SendHwnd;
    use poni_core::radio::STATIONS;
    use std::sync::atomic::{AtomicBool, Ordering};

    pub static QUIET: AtomicBool = AtomicBool::new(false);

    fn service() -> (PlayerService, Receiver<AppEvent>) {
        QUIET.store(true, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        (PlayerService::new(EventSink::new(tx, SendHwnd(0))), rx)
    }

    fn next(rx: &Receiver<AppEvent>, secs: u64) -> Option<PlayerEvent> {
        match rx.recv_timeout(Duration::from_secs(secs)) {
            Ok(AppEvent::Player(e)) => Some(e),
            _ => None,
        }
    }

    /// Wait for a state report of `phase`, or of a failure.
    fn until(rx: &Receiver<AppEvent>, phase: Phase, secs: u64) -> Option<(Phase, f64, f64)> {
        let end = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < end {
            if let Some(PlayerEvent::State { phase: p, position, duration, .. }) = next(rx, 1) {
                if p == phase || p.failed() {
                    return Some((p, position, duration));
                }
            }
        }
        None
    }

    fn item(id: u64, url: &str, file: bool) -> Item {
        Item { id, url: url.into(), file, live: !file, art: String::new(), title: "Test".into(), artist: "Test".into() }
    }

    fn gone(s: &PlayerService) -> bool {
        for _ in 0..50 {
            if lock(&s.slot).is_none() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        false
    }

    #[test]
    #[ignore = "network"]
    fn every_built_in_station_plays() {
        let (s, rx) = service();
        let mut bad = Vec::new();
        for (i, st) in STATIONS.iter().enumerate() {
            let from = Instant::now();
            s.send(Cmd::Open(item(i as u64 + 1, st.url, false), 0.0));
            let got = until(&rx, Phase::Playing, 25);
            println!("{:<18} {:?} after {:.1} s", st.id, got.map(|g| g.0), from.elapsed().as_secs_f32());
            if got.map(|g| g.0) != Some(Phase::Playing) {
                bad.push(st.id);
            }
            s.send(Cmd::Close);
            assert!(gone(&s), "the thread ends with the player");
            while rx.try_recv().is_ok() {}
        }
        assert!(bad.is_empty(), "{bad:?}");
    }


    /// The real catalogue: a list, a search, a song played and its picture
    /// (four requests and a stream).
    #[test]
    #[ignore = "network"]
    fn discover_lists_searches_and_plays() {
        use crate::services::player_files;
        use poni_core::discover::{Catalogue, Feed, Song};
        let (s, rx) = service();
        let (tx, lists) = mpsc::channel();
        let sink = EventSink::new(tx, SendHwnd(0));
        let ask = |feed: Feed| -> Vec<Song> {
            player_files::fetch(Catalogue::Audius, feed.clone(), sink.clone());
            match next(&lists, 20) {
                Some(PlayerEvent::Feed { got: Ok(l), .. }) => {
                    println!("{feed:?}: {} songs, first {:?}", l.len(), l.first().map(|s| (&s.title, &s.artist, &s.licence, s.secs)));
                    l
                }
                other => panic!("{feed:?}: {other:?}"),
            }
        };
        let trending = ask(Feed::Trending(0));
        assert!(!trending.is_empty());
        assert!(!ask(Feed::Trending(2)).is_empty());
        assert!(!ask(Feed::Search("rain".into())).is_empty());
        let song = &trending[0];
        let url = song.catalogue.stream_url(&song.id).unwrap();
        s.send(Cmd::Open(Item { id: 9, url, file: false, live: false, art: song.artwork.clone(), title: "Test".into(), artist: "Test".into() }, 0.0));
        let got = until(&rx, Phase::Playing, 30).expect("plays");
        println!("stream: {got:?}");
        assert_eq!(got.0, Phase::Playing);
        assert!(got.2 > 1.0, "a song has a length");
        s.send(Cmd::Seek(30.0));
        std::thread::sleep(Duration::from_secs(5));
        s.send(Cmd::Pause);
        let (_, at, _) = until(&rx, Phase::Paused, 10).expect("pauses");
        println!("paused at {at:.1}");
        assert!(at > 30.0);
        s.send(Cmd::Close);
        player_files::artwork(song.artwork.clone(), sink.clone());
        match lists.recv_timeout(Duration::from_secs(20)) {
            Ok(AppEvent::ShelfThumb { image, .. }) => println!("artwork decoded: {}", image.is_some()),
            _ => panic!("no artwork answer"),
        }
    }

    /// The real station directory, one search.
    #[test]
    #[ignore = "network"]
    fn the_station_search_answers() {
        let (tx, rx) = mpsc::channel();
        crate::services::player_files::search("jazz".into(), EventSink::new(tx, SendHwnd(0)));
        match next(&rx, 40) {
            Some(PlayerEvent::Found { got: Ok(l), .. }) => {
                println!("{} stations, first {:?}", l.len(), l.first().map(|s| (&s.name, &s.about)));
                assert!(!l.is_empty());
            }
            other => panic!("{other:?}"),
        }
    }
    #[test]
    #[ignore = "network"]
    fn a_dead_address_says_so() {
        let (s, rx) = service();
        s.send(Cmd::Open(item(1, "https://stream.radioparadise.com/no-such-mount", false), 0.0));
        let from = Instant::now();
        let got = until(&rx, Phase::Playing, 30);
        println!("{got:?} after {:.1} s", from.elapsed().as_secs_f32());
        assert_eq!(got.map(|g| g.0), Some(Phase::NotAnswering));
        assert!(gone(&s));
    }

    /// Two seconds of silence-like tone as a WAV file.
    fn wav(name: &str, secs: u32) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(name);
        let data = 8000 * 2 * secs;
        let mut w = Vec::new();
        w.extend(b"RIFF");
        w.extend((36 + data).to_le_bytes());
        w.extend(b"WAVEfmt ");
        for v in [16u32, 0x0001_0001, 8000, 16000, 0x0010_0002] {
            w.extend(v.to_le_bytes());
        }
        w.extend(b"data");
        w.extend(data.to_le_bytes());
        w.resize(44 + data as usize, 0);
        std::fs::write(&p, w).unwrap();
        p
    }

    #[test]
    #[ignore = "uses Windows' player"]
    fn a_file_plays_seeks_pauses_and_ends() {
        let (s, rx) = service();
        let p = wav("notchera-player-test.wav", 6);
        s.send(Cmd::Open(item(7, &p.to_string_lossy(), true), 0.0));
        let got = until(&rx, Phase::Playing, 10).expect("plays");
        println!("playing: {got:?}");
        s.send(Cmd::Pause);
        assert_eq!(until(&rx, Phase::Paused, 5).map(|g| g.0), Some(Phase::Paused));
        s.send(Cmd::Seek(4.0));
        let (_, at, len) = until(&rx, Phase::Paused, 5).expect("seeks");
        println!("after seek: {at:.2} of {len:.2}");
        assert!((at - 4.0).abs() < 0.2 && (len - 6.0).abs() < 0.2);
        s.send(Cmd::Play);
        let end = Instant::now() + Duration::from_secs(8);
        let mut ended = false;
        while !ended && Instant::now() < end {
            ended = next(&rx, 1) == Some(PlayerEvent::Ended { id: 7 });
        }
        assert!(ended);
        // A file Windows can't read says so, and leaves no thread.
        s.send(Cmd::Open(item(8, r"C:\no\such\file.mp3", true), 0.0));
        assert_eq!(until(&rx, Phase::Playing, 10).map(|g| g.0), Some(Phase::Unplayable));
        assert!(gone(&s));
        let _ = std::fs::remove_file(p);
    }
}

#[cfg(test)]
mod cost {
    use super::*;
    use crate::events::SendHwnd;
    use crate::services::player_cost::report;

    #[test]
    #[ignore = "network"]
    fn radio() {
        live::QUIET.store(true, std::sync::atomic::Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        report("at rest", 5);
        let s = PlayerService::new(EventSink::new(tx, SendHwnd(0)));
        let url = poni_core::radio::STATIONS[0].url;
        s.send(Cmd::Open(Item { id: 1, url: url.into(), file: false, live: true, art: String::new(), title: "Test".into(), artist: "Test".into() }, 0.0));
        std::thread::sleep(Duration::from_secs(8));
        report("radio playing (MP3 stream)", 20);
        s.send(Cmd::Close);
        std::thread::sleep(Duration::from_secs(5));
        report("closed", 5);
        drop(rx);
    }
}

//! The self-test's pictures of the Music page's own player: the state is fed
//! in, nothing plays and nothing is fetched. Track and artist names are
//! invented; the station names are the built-in list's.

use crate::gfx::Image;
use crate::state::AppState;
use poni_core::ambient::Sound;
use poni_core::discover::{Feed, Song};
use poni_core::music::Track;
use poni_core::player::{Discover, Phase, Playing, PlayerState, PlayerStore, Search, Source, View};
use poni_core::radio::{self, Mood, Station};

/// Where the library's songs are said to be.
const FOLDER: &str = "C:\\Users\\Sample\\Music";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerPicture {
    Nothing,
    Discover,
    DiscoverNarrow,
    RadioNarrow,
    SoundsNarrow,
    MineNarrow,
    RadioList,
    RadioPlaying,
    Search,
    Sounds,
    Mine,
}

impl PlayerPicture {
    pub fn name(self) -> &'static str {
        match self {
            PlayerPicture::Nothing => "page-music-nothing",
            PlayerPicture::Discover => "page-music-discover",
            PlayerPicture::DiscoverNarrow => "page-music-discover-narrow",
            PlayerPicture::RadioNarrow => "page-music-radio-narrow",
            PlayerPicture::SoundsNarrow => "page-music-sounds-narrow",
            PlayerPicture::MineNarrow => "page-music-mine-narrow",
            PlayerPicture::RadioList => "page-music-radio",
            PlayerPicture::RadioPlaying => "page-music-radio-playing",
            PlayerPicture::Search => "page-music-radio-search",
            PlayerPicture::Sounds => "page-music-sounds",
            PlayerPicture::Mine => "page-music-mine",
        }
    }
}

fn track(n: usize, title: &str, artist: &str, secs: u32) -> Track {
    Track { path: format!("{FOLDER}\\{n:02}.mp3"), title: title.into(), artist: artist.into(), secs }
}

fn song(n: u32, title: &str, artist: &str, secs: u32, licence: &str) -> Song {
    Song {
        id: format!("audius:{n}"),
        title: title.into(),
        artist: artist.into(),
        secs,
        artwork: format!("https://example.invalid/{n}.jpg"),
        page: "https://audius.co".into(),
        licence: licence.into(),
        ..Default::default()
    }
}

fn found(id: &str, name: &str, about: &str) -> Station {
    Station { id: format!("rb:{id}"), name: name.into(), about: about.into(), url: "https://example.invalid/stream".into() }
}

fn playing(source: Source, position: f64, duration: f64, now: f64) -> Playing {
    Playing { id: 1, source, phase: Phase::Playing, position, duration, at: now, live_title: String::new(), released: false }
}

/// Set the player up for a scene (`None`: the page as the other scenes have
/// it, on Now playing with nothing of the island's own).
pub fn seed(st: &mut AppState, picture: Option<PlayerPicture>, cover: &Image, now: f64) {
    st.player = PlayerState::default();
    st.store.player = PlayerStore::default();
    st.ui.player = Default::default();
    let Some(picture) = picture else { return };
    let fireplace = Sound::Fire;
    match picture {
        PlayerPicture::Nothing => {}
        PlayerPicture::Discover | PlayerPicture::DiscoverNarrow => {
            st.ui.player.view = View::Discover;
            let songs = vec![
                song(1, "Paper Boats", "The Lanterns", 214, ""),
                song(2, "Northern Window", "Mira Holt", 187, "Attribution CC BY"),
                song(3, "A Very Long Song Title That Has To Be Cut Short Somewhere Along The Way", "Ines Marlow & the Quiet Orchestra", 401, ""),
                song(4, "Slow Ferry", "The Lanterns", 252, ""),
                song(5, "Kettle", "Orchard Room", 143, ""),
                song(6, "Second Snow", "Mira Holt", 229, ""),
            ];
            st.store.player.liked = vec![songs[1].clone()];
            st.shelf_thumbs.insert(songs[0].artwork.clone(), Some(cover.clone()));
            for s in &songs[1..] {
                st.shelf_thumbs.insert(s.artwork.clone(), None);
            }
            st.player.now = Some(playing(Source::Song(songs[0].clone()), 83.0, 214.0, now));
            st.player.discover = Discover::Shown(Feed::Trending(0), songs);
        }
        PlayerPicture::RadioList | PlayerPicture::RadioNarrow => {
            st.ui.player.view = View::Radio;
            let chill = radio::of_mood(Mood::Chill);
            st.store.player.favourites = vec![chill[1].clone()];
            st.store.player.last_station = Some(chill[0].clone());
        }
        PlayerPicture::RadioPlaying => {
            st.ui.player.view = View::Radio;
            st.ui.player.chip = crate::pages::player::Chip::Mood(Mood::Jazz);
            let jazz = radio::of_mood(Mood::Jazz);
            st.store.player.favourites = vec![jazz[0].clone()];
            let mut p = playing(Source::Radio(jazz[0].clone()), 0.0, 0.0, now);
            p.live_title = "The Lanterns \u{2014} Paper Boats".into();
            st.player.now = Some(p);
            st.player.stations = jazz;
        }
        PlayerPicture::Search => {
            st.ui.player.view = View::Radio;
            st.ui.player.query = "harbour".into();
            st.player.search = Search::Found(
                "harbour".into(),
                vec![
                    found("1", "Harbour FM", "Netherlands \u{b7} MP3 128 kbps"),
                    found("2", "Old Harbour Jazz", "Canada \u{b7} AAC 96 kbps"),
                    found("3", "Harbour Lights Classical Music Through The Whole Night", "Germany \u{b7} MP3 192 kbps"),
                    found("4", "Radio Harbour Town", "Iceland \u{b7} MP3 128 kbps"),
                    found("5", "Harbour Rock", "Ireland \u{b7} AAC 64 kbps"),
                    found("6", "Harbour News Service", "Australia \u{b7} MP3 64 kbps"),
                ],
            );
        }
        PlayerPicture::Sounds | PlayerPicture::SoundsNarrow => {
            st.ui.player.view = View::Sounds;
            for s in [Sound::Rain, Sound::Wind, fireplace] {
                st.player.sounds_on[s.index()] = true;
            }
            st.store.player.levels = vec![0.6; poni_core::ambient::COUNT];
            st.store.player.levels[Sound::Rain.index()] = 0.8;
            st.store.player.levels[Sound::Wind.index()] = 0.35;
            st.player.sleep_until = Some(now + 24.0 * 60.0 + 30.0);
        }
        PlayerPicture::Mine | PlayerPicture::MineNarrow => {
            st.ui.player.view = View::Mine;
            st.store.player.music_folder = FOLDER.into();
            st.store.player.shuffle = true;
            st.player.library = vec![
                track(1, "Paper Boats", "The Lanterns", 214),
                track(2, "Northern Window", "Mira Holt", 187),
                track(3, "Slow Ferry", "The Lanterns", 252),
                track(4, "A Very Long Song Title That Has To Be Cut Short Somewhere Along The Way", "Ines Marlow & the Quiet Orchestra", 401),
                track(5, "Kettle", "Orchard Room", 143),
                track(6, "Second Snow", "Mira Holt", 229),
                track(7, "Untitled sketch 3", "", 58),
            ];
            st.player.scanned = Some(FOLDER.into());
            st.player.now = Some(playing(Source::File(st.player.library[0].clone()), 83.0, 214.0, now));
            st.shelf_thumbs.insert(st.player.library[0].path.clone(), Some(cover.clone()));
            for t in &st.player.library[1..] {
                st.shelf_thumbs.insert(t.path.clone(), None);
            }
        }
    }
}

//! Discover: full songs from open catalogues. One so far, Audius; another is
//! another [`Catalogue`].
//!
//! Audius (<https://audius.co>) lets music players stream its tracks under the
//! Open Music License
//! (<https://openaudiofoundation.org/open-music-license.pdf>), unless the
//! uploader set other terms. So a song is always shown with its artist and
//! "Audius", links to its own page, names its licence when it isn't "All
//! rights reserved", and is only streamed: never downloaded, kept or changed.
//! No key and no account: the requests carry the app's name and, for a search,
//! the words typed.

use crate::urlenc;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Catalogue {
    #[default]
    Audius,
}

/// A song of a catalogue.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Song {
    pub catalogue: Catalogue,
    /// Its key in the queue: the catalogue's name, ':' and the catalogue's id.
    pub id: String,
    pub title: String,
    pub artist: String,
    /// Whole seconds (0 = unknown).
    pub secs: u32,
    /// A small picture's address ("" = none).
    pub artwork: String,
    /// The song's own page.
    pub page: String,
    /// Its licence, when it isn't "All rights reserved" ("" otherwise).
    pub licence: String,
}

/// The genres offered for what's trending: the chip's name and the
/// catalogue's.
pub const GENRES: [(&str, Option<&str>); 8] = [
    ("All", None),
    ("Electronic", Some("Electronic")),
    ("Hip-Hop", Some("Hip-Hop/Rap")),
    ("Pop", Some("Pop")),
    ("Lo-Fi", Some("Lo-Fi")),
    ("Ambient", Some("Ambient")),
    ("Rock", Some("Rock")),
    ("Jazz", Some("Jazz")),
];

/// What one request asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Feed {
    /// This week's trending, in the genre at this place in [`GENRES`].
    Trending(usize),
    Search(String),
}

/// How many songs one request asks for.
pub const LIMIT: usize = 40;
/// The app's name, as the catalogue asks to be told.
const APP: &str = "app_name=Notchera";

impl Catalogue {
    pub fn name(self) -> &'static str {
        match self {
            Catalogue::Audius => "Audius",
        }
    }

    fn base(self) -> &'static str {
        match self {
            Catalogue::Audius => "https://api.audius.co/v1",
        }
    }

    /// The address to ask for `feed`.
    pub fn url(self, feed: &Feed) -> String {
        match feed {
            Feed::Trending(g) => {
                let genre = GENRES.get(*g).and_then(|(_, name)| *name).map_or_else(String::new, |n| format!("&genre={}", urlenc::encode(n)));
                format!("{}/tracks/trending?time=week&limit={LIMIT}{genre}&{APP}", self.base())
            }
            Feed::Search(q) => format!("{}/tracks/search?query={}&limit={LIMIT}&{APP}", self.base(), urlenc::encode(q.trim())),
        }
    }

    /// Where a song's audio is streamed from (`None`: not this catalogue's).
    pub fn stream_url(self, key: &str) -> Option<String> {
        let id = key.strip_prefix(self.prefix())?;
        plain_id(id).then(|| format!("{}/tracks/{id}/stream?{APP}", self.base()))
    }

    fn prefix(self) -> &'static str {
        match self {
            Catalogue::Audius => "audius:",
        }
    }

    /// The songs in an answer, without the ones that mustn't or can't be
    /// streamed.
    pub fn songs(self, json: &str) -> Result<Vec<Song>, String> {
        let answer: Answer = serde_json::from_str(json).map_err(|e| e.to_string())?;
        let mut out: Vec<Song> = Vec::new();
        for t in answer.data.ok_or("no data")? {
            // One odd entry doesn't lose the others.
            let Ok(t) = serde_json::from_value::<AudiusTrack>(t) else { continue };
            if let Some(s) = self.song(t) {
                if !out.iter().any(|o| o.id == s.id) {
                    out.push(s);
                }
            }
        }
        Ok(out)
    }

    fn song(self, t: AudiusTrack) -> Option<Song> {
        let closed = t.is_stream_gated == Some(true)
            || t.stream_conditions.as_ref().is_some_and(|c| !c.is_null())
            || t.is_unlisted == Some(true)
            || t.is_delete == Some(true)
            || t.is_available == Some(false)
            || t.is_streamable == Some(false)
            || t.access.and_then(|a| a.stream) == Some(false)
            || t.allowed_api_keys.as_ref().is_some_and(|k| !k.is_null());
        let title = tidy(&t.title);
        if closed || !plain_id(&t.id) || title.is_empty() {
            return None;
        }
        let artist = t.user.map(|u| tidy(&u.name)).unwrap_or_default();
        let artwork = t.artwork.and_then(|a| a.small).filter(|a| web(a)).unwrap_or_default();
        let permalink = t.permalink.unwrap_or_default();
        let page = if permalink.starts_with('/') && !permalink.contains(|c: char| c.is_whitespace() || c.is_control() || c == '"') {
            format!("https://audius.co{permalink}")
        } else {
            "https://audius.co".into()
        };
        let licence = t.license.map(|l| tidy(&l)).filter(|l| !l.eq_ignore_ascii_case("All rights reserved")).unwrap_or_default();
        Some(Song {
            catalogue: self,
            id: format!("{}{}", self.prefix(), t.id),
            title,
            artist,
            secs: t.duration.unwrap_or(0.0).clamp(0.0, 1e6) as u32,
            artwork,
            page,
            licence,
        })
    }

    /// The catalogue a queue's key belongs to.
    pub fn of_key(key: &str) -> Option<Catalogue> {
        [Catalogue::Audius].into_iter().find(|c| key.starts_with(c.prefix()))
    }
}

fn plain_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 32 && id.chars().all(|c| c.is_ascii_alphanumeric())
}

fn web(url: &str) -> bool {
    url.starts_with("https://") && !url.contains(|c: char| c.is_whitespace() || c.is_control())
}

/// One line of text of a sensible length.
fn tidy(s: &str) -> String {
    let line: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    line.chars().filter(|c| !c.is_control()).take(160).collect()
}

#[derive(Deserialize)]
struct Answer {
    data: Option<Vec<serde_json::Value>>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct AudiusTrack {
    id: String,
    title: String,
    duration: Option<f64>,
    user: Option<AudiusUser>,
    artwork: Option<AudiusArt>,
    permalink: Option<String>,
    license: Option<String>,
    is_stream_gated: Option<bool>,
    stream_conditions: Option<serde_json::Value>,
    is_unlisted: Option<bool>,
    is_delete: Option<bool>,
    is_available: Option<bool>,
    is_streamable: Option<bool>,
    access: Option<AudiusAccess>,
    allowed_api_keys: Option<serde_json::Value>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct AudiusUser {
    name: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct AudiusArt {
    #[serde(rename = "150x150")]
    small: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct AudiusAccess {
    stream: Option<bool>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: &str, extra: &str) -> String {
        format!(
            r#"{{"id":"{id}","title":"Paper  Boats\n","duration":214,"user":{{"name":"The Lanterns"}},
            "artwork":{{"150x150":"https://art.example/{id}.jpg","1000x1000":"https://art.example/big.jpg"}},
            "permalink":"/lanterns/paper-boats"{extra}}}"#
        )
    }

    fn parse(tracks: &[String]) -> Vec<Song> {
        Catalogue::Audius.songs(&format!(r#"{{"data":[{}]}}"#, tracks.join(","))).unwrap()
    }

    #[test]
    fn a_song_has_its_artist_page_and_small_picture() {
        let s = &parse(&[track("Ab1", r#","license":"All rights reserved","access":{"stream":true}"#)])[0];
        assert_eq!((s.id.as_str(), s.title.as_str(), s.artist.as_str(), s.secs), ("audius:Ab1", "Paper Boats", "The Lanterns", 214));
        assert_eq!(s.artwork, "https://art.example/Ab1.jpg");
        assert_eq!(s.page, "https://audius.co/lanterns/paper-boats");
        assert_eq!(s.licence, "");
    }

    #[test]
    fn another_licence_is_named() {
        let s = &parse(&[track("A", r#","license":"Attribution CC BY""#)])[0];
        assert_eq!(s.licence, "Attribution CC BY");
    }

    #[test]
    fn what_may_not_be_streamed_is_left_out() {
        let closed = [
            r#","is_stream_gated":true"#,
            r#","stream_conditions":{"usdc_purchase":{}}"#,
            r#","is_unlisted":true"#,
            r#","is_delete":true"#,
            r#","is_available":false"#,
            r#","is_streamable":false"#,
            r#","access":{"stream":false}"#,
            r#","allowed_api_keys":["0x1"]"#,
        ];
        for c in closed {
            assert!(parse(&[track("A", c)]).is_empty(), "{c}");
        }
        // Said outright to be open.
        let open = r#","is_stream_gated":false,"stream_conditions":null,"allowed_api_keys":null"#;
        assert_eq!(parse(&[track("A", open)]).len(), 1);
    }

    #[test]
    fn odd_entries_and_repeats_are_dropped_alone() {
        let songs = parse(&[r#"{"id":5}"#.into(), track("../x", ""), track("A", ""), track("A", ""), track("B", "")]);
        assert_eq!(songs.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["audius:A", "audius:B"]);
    }

    #[test]
    fn a_refusal_is_not_an_empty_list() {
        assert!(Catalogue::Audius.songs(r#"{"error":"missing api key"}"#).is_err());
        assert!(Catalogue::Audius.songs("<html>").is_err());
    }

    #[test]
    fn addresses_carry_only_the_app_and_the_words() {
        let a = Catalogue::Audius;
        assert_eq!(a.url(&Feed::Trending(0)), "https://api.audius.co/v1/tracks/trending?time=week&limit=40&app_name=Notchera");
        assert!(a.url(&Feed::Trending(2)).contains("&genre=Hip-Hop%2FRap&"));
        assert!(a.url(&Feed::Search(" slow ferry & co ".into())).contains("query=slow%20ferry%20%26%20co&"));
        assert_eq!(a.stream_url("audius:Ab1").unwrap(), "https://api.audius.co/v1/tracks/Ab1/stream?app_name=Notchera");
        assert_eq!(a.stream_url("audius:a/b"), None);
        assert_eq!(Catalogue::of_key("audius:Ab1"), Some(a));
        assert_eq!(Catalogue::of_key("C:\\a.mp3"), None);
    }
}

//! Internet radio: the built-in stations and the search over the community
//! Radio Browser (radio-browser.info). Data and parsing only; the app plays.
//!
//! A station is in the built-in list only when the station itself publishes
//! the address for players of one's own, or (noted per entry) names it for
//! one, and the address answered with audio when it was added (2026-12-29).
//! SomaFM is left out on purpose: its terms (somafm.com/contact/tos.html)
//! allow no third-party players.

use crate::urlenc;
use serde::{Deserialize, Serialize};

/// What a station is for: the chips over the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mood {
    Chill,
    Focus,
    Jazz,
    Classical,
    Electronic,
    Rock,
    News,
}

impl Mood {
    pub const ALL: [Mood; 7] = [Mood::Chill, Mood::Focus, Mood::Jazz, Mood::Classical, Mood::Electronic, Mood::Rock, Mood::News];

    pub fn label(self) -> &'static str {
        match self {
            Mood::Chill => "Chill",
            Mood::Focus => "Focus",
            Mood::Jazz => "Jazz",
            Mood::Classical => "Classical",
            Mood::Electronic => "Electronic",
            Mood::Rock => "Rock",
            Mood::News => "News",
        }
    }
}

/// A built-in station.
pub struct Builtin {
    /// Stable: favourites and the last station are kept by it.
    pub id: &'static str,
    pub name: &'static str,
    /// One line under the name.
    pub about: &'static str,
    pub url: &'static str,
    pub moods: &'static [Mood],
    /// The page that publishes the address.
    pub source: &'static str,
    /// What that page says about use.
    pub terms: &'static str,
}

const RP_SOURCE: &str = "https://radioparadise.com/listen/stream-links";
const RP_TERMS: &str = "Published \"for WiFi Radios & other players\"; listener-supported";
const SRG_TERMS: &str = "Published for internet radio devices; no further terms stated";

use Mood::*;

pub const STATIONS: &[Builtin] = &[
    Builtin { id: "code-radio", name: "Code Radio", about: "Lo-fi to code to \u{b7} freeCodeCamp", url: "https://coderadio-admin-v2.freecodecamp.org/listen/coderadio/radio.mp3", moods: &[Chill, Focus], source: "https://coderadio-admin-v2.freecodecamp.org/api/nowplaying/coderadio", terms: "Public station; its own API gives the address; no terms stated" },
    Builtin { id: "rp-mellow", name: "Paradise Mellow", about: "Gentle songs \u{b7} Radio Paradise", url: "https://stream.radioparadise.com/mellow-128", moods: &[Chill], source: RP_SOURCE, terms: RP_TERMS },
    Builtin { id: "nightride-chill", name: "Chillsynth", about: "Slow synthwave \u{b7} Nightride FM", url: "https://stream.nightride.fm/chillsynth.mp3", moods: &[Chill, Electronic], source: "https://nightride.fm/blog/about", terms: "The About page named these addresses for VLC (the page now redirects); no terms stated" },
    Builtin { id: "rp-serenity", name: "Serenity", about: "Ambient calm \u{b7} Radio Paradise", url: "https://stream.radioparadise.com/serenity", moods: &[Focus, Chill], source: RP_SOURCE, terms: RP_TERMS },
    Builtin { id: "wbgo", name: "WBGO Jazz 88.3", about: "Jazz from Newark", url: "https://ais-sa8.cdnstream1.com/3629_128.mp3", moods: &[Jazz], source: "https://www.wbgo.org/how-to-listen-online", terms: "Published for players; no terms for the stream stated" },
    Builtin { id: "swiss-jazz", name: "Radio Swiss Jazz", about: "Jazz, soul and blues \u{b7} no talk", url: "https://stream.srg-ssr.ch/srgssr/rsj/mp3/128", moods: &[Jazz], source: "https://www.radioswissjazz.ch/de/empfang/internet", terms: SRG_TERMS },
    Builtin { id: "swiss-classic", name: "Radio Swiss Classic", about: "Classical music \u{b7} no talk", url: "https://stream.srg-ssr.ch/srgssr/rsc_de/mp3/128", moods: &[Classical, Focus], source: "https://www.radioswissclassic.ch/de/empfang/internet", terms: SRG_TERMS },
    Builtin { id: "rnz-concert", name: "RNZ Concert", about: "Classical and more \u{b7} New Zealand", url: "https://rnz.streamguys1.com/concert/concert/playlist.m3u8", moods: &[Classical], source: "https://www.rnz.co.nz/listen/audiohelp", terms: "Published for third-party players; no support offered" },
    Builtin { id: "nightride", name: "Nightride FM", about: "Synthwave", url: "https://stream.nightride.fm/nightride.mp3", moods: &[Electronic], source: "https://nightride.fm/blog/about", terms: "The About page named these addresses for VLC (the page now redirects); no terms stated" },
    Builtin { id: "rp-global", name: "Paradise Global", about: "World and electronic \u{b7} Radio Paradise", url: "https://stream.radioparadise.com/global-128", moods: &[Electronic], source: RP_SOURCE, terms: RP_TERMS },
    Builtin { id: "kexp", name: "KEXP", about: "New and independent \u{b7} Seattle", url: "https://kexp.streamguys1.com/kexp160.aac", moods: &[Rock], source: "https://kexp.org/streaming-urls", terms: "Published for third-party players; no support offered" },
    Builtin { id: "rp-rock", name: "Paradise Rock", about: "Rock, old and new \u{b7} Radio Paradise", url: "https://stream.radioparadise.com/rock-128", moods: &[Rock], source: RP_SOURCE, terms: RP_TERMS },
    Builtin { id: "rp-main", name: "Radio Paradise", about: "The eclectic main mix", url: "https://stream.radioparadise.com/aac-128", moods: &[Rock, Chill], source: RP_SOURCE, terms: RP_TERMS },
    Builtin { id: "rnz-national", name: "RNZ National", about: "News and talk in English \u{b7} New Zealand", url: "https://rnz.streamguys1.com/national/national/playlist.m3u8", moods: &[News], source: "https://www.rnz.co.nz/listen/audiohelp", terms: "Published for third-party players; no support offered" },
];

/// A station to play, built in or found by a search. Kept whole in the store,
/// so a favourite found by a search survives without searching again.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Station {
    pub id: String,
    pub name: String,
    pub about: String,
    pub url: String,
}

impl From<&Builtin> for Station {
    fn from(b: &Builtin) -> Self {
        Station { id: b.id.into(), name: b.name.into(), about: b.about.into(), url: b.url.into() }
    }
}

pub fn builtin(id: &str) -> Option<&'static Builtin> {
    STATIONS.iter().find(|s| s.id == id)
}

/// The built-in stations of `mood`.
pub fn of_mood(mood: Mood) -> Vec<Station> {
    STATIONS.iter().filter(|s| s.moods.contains(&mood)).map(Station::from).collect()
}

/// The station after (`forward`) or before `id` in `list`, round the ends.
/// From a station that isn't in the list: its first, or last.
pub fn step<'a>(list: &'a [Station], id: &str, forward: bool) -> Option<&'a Station> {
    let n = list.len();
    let i = match list.iter().position(|s| s.id == id) {
        Some(i) if forward => (i + 1) % n,
        Some(i) => (i + n - 1) % n,
        None if forward => 0,
        None => n.checked_sub(1)?,
    };
    list.get(i)
}

// ---------------------------------------------------------------- Radio Browser

/// Lists the service's mirrors (the docs ask apps not to hard-code one).
pub const SERVERS_URL: &str = "https://all.api.radio-browser.info/json/servers";
/// The most stations a search shows.
pub const SEARCH_LIMIT: usize = 30;

/// The mirrors in the answer of [`SERVERS_URL`]: host names of the service's
/// own domain only.
pub fn servers(json: &str) -> Vec<String> {
    #[derive(Deserialize)]
    struct S {
        #[serde(default)]
        name: String,
    }
    let mut out: Vec<String> = serde_json::from_str::<Vec<S>>(json)
        .unwrap_or_default()
        .into_iter()
        .map(|s| s.name)
        .filter(|n| n.ends_with(".api.radio-browser.info") && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-'))
        .collect();
    out.sort();
    out.dedup();
    out
}

pub fn search_url(server: &str, query: &str) -> String {
    format!(
        "https://{server}/json/stations/search?name={}&limit={SEARCH_LIMIT}&hidebroken=true&order=clickcount&reverse=true",
        urlenc::encode(query.trim())
    )
}

/// The stations in a search's answer. An address that isn't a web stream is
/// left out, as is a second entry with the same address.
pub fn found(json: &str) -> Result<Vec<Station>, String> {
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct S {
        stationuuid: String,
        name: String,
        url: String,
        url_resolved: String,
        country: String,
        codec: String,
        bitrate: u32,
    }
    let list: Vec<S> = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let mut out: Vec<Station> = Vec::new();
    for s in list {
        let url = if s.url_resolved.is_empty() { s.url } else { s.url_resolved };
        let name = clean(&s.name, 80);
        let web = url.starts_with("https://") || url.starts_with("http://");
        if !web || url.len() > 600 || name.is_empty() || s.stationuuid.is_empty() || out.iter().any(|o| o.url == url) {
            continue;
        }
        let mut about = Vec::new();
        let country = clean(&s.country, 40);
        if !country.is_empty() {
            about.push(country);
        }
        let codec = clean(&s.codec, 8);
        if !codec.is_empty() && codec != "UNKNOWN" {
            about.push(if s.bitrate > 0 { format!("{codec} {} kbps", s.bitrate) } else { codec });
        }
        out.push(Station { id: format!("rb:{}", s.stationuuid), name, about: about.join(" \u{b7} "), url });
        if out.len() == SEARCH_LIMIT {
            break;
        }
    }
    Ok(out)
}

/// One line of somebody else's text: no control characters, not endless.
fn clean(s: &str, max: usize) -> String {
    s.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ").chars().take(max).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_station_is_whole_and_every_mood_has_one() {
        for (i, s) in STATIONS.iter().enumerate() {
            assert!(s.url.starts_with("https://"), "{}", s.id);
            assert!(s.source.starts_with("https://"), "{}", s.id);
            assert!(!s.name.is_empty() && !s.about.is_empty() && !s.terms.is_empty() && !s.moods.is_empty());
            assert!(!s.url.contains("somafm"), "their terms allow no third-party players");
            assert!(STATIONS[i + 1..].iter().all(|o| o.id != s.id && o.url != s.url), "{} twice", s.id);
        }
        for m in Mood::ALL {
            assert!(!of_mood(m).is_empty(), "{}", m.label());
        }
    }

    #[test]
    fn next_and_previous_go_round() {
        let list = of_mood(Mood::Jazz);
        assert_eq!(step(&list, "wbgo", true).unwrap().id, "swiss-jazz");
        assert_eq!(step(&list, "swiss-jazz", true).unwrap().id, "wbgo");
        assert_eq!(step(&list, "wbgo", false).unwrap().id, "swiss-jazz");
        assert_eq!(step(&list, "elsewhere", true).unwrap().id, "wbgo");
        assert_eq!(step(&list, "elsewhere", false).unwrap().id, "swiss-jazz");
        assert!(step(&[], "wbgo", true).is_none());
        assert!(step(&[], "wbgo", false).is_none());
    }

    #[test]
    fn mirrors_are_of_the_service_only() {
        let j = r#"[{"ip":"1","name":"de1.api.radio-browser.info"},{"ip":"2","name":"de1.api.radio-browser.info"},{"name":"evil.example/x?.api.radio-browser.info"},{"name":"example.com"}]"#;
        assert_eq!(servers(j), ["de1.api.radio-browser.info"]);
        assert!(servers("<html>").is_empty());
    }

    #[test]
    fn a_search_is_encoded_and_its_answer_cleaned() {
        let u = search_url("de1.api.radio-browser.info", " lo fi & co ");
        assert!(u.contains("name=lo%20fi%20%26%20co&") || u.contains("name=lo+fi+%26+co&"), "{u}");
        let j = r#"[
            {"stationuuid":"a","name":"  Night\n Owl ","url":"http://x/1","url_resolved":"https://x/1","country":"Norway","codec":"MP3","bitrate":128},
            {"stationuuid":"b","name":"Same address","url_resolved":"https://x/1"},
            {"stationuuid":"c","name":"A file","url_resolved":"file:///c:/boot.ini"},
            {"stationuuid":"d","name":"","url_resolved":"https://x/2"},
            {"stationuuid":"e","name":"Plain","url":"http://x/3","codec":"UNKNOWN"}]"#;
        let got = found(j).unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!(got[0], Station { id: "rb:a".into(), name: "Night Owl".into(), about: "Norway \u{b7} MP3 128 kbps".into(), url: "https://x/1".into() });
        assert_eq!((got[1].url.as_str(), got[1].about.as_str()), ("http://x/3", ""));
        assert!(found("oops").is_err());
    }
}

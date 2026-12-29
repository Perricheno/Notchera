//! The Music page's own player: a quiet switch over the page chooses between
//! Now playing (the page as it was, `pages::media`), Radio, Sounds and My
//! music. The model is `poni_core::player`; this draws it and pushes
//! `Command::Player`.

use crate::commands::Command;
use crate::gfx::{ts, TextStyle, Weight};
use crate::icons::Icon;
use crate::state::AppState;
use crate::ui::{wid, wid_n, PillStyle, Ui, WidgetId, PILL_GAP, PILL_SMALL};
use poni_core::ambient::{Sound, COUNT, SCENES};
use poni_core::datetime::fmt_duration;
use poni_core::discover::{Feed, Song, GENRES};
use poni_core::geom::{palette, Color, Point, Rect};
use poni_core::music::{Repeat, Track};
use poni_core::player::{Discover, Phase, PlayerCmd, Playing, Search, Source, View};
use poni_core::radio::{self, Mood, Station};

/// The switch and the air under it.
const SWITCH_H: f32 = 28.0;
const TOP: f32 = SWITCH_H + 16.0;
const SWITCH_W: f32 = 460.0;

const H_EMPTY: f32 = 150.0;
const HERO: f32 = 68.0;
const ROW_H: f32 = 40.0;
const ROWS: f32 = 5.0;
const LIST_H: f32 = ROW_H * ROWS;
const SEARCH_H: f32 = 32.0;
/// Radio: hero, search, chips, list.
const CHIPS_Y: f32 = HERO + 12.0 + SEARCH_H + 10.0;
const RADIO_LIST_Y: f32 = CHIPS_Y + PILL_SMALL + 8.0;
const RADIO_H: f32 = RADIO_LIST_Y + LIST_H;
const DISCOVER_H: f32 = RADIO_LIST_Y + LIST_H + 8.0 + PILL_SMALL;
/// My music: hero, search, list, foot.
const MINE_LIST_Y: f32 = HERO + 14.0 + SEARCH_H + 8.0;
const MINE_H: f32 = MINE_LIST_Y + LIST_H + 8.0 + PILL_SMALL;
const MINE_EMPTY_H: f32 = 190.0;
const HEAD_H: f32 = 46.0;
const TILE_H: f32 = 74.0;
const TILE_GAP: f32 = 8.0;
const SCENES_Y: f32 = HEAD_H + 2.0 * TILE_H + TILE_GAP + 14.0;
const FOOT_Y: f32 = SCENES_Y + PILL_SMALL + 14.0;
const SOUNDS_H: f32 = FOOT_Y + PILL_SMALL;

/// Which stations the Radio list shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chip {
    Favourites,
    Mood(Mood),
}

impl Default for Chip {
    fn default() -> Self {
        Chip::Mood(Mood::Chill)
    }
}

/// The page's own state while the app runs.
#[derive(Clone, Debug, Default)]
pub struct PlayerUi {
    pub view: View,
    pub chip: Chip,
    pub query: String,
    pub radio_scroll: f32,
    pub find: String,
    pub discover_query: String,
    pub discover_scroll: f32,
    /// Discover shows the liked songs.
    pub liked: bool,
    pub mine_scroll: f32,
}

pub fn height(st: &AppState) -> f32 {
    TOP + match st.ui.player.view {
        View::Now if st.media.is_some() => super::media::height(st),
        View::Now => H_EMPTY,
        View::Discover => DISCOVER_H,
        View::Radio => RADIO_H,
        View::Sounds => SOUNDS_H,
        View::Mine if empty_library(st) => MINE_EMPTY_H,
        View::Mine => MINE_H,
    }
}

pub fn draw(ui: &mut Ui, st: &mut AppState, area: Rect) {
    switch(ui, st, area);
    let body = Rect::new(area.x, area.y + TOP, area.w, (area.h - TOP).max(0.0));
    match st.ui.player.view {
        View::Now if st.media.is_some() => super::media::draw(ui, st, body),
        View::Now => nothing(ui, st, body),
        View::Discover => discover_view(ui, st, body),
        View::Radio => radio_view(ui, st, body),
        View::Sounds => sounds_view(ui, st, body),
        View::Mine => mine_view(ui, st, body),
    }
}

/// The next time the page changes by itself: the sleep timer's minutes.
pub fn next_wake(st: &AppState) -> Option<f64> {
    let until = st.player.sleep_until.filter(|u| *u > st.now && st.ui.player.view == View::Sounds)?;
    Some(st.now + ((until - st.now) % 60.0).max(0.5))
}

/// Music files dropped now would be taken.
pub fn takes_drop(st: &AppState) -> bool {
    st.page == super::PageKind::Media && st.ui.player.view == View::Mine
}

pub fn take_drop(st: &mut AppState, paths: &[String]) -> bool {
    if !takes_drop(st) || !paths.iter().any(|p| poni_core::music::is_audio(p)) {
        return false;
    }
    if st.player.dropped(paths, &mut st.store.player) > 0 {
        st.save();
    }
    st.ui.player.mine_scroll = 0.0;
    st.ui.player.find.clear();
    true
}

fn send(st: &mut AppState, c: PlayerCmd) {
    st.cmd(Command::Player(c));
}

fn show(st: &mut AppState, v: View) {
    st.ui.player.view = v;
    // Choosing Discover asks for what's trending, once.
    if v == View::Discover && !st.ui.player.liked && st.player.discover == Discover::Idle {
        send(st, PlayerCmd::Discover(Feed::Trending(st.store.player.genre)));
    }
    if v == View::Mine {
        send(st, PlayerCmd::Load);
    }
}

// ---------------------------------------------------------------- parts

/// Now playing | Radio | Sounds | My music. A dot marks what is making sound.
fn switch(ui: &mut Ui, st: &mut AppState, area: Rect) {
    let w = SWITCH_W.min(area.w);
    let track = Rect::new(area.x + (area.w - w) / 2.0, area.y, w, SWITCH_H);
    ui.c.fill_rrect(track, SWITCH_H / 2.0, palette::SURFACE);
    let seg = w / View::ALL.len() as f32;
    let mut chosen = None;
    for (i, v) in View::ALL.into_iter().enumerate() {
        let r = Rect::new(track.x + seg * i as f32, track.y, seg, SWITCH_H);
        let resp = ui.button(wid_n("player.view", i as u64), r);
        let on = st.ui.player.view == v;
        if on {
            ui.c.fill_rrect(r.inset(2.0, 2.0), SWITCH_H / 2.0 - 2.0, palette::SURFACE_PRESSED);
        } else if resp.hovered {
            ui.c.fill_rrect(r.inset(2.0, 2.0), SWITCH_H / 2.0 - 2.0, palette::SURFACE);
        }
        let color = if on || resp.hovered { palette::TEXT } else { palette::TEXT_DIM };
        let style = TextStyle::footnote().weight(Weight::Semibold).color(color).center();
        let sounding = match v {
            View::Radio => st.player.playing() && st.player.now.as_ref().is_some_and(|p| p.station().is_some()),
            View::Mine => st.player.playing() && st.player.now.as_ref().is_some_and(|p| p.track().is_some()),
            View::Discover => st.player.playing() && st.player.now.as_ref().is_some_and(|p| p.song().is_some()),
            View::Sounds => st.player.sounds_playing() > 0,
            View::Now => false,
        };
        ui.c.text(v.label(), r, &style);
        if sounding {
            let tw = ui.c.measure(v.label(), &style, seg).0;
            ui.c.fill_circle(Point::new(r.center().x + tw / 2.0 + 7.0, r.center().y), 2.5, st.accent);
        }
        if resp.clicked && !on {
            chosen = Some(v);
        }
    }
    if let Some(v) = chosen {
        show(st, v);
    }
}

/// Nothing is playing anywhere: the three ways to start something here.
fn nothing(ui: &mut Ui, st: &mut AppState, area: Rect) {
    let top = Rect::new(area.x, area.y, area.w, 84.0);
    super::empty_state(ui, top, Icon::Music, "Nothing playing", "Play in any app, or start something here");
    let items = [(View::Discover, Icon::Globe), (View::Radio, Icon::Radio), (View::Sounds, Icon::Rain), (View::Mine, Icon::Music)];
    let widths: Vec<f32> = items.iter().map(|(v, _)| ui.pill_width(v.label(), true, false)).collect();
    let total = widths.iter().sum::<f32>() + PILL_GAP * (items.len() - 1) as f32;
    let mut x = area.center().x - total / 2.0;
    for ((v, icon), w) in items.into_iter().zip(widths) {
        let r = Rect::new(x, area.y + 100.0, w, crate::ui::PILL_REGULAR);
        if ui.pill(wid_n("player.start", v as u64), r, v.label(), Some(icon), PillStyle::Neutral).clicked {
            show(st, v);
        }
        x += w + PILL_GAP;
    }
}

/// A round icon button; `lit` draws it in the accent (a switch that is on).
fn round(ui: &mut Ui, id: WidgetId, c: Point, d: f32, icon: Icon, size: f32, color: Color) -> bool {
    ui.icon_button(id, Rect::from_center(c, d, d), icon, color, size).clicked
}

/// The big play / pause disc.
fn disc(ui: &mut Ui, id: WidgetId, c: Point, playing: bool) -> bool {
    let resp = ui.button(id, Rect::from_center(c, 42.0, 42.0));
    let fill = if resp.pressed { palette::SURFACE_PRESSED } else if resp.hovered { palette::SURFACE_HOVER } else { palette::SURFACE };
    ui.c.fill_circle(c, 21.0, fill);
    let icon = if playing { Icon::Pause } else { Icon::Play };
    let nudge = if playing { 0.0 } else { 1.0 };
    ui.c.icon(icon, Rect::from_center(Point::new(c.x + nudge, c.y), 18.0, 18.0), palette::TEXT);
    resp.clicked
}

/// A level from 0 to 1, dragged or clicked. Returns the new level as it moves.
fn slider(ui: &mut Ui, id: WidgetId, r: Rect, value: f32, fill: Color) -> Option<f32> {
    let s = ui.progress_bar(id, r, value, fill, true);
    let now = s.held.or(s.released);
    let v = now.unwrap_or(value);
    ui.c.fill_circle(Point::new(r.x + r.w * v.clamp(0.0, 1.0), r.center().y), r.h + 1.5, palette::TEXT);
    now.filter(|v| (v - value).abs() > 0.004)
}

/// The volume's glyph and slider, `w` wide from `x`, centred on `cy`.
fn volume(ui: &mut Ui, id: WidgetId, x: f32, cy: f32, w: f32, value: f32, accent: Color) -> Option<f32> {
    let icon = if value <= 0.01 { Icon::VolumeMute } else if value < 0.5 { Icon::VolumeLow } else { Icon::Volume };
    ui.c.icon(icon, Rect::new(x, cy - 7.0, 14.0, 14.0), palette::TEXT_DIM);
    slider(ui, id, Rect::new(x + 22.0, cy - 2.0, w - 28.0, 4.0), value, accent)
}

/// A rounded artwork tile: a calm colour and a glyph, or a picture.
fn art(ui: &mut Ui, r: Rect, color: Color, icon: Icon) {
    ui.c.fill_rrect(r, r.w * 0.2, color.with_alpha(0.24));
    ui.c.icon(icon, Rect::from_center(r.center(), r.w * 0.46, r.w * 0.46), color);
}

fn mood_color(m: Option<Mood>) -> Color {
    match m {
        Some(Mood::Chill) => palette::CYAN,
        Some(Mood::Focus) => palette::PURPLE,
        Some(Mood::Jazz) => palette::ORANGE,
        Some(Mood::Classical) => palette::YELLOW,
        Some(Mood::Electronic) => palette::PINK,
        Some(Mood::Rock) => palette::RED,
        Some(Mood::News) => palette::BLUE,
        None => palette::GREEN,
    }
}

fn station_color(s: &Station, chip: Chip) -> Color {
    let of = radio::builtin(&s.id).map(|b| match chip {
        Chip::Mood(m) if b.moods.contains(&m) => m,
        _ => b.moods[0],
    });
    mood_color(of)
}

/// The room the five transport buttons take at the hero's right.
const TRANSPORT_W: f32 = 196.0;

/// The seek bar with its times under it.
fn seek_bar(ui: &mut Ui, st: &mut AppState, p: &Playing, bar: Rect) {
    let pos = p.position_at(st.now);
    let style = TextStyle::caption().tabular().color(palette::TEXT_DIM);
    let progress = if p.duration > 0.0 { (pos / p.duration) as f32 } else { 0.0 };
    let accent = st.accent;
    let scrub = ui.progress_bar(wid("player.seek"), bar, progress, accent, p.duration > 0.0 && !p.released);
    if let Some(f) = scrub.released {
        send(st, PlayerCmd::Seek(f64::from(f) * p.duration));
    }
    let pos = scrub.held.map_or(pos, |f| f64::from(f) * p.duration);
    ui.c.text(&fmt_duration(pos), Rect::new(bar.x, bar.y + 8.0, bar.w / 2.0, 14.0), &style);
    if p.duration > 0.0 {
        ui.c.text(&fmt_duration(p.duration), Rect::new(bar.x + bar.w / 2.0, bar.y + 8.0, bar.w / 2.0, 14.0), &style.right());
    }
    if p.phase == Phase::Playing {
        ui.request_live();
    }
}

/// Shuffle, previous, play, next, repeat.
fn transport(ui: &mut Ui, st: &mut AppState, area: Rect) {
    let accent = st.accent;
    let cy = area.y + HERO / 2.0;
    let cx = area.right() - TRANSPORT_W / 2.0;
    let shuffle = st.store.player.shuffle;
    let repeat = st.store.player.repeat;
    if round(ui, wid("player.shuffle"), Point::new(cx - 82.0, cy), 30.0, Icon::Shuffle, 16.0, if shuffle { accent } else { palette::TEXT_FAINT }) {
        send(st, PlayerCmd::Shuffle);
    }
    if round(ui, wid("player.prev"), Point::new(cx - 45.0, cy), 34.0, Icon::Prev, 18.0, palette::TEXT) {
        send(st, PlayerCmd::Prev);
    }
    if disc(ui, wid("player.play"), Point::new(cx, cy), st.player.playing()) {
        send(st, PlayerCmd::Toggle);
    }
    if round(ui, wid("player.next"), Point::new(cx + 45.0, cy), 34.0, Icon::Next, 18.0, palette::TEXT) {
        send(st, PlayerCmd::Next);
    }
    let rc = Point::new(cx + 82.0, cy);
    if round(ui, wid("player.repeat"), rc, 30.0, Icon::Repeat, 16.0, if repeat == Repeat::Off { palette::TEXT_FAINT } else { accent }) {
        send(st, PlayerCmd::Repeat);
    }
    if repeat == Repeat::One {
        ui.c.text("1", Rect::new(rc.x + 6.0, rc.y - 17.0, 12.0, 14.0), &TextStyle::caption().weight(Weight::Bold).color(accent).center());
    }
}

// ---------------------------------------------------------------- discover

fn discover_hero(ui: &mut Ui, st: &mut AppState, area: Rect) {
    let now = st.player.now.as_ref().filter(|p| p.song().is_some()).cloned();
    let tile = Rect::new(area.x, area.y, HERO, HERO);
    let x = tile.right() + 16.0;
    let accent = st.accent;
    let Some((p, song)) = now.as_ref().and_then(|p| p.song().map(|s| (p, s.clone()))) else {
        art(ui, tile, accent, Icon::Globe);
        ui.c.text("Discover", Rect::new(x, area.y + 10.0, area.right() - x, 24.0), &TextStyle::new(ts::VALUE).weight(Weight::Semibold));
        ui.c.text("Full songs from Audius, an open catalogue", Rect::new(x, area.y + 36.0, area.right() - x, 18.0), &TextStyle::body().color(palette::TEXT_DIM));
        return;
    };
    cover(ui, st, &song.artwork, tile);
    let text_w = (area.right() - TRANSPORT_W - 14.0 - x).max(0.0);
    ui.c.text(&song.title, Rect::new(x, area.y - 2.0, text_w, 24.0), &TextStyle::new(ts::VALUE).weight(Weight::Semibold));
    let (line, warns) = match p.phase {
        Phase::Offline => ("No internet connection".to_string(), true),
        Phase::NotAnswering | Phase::Unplayable => ("Audius isn\u{2019}t giving this song".to_string(), true),
        Phase::Connecting => (format!("{} \u{b7} Connecting\u{2026}", song.artist), false),
        _ if song.licence.is_empty() => (format!("{} \u{b7} {}", song.artist, song.catalogue.name()), false),
        _ => (format!("{} \u{b7} {} \u{b7} {}", song.artist, song.catalogue.name(), song.licence), false),
    };
    ui.c.text(&line, Rect::new(x, area.y + 22.0, text_w, 18.0), &TextStyle::body().color(if warns { palette::ORANGE } else { palette::TEXT_DIM }));
    seek_bar(ui, st, p, Rect::new(x, area.y + 48.0, text_w, 4.0));
    transport(ui, st, area);
}

fn discover_view(ui: &mut Ui, st: &mut AppState, area: Rect) {
    discover_hero(ui, st, area);

    let row = Rect::new(area.x, area.y + HERO + 12.0, area.w, SEARCH_H);
    let asked = match st.player.discover.feed() {
        Some(Feed::Search(q)) => Some(q.clone()),
        _ => None,
    };
    let clear_w = if asked.is_some() || !st.ui.player.discover_query.is_empty() { SEARCH_H + 4.0 } else { 0.0 };
    let field = Rect::new(row.x, row.y, row.w - clear_w, row.h);
    let accent = st.accent;
    let resp = ui.text_input_row(wid("player.discover.search"), field, &mut st.ui.player.discover_query, "Search Audius, then press Enter", 60, accent, Some(Icon::Search));
    if resp.submitted {
        let q = st.ui.player.discover_query.trim().to_string();
        if !q.is_empty() {
            st.ui.player.liked = false;
            st.ui.player.discover_scroll = 0.0;
            send(st, PlayerCmd::Discover(Feed::Search(q)));
        }
    }
    let clear = clear_w > 0.0 && round(ui, wid("player.discover.clear"), Point::new(row.right() - SEARCH_H / 2.0, row.center().y), SEARCH_H - 4.0, Icon::Close, 12.0, palette::TEXT_DIM);
    if clear || resp.cancelled {
        st.ui.player.discover_query.clear();
        st.ui.player.discover_scroll = 0.0;
        if asked.is_some() {
            send(st, PlayerCmd::Discover(Feed::Trending(st.store.player.genre)));
        }
    }

    let chips_y = area.y + CHIPS_Y;
    let liked = st.ui.player.liked;
    if let (Some(q), false) = (&asked, liked) {
        let title = match &st.player.discover {
            Discover::Loading(_) => format!("Searching for \u{201c}{q}\u{201d}\u{2026}"),
            Discover::Shown(_, l) => format!("{} for \u{201c}{q}\u{201d}", count(l.len(), "song")),
            _ => format!("\u{201c}{q}\u{201d}"),
        };
        ui.c.text(&title, Rect::new(area.x + 2.0, chips_y, area.w - 4.0, PILL_SMALL), &TextStyle::footnote().weight(Weight::Semibold).color(palette::TEXT_DIM));
    } else {
        let labels: Vec<&str> = std::iter::once("Liked").chain(GENRES.iter().map(|g| g.0)).collect();
        let on = if liked { 0 } else { st.store.player.genre + 1 };
        if let Some(i) = chips(ui, st.accent, "player.genre", Rect::new(area.x, chips_y, area.w, PILL_SMALL), &labels, on) {
            st.ui.player.liked = i == 0;
            st.ui.player.discover_scroll = 0.0;
            if i > 0 {
                send(st, PlayerCmd::Discover(Feed::Trending(i - 1)));
            }
        }
    }

    let list = Rect::new(area.x, area.y + RADIO_LIST_Y, area.w, LIST_H);
    let middle = Rect::new(list.x, list.y + list.h / 2.0 - 10.0, list.w, 20.0);
    let dim = TextStyle::footnote().color(palette::TEXT_DIM).center();
    // Nothing is asked by itself: a button, when there is no list.
    let mut again = None;
    let songs: Vec<Song> = if st.ui.player.liked {
        if st.store.player.liked.is_empty() {
            ui.c.text("No liked songs yet. Press a song\u{2019}s heart.", middle, &dim);
        }
        st.store.player.liked.clone()
    } else {
        match &st.player.discover {
            Discover::Idle => {
                again = Some((Feed::Trending(st.store.player.genre), "Show what\u{2019}s trending", None));
                Vec::new()
            }
            Discover::Loading(_) => {
                ui.c.text("Asking Audius\u{2026}", middle, &dim);
                Vec::new()
            }
            Discover::Failed(f, why) => {
                again = Some((f.clone(), "Try again", Some(why.clone())));
                Vec::new()
            }
            Discover::Shown(_, l) => {
                if l.is_empty() {
                    ui.c.text("Nothing by that name. Try another word.", middle, &dim);
                }
                l.clone()
            }
        }
    };
    if let Some((feed, label, why)) = again {
        if let Some(why) = why {
            ui.c.text(&why, Rect::new(list.x, list.y + 56.0, list.w, 20.0), &dim);
        }
        let w = ui.pill_width(label, false, false);
        let r = Rect::new(list.center().x - w / 2.0, list.y + 88.0, w, crate::ui::PILL_REGULAR);
        if ui.pill(wid("player.discover.show"), r, label, None, PillStyle::Neutral).clicked {
            send(st, PlayerCmd::Discover(feed));
        }
    }
    song_list(ui, st, list, &songs);
    discover_foot(ui, st, area, list.bottom() + 8.0);
}

fn song_list(ui: &mut Ui, st: &mut AppState, list: Rect, songs: &[Song]) {
    let mut scroll = st.ui.player.discover_scroll;
    let rows = visible_rows(ui, list, &mut scroll, songs.len());
    st.ui.player.discover_scroll = scroll;
    let current = st.player.now.as_ref().and_then(|p| p.song()).map(|s| s.id.clone());
    ui.c.clip(list);
    for (i, r) in rows {
        let s = &songs[i];
        let live = reachable(list, r);
        let resp = if live { ui.button(wid_n("player.song", i as u64), shown_part(list, r)) } else { Default::default() };
        let cy = r.center().y;
        let (next_c, like_c, open_c) = (Point::new(r.right() - 24.0, cy), Point::new(r.right() - 56.0, cy), Point::new(r.right() - 88.0, cy));
        let over = ui.hovered(Rect::new(open_c.x - 15.0, cy - 15.0, 94.0, 30.0));
        if resp.hovered {
            ui.c.fill_rrect(r.inset(0.0, 1.0), 10.0, palette::SURFACE);
        }
        let this = current.as_deref() == Some(s.id.as_str());
        cover(ui, st, &s.artwork, Rect::new(r.x + 6.0, r.y + 5.0, 30.0, 30.0));
        let x = r.x + 46.0;
        let w = (open_c.x - 70.0 - x).max(0.0);
        ui.c.text(&s.title, Rect::new(x, r.y + 3.0, w, 18.0), &TextStyle::body().weight(Weight::Semibold).color(if this { st.accent } else { palette::TEXT }));
        let by = if s.licence.is_empty() { s.artist.clone() } else { format!("{} \u{b7} {}", s.artist, s.licence) };
        ui.c.text(&by, Rect::new(x, r.y + 20.0, w, 16.0), &TextStyle::caption().color(palette::TEXT_DIM));
        if s.secs > 0 {
            ui.c.text(&fmt_duration(f64::from(s.secs)), Rect::new(open_c.x - 64.0, r.y + 11.0, 44.0, 18.0), &TextStyle::footnote().tabular().color(palette::TEXT_DIM).right());
        }
        let liked = st.store.player.is_liked(&s.id);
        let heart = if liked { Icon::HeartFill } else { Icon::Heart };
        if live && round(ui, wid_n("player.song.open", i as u64), open_c, 30.0, Icon::Globe, 13.0, palette::TEXT_FAINT) {
            st.cmd(Command::OpenUrl(s.page.clone()));
        } else if live && round(ui, wid_n("player.song.like", i as u64), like_c, 30.0, heart, 14.0, if liked { palette::PINK } else { palette::TEXT_FAINT }) {
            send(st, PlayerCmd::Like(s.clone()));
        } else if live && round(ui, wid_n("player.song.next", i as u64), next_c, 30.0, Icon::Plus, 12.0, palette::TEXT_FAINT) {
            send(st, PlayerCmd::SongNext(s.clone()));
        } else if resp.clicked && !over {
            send(st, PlayerCmd::Song(s.clone(), songs.to_vec()));
        }
    }
    ui.c.unclip();
    scroll_bar(ui, list, st.ui.player.discover_scroll, songs.len());
}

/// The credit, the volume and the playing song's own page.
fn discover_foot(ui: &mut Ui, st: &mut AppState, area: Rect, y: f32) {
    let song = st.player.now.as_ref().and_then(|p| p.song()).map(|s| s.page.clone());
    let label = "Open on Audius";
    let pw = ui.pill_width(label, true, true);
    let page = song.clone().unwrap_or_else(|| "https://audius.co".into());
    if ui.pill(wid("player.discover.open"), Rect::new(area.right() - pw, y, pw, PILL_SMALL), label, Some(Icon::Globe), PillStyle::Utility).clicked {
        st.cmd(Command::OpenUrl(page));
    }
    let mut right = area.right() - pw - 12.0;
    if song.is_some() {
        right -= 150.0;
        let accent = st.accent;
        if let Some(v) = volume(ui, wid("player.discover.volume"), right, y + PILL_SMALL / 2.0, 140.0, st.store.player.volume, accent) {
            send(st, PlayerCmd::Volume(v));
        }
    }
    ui.c.text("Music from Audius", Rect::new(area.x + 2.0, y, (right - 8.0 - area.x).max(0.0), PILL_SMALL), &TextStyle::footnote().color(palette::TEXT_DIM));
}

// ---------------------------------------------------------------- radio

/// The second line under the playing station, and whether it warns.
fn radio_state(st: &AppState) -> Option<(String, bool)> {
    let p = st.player.now.as_ref()?;
    let s = p.station()?;
    Some(match p.phase {
        Phase::Connecting => ("Connecting\u{2026}".into(), false),
        Phase::Playing if !p.live_title.is_empty() => (p.live_title.clone(), false),
        Phase::Playing => (format!("Live \u{b7} {}", s.about), false),
        Phase::Paused => (format!("Paused \u{b7} {}", s.about), false),
        Phase::Offline => ("No internet connection".into(), true),
        Phase::NotAnswering | Phase::Unplayable => ("The station isn\u{2019}t answering".into(), true),
    })
}

fn radio_view(ui: &mut Ui, st: &mut AppState, area: Rect) {
    radio_hero(ui, st, area);

    // Search: sent when Enter is pressed, never as one types.
    let row = Rect::new(area.x, area.y + HERO + 12.0, area.w, SEARCH_H);
    let searched = st.player.search != Search::Idle;
    let clear_w = if searched || !st.ui.player.query.is_empty() { SEARCH_H + 4.0 } else { 0.0 };
    let field = Rect::new(row.x, row.y, row.w - clear_w, row.h);
    let accent = st.accent;
    let resp = ui.text_input_row(wid("player.search"), field, &mut st.ui.player.query, "Search any station, then press Enter", 60, accent, Some(Icon::Search));
    if resp.submitted {
        let q = st.ui.player.query.clone();
        st.ui.player.radio_scroll = 0.0;
        send(st, PlayerCmd::Search(q));
    }
    let clear = clear_w > 0.0 && round(ui, wid("player.search.clear"), Point::new(row.right() - SEARCH_H / 2.0, row.center().y), SEARCH_H - 4.0, Icon::Close, 12.0, palette::TEXT_DIM);
    if clear || resp.cancelled {
        st.ui.player.query.clear();
        st.ui.player.radio_scroll = 0.0;
        send(st, PlayerCmd::ClearSearch);
    }

    let chips_y = area.y + CHIPS_Y;
    let list = Rect::new(area.x, area.y + RADIO_LIST_Y, area.w, LIST_H);
    let chip = st.ui.player.chip;
    let (stations, note) = match &st.player.search {
        Search::Idle => {
            radio_chips(ui, st, Rect::new(area.x, chips_y, area.w, PILL_SMALL));
            let mood = match chip {
                Chip::Mood(m) => Some(m),
                Chip::Favourites => None,
            };
            (st.player.chip(mood, &st.store.player), "No favourites yet. Press a station\u{2019}s star.".to_string())
        }
        other => {
            let (title, stations, note) = match other {
                Search::Searching(q) => (format!("Searching for \u{201c}{q}\u{201d}\u{2026}"), Vec::new(), String::new()),
                Search::Found(q, l) => (format!("{} for \u{201c}{q}\u{201d} \u{b7} radio-browser.info", count(l.len(), "station")), l.clone(), "Nothing by that name. Try another word.".into()),
                Search::Failed(q, e) => (format!("\u{201c}{q}\u{201d}"), Vec::new(), format!("{e}. Press Enter to try again.")),
                Search::Idle => unreachable!(),
            };
            let r = Rect::new(area.x + 2.0, chips_y, area.w - 4.0, PILL_SMALL);
            ui.c.text(&title, r, &TextStyle::footnote().weight(Weight::Semibold).color(palette::TEXT_DIM));
            (stations, note)
        }
    };
    station_list(ui, st, list, stations, &note);
}

fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// A row of chips spread over `row`, one of them lit. The one pressed.
fn chips(ui: &mut Ui, accent: Color, id: &str, row: Rect, labels: &[&str], lit: usize) -> Option<usize> {
    let style = TextStyle::footnote().weight(Weight::Semibold);
    let widths: Vec<f32> = labels.iter().map(|l| ui.c.measure(l, &style, 200.0).0).collect();
    // What the names leave over is shared as the chips' padding.
    let gap = 4.0;
    let pad = ((row.w - widths.iter().sum::<f32>() - gap * (labels.len() - 1) as f32) / labels.len() as f32).clamp(6.0, 26.0);
    let mut at = row.x;
    let mut pressed = None;
    for (i, (label, tw)) in labels.iter().zip(widths).enumerate() {
        let r = Rect::new(at, row.y, (tw + pad).floor(), row.h);
        at += r.w + gap;
        let resp = ui.button(wid_n(id, i as u64), r);
        if i == lit {
            ui.c.fill_rrect(r, r.h / 2.0, accent.with_alpha(0.22));
        } else if resp.hovered {
            ui.c.fill_rrect(r, r.h / 2.0, palette::SURFACE);
        }
        let color = if i == lit { accent } else if resp.hovered { palette::TEXT } else { palette::TEXT_DIM };
        ui.c.text(label, r, &style.color(color).center());
        if resp.clicked {
            pressed = Some(i);
        }
    }
    pressed
}

fn radio_chips(ui: &mut Ui, st: &mut AppState, row: Rect) {
    let all: Vec<Chip> = std::iter::once(Chip::Favourites).chain(Mood::ALL.into_iter().map(Chip::Mood)).collect();
    let labels: Vec<&str> = std::iter::once("Favourites").chain(Mood::ALL.into_iter().map(Mood::label)).collect();
    let lit = all.iter().position(|c| *c == st.ui.player.chip).unwrap_or(0);
    if let Some(i) = chips(ui, st.accent, "player.chip", row, &labels, lit) {
        st.ui.player.chip = all[i];
        st.ui.player.radio_scroll = 0.0;
    }
}

fn radio_hero(ui: &mut Ui, st: &mut AppState, area: Rect) {
    // The station on air, or the last one, ready to be taken up again.
    let on_air = st.player.now.as_ref().and_then(|p| p.station().cloned());
    let shown = on_air.clone().or_else(|| st.store.player.last_station.clone());
    let tile = Rect::new(area.x, area.y, HERO, HERO);
    let color = shown.as_ref().map_or(st.accent, |s| station_color(s, st.ui.player.chip));
    art(ui, tile, color, Icon::Radio);

    let x = tile.right() + 16.0;
    let controls_w = 160.0;
    let text_w = (area.right() - controls_w - 12.0 - x).max(0.0);
    let title = shown.as_ref().map_or("Radio", |s| s.name.as_str());
    ui.c.text(title, Rect::new(x, area.y - 2.0, text_w, 24.0), &TextStyle::new(ts::VALUE).weight(Weight::Semibold));
    let (line, warns) = match (&on_air, &shown) {
        (Some(_), _) => radio_state(st).unwrap_or_default(),
        (None, Some(s)) => (s.about.clone(), false),
        (None, None) => ("Choose a station. Nothing loads until you do.".into(), false),
    };
    let w = if shown.is_some() { text_w } else { area.right() - x };
    ui.c.text(&line, Rect::new(x, area.y + 23.0, w, 18.0), &TextStyle::body().color(if warns { palette::ORANGE } else { palette::TEXT_DIM }));

    let Some(s) = shown else { return };
    if let Some(v) = volume(ui, wid("player.radio.volume"), x, area.y + 56.0, 150.0, st.store.player.volume, st.accent) {
        send(st, PlayerCmd::Volume(v));
    }
    let cy = area.y + HERO / 2.0;
    let cx = area.right() - 60.0;
    let fav = st.store.player.is_favourite(&s.id);
    let star = if fav { Icon::StarFill } else { Icon::Star };
    if round(ui, wid("player.radio.star"), Point::new(cx - 88.0, cy), 30.0, star, 16.0, if fav { palette::YELLOW } else { palette::TEXT_DIM }) {
        send(st, PlayerCmd::Favourite(s.clone()));
    }
    let playing = on_air.is_some() && st.player.playing();
    if round(ui, wid("player.radio.prev"), Point::new(cx - 45.0, cy), 34.0, Icon::Prev, 18.0, palette::TEXT) && on_air.is_some() {
        send(st, PlayerCmd::Prev);
    }
    if disc(ui, wid("player.radio.play"), Point::new(cx, cy), playing) {
        send(st, PlayerCmd::Toggle);
    }
    if round(ui, wid("player.radio.next"), Point::new(cx + 43.0, cy), 34.0, Icon::Next, 18.0, palette::TEXT) && on_air.is_some() {
        send(st, PlayerCmd::Next);
    }
}

/// The rows of a list that are in sight, with each row's rectangle; scrolls by
/// wheel and finger.
fn visible_rows(ui: &mut Ui, list: Rect, scroll: &mut f32, n: usize) -> Vec<(usize, Rect)> {
    let max = (n as f32 * ROW_H - list.h).max(0.0);
    *scroll = ui.scroll(list, *scroll, max, ROW_H);
    let first = (*scroll / ROW_H).floor() as usize;
    (first..n)
        .map(|i| (i, Rect::new(list.x, list.y + i as f32 * ROW_H - *scroll, list.w, ROW_H)))
        .take_while(|(_, r)| r.y < list.bottom() - 0.5)
        .collect()
}

/// Can a press at this row's middle reach it, or is it scrolled out of sight?
fn reachable(list: Rect, row: Rect) -> bool {
    row.center().y > list.y && row.center().y < list.bottom()
}

/// The row's click area: what of it shows.
fn shown_part(list: Rect, row: Rect) -> Rect {
    let y = row.y.max(list.y);
    Rect::new(row.x, y, row.w, (row.bottom().min(list.bottom()) - y).max(0.0))
}

fn scroll_bar(ui: &mut Ui, list: Rect, scroll: f32, n: usize) {
    let all = n as f32 * ROW_H;
    if all <= list.h {
        return;
    }
    let h = (list.h * list.h / all).max(24.0);
    let y = list.y + (list.h - h) * scroll / (all - list.h);
    ui.c.fill_rrect(Rect::new(list.right() - 3.0, y, 3.0, h), 1.5, palette::TRACK);
}

fn station_list(ui: &mut Ui, st: &mut AppState, list: Rect, stations: Vec<Station>, note: &str) {
    if stations.is_empty() {
        ui.c.text(note, Rect::new(list.x, list.y + list.h / 2.0 - 10.0, list.w, 20.0), &TextStyle::footnote().color(palette::TEXT_DIM).center());
        return;
    }
    let mut scroll = st.ui.player.radio_scroll;
    let rows = visible_rows(ui, list, &mut scroll, stations.len());
    st.ui.player.radio_scroll = scroll;
    let on_air = st.player.now.as_ref().and_then(|p| p.station()).map(|s| s.id.clone());
    ui.c.clip(list);
    for (i, r) in rows {
        let s = &stations[i];
        let live = reachable(list, r);
        let resp = if live { ui.button(wid_n("player.station", i as u64), shown_part(list, r)) } else { Default::default() };
        let star_c = Point::new(r.right() - 24.0, r.center().y);
        let over_star = ui.hovered(Rect::from_center(star_c, 30.0, 30.0));
        if resp.hovered {
            ui.c.fill_rrect(r.inset(0.0, 1.0), 10.0, palette::SURFACE);
        }
        let this = on_air.as_deref() == Some(s.id.as_str());
        let color = station_color(s, st.ui.player.chip);
        let tile = Rect::new(r.x + 6.0, r.y + 5.0, 30.0, 30.0);
        if this && st.player.playing() {
            art(ui, tile, color, Icon::Volume);
        } else {
            let letter: String = s.name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect()).unwrap_or_default();
            ui.c.fill_rrect(tile, 7.0, color.with_alpha(0.24));
            ui.c.text(&letter, tile, &TextStyle::body().weight(Weight::Semibold).color(color).center());
        }
        let x = tile.right() + 10.0;
        let w = (star_c.x - 24.0 - x).max(0.0);
        ui.c.text(&s.name, Rect::new(x, r.y + 3.0, w, 18.0), &TextStyle::body().weight(Weight::Semibold).color(if this { st.accent } else { palette::TEXT }));
        ui.c.text(&s.about, Rect::new(x, r.y + 20.0, w, 16.0), &TextStyle::caption().color(palette::TEXT_DIM));
        let fav = st.store.player.is_favourite(&s.id);
        let star = if fav { Icon::StarFill } else { Icon::Star };
        let star_click = live && round(ui, wid_n("player.station.star", i as u64), star_c, 30.0, star, 14.0, if fav { palette::YELLOW } else { palette::TEXT_FAINT });
        if star_click {
            send(st, PlayerCmd::Favourite(s.clone()));
        } else if resp.clicked && !over_star {
            send(st, PlayerCmd::Station(s.clone(), stations.clone()));
        }
    }
    ui.c.unclip();
    scroll_bar(ui, list, st.ui.player.radio_scroll, stations.len());
}

// ---------------------------------------------------------------- sounds

fn sound_icon(s: Sound) -> Icon {
    match s {
        Sound::Rain => Icon::Rain,
        Sound::Storm => Icon::Storm,
        Sound::Sea => Icon::Sea,
        Sound::Wind => Icon::Wind,
        Sound::Forest => Icon::Tree,
        Sound::Night => Icon::Crickets,
        Sound::Fire => Icon::Flame,
        Sound::Fan => Icon::Fan,
        Sound::Brown => Icon::BrownNoise,
        Sound::White => Icon::WhiteNoise,
    }
}

fn sounds_view(ui: &mut Ui, st: &mut AppState, area: Rect) {
    let on = st.player.sounds_on;
    let playing: Vec<&str> = Sound::ALL.iter().filter(|s| on[s.index()]).map(|s| s.label()).collect();
    let line = if playing.is_empty() { "Mix any of them. They play over music and radio.".to_string() } else { playing.join(", ") };
    ui.c.text("Sounds", Rect::new(area.x, area.y - 2.0, area.w, 24.0), &TextStyle::new(ts::VALUE).weight(Weight::Semibold));
    ui.c.text(&line, Rect::new(area.x, area.y + 22.0, area.w - 90.0, 18.0), &TextStyle::body().color(palette::TEXT_DIM));
    if !playing.is_empty() {
        let w = ui.pill_width("Stop", true, true);
        let r = Rect::new(area.right() - w, area.y + 6.0, w, PILL_SMALL);
        if ui.pill(wid("player.sounds.stop"), r, "Stop", Some(Icon::Stop), PillStyle::Neutral).clicked {
            send(st, PlayerCmd::SoundsOff);
        }
    }

    const COLS: usize = COUNT / 2;
    let tw = (area.w - TILE_GAP * (COLS - 1) as f32) / COLS as f32;
    let accent = st.accent;
    for s in Sound::ALL {
        let i = s.index();
        let r = Rect::new(area.x + (i % COLS) as f32 * (tw + TILE_GAP), area.y + HEAD_H + (i / COLS) as f32 * (TILE_H + TILE_GAP), tw, TILE_H);
        let resp = ui.button(wid_n("player.sound", i as u64), r);
        let fill = if on[i] { accent.with_alpha(if resp.hovered { 0.30 } else { 0.24 }) } else if resp.hovered { palette::SURFACE_HOVER } else { palette::SURFACE };
        ui.c.fill_rrect(r, 14.0, fill);
        let color = if on[i] { palette::TEXT } else { palette::TEXT_DIM };
        let lift = if on[i] { 0.0 } else { 6.0 };
        ui.c.icon(sound_icon(s), Rect::new(r.center().x - 11.0, r.y + 10.0 + lift, 22.0, 22.0), if on[i] { accent } else { color });
        ui.c.text(s.label(), Rect::new(r.x + 2.0, r.y + 36.0 + lift, r.w - 4.0, 16.0), &TextStyle::footnote().weight(Weight::Semibold).color(color).center());
        if on[i] {
            let level = st.store.player.level(s);
            if let Some(v) = slider(ui, wid_n("player.level", i as u64), Rect::new(r.x + 14.0, r.y + 61.0, r.w - 28.0, 4.0), level, accent) {
                send(st, PlayerCmd::Level(s, v));
            }
        }
        // A click on the slider isn't a click on the tile.
        let on_slider = on[i] && ui.input.mouse.is_some_and(|m| m.y > r.y + 53.0);
        if resp.clicked && !on_slider {
            send(st, PlayerCmd::Sound(s));
        }
    }

    // Scenes: one press.
    let names: Vec<&str> = SCENES.iter().map(|s| s.name).collect();
    let lit = SCENES.iter().position(|scene| Sound::ALL.iter().all(|s| on[s.index()] == scene.parts.iter().any(|(p, _)| p == s)));
    if let Some(i) = chips(ui, accent, "player.scene", Rect::new(area.x, area.y + SCENES_Y, area.w, PILL_SMALL), &names, lit.unwrap_or(usize::MAX)) {
        send(st, PlayerCmd::Scene(i));
    }

    // Master volume and the sleep timer.
    let cy = area.y + FOOT_Y + PILL_SMALL / 2.0;
    let choices = [15u32, 30, 60];
    let widths: Vec<f32> = choices.iter().map(|m| ui.pill_width(&format!("{m} min"), false, true)).collect();
    let mut x = area.right() - widths.iter().sum::<f32>() - 4.0 * 2.0;
    // The volume takes what the timer leaves, up to its usual width.
    const LABEL_W: f32 = 104.0;
    let volume_w = (x - area.x - LABEL_W - 16.0).clamp(80.0, 190.0);
    if let Some(v) = volume(ui, wid("player.master"), area.x, cy, volume_w, st.store.player.master, accent) {
        send(st, PlayerCmd::Master(v));
    }
    let left = st.player.sleep_until.map(|u| ((u - st.now).max(0.0) / 60.0).ceil() as u32);
    let label = match left {
        Some(m) => format!("Stops in {m} min"),
        None => "Sleep timer".into(),
    };
    ui.c.text(&label, Rect::new(x - LABEL_W - 10.0, cy - 9.0, LABEL_W, 18.0), &TextStyle::footnote().color(if left.is_some() { accent } else { palette::TEXT_DIM }).right());
    // The one pressed last is lit while it runs; pressed again it goes off.
    let lit = left.map(|m| choices.into_iter().find(|c| *c >= m).unwrap_or(60));
    for (m, w) in choices.into_iter().zip(widths) {
        let r = Rect::new(x, area.y + FOOT_Y, w, PILL_SMALL);
        x += w + 4.0;
        let is = lit == Some(m);
        let style = if is { PillStyle::Primary(accent) } else { PillStyle::Utility };
        let can = st.player.sounds_playing() > 0 || st.player.playing();
        if ui.pill(wid_n("player.sleep", u64::from(m)), r, &format!("{m} min"), None, style).clicked && can {
            send(st, PlayerCmd::Sleep((!is).then_some(m)));
        }
    }
}

// ---------------------------------------------------------------- my music

fn empty_library(st: &AppState) -> bool {
    st.store.player.music_folder.is_empty() && st.store.player.dropped.is_empty()
}

fn mine_view(ui: &mut Ui, st: &mut AppState, area: Rect) {
    if empty_library(st) {
        mine_empty(ui, st, area);
    } else {
        mine_hero(ui, st, area);
        mine_list(ui, st, area);
    }
    if st.drag_hover {
        let r = Rect::new(area.x, area.y, area.w, area.h);
        ui.c.fill_rrect(r, 16.0, Color::black(0.82));
        ui.c.stroke_rrect(r.inset(1.0, 1.0), 16.0, st.accent, 1.5);
        ui.c.text("Drop music to add it here", r, &TextStyle::headline().center());
    }
}

fn mine_empty(ui: &mut Ui, st: &mut AppState, area: Rect) {
    let top = Rect::new(area.x, area.y, area.w, 104.0);
    super::empty_state(ui, top, Icon::Music, "Your music", "Pick a folder, or drop files on this page");
    let (a, b) = ("Use my Music folder", "Choose folder\u{2026}");
    let (wa, wb) = (ui.pill_width(a, false, false), ui.pill_width(b, true, false));
    let mut x = area.center().x - (wa + wb + PILL_GAP) / 2.0;
    let y = area.y + 122.0;
    let h = crate::ui::PILL_REGULAR;
    if ui.pill(wid("player.mine.music"), Rect::new(x, y, wa, h), a, None, PillStyle::Primary(st.accent)).clicked {
        send(st, PlayerCmd::MusicFolder);
    }
    x += wa + PILL_GAP;
    if ui.pill(wid("player.mine.pick"), Rect::new(x, y, wb, h), b, Some(Icon::Folder), PillStyle::Neutral).clicked {
        send(st, PlayerCmd::PickFolder);
    }
}

/// The file's cover, from Windows' thumbnails, or a tile with a note.
fn cover(ui: &mut Ui, st: &mut AppState, path: &str, r: Rect) {
    match st.shelf_thumbs.get(path) {
        Some(Some(img)) => ui.c.image(img, r, r.w * 0.18),
        known => {
            if known.is_none() && !path.is_empty() && !ui.preview {
                st.cmd(Command::LoadThumb(path.to_string()));
            }
            art(ui, r, st.accent, Icon::Music);
        }
    }
}

fn mine_hero(ui: &mut Ui, st: &mut AppState, area: Rect) {
    let now = st.player.now.as_ref().filter(|p| matches!(p.source, Source::File(_))).cloned();
    let tile = Rect::new(area.x, area.y, HERO, HERO);
    let x = tile.right() + 16.0;
    let accent = st.accent;
    let Some(p) = now else {
        art(ui, tile, accent, Icon::Music);
        ui.c.text("My music", Rect::new(x, area.y + 10.0, area.right() - x, 24.0), &TextStyle::new(ts::VALUE).weight(Weight::Semibold));
        ui.c.text("Pick a song below", Rect::new(x, area.y + 36.0, area.right() - x, 18.0), &TextStyle::body().color(palette::TEXT_DIM));
        return;
    };
    let Some(t) = p.track().cloned() else { return };
    cover(ui, st, &t.path, tile);
    let text_w = (area.right() - TRANSPORT_W - 14.0 - x).max(0.0);
    ui.c.text(&t.title, Rect::new(x, area.y - 2.0, text_w, 24.0), &TextStyle::new(ts::VALUE).weight(Weight::Semibold));
    let (line, warns) = match p.phase {
        Phase::Unplayable => ("Windows can\u{2019}t play this file".to_string(), true),
        _ => (t.artist.clone(), false),
    };
    ui.c.text(&line, Rect::new(x, area.y + 22.0, text_w, 18.0), &TextStyle::body().color(if warns { palette::ORANGE } else { palette::TEXT_DIM }));

    seek_bar(ui, st, &p, Rect::new(x, area.y + 48.0, text_w, 4.0));
    transport(ui, st, area);
}

fn mine_list(ui: &mut Ui, st: &mut AppState, area: Rect) {
    let row = Rect::new(area.x, area.y + HERO + 14.0, area.w, SEARCH_H);
    let accent = st.accent;
    let resp = ui.text_input_row(wid("player.mine.find"), row, &mut st.ui.player.find, "Search your music", 60, accent, Some(Icon::Search));
    if resp.changed {
        st.ui.player.mine_scroll = 0.0;
    }
    if resp.cancelled {
        st.ui.player.find.clear();
    }
    let tracks: Vec<Track> = st.player.listing(&st.store.player, &st.ui.player.find);
    let list = Rect::new(area.x, area.y + MINE_LIST_Y, area.w, LIST_H);
    if tracks.is_empty() {
        let note = if st.player.scanning {
            "Reading the folder\u{2026}"
        } else if !st.ui.player.find.is_empty() {
            "No song matches that"
        } else {
            "No music files in this folder"
        };
        ui.c.text(note, Rect::new(list.x, list.y + list.h / 2.0 - 10.0, list.w, 20.0), &TextStyle::footnote().color(palette::TEXT_DIM).center());
    }
    let mut scroll = st.ui.player.mine_scroll;
    let rows = visible_rows(ui, list, &mut scroll, tracks.len());
    st.ui.player.mine_scroll = scroll;
    let current = st.player.now.as_ref().and_then(|p| p.track()).map(|t| t.path.clone());
    ui.c.clip(list);
    for (i, r) in rows {
        let t = &tracks[i];
        let live = reachable(list, r);
        let resp = if live { ui.button(wid_n("player.track", i as u64), shown_part(list, r)) } else { Default::default() };
        let add_c = Point::new(r.right() - 24.0, r.center().y);
        let over_add = ui.hovered(Rect::from_center(add_c, 30.0, 30.0));
        if resp.hovered {
            ui.c.fill_rrect(r.inset(0.0, 1.0), 10.0, palette::SURFACE);
        }
        let this = current.as_deref() == Some(t.path.as_str());
        cover(ui, st, &t.path, Rect::new(r.x + 6.0, r.y + 5.0, 30.0, 30.0));
        let x = r.x + 46.0;
        let w = (add_c.x - 70.0 - x).max(0.0);
        let title = Rect::new(x, r.y + if t.artist.is_empty() { 11.0 } else { 3.0 }, w, 18.0);
        ui.c.text(&t.title, title, &TextStyle::body().weight(Weight::Semibold).color(if this { accent } else { palette::TEXT }));
        ui.c.text(&t.artist, Rect::new(x, r.y + 20.0, w, 16.0), &TextStyle::caption().color(palette::TEXT_DIM));
        if t.secs > 0 {
            ui.c.text(&fmt_duration(f64::from(t.secs)), Rect::new(add_c.x - 66.0, r.y + 11.0, 44.0, 18.0), &TextStyle::footnote().tabular().color(palette::TEXT_DIM).right());
        }
        // "+": play it next.
        let add = live && round(ui, wid_n("player.track.next", i as u64), add_c, 30.0, Icon::Plus, 12.0, palette::TEXT_FAINT);
        if add {
            send(st, PlayerCmd::PlayNext(t.path.clone()));
        } else if resp.clicked && !over_add {
            send(st, PlayerCmd::Track(t.path.clone(), tracks.iter().map(|t| t.path.clone()).collect()));
        }
    }
    ui.c.unclip();
    scroll_bar(ui, list, st.ui.player.mine_scroll, tracks.len());

    // The foot: how much there is, its volume, and the folder.
    let y = list.bottom() + 8.0;
    let cy = y + PILL_SMALL / 2.0;
    let pick = "Folder\u{2026}";
    let pw = ui.pill_width(pick, true, true);
    if ui.pill(wid("player.mine.pick"), Rect::new(area.right() - pw, y, pw, PILL_SMALL), pick, Some(Icon::Folder), PillStyle::Utility).clicked {
        send(st, PlayerCmd::PickFolder);
    }
    let again = Point::new(area.right() - pw - 20.0, cy);
    if round(ui, wid("player.mine.rescan"), again, PILL_SMALL, Icon::Reset, 14.0, palette::TEXT_DIM) {
        send(st, PlayerCmd::Rescan);
    }
    if let Some(v) = volume(ui, wid("player.mine.volume"), again.x - 184.0, cy, 150.0, st.store.player.volume, accent) {
        send(st, PlayerCmd::Volume(v));
    }
    let folder = st.store.player.music_folder.rsplit(['\\', '/']).find(|s| !s.is_empty()).unwrap_or("Dropped files");
    let songs = if st.player.scanning { "reading\u{2026}".to_string() } else { count(st.player.listing(&st.store.player, "").len(), "song") };
    ui.c.text(&format!("{folder} \u{b7} {songs}"), Rect::new(area.x + 2.0, y, (again.x - 196.0 - area.x).max(0.0), PILL_SMALL), &TextStyle::footnote().color(palette::TEXT_DIM));
}

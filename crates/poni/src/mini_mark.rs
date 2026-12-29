//! Mini notices on the closed island (`Mode::Mini`): an icon, a bold word and
//! a dimmer one for about two seconds, then what rested there comes back.
//! `services::mini` finds out what happened, `poni_core::mini` decides which
//! one shows.
//!
//! The island only widens: its height stays what it was. The icon pops in
//! once, for less than half a second; with Windows' animations off nothing
//! moves. Then no frame is drawn until the notice's end.

use crate::activities::{self, Mode};
use crate::gfx::{scale_about, TextStyle, Weight};
use crate::icons::Icon;
use crate::island::Geom;
use crate::pill::notice::guess;
use crate::state::AppState;
use crate::ui::Ui;
use poni_core::geom::{clamp01, palette, Color, Point, Rect};
use poni_core::mini::{Copied, Mini, Queue, Room};
use std::cell::RefCell;

const BODY: f32 = crate::gfx::ts::BODY;
/// From an end of the island, the icon, and the room after it.
const INSET: f32 = 14.0;
const ICON: f32 = 16.0;
const APP_ICON: f32 = 18.0;
const GAP: f32 = 7.0;
const WORD_GAP: f32 = 5.0;
/// The arrow between two layouts, and the key around the new one.
const ARROW: f32 = 12.0;
const KEY_H: f32 = 20.0;
const KEY_PAD: f32 = 6.0;
const MAX_W: f32 = 372.0;
/// Everything has come to rest.
const MOVES_S: f64 = 0.4;

/// What the closed island knows of them.
#[derive(Clone, Debug, Default)]
pub struct MiniView {
    queue: Queue,
    /// Nothing moves (`App::sync_mini`).
    pub still: bool,
}

impl MiniView {
    pub fn push(&mut self, m: Mini, now: f64) {
        self.queue.push(m, now);
    }

    pub fn tick(&mut self, now: f64, room: Room) {
        self.queue.tick(now, room);
    }

    /// One has the island.
    pub fn showing(&self) -> bool {
        self.queue.showing()
    }

    pub fn clear(&mut self) {
        self.queue.clear();
    }

    fn card(&self) -> Option<&Mini> {
        self.queue.card().map(|c| &c.mini)
    }
}

thread_local! {
    /// The width of the one on screen, by its words: `geom` has no canvas to
    /// measure with, so `draw` leaves it here.
    static FIT: RefCell<(String, f32)> = const { RefCell::new((String::new(), 0.0)) };
}

/// Its end.
pub fn next_wake(m: &Mode, st: &AppState) -> Option<f64> {
    (*m == Mode::Mini).then(|| st.mini.queue.next_wake())?
}

/// Its picture, and the picture's colour.
fn icon(m: &Mini) -> Option<(Icon, Color)> {
    Some(match m {
        Mini::Copied(Copied::Text) => (Icon::Copy, palette::BLUE),
        Mini::Copied(Copied::Link) => (Icon::Link, palette::BLUE),
        Mini::Copied(Copied::Picture) => (Icon::Picture, palette::BLUE),
        Mini::Copied(Copied::Files(_)) => (Icon::File, palette::BLUE),
        // Until its own icon has been read.
        Mini::Opened { .. } => (Icon::AppWindow, palette::TEXT),
        Mini::Screenshot => (Icon::Area, palette::PURPLE),
        Mini::Downloaded { .. } => (Icon::Download, palette::GREEN),
        Mini::Usb => (Icon::Usb, palette::ORANGE),
        Mini::Caps(on) => (Icon::CapsLock, if *on { palette::GREEN } else { palette::TEXT_DIM }),
        Mini::Layout { .. } => return None,
    })
}

fn bold() -> TextStyle {
    TextStyle::body().weight(Weight::Semibold)
}

/// The width of all but the words.
fn rest_w(m: &Mini) -> f32 {
    2.0 * INSET
        + match m {
            Mini::Layout { .. } => GAP + ARROW + GAP + 2.0 * KEY_PAD,
            Mini::Opened { .. } => APP_ICON + GAP + WORD_GAP,
            _ => ICON + GAP + WORD_GAP,
        }
}

fn even(w: f32) -> f32 {
    ((w / 2.0).ceil() * 2.0).min(MAX_W)
}

fn key(words: &(String, String)) -> String {
    format!("{}\n{}", words.0, words.1)
}

/// The resting island's own height and corners, and at least its width.
pub fn geom(st: &AppState) -> Geom {
    let rest = activities::geom(&activities::resting_mode(st), st);
    // (Under the Hidden look there is only a strip.)
    let there = rest.h >= 26.0;
    let (h, r) = match (there, crate::pill::on(st.settings.theme)) {
        (true, _) => (rest.h, rest.r),
        (false, true) => (32.0, 16.0),
        (false, false) => (30.0, 14.0),
    };
    let w = st.mini.card().map_or(200.0, |m| {
        let words = m.words();
        FIT.with_borrow(|(k, fit)| if *k == key(&words) { *fit } else { even(rest_w(m) + guess(&words.0, BODY) + guess(&words.1, BODY)) })
    });
    Geom::new(if there { w.max(rest.w) } else { w }, h, r)
}

pub fn draw(ui: &mut Ui, st: &AppState, body: Rect) {
    let Some(card) = st.mini.queue.card() else { return };
    let (m, t) = (&card.mini, st.now - card.at);
    let still = st.mini.still || t >= MOVES_S;
    if !still {
        ui.request_anim();
    }
    let k = |over: f64| if still { 1.0 } else { clamp01((t / over) as f32) };
    let words = m.words();
    let dim = TextStyle::body().color(palette::TEXT_DIM);
    let (first, second) = if matches!(m, Mini::Layout { .. }) { (dim, bold()) } else { (bold(), dim) };
    let first_w = ui.c.measure(&words.0, &first, 400.0).0.ceil();
    let second_w = ui.c.measure(&words.1, &second, 400.0).0.ceil();
    let full = rest_w(m) + first_w + second_w;
    if FIT.with_borrow(|f| f.0 != key(&words)) {
        FIT.set((key(&words), even(full)));
        ui.request_repaint();
    }
    // Wider than the island may be: the second word ends in "…".
    let second_w = second_w - (full - MAX_W).max(0.0);

    let cy = body.center().y;
    let mut x = body.center().x - full.min(MAX_W) / 2.0 + INSET;
    let prev = ui.c.alpha();
    ui.c.set_alpha(prev * k(0.16));
    if let Some((shape, color)) = icon(m) {
        let size = if matches!(m, Mini::Opened { .. }) { APP_ICON } else { ICON };
        let at = Rect::new(x, cy - size / 2.0, size, size);
        // A little past its size and back.
        let p = k(MOVES_S) - 1.0;
        let pop = 0.5 + 0.5 * (1.0 + 2.9 * p * p * p + 1.9 * p * p);
        let was = ui.c.save_transform();
        ui.c.restore_transform(scale_about(at.center(), pop) * was);
        let own = match m {
            Mini::Opened { path, .. } => st.app_icons.get(path).and_then(Option::as_ref),
            _ => None,
        };
        match own {
            Some(img) => ui.c.image(img, at, 4.0),
            None => ui.c.icon(shape, at, color),
        }
        ui.c.restore_transform(was);
        x += size + GAP;
    }
    let row = |x: f32, w: f32| Rect::new(x, body.y, w, body.h);
    ui.c.text(&words.0, row(x, first_w + 2.0), &first);
    x += first_w;
    if matches!(m, Mini::Layout { .. }) {
        x += GAP;
        // (A line and its head: an icon's arrow is too heavy between words.)
        let (a, b) = (Point::new(x + 1.0, cy), Point::new(x + ARROW - 1.0, cy));
        ui.c.line(a, b, palette::TEXT_DIM, 1.5);
        for dy in [-3.5, 3.5] {
            ui.c.line(Point::new(b.x - 3.5, cy + dy), b, palette::TEXT_DIM, 1.5);
        }
        x += ARROW + GAP;
        let cap = Rect::new(x, cy - KEY_H / 2.0, second_w + 2.0 * KEY_PAD, KEY_H);
        ui.c.stroke_rrect(cap.inset(0.6, 0.6), 5.0, palette::TEXT_DIM, 1.2);
        ui.c.text(&words.1, cap, &second.center());
    } else {
        x += WORD_GAP;
        ui.c.text(&words.1, row(x, second_w + 1.0), &second);
    }
    ui.c.set_alpha(prev);
}

/// Self-test only: `m` on the island, `age` seconds after it came.
pub fn settle(st: &mut AppState, m: Mini, age: f64, still: bool) {
    st.mini = MiniView { queue: Queue::settle(m, st.now, age), still };
}

#[cfg(test)]
mod tests {
    use super::*;
    use poni_core::mini::STAY_S;
    use poni_core::settings::{ClosedSize, IdleStyle, Settings, Theme};
    use poni_core::store::Store;

    fn state(theme: Theme) -> AppState {
        let mut st = AppState::new(Settings::default(), Store::default());
        st.settings.theme = theme;
        st.now = 100.0;
        st
    }

    #[test]
    fn the_island_only_widens() {
        for theme in [Theme::Classic, Theme::Pill, Theme::Glass, Theme::Diorama] {
            for size in [ClosedSize::Compact, ClosedSize::Mac, ClosedSize::Large] {
                let mut st = state(theme);
                st.settings.closed_size = size;
                let rest = activities::geom(&Mode::Idle, &st);
                for m in [Mini::Caps(true), Mini::Usb, Mini::Downloaded { name: "x".repeat(200), count: 1 }] {
                    settle(&mut st, m, 1.0, false);
                    let g = activities::geom(&Mode::Mini, &st);
                    assert_eq!((g.h, g.r), (rest.h, rest.r), "{theme:?} {size:?}");
                    assert!(g.w >= rest.w && g.w <= MAX_W.max(rest.w), "{theme:?} {size:?} {g:?}");
                }
            }
        }
    }

    #[test]
    fn it_shows_from_a_hidden_island_too() {
        let mut st = state(Theme::Classic);
        st.settings.idle_style = IdleStyle::Hidden;
        settle(&mut st, Mini::Usb, 1.0, false);
        for (size, h) in [(ClosedSize::Compact, 30.0), (ClosedSize::Mac, 36.0)] {
            st.settings.closed_size = size;
            assert_eq!(activities::geom(&Mode::Mini, &st).h, h);
        }
    }

    #[test]
    fn it_wakes_the_island_at_its_end_and_gives_way() {
        let mut st = state(Theme::Pill);
        assert_eq!(activities::collapsed_mode(&st), Mode::Idle);
        st.mini.push(Mini::Usb, 100.0);
        st.mini.tick(100.0, Room::Free);
        assert_eq!(activities::collapsed_mode(&st), Mode::Mini);
        assert_eq!(activities::next_wake(&Mode::Mini, &st), Some(100.0 + STAY_S));
        // A volume change comes first.
        st.hud = Some(crate::state::Hud { kind: crate::state::HudKind::Volume { level: 0.5, muted: false }, until: 101.0 });
        assert_ne!(activities::collapsed_mode(&st), Mode::Mini);
        st.hud = None;
        st.now = 100.0 + STAY_S;
        st.mini.tick(st.now, Room::Free);
        assert_eq!(activities::collapsed_mode(&st), Mode::Idle);
        assert_eq!(next_wake(&Mode::Mini, &st), None);
    }
}

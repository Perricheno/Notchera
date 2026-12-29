//! Who is working now, on the closed island: Claude's spark while Claude Code
//! works, OpenAI's mark while Codex does, both when both do
//! (`services::agent_activity` finds out).
//!
//! The marks take a strip at the island's left end and leave the rest to
//! whatever rests there (the clock, a song, a timer, downloads, a
//! recording), which keeps its own layout. Pop-ups, notices, dictation and
//! the readout over games have the island to themselves meanwhile.
//!
//! Working, a mark turns slowly and breathes; waiting for the person, it is
//! still, with a yellow dot; just finished, it has a green tick. The motion
//! is drawn [`FPS`] times a second by one-shot wakes, never by the frame
//! clock, and only while someone can see it ([`AgentView::still`]).

use crate::activities::{Activity, Mode};
use crate::gfx::{scale_about, TextStyle, Weight};
use crate::icons::Icon;
use crate::island::Geom;
use crate::state::AppState;
use crate::ui::{wid, CursorKind, Ui};
use poni_core::agent_activity::{Mark, Marks, State};
use poni_core::geom::{clamp01, lerp, palette, Color, Point, Rect};
use poni_core::settings::{IdleStyle, Theme};
use poni_core::svgpath::Seg;
use windows::Foundation::Numerics::Matrix3x2;

/// The marks as a widget: a click on them opens the AI page.
pub const MARK_ID: &str = "agents.mark";

/// Enough for a 16-DIP mark that turns 3 degrees a step to look even; every
/// frame more is paid for as long as the tools work.
const FPS: f64 = 12.0;
const SIZE: f32 = 16.0;
/// From the island's left end to the first mark (what follows brings its own
/// inset), between two marks, and from a mark to its count.
const INSET: f32 = 10.0;
const BETWEEN: f32 = 7.0;
const COUNT_GAP: f32 = 3.0;
const DIGIT: f32 = 7.0;
/// The strip opens and closes with the island's own resize.
const EASE_S: f64 = 0.22;
/// The tick's pop.
const POP_S: f64 = 0.3;
const CLAUDE: Color = Color::hex(0xD97757);

/// What the closed island knows of the tools.
#[derive(Clone, Debug, Default)]
pub struct AgentView {
    marks: Marks,
    /// Nothing moves: Windows' animations are off, battery saver is on, or
    /// nobody can see it (`App::sync_agents`).
    pub still: bool,
    /// The strip's width when the marks last changed, and when that was.
    from: f32,
    since: f64,
}

impl AgentView {
    pub fn set(&mut self, marks: Marks, now: f64) {
        if marks != self.marks {
            self.from = self.strip(now);
            self.marks = marks;
            self.since = now;
        }
    }

    fn eased(&self, now: f64, over: f64) -> f32 {
        if self.still {
            return 1.0;
        }
        let t = clamp01(((now - self.since) / over) as f32);
        t * t * (3.0 - 2.0 * t)
    }

    /// The strip's width on its way to what the marks need.
    fn strip(&self, now: f64) -> f32 {
        let to = if self.marks.any() { INSET + self.width() } else { 0.0 };
        lerp(self.from, to, self.eased(now, EASE_S))
    }

    fn width(&self) -> f32 {
        let each = |m: Mark| SIZE + if m.count > 1 { COUNT_GAP + DIGIT * shown_count(m).len() as f32 } else { 0.0 };
        match (self.marks.claude, self.marks.codex) {
            (Some(a), Some(b)) => each(a) + BETWEEN + each(b),
            (a, b) => a.or(b).map_or(0.0, each),
        }
    }
}

fn shown_count(m: Mark) -> String {
    m.count.min(99).to_string()
}

/// How the marks sit in what `m` shows.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Place {
    /// In a strip of their own, the rest beside it.
    Strip,
    /// In the middle of an island that shows nothing else.
    Alone,
    /// On Diorama's picture, which fills its island.
    Picture,
}

fn place(m: &Mode, st: &AppState) -> Option<Place> {
    match m {
        Mode::Idle if crate::pill::diorama::shows(st) => Some(Place::Picture),
        Mode::Idle if matches!(st.settings.idle_style, IdleStyle::Hidden | IdleStyle::Minimal) => Some(Place::Alone),
        Mode::Idle => Some(Place::Strip),
        Mode::Activity(a) => match a {
            Activity::Media | Activity::Timer | Activity::MediaTimer | Activity::Download | Activity::Recording | Activity::Meeting => Some(Place::Strip),
            Activity::Game | Activity::Dictation => None,
        },
        // Beside a commit's picture: the tools go on working.
        Mode::Code => Some(Place::Strip),
        _ => None,
    }
}

/// The marks show in `m`.
pub fn shows(m: &Mode, st: &AppState) -> bool {
    st.agents.marks.any() && place(m, st).is_some()
}

/// How wide the marks make the island in `m`.
pub fn strip_w(m: &Mode, st: &AppState) -> f32 {
    if shows(m, st) {
        INSET + st.agents.width()
    } else {
        0.0
    }
}

/// How much of Diorama's picture their capsule takes, with a gap after it.
pub fn on_picture_w(st: &AppState) -> f32 {
    if st.agents.marks.any() {
        st.agents.width() + 10.0 + 6.0
    } else {
        0.0
    }
}

/// `g`, the island's size for `m`, with room for the marks.
pub fn widen(m: &Mode, st: &AppState, g: Geom) -> Geom {
    let Some(place) = place(m, st).filter(|_| st.agents.marks.any()) else { return g };
    let w = st.agents.width();
    match place {
        Place::Strip => Geom { w: g.w + INSET + w, ..g },
        Place::Alone if st.settings.idle_style == IdleStyle::Hidden => {
            let (h, r) = if crate::pill::on(st.settings.theme) { (32.0, 16.0) } else { (30.0, 14.0) };
            Geom::new(w + 2.0 * INSET, h, r)
        }
        Place::Alone => Geom { w: g.w.max(w + 2.0 * INSET), ..g },
        Place::Picture => g,
    }
}

/// What is left of `body` for the rest.
pub fn beside(m: &Mode, st: &AppState, body: Rect) -> Rect {
    if place(m, st) != Some(Place::Strip) {
        return body;
    }
    let w = st.agents.strip(st.now).min(body.w);
    Rect::new(body.x + w, body.y, body.w - w, body.h)
}

/// The island a resting song's `body` is part of: its glow runs along all of it.
pub fn around(st: &AppState, body: Rect) -> Rect {
    let w = st.agents.strip(st.now);
    Rect::new(body.x - w, body.y, body.w + w, body.h)
}

/// The next step of the motion.
pub fn next_wake(m: &Mode, st: &AppState) -> Option<f64> {
    (shows(m, st) && st.agents.marks.working() && !st.agents.still).then(|| ((st.now * FPS).floor() + 1.0) / FPS + 0.001)
}

pub fn draw(ui: &mut Ui, st: &AppState, m: &Mode, body: Rect) {
    let Some(place) = place(m, st) else { return };
    let v = &st.agents;
    if !v.still && st.now - v.since < EASE_S {
        ui.request_anim();
    }
    if !v.marks.any() {
        return;
    }
    let cy = body.center().y;
    let w = v.width();
    let mut x = match place {
        Place::Strip => body.x + INSET,
        Place::Alone => body.center().x - w / 2.0,
        Place::Picture => {
            // A dark capsule of their own, to read on any sky, at the end
            // where the glass ball isn't: by day it rests at the left.
            let left = if crate::pill::diorama::night(st) { body.x + 6.0 } else { body.right() - w - 16.0 };
            let chip = Rect::new(left, cy - 11.0, w + 10.0, 22.0);
            ui.c.unthemed(|c| c.fill_rrect(chip, 11.0, Color::black(0.62)));
            chip.x + 5.0
        }
    };
    let left = match place {
        Place::Picture => x - 5.0,
        _ => body.x,
    };
    // Appearing, they fade in with the strip.
    let alpha = if v.from == 0.0 { v.eased(st.now, EASE_S) } else { 1.0 };
    let prev = ui.c.alpha();
    ui.c.set_alpha(prev * alpha);
    for (mark, icon, color, turn) in [(v.marks.claude, Icon::Claude, CLAUDE, 36.0), (v.marks.codex, Icon::OpenAi, palette::TEXT, 30.0)] {
        let Some(mark) = mark else { continue };
        let c = Point::new(x + SIZE / 2.0, cy);
        one(ui, st, mark, icon, color, turn, c, place == Place::Picture);
        x += SIZE;
        if mark.count > 1 {
            let ts = TextStyle::footnote().weight(Weight::Semibold).tabular();
            let n = shown_count(mark);
            let w = DIGIT * n.len() as f32;
            let r = Rect::new(x + COUNT_GAP - 2.0, body.y, w + 6.0, body.h);
            if place == Place::Picture {
                ui.c.unthemed(|c| c.text(&n, r, &ts));
            } else {
                ui.c.text(&n, r, &ts);
            }
            x += COUNT_GAP + w;
        }
        x += BETWEEN;
    }
    ui.c.set_alpha(prev);
    let right = if place == Place::Alone { body.right() } else { x - BETWEEN + 4.0 };
    ui.interact(wid(MARK_ID), Rect::new(left, body.y, right - left, body.h), CursorKind::Hand);
}

/// One mark centred on `c`; `turn`: its degrees a second at work.
#[allow(clippy::too_many_arguments)]
fn one(ui: &mut Ui, st: &AppState, mark: Mark, icon: Icon, color: Color, turn: f64, c: Point, on_picture: bool) {
    let v = &st.agents;
    let r = Rect::from_center(c, SIZE, SIZE);
    let draw = |ui: &mut Ui, color: Color| {
        if on_picture {
            ui.c.unthemed(|c| c.icon(icon, r, color));
        } else {
            ui.c.icon(icon, r, color);
        }
    };
    match mark.state {
        State::Working if v.still => draw(ui, color),
        State::Working => {
            // Whole steps, so frames drawn for something else (music) don't
            // make it move unevenly.
            let t = (st.now * FPS).floor() / FPS;
            let breath = 0.93 + 0.07 * (t * std::f64::consts::TAU / 1.8).sin() as f32;
            let was = ui.c.save_transform();
            let spin = rotate_about(c, ((t * turn) % 360.0) as f32);
            ui.c.restore_transform(spin * scale_about(c, breath) * was);
            draw(ui, color);
            ui.c.restore_transform(was);
        }
        State::Waiting => {
            draw(ui, color);
            badge(ui, st, Point::new(c.x + 6.5, c.y - 6.0), 3.0, palette::YELLOW);
        }
        State::Finished => {
            draw(ui, color);
            let k = v.eased(st.now, POP_S);
            if k < 1.0 {
                ui.request_anim();
            }
            let at = Point::new(c.x + 5.5, c.y + 5.0);
            badge(ui, st, at, 4.5 * k, palette::GREEN);
            let s = k;
            let tick = [Seg::MoveTo(at.x - 2.0 * s, at.y + 0.2 * s), Seg::LineTo(at.x - 0.6 * s, at.y + 1.6 * s), Seg::LineTo(at.x + 2.0 * s, at.y - 1.4 * s)];
            ui.c.path(&tick, None, Some((palette::ON_ACCENT_DARK, 1.2)));
        }
    }
}

/// A dot on a mark's corner, cut free of it with the island's own ground
/// (glass has none).
fn badge(ui: &mut Ui, st: &AppState, c: Point, r: f32, color: Color) {
    if st.settings.theme != Theme::Glass {
        ui.c.fill_circle(c, r + 1.25, palette::ISLAND);
    }
    ui.c.fill_circle(c, r, color);
}

fn rotate_about(p: Point, degrees: f32) -> Matrix3x2 {
    let (s, c) = degrees.to_radians().sin_cos();
    Matrix3x2 { M11: c, M12: s, M21: -s, M22: c, M31: p.x - p.x * c + p.y * s, M32: p.y - p.x * s - p.y * c }
}

/// Self-test only: hold the marks as they are once every ease is over.
pub fn settle(st: &mut AppState, marks: Marks, still: bool) {
    st.agents = AgentView { marks, still, from: 0.0, since: f64::NEG_INFINITY };
}

#[cfg(test)]
mod tests {
    use super::*;
    use poni_core::settings::Settings;
    use poni_core::store::Store;

    const ONE: Marks = Marks { claude: Some(Mark { state: State::Working, count: 1 }), codex: None };

    fn state(theme: Theme, marks: Marks) -> AppState {
        let mut st = AppState::new(Settings::default(), Store::default());
        st.settings.theme = theme;
        st.now = 100.0;
        settle(&mut st, marks, false);
        st
    }

    #[test]
    fn the_strip_is_added_to_what_rests_and_taken_from_its_body() {
        for theme in [Theme::Classic, Theme::Pill, Theme::Glass] {
            let bare = crate::activities::geom(&Mode::Idle, &state(theme, Marks::default()));
            let st = state(theme, ONE);
            let g = widen(&Mode::Idle, &st, bare);
            assert_eq!(g.w, bare.w + INSET + SIZE, "{theme:?}");
            assert_eq!(beside(&Mode::Idle, &st, Rect::new(0.0, 0.0, g.w, g.h)), Rect::new(INSET + SIZE, 0.0, bare.w, g.h));
        }
    }

    #[test]
    fn pop_ups_games_and_the_open_island_are_left_alone() {
        use crate::activities::HudTag;
        let st = state(Theme::Pill, ONE);
        for m in [Mode::Notice, Mode::Hud(HudTag::Volume), Mode::Activity(Activity::Game), Mode::Activity(Activity::Dictation), Mode::Aside, Mode::Expanded(crate::pages::PageKind::Ai)] {
            assert!(!shows(&m, &st) && next_wake(&m, &st).is_none(), "{m:?}");
            let g = Geom::new(200.0, 32.0, 16.0);
            assert_eq!(widen(&m, &st, g), g, "{m:?}");
        }
    }

    #[test]
    fn it_moves_only_while_something_works_and_someone_looks() {
        let mut st = state(Theme::Pill, ONE);
        let next = next_wake(&Mode::Idle, &st).unwrap();
        assert!(next > st.now && next - st.now <= 1.0 / FPS + 0.002);
        st.agents.still = true;
        assert_eq!(next_wake(&Mode::Idle, &st), None);
        for s in [State::Waiting, State::Finished] {
            let st = state(Theme::Pill, Marks { claude: None, codex: Some(Mark { state: s, count: 1 }) });
            assert_eq!(next_wake(&Mode::Idle, &st), None, "{s:?}");
        }
    }

    #[test]
    fn a_hidden_island_shows_the_marks_alone() {
        let mut st = state(Theme::Pill, ONE);
        st.settings.idle_style = IdleStyle::Hidden;
        assert_eq!(crate::activities::geom(&Mode::Idle, &st), Geom::new(36.0, 32.0, 16.0));
        settle(&mut st, Marks::default(), false);
        assert!(crate::activities::geom(&Mode::Idle, &st).h < 8.0);
    }

    #[test]
    fn the_strip_eases_from_where_it_was() {
        let mut st = state(Theme::Pill, Marks::default());
        st.agents.set(ONE, 100.0);
        assert_eq!(st.agents.strip(100.0), 0.0);
        assert_eq!(st.agents.strip(101.0), INSET + SIZE);
        st.agents.set(Marks::default(), 101.0);
        assert_eq!(st.agents.strip(101.0), INSET + SIZE);
        assert_eq!(st.agents.strip(102.0), 0.0);
    }
}

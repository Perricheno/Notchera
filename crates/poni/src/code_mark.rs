//! Code today on the closed island (`services::code_today` finds it out):
//!
//! - the day's counter, resting at the island's right end beside whatever
//!   else is there: commits, pushes, pulls, lines added and removed. It is
//!   shorter where a sung line needs the room, and away while all is zero;
//! - a picture of its own (`Mode::Code`) for each commit, push and pull, for
//!   a moment. They wait for their turn: none is dropped.
//!
//! Everything moves once, when it changes, for less than a second. Then it is
//! still, and no frame is drawn. With Windows' animations off it is still
//! from the start.

use crate::activities::{Activity, Mode};
use crate::gfx::{scale_about, Canvas, TextStyle, Weight};
use crate::icons::Icon;
use crate::island::Geom;
use crate::pill::notice::guess;
use crate::services::code_today::{Followed, Report};
use crate::state::AppState;
use crate::ui::Ui;
use poni_core::code_today::{News, Queue, Today, What};
use poni_core::geom::{clamp01, lerp, palette, Color, Point, Rect};
use poni_core::settings::IdleStyle;
use std::cell::{Cell, RefCell};

/// The counter: from the island's right end to the last number, from an icon
/// to its number, between two of them, and between the lines' two numbers.
const INSET: f32 = 13.0;
const ICON: f32 = 13.0;
const ICON_GAP: f32 = 3.0;
const BETWEEN: f32 = 9.0;
const LINES_GAP: f32 = 6.0;
/// Its text, and a picture's.
const SMALL: f32 = crate::gfx::ts::FOOTNOTE;
const BODY: f32 = crate::gfx::ts::BODY;
/// The strip opens and closes with the island's own resize.
const EASE_S: f64 = 0.22;
/// A number rolls this long, and each digit starts this much after the last.
const ROLL_S: f64 = 0.62;
const STAGGER_S: f64 = 0.05;

/// A picture stays this long, or shorter when more are waiting.
const CARD_S: f64 = 2.6;
const CARD_BUSY_S: f64 = 1.8;
/// Interrupted before this, it was hardly seen: it comes again.
const SEEN_S: f64 = 1.2;
/// Everything in it has come to rest.
const CARD_MOVES_S: f64 = 1.0;
const CARD_H: f32 = 36.0;
const CARD_INSET: f32 = 16.0;
const CARD_ICON: f32 = 17.0;
const CARD_GAP: f32 = 8.0;
const CARD_MAX_W: f32 = 372.0;
const REPO_MAX_W: f32 = 150.0;
/// Wider than this with the counter whole, the island shows it short.
const MOST_W: f32 = 372.0;
/// An arrow is this much narrower than its icon's square, on each side.
const ARROW_TRIM: f32 = 2.0;

#[derive(Clone, Debug)]
struct Card {
    news: News,
    at: f64,
    until: f64,
}

/// What the closed island knows of the day's code.
#[derive(Clone, Debug, Default)]
pub struct CodeView {
    today: Today,
    /// What it showed before, and when that changed.
    was: Today,
    since: f64,
    queue: Queue,
    /// The picture on the island; the last one stays here for its fade.
    card: Option<Card>,
    showing: bool,
    /// Nothing moves (`App::sync_code`).
    pub still: bool,
    /// For the Settings window: what is followed, and whether Git is missing.
    pub repos: Vec<Followed>,
    pub no_git: bool,
    /// The watcher has looked once.
    pub heard: bool,
    /// What "Add folder…" last said, and its dialog is open.
    pub note: Option<&'static str>,
    pub picking: bool,
}

impl CodeView {
    pub fn report(&mut self, r: Report, news: bool, now: f64) {
        self.set(r.today, now);
        if news {
            r.news.into_iter().for_each(|n| self.queue.push(n));
        }
        (self.repos, self.no_git, self.heard) = (r.repos, r.no_git, true);
    }

    fn set(&mut self, today: Today, now: f64) {
        if today != self.today {
            (self.was, self.today, self.since) = (self.today, today, now);
        }
    }

    /// The feature was switched off.
    pub fn clear(&mut self) {
        *self = Self { still: self.still, picking: self.picking, ..Self::default() };
    }

    /// Each frame: the next picture once the island is `free`, and the end of
    /// the one on it.
    pub fn tick(&mut self, now: f64, free: bool) {
        if self.showing {
            let Some(c) = &self.card else { return };
            if !free {
                // Something else took the island.
                if now - c.at < SEEN_S {
                    self.queue.again(c.news.clone());
                }
                self.showing = false;
            } else if now >= c.until {
                self.showing = false;
            }
        }
        if !self.showing && free {
            if let Some(news) = self.queue.next() {
                let long = if self.queue.len() >= 2 { CARD_BUSY_S } else { CARD_S };
                self.card = Some(Card { news, at: now, until: now + long });
                self.showing = true;
            }
        }
    }

    /// A picture has the island.
    pub fn showing(&self) -> bool {
        self.showing
    }

    /// ...or waits for it.
    pub fn has_news(&self) -> bool {
        self.showing || !self.queue.is_empty()
    }

    fn eased(&self, now: f64) -> f32 {
        if self.still {
            return 1.0;
        }
        smooth(((now - self.since) / EASE_S) as f32)
    }

    /// The strip's width on its way to what the numbers need.
    fn strip(&self, now: f64, form: Form) -> f32 {
        lerp(strip_w(&self.was, form), strip_w(&self.today, form), self.eased(now))
    }

    /// Its numbers are still rolling.
    fn moving(&self, now: f64) -> bool {
        !self.still && now - self.since < ROLL_S + 6.0 * STAGGER_S
    }
}

fn smooth(t: f32) -> f32 {
    let t = clamp01(t);
    t * t * (3.0 - 2.0 * t)
}

/// Ends a little past the goal and comes back: 0 to 1.
fn overshoot(t: f32, by: f32) -> f32 {
    let t = clamp01(t) - 1.0;
    1.0 + (by + 1.0) * t * t * t + by * t * t
}

// ------------------------------------------------------------------- numbers

/// "842", "12.3k", "153k": short enough to rest on the island.
fn short(n: u64) -> String {
    let of = |n: u64, unit: u64, name: &str| if n >= 100 * unit { format!("{}{name}", n / unit) } else { format!("{}.{}{name}", n / unit, n % unit / (unit / 10)) };
    match n {
        0..10_000 => n.to_string(),
        10_000..1_000_000 => of(n, 1000, "k"),
        _ => of(n.min(999_000_000), 1_000_000, "M"),
    }
}

/// The signs that numbers are made of.
const SIGNS: [&str; 6] = ["0", "+", "\u{2212}", ".", "k", "M"];

thread_local! {
    /// How wide each of [`SIGNS`] is at the two sizes. `geom` has no canvas to
    /// measure with, so the first `draw` leaves it here.
    static WIDTHS: Cell<([[f32; 6]; 2], bool)> = const { Cell::new(([[7.0, 7.4, 7.4, 3.2, 6.6, 10.6], [7.6, 8.0, 8.0, 3.5, 7.1, 11.5]], false)) };
    /// The width of the picture on screen, by its words.
    static FIT: RefCell<(String, f32)> = const { RefCell::new((String::new(), 0.0)) };
}

fn style(size: f32) -> TextStyle {
    TextStyle::new(size).weight(Weight::Semibold).tabular()
}

fn measure_signs(ui: &mut Ui) {
    let (mut all, done) = WIDTHS.get();
    if done {
        return;
    }
    for (row, size) in all.iter_mut().zip([SMALL, BODY]) {
        for (w, s) in row.iter_mut().zip(SIGNS) {
            // Ten of them, so that rounding doesn't add up.
            *w = ui.c.measure(&s.repeat(10), &style(size), 1000.0).0 / 10.0;
        }
    }
    WIDTHS.set((all, true));
    ui.request_repaint();
}

fn sign_w(c: char, size: f32) -> f32 {
    let i = match c {
        '+' => 1,
        '\u{2212}' => 2,
        '.' => 3,
        'k' => 4,
        'M' => 5,
        _ => 0,
    };
    WIDTHS.get().0[usize::from(size == BODY)][i]
}

fn number_w(s: &str, size: f32) -> f32 {
    s.chars().map(|c| sign_w(c, size)).sum()
}

/// Draw `s` from `x`, its digits rolling up from those of `was` like an
/// odometer's, `t` seconds after the change (None: still).
#[allow(clippy::too_many_arguments)]
fn number(c: &mut Canvas<'_>, s: &str, was: &str, x: f32, cy: f32, size: f32, color: Color, t: Option<f64>) {
    let st = style(size).color(color);
    let h = size + 5.0;
    let row = |x: f32, y: f32, w: f32| Rect::new(x, y - h / 2.0, w, h);
    let Some(t) = t.filter(|t| s != was && *t < ROLL_S + s.len() as f64 * STAGGER_S) else {
        c.text(s, row(x, cy, number_w(s, size) + 4.0), &st);
        return;
    };
    let old: Vec<char> = was.chars().rev().collect();
    let new: Vec<char> = s.chars().collect();
    let snap = c.set_text_snap(false);
    c.clip(row(x - 1.0, cy, number_w(s, size) + 3.0));
    let mut at = x;
    for (i, ch) in new.iter().enumerate() {
        let w = sign_w(*ch, size);
        let from = old.get(new.len() - 1 - i).and_then(|o| o.to_digit(10));
        match ch.to_digit(10) {
            Some(to) => {
                let fresh = from.is_none();
                let from = from.unwrap_or(0);
                // The last digit first, as on a real one; slowing to a stop.
                let late = (new.len() - 1 - i) as f64 * STAGGER_S;
                let k = 1.0 - (1.0 - clamp01(((t - late) / ROLL_S) as f32)).powi(3);
                let pos = from as f32 + ((to + 10 - from) % 10) as f32 * k;
                let up = pos.fract() * h;
                for (d, y) in [(pos as u32 % 10, cy - up), (pos as u32 % 10 + 1, cy - up + h)] {
                    // (Where there was no digit, none leaves.)
                    if (y - cy).abs() < h && !(fresh && d == 0 && pos < 1.0) {
                        c.text(&(d % 10).to_string(), row(at, y, w + 4.0), &st);
                    }
                }
            }
            None => c.text(&ch.to_string(), row(at, cy, w + 4.0), &st),
        }
        at += w;
    }
    c.unclip();
    c.set_text_snap(snap);
}

// --------------------------------------------------------------- the counter

#[derive(Clone, Copy, PartialEq, Debug)]
enum Form {
    Full,
    /// Without pushes and pulls (unless there is nothing else).
    Short,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Place {
    /// At the island's right end.
    Strip,
    /// In the middle of an island that shows nothing else.
    Alone,
    /// On Diorama's picture, which fills its island.
    Picture,
}

/// The whole counter where there is room for it beside about `rest` DIPs of
/// something else and the marks of who is working.
fn fitting(m: &Mode, st: &AppState, rest: f32) -> Form {
    if rest + crate::agent_mark::strip_w(m, st) + strip_w(&st.code.today, Form::Full) > MOST_W {
        Form::Short
    } else {
        Form::Full
    }
}

fn place(m: &Mode, st: &AppState) -> Option<(Place, Form)> {
    match m {
        Mode::Idle if crate::pill::diorama::shows(st) => Some((Place::Picture, Form::Short)),
        Mode::Idle if matches!(st.settings.idle_style, IdleStyle::Hidden | IdleStyle::Minimal) => {
            Some((if crate::agent_mark::shows(m, st) { Place::Strip } else { Place::Alone }, Form::Full))
        }
        // The status bar is long already.
        Mode::Idle if st.settings.idle_style == IdleStyle::Status && crate::pill::on(st.settings.theme) => Some((Place::Strip, Form::Short)),
        Mode::Idle => Some((Place::Strip, fitting(m, st, 136.0))),
        Mode::Activity(a) => match a {
            Activity::Media if crate::pill::lyric::sings(st) => Some((Place::Strip, Form::Short)),
            Activity::Media | Activity::Timer | Activity::MediaTimer | Activity::Download | Activity::Recording | Activity::Meeting => Some((Place::Strip, fitting(m, st, 132.0))),
            Activity::Game | Activity::Dictation => None,
        },
        _ => None,
    }
}

/// The counter shows in `m`.
pub fn shows(m: &Mode, st: &AppState) -> bool {
    st.settings.code.counter && st.code.today.any() && place(m, st).is_some()
}

/// What it is made of: an icon and its number, or a number of lines.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Part {
    Commits,
    Pushes,
    Pulls,
    /// Before anything is committed: only its lines.
    Code,
    Added,
    Removed,
}

impl Part {
    fn of(self, t: &Today) -> u64 {
        match self {
            Self::Commits => t.commits.into(),
            Self::Pushes => t.pushes.into(),
            Self::Pulls => t.pulls.into(),
            Self::Code => 0,
            Self::Added => t.lines.added,
            Self::Removed => t.lines.removed,
        }
    }
    fn words(self, t: &Today) -> String {
        let n = short(self.of(t));
        match self {
            Self::Code => String::new(),
            Self::Added => format!("+{n}"),
            Self::Removed => format!("\u{2212}{n}"),
            _ => n,
        }
    }
    fn icon(self) -> Option<(Icon, Color)> {
        match self {
            Self::Commits => Some((Icon::Commit, palette::GREEN)),
            Self::Pushes => Some((Icon::ArrowUp, palette::BLUE)),
            Self::Pulls => Some((Icon::ArrowDown, palette::PURPLE)),
            Self::Code => Some((Icon::Brackets, palette::TEXT_DIM)),
            _ => None,
        }
    }
    /// What its icon leaves empty at each side.
    fn trim(self) -> f32 {
        if matches!(self, Self::Pushes | Self::Pulls) {
            ARROW_TRIM
        } else {
            0.0
        }
    }
    fn color(self) -> Color {
        match self {
            Self::Added => palette::GREEN,
            Self::Removed => palette::RED,
            _ => palette::TEXT,
        }
    }
    fn w(self, t: &Today) -> f32 {
        let n = number_w(&self.words(t), SMALL);
        n + match self {
            Self::Added | Self::Removed => 0.0,
            Self::Code => ICON,
            _ => ICON - 2.0 * self.trim() + ICON_GAP,
        }
    }
}

fn parts(t: &Today, form: Form) -> Vec<Part> {
    let mut all: Vec<Part> = [Part::Commits, Part::Pushes, Part::Pulls].into_iter().filter(|p| p.of(t) > 0).collect();
    let lines = t.lines.added + t.lines.removed > 0;
    if form == Form::Short && (t.commits > 0 || lines) {
        all.retain(|p| *p == Part::Commits);
    }
    if all.is_empty() && lines {
        all.push(Part::Code);
    }
    all.extend([Part::Added, Part::Removed].into_iter().filter(|p| p.of(t) > 0));
    all
}

fn gap(before: Part, p: Part) -> f32 {
    match (before, p) {
        (Part::Added, _) => LINES_GAP,
        (Part::Code, _) => ICON_GAP + 2.0,
        _ => BETWEEN,
    }
}

fn parts_w(t: &Today, form: Form) -> f32 {
    let all = parts(t, form);
    all.iter().map(|p| p.w(t)).sum::<f32>() + all.windows(2).map(|p| gap(p[0], p[1])).sum::<f32>()
}

fn strip_w(t: &Today, form: Form) -> f32 {
    if t.any() {
        (parts_w(t, form) + INSET).ceil()
    } else {
        0.0
    }
}

/// `g`, the island's size for `m`, with room for the counter.
pub fn widen(m: &Mode, st: &AppState, g: Geom) -> Geom {
    let Some((place, form)) = place(m, st).filter(|_| shows(m, st)) else { return g };
    let w = strip_w(&st.code.today, form);
    match place {
        Place::Strip => Geom { w: g.w + w, ..g },
        Place::Alone if st.settings.idle_style == IdleStyle::Hidden => {
            let (h, r) = if crate::pill::on(st.settings.theme) { (32.0, 16.0) } else { (30.0, 14.0) };
            Geom::new(w + INSET, h, r)
        }
        Place::Alone => Geom { w: g.w.max(w + INSET), ..g },
        Place::Picture => g,
    }
}

/// How much of Diorama's picture the counter and the marks beside it take,
/// at the end away from the glass ball; 0 without the counter.
pub fn on_picture_w(st: &AppState) -> f32 {
    match place(&Mode::Idle, st) {
        Some((Place::Picture, form)) if shows(&Mode::Idle, st) => 6.0 + crate::agent_mark::on_picture_w(st) + parts_w(&st.code.today, form) + 14.0 + 2.0,
        _ => 0.0,
    }
}

/// The strip's width in `m` now.
fn taken(m: &Mode, st: &AppState) -> f32 {
    match place(m, st) {
        Some((Place::Strip, form)) if st.settings.code.counter => st.code.strip(st.now, form),
        _ => 0.0,
    }
}

/// What is left of `body` for the rest.
pub fn beside(m: &Mode, st: &AppState, body: Rect) -> Rect {
    Rect::new(body.x, body.y, body.w - taken(m, st).min(body.w), body.h)
}

/// The island a resting song's `body` is part of ([`beside`] undone).
pub fn around(st: &AppState, body: Rect) -> Rect {
    Rect::new(body.x, body.y, body.w + taken(&Mode::Activity(Activity::Media), st), body.h)
}

/// The picture's end.
pub fn next_wake(m: &Mode, st: &AppState) -> Option<f64> {
    (*m == Mode::Code).then(|| st.code.card.as_ref().map(|c| c.until))?
}

/// The counter, on `body`, the whole island.
pub fn draw(ui: &mut Ui, st: &AppState, m: &Mode, body: Rect) {
    let Some((place, form)) = place(m, st).filter(|_| shows(m, st)) else {
        if st.code.moving(st.now) {
            // The strip closes.
            ui.request_anim();
        }
        return;
    };
    measure_signs(ui);
    let v = &st.code;
    if v.moving(st.now) {
        ui.request_anim();
    }
    let t = v.moving(st.now).then_some(st.now - v.since);
    let w = parts_w(&v.today, form);
    let cy = body.center().y;
    let x = match place {
        Place::Strip => body.right() - INSET - w,
        Place::Alone => body.center().x - w / 2.0,
        Place::Picture => {
            // On a dark capsule, as the marks of who is working are, and next
            // to them.
            let marks = crate::agent_mark::on_picture_w(st);
            let left = if crate::pill::diorama::night(st) { body.x + 6.0 + marks } else { body.right() - 6.0 - marks - w - 14.0 };
            let chip = Rect::new(left, cy - 11.0, w + 14.0, 22.0);
            ui.c.unthemed(|c| c.fill_rrect(chip, 11.0, Color::black(0.62)));
            chip.x + 7.0
        }
    };
    let alpha = if v.was.any() { 1.0 } else { v.eased(st.now) };
    let prev = ui.c.alpha();
    ui.c.set_alpha(prev * alpha);
    if place == Place::Picture {
        // (The picture has its own light: no theme's colours on it.)
        ui.c.unthemed(|c| row(c, v, form, x, cy, t));
    } else {
        ui.c.with_alpha(1.0, |c| row(c, v, form, x, cy, t));
    }
    ui.c.set_alpha(prev);
}

fn row(c: &mut Canvas<'_>, v: &CodeView, form: Form, mut x: f32, cy: f32, t: Option<f64>) {
    let mut before = None;
    for p in parts(&v.today, form) {
        x += before.map_or(0.0, |b| gap(b, p));
        let mut at = x;
        if let Some((icon, color)) = p.icon() {
            c.icon(icon, Rect::new(at - p.trim(), cy - ICON / 2.0, ICON, ICON), color);
            at += ICON - 2.0 * p.trim() + ICON_GAP;
        }
        if p != Part::Code {
            number(c, &p.words(&v.today), &p.words(&v.was), at, cy, SMALL, p.color(), t);
        }
        x += p.w(&v.today);
        before = Some(p);
    }
}

// --------------------------------------------------------------- the pictures

struct Words {
    title: String,
    /// Dimmed, after it.
    detail: String,
    added: String,
    removed: String,
}

fn words(n: &News) -> Words {
    let count = |k: u32| if k == 1 { "1 commit".to_string() } else { format!("{k} commits") };
    let (title, detail) = match n.what {
        What::Commit => match n.commits {
            Some(k) if k > 1 => (count(k), n.repo.clone()),
            _ => ("Commit".into(), n.repo.clone()),
        },
        What::Amend => ("Amended".into(), n.repo.clone()),
        What::Push => ("Pushed".into(), n.commits.map_or(n.repo.clone(), count)),
        What::Pull => ("Pulled".into(), n.commits.map_or(n.repo.clone(), count)),
    };
    let l = n.lines.unwrap_or_default();
    Words {
        title,
        detail,
        added: if l.added > 0 { format!("+{}", short(l.added)) } else { String::new() },
        removed: if l.removed > 0 { format!("\u{2212}{}", short(l.removed)) } else { String::new() },
    }
}

impl Words {
    fn key(&self) -> String {
        [&self.title, &self.detail, &self.added, &self.removed].map(String::as_str).join("\n")
    }
    /// The width of all but the words.
    fn rest(&self) -> f32 {
        let lines = [&self.added, &self.removed].into_iter().filter(|s| !s.is_empty()).map(|s| number_w(s, BODY)).reduce(|a, b| a + LINES_GAP + b);
        2.0 * CARD_INSET + CARD_ICON + CARD_GAP + 6.0 + lines.map_or(0.0, |l| CARD_GAP + 2.0 + l)
    }
}

fn even(w: f32) -> f32 {
    ((w / 2.0).ceil() * 2.0).min(CARD_MAX_W)
}

pub fn card_geom(st: &AppState) -> Geom {
    let r = if crate::pill::on(st.settings.theme) { CARD_H / 2.0 } else { 14.0 };
    let w = st.code.card.as_ref().map_or(200.0, |c| {
        let w = words(&c.news);
        FIT.with_borrow(|(k, fit)| if *k == w.key() { *fit } else { even(w.rest() + guess(&w.title, BODY) + guess(&w.detail, BODY).min(REPO_MAX_W)) })
    });
    Geom::new(w, CARD_H, r)
}

pub fn draw_card(ui: &mut Ui, st: &AppState, body: Rect) {
    let Some(card) = &st.code.card else { return };
    measure_signs(ui);
    let still = st.code.still;
    let t = st.now - card.at;
    if !still && t < CARD_MOVES_S {
        ui.request_anim();
    }
    let w = words(&card.news);
    let title_st = TextStyle::body().weight(Weight::Semibold);
    let detail_st = TextStyle::body().color(palette::TEXT_DIM);
    let title_w = ui.c.measure(&w.title, &title_st, 400.0).0.ceil();
    let detail_w = ui.c.measure(&w.detail, &detail_st, 1000.0).0.ceil().min(REPO_MAX_W);
    let full = w.rest() + title_w + detail_w;
    if FIT.with_borrow(|f| f.0 != w.key()) {
        FIT.set((w.key(), even(full)));
        ui.request_repaint();
    }

    let cy = body.center().y;
    let mut x = body.center().x - full / 2.0 + CARD_INSET;
    let c = Point::new(x + CARD_ICON / 2.0, cy);
    let r = Rect::from_center(c, CARD_ICON, CARD_ICON);
    // The words are there from the start; the icon and the lines arrive.
    let k = |from: f64, over: f64| if still { 1.0 } else { clamp01(((t - from) / over) as f32) };
    match card.news.what {
        What::Commit | What::Amend => {
            let s = overshoot(k(0.06, 0.42), 2.2).max(0.01);
            let was = ui.c.save_transform();
            ui.c.restore_transform(scale_about(c, s) * was);
            ui.c.icon(Icon::Commit, r, palette::GREEN);
            ui.c.restore_transform(was);
        }
        What::Push | What::Pull => {
            let up = card.news.what == What::Push;
            let (icon, color, way) = if up { (Icon::ArrowUp, palette::BLUE, 1.0) } else { (Icon::ArrowDown, palette::PURPLE, -1.0) };
            // One flies all the way through, the next one stays.
            ui.c.clip(Rect::new(r.x - 4.0, body.y, r.w + 8.0, body.h));
            let through = k(0.0, 0.42);
            let far = body.h / 2.0 + CARD_ICON;
            for (y, seen) in [(lerp(far, -far, through), through < 1.0), (far * (1.0 - overshoot(k(0.24, 0.5), 1.5)), true)] {
                if seen {
                    ui.c.icon(icon, Rect::new(r.x, r.y + y * way, r.w, r.h), color);
                }
            }
            ui.c.unclip();
        }
    }
    x += CARD_ICON + CARD_GAP;
    let prev = ui.c.alpha();
    ui.c.set_alpha(prev * smooth(k(0.0, 0.16)));
    ui.c.text(&w.title, Rect::new(x, body.y, title_w + 2.0, body.h), &title_st);
    x += title_w + 6.0;
    ui.c.text(&w.detail, Rect::new(x, body.y, detail_w + 1.0, body.h), &detail_st);
    x += detail_w + CARD_GAP + 2.0;
    let roll = (!still && t < CARD_MOVES_S).then_some(t - 0.15);
    for (s, color, sign) in [(&w.added, palette::GREEN, "+"), (&w.removed, palette::RED, "\u{2212}")] {
        if !s.is_empty() {
            ui.c.with_alpha(1.0, |c| number(c, s, sign, x, cy, BODY, color, roll));
            x += number_w(s, BODY) + LINES_GAP;
        }
    }
    ui.c.set_alpha(prev);
}

/// Self-test only: the counter at rest at `today`, and `card` `age` seconds
/// after it came.
pub fn settle(st: &mut AppState, today: Today, card: Option<(News, f64)>, still: bool) {
    let card = card.map(|(news, age)| Card { news, at: st.now - age, until: st.now + 60.0 });
    st.code = CodeView { today, was: today, since: f64::NEG_INFINITY, showing: card.is_some(), card, still, ..Default::default() };
}

/// Self-test only: the counter `age` seconds after it was `was`.
pub fn roll(st: &mut AppState, was: Today, today: Today, age: f64) {
    settle(st, was, None, false);
    st.code.set(today, st.now - age);
}

#[cfg(test)]
mod tests {
    use super::*;
    use poni_core::code_today::Lines;
    use poni_core::settings::{Settings, Theme};
    use poni_core::store::Store;

    const DAY: Today = Today { commits: 7, pushes: 3, pulls: 2, lines: Lines { added: 842, removed: 210 } };

    fn state(theme: Theme, today: Today) -> AppState {
        let mut st = AppState::new(Settings::default(), Store::default());
        st.settings.theme = theme;
        st.now = 100.0;
        settle(&mut st, today, None, false);
        st
    }
    fn news(what: What, repo: &str) -> News {
        News { what, repo: repo.into(), commits: Some(1), lines: None }
    }

    #[test]
    fn numbers_stay_short() {
        for (n, s) in [(0, "0"), (842, "842"), (9999, "9999"), (10_000, "10.0k"), (12_345, "12.3k"), (153_544, "153k"), (1_250_000, "1.2M"), (u64::MAX, "999M")] {
            assert_eq!(short(n), s);
        }
    }

    #[test]
    fn what_is_zero_is_left_out() {
        use Part::*;
        assert_eq!(parts(&DAY, Form::Full), [Commits, Pushes, Pulls, Added, Removed]);
        assert_eq!(parts(&DAY, Form::Short), [Commits, Added, Removed]);
        let lines = Today { lines: Lines { added: 142, removed: 36 }, ..Default::default() };
        assert_eq!(parts(&lines, Form::Short), [Code, Added, Removed]);
        assert_eq!(parts(&Today { pushes: 1, ..Default::default() }, Form::Short), [Pushes]);
        assert_eq!(parts(&Today { pushes: 1, ..lines }, Form::Full), [Pushes, Added, Removed]);
        assert_eq!(strip_w(&Today::default(), Form::Full), 0.0);
    }

    #[test]
    fn the_counter_is_added_to_what_rests_and_taken_from_its_body() {
        for theme in [Theme::Classic, Theme::Pill, Theme::Glass] {
            let bare = Geom::new(100.0, 32.0, 16.0);
            let st = state(theme, DAY);
            let g = widen(&Mode::Idle, &st, bare);
            assert!(g.w > bare.w + 100.0);
            assert_eq!(beside(&Mode::Idle, &st, Rect::new(5.0, 0.0, g.w, g.h)), Rect::new(5.0, 0.0, bare.w, g.h));
            let mut off = state(theme, DAY);
            off.settings.code.counter = false;
            assert_eq!(widen(&Mode::Idle, &off, bare), bare);
            assert!(!shows(&Mode::Idle, &state(theme, Today::default())));
        }
    }

    #[test]
    fn a_hidden_island_shows_the_counter_alone() {
        let mut st = state(Theme::Pill, DAY);
        st.settings.idle_style = IdleStyle::Hidden;
        assert_eq!(crate::activities::geom(&Mode::Idle, &st).h, 32.0);
        settle(&mut st, Today::default(), None, false);
        assert!(crate::activities::geom(&Mode::Idle, &st).h < 8.0);
    }

    #[test]
    fn every_picture_gets_its_turn() {
        let mut v = CodeView::default();
        for w in [What::Commit, What::Push, What::Pull] {
            v.queue.push(news(w, "a"));
        }
        // Nobody could see it: it waits.
        v.tick(0.0, false);
        assert!(!v.showing());
        let mut seen = Vec::new();
        let mut now = 1.0;
        while seen.len() < 9 {
            v.tick(now, true);
            if !v.showing() {
                break;
            }
            let c = v.card.clone().unwrap();
            seen.push(c.news.what);
            // The first is cut off at once by something else, and comes back.
            if seen.len() == 1 {
                v.tick(now + 0.5, false);
                assert!(!v.showing());
                now += 3.0;
            } else {
                assert!((CARD_BUSY_S - 1e-9..=CARD_S + 1e-9).contains(&(c.until - c.at)));
                now = c.until;
            }
        }
        assert_eq!(seen, [What::Commit, What::Commit, What::Push, What::Pull]);
        // Seen long enough: not again.
        v.queue.push(news(What::Push, "a"));
        v.tick(100.0, true);
        v.tick(101.5, false);
        v.tick(102.0, true);
        assert!(!v.showing());
    }

    #[test]
    fn a_picture_has_the_island_and_wakes_it_at_its_end() {
        let mut st = state(Theme::Pill, DAY);
        assert_eq!(next_wake(&Mode::Idle, &st), None, "at rest nothing wakes");
        st.code.queue.push(news(What::Commit, "a"));
        st.code.tick(100.0, true);
        assert_eq!(crate::activities::collapsed_mode(&st), Mode::Code);
        assert_eq!(next_wake(&Mode::Code, &st), Some(100.0 + CARD_S));
        // The counter waits meanwhile.
        assert!(!shows(&Mode::Code, &st));
        st.aside = true;
        assert_eq!(crate::activities::collapsed_mode(&st), Mode::Code, "over a stepped-aside island too");
    }

    #[test]
    fn it_moves_only_after_a_change() {
        let mut st = state(Theme::Pill, DAY);
        assert!(!st.code.moving(100.0));
        st.code.set(Today { commits: 8, ..DAY }, 100.0);
        assert!(st.code.moving(100.1) && !st.code.moving(101.0));
        st.code.still = true;
        assert!(!st.code.moving(100.1));
    }
}

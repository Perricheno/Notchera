//! The calendar (the Today tab): a month on the left, the picked day on the
//! right. The day's events open in place (details, Join, Open link, Copy),
//! and the person's own events are added, changed and deleted here, with no
//! account: a quick line ("Dentist tomorrow 15:30") under the day, or the
//! editor behind "+". Linked calendars (`AppState::agenda`) show among them.
//!
//! With the keyboard on it (after a day is pressed): arrows move the day,
//! Home is today, Enter opens, Esc goes back and then lets the keyboard go.
//! It is let go too when the pointer leaves, so the island can close.
//!
//! Nothing runs at rest, and frames are asked for only while a month slides
//! in. While the page shows it wakes once a minute ("48 min left", a new day).

use crate::commands::Command;
use crate::gfx::{TextStyle, Weight};
use crate::icons::Icon;
use crate::pages::calendars::{CalendarCmd, COLOURS};
use crate::state::AppState;
use crate::ui::{wid, wid_n, KeyInput, PillStyle, Ui, WidgetId, PILL_SMALL};
use poni_core::agenda::{self, Event};
use poni_core::datetime::{civil_from_days, days_from_civil};
use poni_core::geom::{palette, Color, Point, Rect};
use poni_core::planner::{self, Draft, Item, OwnEvent, Remind, Source, Tint, MONTH_LONG};

const HEIGHT: f32 = 312.0;
/// Below this content width the grid's cells narrow (the island can be made
/// as narrow as 480).
const COMPACT_BELOW: f32 = 520.0;
const CELL_W: f32 = 36.0;
const CELL_W_NARROW: f32 = 30.0;
const CELL_H: f32 = 43.0;
/// The month's name and its arrows, then the weekdays' initials.
const HEAD_H: f32 = 28.0;
const INITIALS_Y: f32 = 34.0;
const GRID_Y: f32 = 54.0;
const WEEKS: usize = 6;
/// A day's circle, from its cell's top, and its dots.
const DAY_Y: f32 = 17.0;
const DAY_R: f32 = 13.0;
const DOTS_Y: f32 = 36.0;
const GAP: f32 = 28.0;
const GAP_NARROW: f32 = 18.0;
/// The day: its heading, a row, and the quick line at the bottom.
const LIST_Y: f32 = 50.0;
const ROW_H: f32 = 44.0;
const QUICK_H: f32 = 32.0;
const BAR_H: f32 = 28.0;
/// The editor's rows, and the column of their names.
const FIELD_H: f32 = 31.0;
const LABEL_W: f32 = 62.0;
const LABEL_W_NARROW: f32 = 52.0;
const FADE: f32 = 18.0;
const WHEEL_STEP: f32 = ROW_H;
/// How long "Undo" is offered after a delete.
const UNDO_SECS: f64 = 8.0;
/// A month turned to slides in over this long.
const TURN_S: f64 = 0.2;
const INITIALS: [&str; 7] = ["M", "T", "W", "T", "F", "S", "S"];
const MONTH_FIRST: i32 = 1970;
const MONTH_LAST: i32 = 2199;

/// The keyboard's holder while no text field has it.
pub const KEYS_ID: &str = "today.keys";
const QUICK_ID: &str = "today.quick";
const TITLE_ID: &str = "today.title";

// ------------------------------------------------------------------ state

/// Which event the details show.
#[derive(Clone, Debug, PartialEq)]
pub enum Ref {
    Own(u64),
    /// A linked calendar's, found again after a refresh.
    Feed { calendar: u32, start: String, title: String },
}

/// What the right side shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum View {
    #[default]
    Day,
    Details(Ref),
    Edit,
}

/// The editor's fields.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Form {
    /// The event being changed; None: a new one.
    pub id: Option<u64>,
    pub title: String,
    pub day: i64,
    /// Minute of the day; None: all day.
    pub start: Option<u16>,
    pub len: u16,
    pub colour: u8,
    /// None until picked: ten minutes before a timed event, none for a day.
    pub remind: Option<Remind>,
    /// Chosen with the buttons: what the title says no longer changes them.
    pub day_set: bool,
    pub time_set: bool,
    /// The title takes the keyboard on the next frame.
    pub grab: bool,
}

#[derive(Clone, Debug, Default)]
pub struct CalendarUi {
    /// The month shown; None: today's.
    pub month: Option<(i32, u8)>,
    /// The day picked; None: today.
    pub pick: Option<i64>,
    pub view: View,
    pub form: Form,
    /// The quick line's text.
    pub quick: String,
    pub scroll: f32,
    /// A deleted event and when, for "Undo".
    pub undo: Option<(OwnEvent, f64)>,
    /// When the month last turned and which way, while it slides in.
    turned: Option<(f64, f32)>,
    wheel: f32,
    /// The pointer was on the island last frame.
    hover: bool,
    /// This page's buttons: a press on one leaves the keyboard where it is.
    ids: Vec<WidgetId>,
}

impl CalendarUi {
    /// The island closed or the tab changed: the next look starts at today. A
    /// half-written event stays.
    pub fn reset(&mut self) {
        let keep = self.view == View::Edit && !self.form.title.trim().is_empty();
        if !keep {
            *self = CalendarUi { quick: std::mem::take(&mut self.quick), undo: self.undo.take(), ..Default::default() };
        }
    }
}

/// A press on this page keeps the keyboard where it is (`app`).
pub fn keeps_keys(st: &AppState, pressed: Option<WidgetId>) -> bool {
    st.page == super::PageKind::Today && pressed.is_some_and(|p| st.ui.cal.ids.contains(&p))
}

pub fn height(_st: &AppState) -> f32 {
    HEIGHT
}

/// The day's "48 min left" and today itself move with the clock: a look at
/// the next minute, or when "Undo" lapses.
pub fn next_wake(st: &AppState) -> Option<f64> {
    let minute = st.now + f64::from(60 - st.local.second.min(59));
    Some(st.ui.cal.undo.as_ref().map_or(minute, |(_, t0)| minute.min(t0 + UNDO_SECS)))
}

fn today_of(st: &AppState) -> Option<i64> {
    agenda::day_num(&st.day_key())
}

fn events(st: &AppState) -> &[Event] {
    st.agenda.as_deref().unwrap_or(&[])
}

fn month_of(day: i64) -> (i32, u8) {
    let (y, m, _) = civil_from_days(day);
    (y, m)
}

fn step_month((y, m): (i32, u8), by: i32) -> (i32, u8) {
    let n = (y * 12 + i32::from(m) - 1 + by).clamp(MONTH_FIRST * 12, MONTH_LAST * 12 + 11);
    (n.div_euclid(12), n.rem_euclid(12) as u8 + 1)
}

fn tint(st: &AppState, t: Tint) -> Color {
    let i = match t {
        Tint::Own(c) => c,
        Tint::Calendar(id) => st.calendars.rows.iter().find(|r| r.id == id).map_or(0, |r| r.colour),
    };
    COLOURS[usize::from(i) % COLOURS.len()]
}

// ------------------------------------------------------------------ moves

/// Shows the month `m` (sliding in from the side it lies on).
fn turn(st: &mut AppState, m: (i32, u8), today: i64) {
    let now = st.now;
    let cal = &mut st.ui.cal;
    let was = cal.month.unwrap_or_else(|| month_of(today));
    if m != was {
        cal.turned = Some((now, if m > was { 1.0 } else { -1.0 }));
    }
    cal.month = Some(m);
}

/// Picks `day`, in its month. The editor takes it as the event's day.
fn pick(st: &mut AppState, day: i64, today: i64) {
    turn(st, month_of(day), today);
    let cal = &mut st.ui.cal;
    if cal.pick != Some(day) {
        cal.scroll = 0.0;
    }
    cal.pick = Some(day);
    match cal.view {
        View::Edit => (cal.form.day, cal.form.day_set) = (day, true),
        _ => cal.view = View::Day,
    }
}

/// An arrow by a month's name: the month, and with it today or its first.
fn browse(st: &mut AppState, by: i32, today: i64) {
    let m = step_month(st.ui.cal.month.unwrap_or_else(|| month_of(today)), by);
    if st.ui.cal.view == View::Edit {
        turn(st, m, today);
    } else {
        let day = if m == month_of(today) { today } else { days_from_civil(m.0, m.1, 1) };
        pick(st, day, today);
    }
}

/// The editor for a new event on the day picked, with what the quick line
/// holds.
pub fn new_event(st: &mut AppState, today: i64) {
    let day = st.ui.cal.pick.unwrap_or(today);
    // The next half hour today, nine in the morning another day.
    let soon = (u32::from(st.local.hour) * 60 + u32::from(st.local.minute)) / 30 * 30 + 30;
    let start = if day == today && soon < 1440 { soon as u16 } else { 9 * 60 };
    let title = std::mem::take(&mut st.ui.cal.quick);
    // A line that says no time was meant as a whole day.
    let start = (title.trim().is_empty() || planner::parse_quick(&title, today).start.is_some()).then_some(start);
    st.ui.cal.form = Form { id: None, title, day, start, len: planner::DEFAULT_LEN, colour: 0, remind: None, day_set: false, time_set: false, grab: true };
    st.ui.cal.view = View::Edit;
    st.ui.cal.scroll = 0.0;
}

fn edit_event(st: &mut AppState, id: u64) {
    let Some(e) = st.store.planner.get(id) else { return };
    let Some(day) = e.day_num() else { return };
    st.ui.cal.form = Form { id: Some(id), title: e.title.clone(), day, start: e.start, len: e.len, colour: e.colour, remind: Some(e.remind), day_set: true, time_set: true, grab: false };
    st.ui.cal.view = View::Edit;
}

/// The event the editor would save: a new one's title may still say its day
/// and time.
pub fn drafted(f: &Form, today: i64) -> Draft {
    let (mut title, mut day, mut start, mut len) = (f.title.clone(), f.day, f.start, f.len);
    if f.id.is_none() {
        let q = planner::parse_quick(&f.title, today);
        title = q.title;
        if let Some(d) = q.day.filter(|_| !f.day_set) {
            day = d;
        }
        if !f.time_set {
            if q.start.is_some() {
                start = q.start;
            }
            len = q.len.unwrap_or(len);
        }
    }
    let remind = f.remind.unwrap_or(if start.is_some() { Remind::Min10 } else { Remind::None });
    Draft { title, day, start, len, colour: f.colour, remind }
}

fn save_form(st: &mut AppState, today: i64) {
    // Nothing written: nothing to add.
    if st.ui.cal.form.title.trim().is_empty() && st.ui.cal.form.id.is_none() {
        st.ui.cal.view = View::Day;
        return;
    }
    let d = drafted(&st.ui.cal.form, today);
    let saved = match st.ui.cal.form.id {
        Some(id) => st.store.planner.update(id, &d),
        None => st.store.planner.add(&d).is_some(),
    };
    if saved {
        st.save();
    }
    st.ui.cal.view = View::Day;
    st.ui.cal.form = Form::default();
    pick(st, d.day, today);
}

/// The quick line's Enter: an event at once, all day when no time was said.
fn add_quick(st: &mut AppState, today: i64) {
    if st.ui.cal.quick.trim().is_empty() {
        return;
    }
    let q = planner::parse_quick(&st.ui.cal.quick, today);
    let day = q.day.unwrap_or_else(|| st.ui.cal.pick.unwrap_or(today));
    let remind = if q.start.is_some() { Remind::Min10 } else { Remind::None };
    let d = Draft { title: q.title, day, start: q.start, len: q.len.unwrap_or(planner::DEFAULT_LEN), colour: 0, remind };
    if st.store.planner.add(&d).is_some() {
        st.save();
        st.ui.cal.quick.clear();
        pick(st, day, today);
    }
}

fn delete(st: &mut AppState, id: u64) {
    if let Some(e) = st.store.planner.remove(id) {
        st.ui.cal.undo = Some((e, st.now));
        st.ui.cal.view = View::Day;
        st.ui.cal.form = Form::default();
        st.save();
    }
}

fn reference(st: &AppState, item: &Item) -> Option<Ref> {
    match item.source {
        Source::Own(id) => Some(Ref::Own(id)),
        Source::Feed(i) => events(st).get(i).map(|e| Ref::Feed { calendar: e.calendar, start: e.start.clone(), title: e.title.clone() }),
    }
}

/// The day picked, what it holds, and the one to hold up (today's).
fn day_now(st: &AppState, today: i64) -> (i64, Vec<Item>, Option<(usize, bool, i32)>) {
    let day = st.ui.cal.pick.unwrap_or(today);
    let items = planner::day_items(events(st), &st.store.planner.events, day);
    let now = i32::from(st.local.hour) * 60 + i32::from(st.local.minute);
    let focus = (day == today).then(|| planner::focus(&items, now)).flatten();
    (day, items, focus)
}

fn keys(ui: &mut Ui, st: &mut AppState, today: i64) {
    if ui.input.focused != Some(wid(KEYS_ID)) || ui.preview {
        return;
    }
    for k in std::mem::take(&mut ui.input.keys) {
        ui.request_repaint();
        let day = st.ui.cal.pick.unwrap_or(today);
        match st.ui.cal.view.clone() {
            View::Day => match k {
                KeyInput::Left => pick(st, day - 1, today),
                KeyInput::Right => pick(st, day + 1, today),
                KeyInput::Up => pick(st, day - 7, today),
                KeyInput::Down => pick(st, day + 7, today),
                KeyInput::Home => pick(st, today, today),
                KeyInput::Enter => {
                    let (_, items, focus) = day_now(st, today);
                    match items.get(focus.map_or(0, |f| f.0)).and_then(|i| reference(st, i)) {
                        Some(r) => (st.ui.cal.view, st.ui.cal.scroll) = (View::Details(r), 0.0),
                        None => new_event(st, today),
                    }
                }
                KeyInput::Escape => ui.blur(),
                _ => {}
            },
            View::Details(r) => match (k, r) {
                (KeyInput::Escape | KeyInput::Backspace, _) => (st.ui.cal.view, st.ui.cal.scroll) = (View::Day, 0.0),
                (KeyInput::Delete, Ref::Own(id)) => delete(st, id),
                (KeyInput::Enter, Ref::Own(id)) => edit_event(st, id),
                _ => {}
            },
            View::Edit => match k {
                KeyInput::Escape => st.ui.cal.view = View::Day,
                KeyInput::Enter => save_form(st, today),
                _ => {}
            },
        }
    }
}

// ------------------------------------------------------------------ drawing

pub fn draw(ui: &mut Ui, st: &mut AppState, area: Rect) {
    // Fixed layout height: the island's spring may still be opening.
    let area = Rect::new(area.x, area.y, area.w, HEIGHT);
    let Some(today) = today_of(st) else { return };
    let first_hit = ui.hits.len();
    // The pointer left: the keyboard goes back, so the island can close.
    let hover = ui.input.mouse.is_some();
    if st.ui.cal.hover && !hover && ui.input.focused == Some(wid(KEYS_ID)) {
        ui.blur();
    }
    st.ui.cal.hover = hover;
    if st.ui.cal.undo.as_ref().is_some_and(|(_, t0)| st.now - t0 >= UNDO_SECS) && ui.input.pressed_id != Some(wid("today.undo")) {
        st.ui.cal.undo = None;
    }
    keys(ui, st, today);

    let compact = area.w < COMPACT_BELOW;
    let cell = if compact { CELL_W_NARROW } else { CELL_W };
    let gap = if compact { GAP_NARROW } else { GAP };
    let grid = Rect::new(area.x, area.y, 7.0 * cell, HEIGHT);
    let side = Rect::new(grid.right() + gap, area.y, (area.right() - grid.right() - gap).max(0.0), HEIGHT);

    let turns = ui.wheel_in(grid);
    if turns != 0.0 && !ui.preview {
        st.ui.cal.wheel += turns;
        let whole = st.ui.cal.wheel.trunc().clamp(-1.0, 1.0);
        if whole != 0.0 {
            st.ui.cal.wheel = 0.0;
            // Away from the person is back in time, as a list scrolls up.
            browse(st, -whole as i32, today);
            ui.request_repaint();
        }
    }
    draw_month(ui, st, grid, cell, today);
    ui.c.line(Point::new(grid.right() + gap / 2.0, area.y + 4.0), Point::new(grid.right() + gap / 2.0, area.bottom() - 4.0), Color::white(0.10), 1.0);
    match st.ui.cal.view.clone() {
        View::Day => draw_day(ui, st, side, today),
        View::Details(r) => draw_details(ui, st, side, r, today),
        View::Edit => draw_editor(ui, st, side, compact, today),
    }
    // A field that is gone hands the keyboard back to the arrows.
    let gone = |id: &str, shown: bool| !shown && ui.input.focused == Some(wid(id));
    if !ui.preview && (gone(TITLE_ID, st.ui.cal.view == View::Edit) || gone(QUICK_ID, st.ui.cal.view == View::Day)) {
        ui.focus_text(wid(KEYS_ID), 0);
    }
    if !ui.preview {
        st.ui.cal.ids = ui.hits[first_hit..].iter().map(|h| h.id).collect();
        // A month's events beyond what is read ahead (from the copies on disk).
        let first = st.ui.cal.month.unwrap_or_else(|| month_of(today));
        let first = agenda::month_start(first.0, first.1);
        if st.agenda.is_some() && st.calendars.view != Some(first) {
            st.calendars.view = Some(first);
            st.cmd(Command::Calendar(CalendarCmd::Show(first)));
        }
    }
}

/// Words that are a button: they brighten under the pointer.
fn link(ui: &mut Ui, id: WidgetId, r: Rect, label: &str, style: TextStyle) -> bool {
    let resp = ui.button(id, r);
    let style = if resp.hovered || resp.pressed { style.color(palette::TEXT) } else { style };
    ui.c.text(label, r, &style);
    resp.clicked
}

fn draw_month(ui: &mut Ui, st: &mut AppState, r: Rect, cell: f32, today: i64) {
    let month = st.ui.cal.month.unwrap_or_else(|| month_of(today));
    let picked = st.ui.cal.pick.unwrap_or(today);
    let accent = st.accent;

    // The month's name, then the arrows with Today between them.
    let arrows_x = r.right() - 26.0;
    let today_w = 44.0;
    let back_x = arrows_x - today_w - 26.0;
    let full = MONTH_LONG[usize::from(month.1.clamp(1, 12)) - 1];
    let name_st = TextStyle::headline().weight(Weight::Bold);
    let year = month.0.to_string();
    let year_st = TextStyle::headline().color(palette::TEXT_DIM).tabular();
    let year_w = ui.c.measure(&year, &year_st, 60.0).0.ceil() + 1.0;
    let x = r.x + 4.0;
    let fits = |ui: &mut Ui, name: &str| x + ui.c.measure(name, &name_st, 200.0).0.ceil() + 5.0 + year_w <= back_x;
    // A narrow grid shortens the month of another year; this year's goes
    // without saying.
    let with_year = fits(ui, full);
    let name = if with_year || month.0 == month_of(today).0 { full } else { &full[..3] };
    let with_year = with_year || (name.len() < full.len() && fits(ui, name));
    let name_w = ui.c.measure(name, &name_st, 200.0).0.ceil();
    ui.c.text(name, Rect::new(x, r.y, name_w + 1.0, HEAD_H), &name_st);
    if with_year {
        ui.c.text(&year, Rect::new(x + name_w + 5.0, r.y, year_w, HEAD_H), &year_st);
    }
    let arrow_y = r.y + (HEAD_H - 26.0) / 2.0;
    let mut turn_by = 0;
    if ui.icon_button(wid("today.prev"), Rect::new(back_x, arrow_y, 26.0, 26.0), Icon::ChevronLeft, palette::TEXT_DIM, 14.0).clicked {
        turn_by = -1;
    }
    if ui.icon_button(wid("today.next"), Rect::new(arrows_x, arrow_y, 26.0, 26.0), Icon::ChevronRight, palette::TEXT_DIM, 14.0).clicked {
        turn_by = 1;
    }
    let today_r = Rect::new(back_x + 26.0, arrow_y, today_w, 26.0);
    let resp = ui.button(wid("today.today"), today_r);
    if resp.hovered || resp.pressed {
        ui.c.fill_rrect(today_r, 13.0, palette::SURFACE_HOVER);
    }
    ui.c.text("Today", today_r, &TextStyle::footnote().weight(Weight::Semibold).color(accent).center());
    if resp.clicked {
        pick(st, today, today);
    }
    if turn_by != 0 {
        browse(st, turn_by, today);
    }

    let initials = TextStyle::caption().weight(Weight::Semibold).color(palette::TEXT_FAINT).center();
    for (col, s) in INITIALS.iter().enumerate() {
        ui.c.text(s, Rect::new(r.x + col as f32 * cell, r.y + INITIALS_Y, cell, 16.0), &initials);
    }

    let first = agenda::month_start(month.0, month.1);
    let dots = planner::dots(events(st), &st.store.planner.events, first, WEEKS * 7);

    let (mut alpha, mut shift) = (1.0, 0.0);
    if let Some((at, dir)) = st.ui.cal.turned {
        let t = ((st.now - at) / TURN_S).clamp(0.0, 1.0) as f32;
        if t < 1.0 && !ui.preview {
            let e = super::ease_out_cubic(t);
            (alpha, shift) = (0.2 + 0.8 * e, dir * 14.0 * (1.0 - e));
            ui.request_anim();
        } else {
            st.ui.cal.turned = None;
        }
    }
    let base = ui.c.alpha();
    let m0 = ui.c.save_transform();
    ui.c.set_alpha(base * alpha);
    ui.c.translate(shift, 0.0);
    let num = TextStyle::body().tabular().center();
    let mut pressed = None;
    for (i, day_dots) in dots.iter().enumerate() {
        let day = first + i as i64;
        let (row, col) = ((i / 7) as f32, i % 7);
        let c = Rect::new(r.x + col as f32 * cell, r.y + GRID_Y + row * CELL_H, cell, CELL_H);
        let resp = ui.button(wid_n("today.date", i as u64), c);
        if resp.clicked {
            pressed = Some(day);
        }
        let centre = Point::new(c.center().x, c.y + DAY_Y);
        let (y, m, d) = civil_from_days(day);
        let inside = (y, m) == month;
        let label = d.to_string();
        let num_r = Rect::new(c.x, centre.y - 11.0, c.w, 22.0);
        if day == today {
            ui.c.fill_circle(centre, DAY_R, accent);
            if day == picked {
                ui.c.stroke_circle(centre, DAY_R + 2.5, Color::white(0.9), 1.5);
            }
            ui.c.text(&label, num_r, &num.weight(Weight::Bold).color(ink_on(accent)));
        } else {
            if day == picked {
                ui.c.fill_circle(centre, DAY_R, palette::SURFACE_PRESSED);
                ui.c.stroke_circle(centre, DAY_R, Color::white(0.9), 1.5);
            } else if resp.hovered {
                ui.c.fill_circle(centre, DAY_R, palette::SURFACE_HOVER);
            }
            let ink = if !inside {
                palette::DISABLED
            } else if col >= 5 {
                palette::TEXT_DIM
            } else {
                palette::TEXT
            };
            let weight = if day == picked { Weight::Bold } else { Weight::Regular };
            ui.c.text(&label, num_r, &num.weight(weight).color(ink));
        }
        let n = day_dots.len();
        for (k, t) in day_dots.iter().enumerate() {
            let x = centre.x + (k as f32 - (n as f32 - 1.0) / 2.0) * 7.0;
            let color = tint(st, *t);
            ui.c.fill_circle(Point::new(x, c.y + DOTS_Y), 2.25, if inside { color } else { color.mul_alpha(0.45) });
        }
    }
    ui.c.restore_transform(m0);
    ui.c.set_alpha(base);
    if let Some(day) = pressed {
        pick(st, day, today);
        // The arrows are the calendar's now, unless a line is being written.
        if st.ui.cal.view != View::Edit && st.ui.cal.quick.is_empty() {
            ui.focus_text(wid(KEYS_ID), 0);
        }
    }
}

// ------------------------------------------------------------------ the day

fn draw_day(ui: &mut Ui, st: &mut AppState, r: Rect, today: i64) {
    let (day, items, focus) = day_now(st, today);
    let accent = st.accent;
    let head_w = (r.w - 36.0).max(0.0);
    ui.c.text(&planner::date_name(day, today), Rect::new(r.x, r.y, head_w, 24.0), &TextStyle::value().weight(Weight::Bold));
    let sub = format!("{} \u{b7} {}", planner::weekday_name(day), planner::relative(day, today));
    ui.c.text(&sub, Rect::new(r.x, r.y + 24.0, head_w, 16.0), &TextStyle::footnote().color(if day == today { accent } else { palette::TEXT_DIM }));
    let plus = Rect::new(r.right() - 30.0, r.y + 5.0, 30.0, 30.0);
    ui.c.fill_circle(plus.center(), 15.0, palette::SURFACE);
    if ui.icon_button(wid("today.add"), plus, Icon::Plus, accent, 15.0).clicked {
        new_event(st, today);
        ui.request_repaint();
    }

    let bottom = r.bottom() - QUICK_H - 6.0;
    let view = Rect::new(r.x, r.y + LIST_Y, r.w, (bottom - r.y - LIST_Y).max(0.0));
    if items.is_empty() {
        draw_empty(ui, st, view, day, today);
    } else {
        let max = (items.len() as f32 * ROW_H - view.h).max(0.0);
        st.ui.cal.scroll = ui.scroll(view, st.ui.cal.scroll.min(max), max, WHEEL_STEP);
        let scroll = st.ui.cal.scroll;
        let mut open = None;
        ui.c.clip(view);
        for (i, item) in items.iter().enumerate() {
            let row = Rect::new(view.x, view.y + i as f32 * ROW_H - scroll, view.w, ROW_H);
            let Some(hit) = intersect(row, view) else { continue };
            let resp = ui.button(wid_n("today.row", i as u64), hit);
            if resp.hovered || resp.pressed {
                ui.c.fill_rrect(row, 10.0, palette::SURFACE);
            }
            if resp.clicked {
                open = reference(st, item);
            }
            let held = focus.filter(|f| f.0 == i);
            let mut right = row.right() - 6.0;
            // Join on the meeting on now or next, while its row is whole.
            if let (Some(_), Some(join)) = (held, &item.join) {
                let w = ui.pill_width("Join", false, true);
                let b = Rect::new(right - w, row.center().y - PILL_SMALL / 2.0, w, PILL_SMALL);
                if b.y >= view.y - 0.5 && b.bottom() <= view.bottom() + 0.5 && ui.pill(wid("today.join"), b, "Join", None, PillStyle::Primary(accent)).clicked {
                    st.cmd(Command::OpenUrl(join.clone()));
                    open = None;
                }
                right = b.x - 8.0;
            }
            ui.c.fill_rrect(Rect::new(row.x + 4.0, row.y + 8.0, 3.0, ROW_H - 16.0), 1.5, tint(st, item.tint));
            let x = row.x + 16.0;
            let w = (right - x).max(0.0);
            ui.c.text(&item.title, Rect::new(x, row.y + 5.0, w, 18.0), &TextStyle::body().weight(Weight::Semibold));
            let small = TextStyle::footnote().tabular();
            let mut line = planner::times(item, st.settings.use_24h);
            let sub_r = Rect::new(x, row.y + 23.0, w, 16.0);
            if let Some((_, on, min)) = held {
                // What is left first: the room runs out at the end.
                let left = if on { format!("{} left", planner::span(min)) } else { format!("in {}", planner::span(min)) };
                let left_st = small.weight(Weight::Semibold).color(accent);
                let left_w = ui.c.measure(&left, &left_st, w).0.ceil();
                ui.c.text(&left, sub_r, &left_st);
                let rest = Rect::new(sub_r.x + left_w, sub_r.y, (sub_r.w - left_w).max(0.0), sub_r.h);
                // A narrow row says the start alone rather than cut the end.
                let dim = small.color(palette::TEXT_DIM);
                let mut after = format!("  \u{b7}  {line}");
                if !item.all_day && ui.c.measure(&after, &dim, 400.0).0 > rest.w {
                    after = format!("  \u{b7}  {}", planner::clock(item.start, st.settings.use_24h));
                }
                ui.c.text(&after, rest, &dim);
            } else {
                if let Some(p) = &item.place {
                    line = format!("{line}  \u{b7}  {p}");
                }
                ui.c.text(&line, sub_r, &small.color(palette::TEXT_DIM));
            }
        }
        if scroll > 0.5 {
            fade(ui, Rect::new(view.x, view.y, view.w, FADE), true);
        }
        if scroll < max - 0.5 {
            fade(ui, Rect::new(view.x, view.bottom() - FADE, view.w, FADE), false);
        }
        ui.c.unclip();
        if let Some(r) = open {
            (st.ui.cal.view, st.ui.cal.scroll) = (View::Details(r), 0.0);
            ui.request_repaint();
        }
    }

    let line = Rect::new(r.x, r.bottom() - QUICK_H, r.w, QUICK_H);
    if st.ui.cal.undo.is_some() {
        draw_undo(ui, st, line, today);
        return;
    }
    let hint = if r.w < 270.0 { "Dentist 15:30" } else { "New event: Dentist 15:30" };
    let resp = ui.text_input_row(wid(QUICK_ID), line, &mut st.ui.cal.quick, hint, planner::MAX_TITLE, accent, Some(Icon::Plus));
    if resp.submitted {
        add_quick(st, today);
        ui.input.caret = st.ui.cal.quick.chars().count();
    }
}

fn draw_empty(ui: &mut Ui, st: &mut AppState, r: Rect, day: i64, today: i64) {
    let linked = st.agenda.is_some();
    let h = 22.0 + 12.0 + PILL_SMALL + if linked { 0.0 } else { 30.0 };
    let mut y = r.y + ((r.h - h) / 2.0).max(0.0);
    let text = match day.cmp(&today) {
        std::cmp::Ordering::Less => "Nothing on this day",
        std::cmp::Ordering::Equal => "Nothing planned today",
        std::cmp::Ordering::Greater => "A free day",
    };
    ui.c.text(text, Rect::new(r.x, y, r.w, 22.0), &TextStyle::body().color(palette::TEXT_DIM).center());
    y += 34.0;
    let w = ui.pill_width("Add event", true, true);
    let b = Rect::new(r.center().x - w / 2.0, y, w, PILL_SMALL);
    if ui.pill(wid("today.add-empty"), b, "Add event", Some(Icon::Plus), PillStyle::Primary(st.accent)).clicked {
        new_event(st, today);
        ui.request_repaint();
    }
    if !linked {
        let style = TextStyle::footnote().color(palette::TEXT_FAINT);
        let label = "Add a calendar link";
        let w = ui.c.measure(label, &style, r.w).0.ceil() + 1.0;
        let at = Rect::new(r.center().x - w / 2.0, y + PILL_SMALL + 10.0, w, 18.0);
        if link(ui, wid("today.add-calendar"), at, label, style) {
            st.cmd(Command::OpenSection(crate::settings_window::Section::Calendar));
        }
    }
}

fn draw_undo(ui: &mut Ui, st: &mut AppState, r: Rect, today: i64) {
    let w = ui.pill_width("Undo", true, true);
    let b = Rect::new(r.right() - w, r.y + (r.h - PILL_SMALL) / 2.0, w, PILL_SMALL);
    let title = st.ui.cal.undo.as_ref().map_or(String::new(), |(e, _)| format!("Deleted \u{201c}{}\u{201d}", e.title));
    ui.c.text(&title, Rect::new(r.x + 8.0, r.y, (b.x - r.x - 16.0).max(0.0), r.h), &TextStyle::footnote().color(palette::TEXT_DIM));
    let accent = st.accent;
    if ui.pill(wid("today.undo"), b, "Undo", Some(Icon::Undo), PillStyle::UtilityAccent(accent)).clicked {
        if let Some((e, _)) = st.ui.cal.undo.take() {
            let day = e.day_num();
            st.store.planner.restore(e);
            st.save();
            if let Some(day) = day {
                pick(st, day, today);
            }
        }
    }
}

// ------------------------------------------------------------------ details

/// Everything the details say.
struct Shown {
    title: String,
    date: String,
    time: String,
    tint: Tint,
    place: Option<String>,
    calendar: String,
    remind: Option<Remind>,
    notes: Option<String>,
    join: Option<String>,
    page: Option<String>,
    own: Option<u64>,
}

fn shown(st: &AppState, r: &Ref, day: i64, today: i64) -> Option<Shown> {
    let use_24h = st.settings.use_24h;
    let long = |d: i64| format!("{} {}", planner::weekday_name(d), planner::date_name(d, today));
    match r {
        Ref::Own(id) => {
            let e = st.store.planner.get(*id)?;
            let d = e.day_num()?;
            let item = planner::day_items(&[], std::slice::from_ref(e), d).pop()?;
            let time = if item.all_day { "All day".into() } else { format!("{}  \u{b7}  {}", planner::times(&item, use_24h), planner::span(i32::from(e.len))) };
            Some(Shown { title: e.title.clone(), date: long(d), time, tint: item.tint, place: None, calendar: "My events".into(), remind: Some(e.remind), notes: None, join: None, page: None, own: Some(*id) })
        }
        Ref::Feed { calendar, start, title } => {
            let e = events(st).iter().find(|e| e.calendar == *calendar && e.start == *start && e.title == *title)?;
            let (first, end) = (agenda::day_num(&e.start)?, agenda::day_num(&e.end)?);
            let last = if e.all_day { (end - 1).max(first) } else { end };
            // On one day: its times. Over several: from and to.
            let on = day.clamp(first, last);
            let item = planner::day_items(std::slice::from_ref(e), &[], on).pop();
            let (date, time) = match item {
                Some(i) if first == last => {
                    let length = if i.all_day { String::new() } else { format!("  \u{b7}  {}", planner::span(i.end - i.start)) };
                    (long(first), format!("{}{length}", planner::times(&i, use_24h)))
                }
                _ if e.all_day => (format!("{} \u{2013}", long(first)), long(last)),
                _ => {
                    let at = |s: &str, d: i64| {
                        let part = |r: std::ops::Range<usize>| s.get(r).and_then(|v| v.parse::<i32>().ok()).unwrap_or(0);
                        format!("{}, {}", planner::date_name(d, today), planner::clock(part(11..13) * 60 + part(14..16), use_24h))
                    };
                    (format!("{} \u{2013}", at(&e.start, first)), at(&e.end, end))
                }
            };
            let name = st.calendars.rows.iter().find(|c| c.id == *calendar).map_or_else(|| "Linked calendar".to_string(), |c| c.name.clone());
            let join = e.join.clone().filter(|j| agenda::join_ok(j));
            let place = e.place.clone().filter(|p| !p.is_empty()).or_else(|| join.as_deref().map(|j| agenda::meeting_service(j).to_string()));
            let title = if e.title.trim().is_empty() { "Busy".into() } else { e.title.clone() };
            Some(Shown { title, date, time, tint: Tint::Calendar(*calendar), place, calendar: name, remind: None, notes: e.description.clone(), join, page: e.link.clone().filter(|l| agenda::open_ok(l)), own: None })
        }
    }
}

fn copied(s: &Shown) -> String {
    let mut lines = vec![s.title.clone(), format!("{}, {}", s.date, s.time.replace("  \u{b7}  ", ", "))];
    lines.extend(s.place.clone());
    lines.extend(s.join.clone().or_else(|| s.page.clone()));
    lines.join("\n")
}

fn draw_details(ui: &mut Ui, st: &mut AppState, r: Rect, event: Ref, today: i64) {
    let day = st.ui.cal.pick.unwrap_or(today);
    let Some(s) = shown(st, &event, day, today) else {
        // Gone with a refresh: back to the day.
        st.ui.cal.view = View::Day;
        ui.request_repaint();
        return;
    };
    let accent = st.accent;
    if back(ui, st, r, "Back") {
        (st.ui.cal.view, st.ui.cal.scroll) = (View::Day, 0.0);
        ui.request_repaint();
    }
    if let Some(id) = s.own {
        let w = ui.pill_width("Edit", false, true);
        let edit = Rect::new(r.right() - w, r.y, w, BAR_H);
        if ui.pill(wid("today.edit"), edit, "Edit", None, PillStyle::Neutral).clicked {
            edit_event(st, id);
            ui.request_repaint();
        }
        if ui.icon_button(wid("today.delete"), Rect::new(edit.x - 34.0, r.y, 28.0, 28.0), Icon::Trash, palette::RED, 15.0).clicked {
            delete(st, id);
            ui.request_repaint();
        }
    }

    let actions = Rect::new(r.x, r.bottom() - BAR_H, r.w, BAR_H);
    let view = Rect::new(r.x, r.y + BAR_H + 12.0, r.w, actions.y - r.y - BAR_H - 20.0);

    // Laid out first: how tall the words are decides the scroll.
    let title_st = TextStyle::headline().weight(Weight::Bold).wrap().top();
    let title_w = (view.w - 16.0).max(0.0);
    let title_h = ui.c.measure(&s.title, &title_st, title_w).1.min(62.0).ceil();
    let field_st = TextStyle::footnote().wrap().top();
    let value_x = 68.0;
    let value_w = (view.w - value_x).max(0.0);
    let mut fields: Vec<(&str, String)> = Vec::new();
    fields.extend(s.place.clone().map(|p| ("Where", p)));
    fields.push(("Calendar", s.calendar.clone()));
    fields.extend(s.remind.map(|m| ("Alert", m.label().to_string())));
    fields.extend(s.notes.clone().map(|n| ("Notes", n)));
    let heights: Vec<f32> = fields.iter().map(|(_, v)| ui.c.measure(v, &field_st, value_w).1.ceil()).collect();
    let total = title_h + 6.0 + 34.0 + 14.0 + heights.iter().map(|h| h + 8.0).sum::<f32>();
    let max = (total - view.h).max(0.0);
    st.ui.cal.scroll = ui.scroll(view, st.ui.cal.scroll.min(max), max, WHEEL_STEP);

    ui.c.clip(view);
    let mut y = view.y - st.ui.cal.scroll;
    ui.c.fill_rrect(Rect::new(view.x + 1.0, y + 2.0, 3.0, title_h + 6.0 + 34.0 - 4.0), 1.5, tint(st, s.tint));
    let x = view.x + 16.0;
    ui.c.text(&s.title, Rect::new(x, y, title_w, title_h), &title_st);
    y += title_h + 6.0;
    let dim = TextStyle::footnote().tabular().color(palette::TEXT_DIM);
    ui.c.text(&s.date, Rect::new(x, y, title_w, 17.0), &dim);
    ui.c.text(&s.time, Rect::new(x, y + 17.0, title_w, 17.0), &dim);
    y += 34.0 + 14.0;
    for ((label, value), h) in fields.iter().zip(&heights) {
        ui.c.text(label, Rect::new(view.x, y, value_x - 8.0, *h), &TextStyle::footnote().color(palette::TEXT_FAINT).top());
        ui.c.text(value, Rect::new(view.x + value_x, y, value_w, *h), &field_st);
        y += h + 8.0;
    }
    if st.ui.cal.scroll > 0.5 {
        fade(ui, Rect::new(view.x, view.y, view.w, FADE), true);
    }
    if st.ui.cal.scroll < max - 0.5 {
        fade(ui, Rect::new(view.x, view.bottom() - FADE, view.w, FADE), false);
    }
    ui.c.unclip();

    let mut x = actions.x;
    let mut button = |ui: &mut Ui, id: &str, label: &str, icon: Option<Icon>, style: PillStyle| {
        let w = ui.pill_width(label, icon.is_some(), true);
        let b = Rect::new(x, actions.y, w, BAR_H);
        x += w + crate::ui::PILL_GAP;
        ui.pill(wid(id), b, label, icon, style).clicked
    };
    if let Some(join) = &s.join {
        if button(ui, "today.details-join", "Join", None, PillStyle::Primary(accent)) {
            st.cmd(Command::OpenUrl(join.clone()));
        }
    }
    if let Some(page) = &s.page {
        if button(ui, "today.open", "Open link", Some(Icon::Open), PillStyle::Neutral) {
            st.cmd(Command::OpenUrl(page.clone()));
        }
    }
    if button(ui, "today.copy", "Copy", Some(Icon::Copy), PillStyle::Neutral) {
        st.cmd(Command::Calendar(CalendarCmd::Copy(copied(&s))));
    }
}

/// "‹ Back" at the top left.
fn back(ui: &mut Ui, st: &AppState, r: Rect, label: &str) -> bool {
    let style = TextStyle::body().color(st.accent);
    let w = ui.c.measure(label, &style, 100.0).0.ceil();
    let hit = Rect::new(r.x - 4.0, r.y, w + 26.0, BAR_H);
    let resp = ui.button(wid("today.back"), hit);
    if resp.hovered || resp.pressed {
        ui.c.fill_rrect(hit, BAR_H / 2.0, palette::SURFACE);
    }
    ui.c.icon(Icon::ChevronLeft, Rect::new(r.x, r.y + 7.0, 14.0, 14.0), st.accent);
    ui.c.text(label, Rect::new(r.x + 17.0, r.y, w + 1.0, BAR_H), &style);
    resp.clicked
}

// ------------------------------------------------------------------ editor

/// "‹ value ›", also turned by the wheel: -1, 0 or +1.
fn stepper(ui: &mut Ui, name: &str, r: Rect, value: &str) -> i32 {
    let w = r.w.min(168.0);
    let mut by = 0;
    if ui.icon_button(wid_n(name, 0), Rect::new(r.x, r.center().y - 13.0, 26.0, 26.0), Icon::ChevronLeft, palette::TEXT_DIM, 13.0).clicked {
        by = -1;
    }
    ui.c.text(value, Rect::new(r.x + 26.0, r.y, w - 52.0, r.h), &TextStyle::body().tabular().center());
    if ui.icon_button(wid_n(name, 1), Rect::new(r.x + w - 26.0, r.center().y - 13.0, 26.0, 26.0), Icon::ChevronRight, palette::TEXT_DIM, 13.0).clicked {
        by = 1;
    }
    let wheel = ui.wheel_in(Rect::new(r.x, r.y, w, r.h));
    if wheel != 0.0 {
        by = if wheel > 0.0 { -1 } else { 1 };
    }
    if by != 0 {
        ui.request_repaint();
    }
    by
}

/// The next quarter hour below or above, round the clock.
fn step_start(start: u16, by: i32) -> u16 {
    let s = i32::from(start);
    let next = if by > 0 { (s / 15 + 1) * 15 } else { (s + 14) / 15 * 15 - 15 };
    next.rem_euclid(1440) as u16
}

fn step_len(len: u16, by: i32) -> u16 {
    let l = planner::LENGTHS;
    let next = if by > 0 { l.iter().find(|x| **x > len) } else { l.iter().rev().find(|x| **x < len) };
    next.copied().unwrap_or(len)
}

fn draw_editor(ui: &mut Ui, st: &mut AppState, r: Rect, compact: bool, today: i64) {
    let accent = st.accent;
    if back(ui, st, r, "Cancel") {
        (st.ui.cal.view, st.ui.cal.form) = (View::Day, Form::default());
        ui.request_repaint();
        return;
    }
    let w = ui.pill_width("Save", false, true);
    let save = Rect::new(r.right() - w, r.y, w, BAR_H);
    let saved = ui.pill(wid("today.save"), save, "Save", None, PillStyle::Primary(accent)).clicked;

    let title = Rect::new(r.x, r.y + BAR_H + 8.0, r.w, 32.0);
    if std::mem::take(&mut st.ui.cal.form.grab) {
        ui.focus_text(wid(TITLE_ID), st.ui.cal.form.title.chars().count());
    }
    let hint = if st.ui.cal.form.id.is_some() { "Title" } else if r.w < 270.0 { "Dentist 15:30" } else { "Title, e.g. Dentist 15:30" };
    let resp = ui.text_input_row(wid(TITLE_ID), title, &mut st.ui.cal.form.title, hint, planner::MAX_TITLE, accent, Some(Icon::Calendar));
    if resp.cancelled {
        (st.ui.cal.view, st.ui.cal.form) = (View::Day, Form::default());
        ui.focus_text(wid(KEYS_ID), 0);
        ui.request_repaint();
        return;
    }
    if saved || resp.submitted {
        save_form(st, today);
        ui.focus_text(wid(KEYS_ID), 0);
        ui.request_repaint();
        return;
    }

    // What the title says shows in the fields at once.
    let d = drafted(&st.ui.cal.form, today);
    let label_w = if compact { LABEL_W_NARROW } else { LABEL_W };
    let label_st = TextStyle::footnote().color(palette::TEXT_FAINT);
    let mut y = title.bottom() + 6.0;
    let mut field = |ui: &mut Ui, label: &str| {
        let row = Rect::new(r.x, y, r.w, FIELD_H);
        ui.c.text(label, Rect::new(row.x + 4.0, row.y, label_w - 4.0, row.h), &label_st);
        y += FIELD_H;
        Rect::new(row.x + label_w, row.y, (row.w - label_w).max(0.0), row.h)
    };

    let at = field(ui, "Day");
    let (_, m, num) = civil_from_days(d.day);
    let text = format!("{} {num} {}", &planner::weekday_name(d.day)[..3], &MONTH_LONG[usize::from(m) - 1][..3]);
    let by = stepper(ui, "today.day", at, &text);
    if by != 0 {
        pick(st, d.day + i64::from(by), today);
    }

    let at = field(ui, "All day");
    let all_day = d.start.is_none();
    let track = Rect::new(at.x + 6.0, at.center().y - 10.0, 36.0, 20.0);
    let resp = ui.button(wid("today.all-day"), Rect::new(at.x, at.y, 52.0, at.h));
    let fill = if all_day { accent } else if resp.hovered { palette::SURFACE_PRESSED } else { palette::TRACK };
    ui.c.fill_rrect(track, 10.0, fill);
    ui.c.fill_circle(Point::new(if all_day { track.right() - 10.0 } else { track.x + 10.0 }, track.center().y), 8.0, palette::ON_ACCENT);
    if resp.clicked {
        let f = &mut st.ui.cal.form;
        f.start = if all_day { Some(9 * 60) } else { None };
        f.time_set = true;
        ui.request_repaint();
    }

    if let Some(start) = d.start {
        let at = field(ui, "Starts");
        let by = stepper(ui, "today.start", at, &planner::clock(i32::from(start), st.settings.use_24h));
        if by != 0 {
            let f = &mut st.ui.cal.form;
            (f.start, f.len, f.time_set) = (Some(step_start(start, by)), d.len, true);
        }
        let at = field(ui, "Length");
        let by = stepper(ui, "today.length", at, &planner::span(i32::from(d.len)));
        if by != 0 {
            let f = &mut st.ui.cal.form;
            (f.start, f.len, f.time_set) = (Some(start), step_len(d.len, by), true);
        }
    }

    let at = field(ui, "Colour");
    let step = (at.w / COLOURS.len() as f32).min(24.0);
    for (i, color) in COLOURS.iter().enumerate() {
        let hit = Rect::new(at.x + i as f32 * step, at.y, step, at.h);
        let resp = ui.button(wid_n("today.colour", i as u64), hit);
        let c = Point::new(hit.center().x, hit.center().y);
        ui.c.fill_circle(c, if resp.hovered { 7.5 } else { 6.5 }, *color);
        if usize::from(st.ui.cal.form.colour) == i {
            ui.c.stroke_circle(c, 9.5, Color::white(0.9), 1.5);
        }
        if resp.clicked {
            st.ui.cal.form.colour = i as u8;
        }
    }

    let at = field(ui, "Alert");
    let names: [&str; 4] = if at.w < 200.0 { ["Off", "Start", "10m", "1h"] } else { ["None", "At start", "10 min", "1 hour"] };
    let seg = (at.w.min(248.0) / 4.0).floor();
    ui.c.fill_rrect(Rect::new(at.x, at.center().y - 12.0, seg * 4.0, 24.0), 12.0, palette::SURFACE);
    for (i, (remind, name)) in Remind::ALL.into_iter().zip(names).enumerate() {
        let b = Rect::new(at.x + i as f32 * seg, at.center().y - 12.0, seg, 24.0);
        let resp = ui.button(wid_n("today.alert", i as u64), b);
        let on = d.remind == remind;
        if on {
            ui.c.fill_rrect(b.inset(2.0, 2.0), 10.0, palette::SURFACE_PRESSED);
        }
        let ink = if on || resp.hovered { palette::TEXT } else { palette::TEXT_DIM };
        ui.c.text(name, b, &TextStyle::caption().weight(Weight::Semibold).color(ink).center());
        if resp.clicked {
            st.ui.cal.form.remind = Some(remind);
        }
    }

    if let Some(id) = st.ui.cal.form.id {
        let label = "Delete event";
        let style = TextStyle::footnote().weight(Weight::Semibold).color(palette::RED);
        let w = ui.c.measure(label, &style, r.w).0.ceil() + 1.0;
        let at = Rect::new(r.x + 4.0, r.bottom() - 20.0, w, 20.0);
        let resp = ui.button(wid("today.delete"), at);
        ui.c.text(label, at, &if resp.hovered { style.color(Color::lerp(palette::RED, Color::white(1.0), 0.25)) } else { style });
        if resp.clicked {
            delete(st, id);
            ui.request_repaint();
        }
    }
}

// ------------------------------------------------------------------ helpers

fn intersect(a: Rect, b: Rect) -> Option<Rect> {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = a.right().min(b.right());
    let y1 = a.bottom().min(b.bottom());
    (x1 > x0 && y1 > y0).then(|| Rect::new(x0, y0, x1 - x0, y1 - y0))
}

/// The island's black over a list's edge (none on Glass, which has no solid
/// ground to fade into).
fn fade(ui: &mut Ui, r: Rect, top: bool) {
    super::tasks::fade(ui, r, top);
}

/// Text colour that stays legible on an accent fill.
fn ink_on(fill: Color) -> Color {
    if fill.luminance() > 0.6 {
        palette::ON_ACCENT_DARK
    } else {
        palette::ON_ACCENT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn months_step_over_the_years_end() {
        assert_eq!(step_month((2026, 12), 1), (2027, 1));
        assert_eq!(step_month((2027, 1), -1), (2026, 12));
        assert_eq!(step_month((MONTH_FIRST, 1), -1), (MONTH_FIRST, 1));
    }

    #[test]
    fn the_steppers_move_by_quarters_and_set_lengths() {
        assert_eq!((step_start(9 * 60 + 5, 1), step_start(9 * 60 + 5, -1), step_start(9 * 60, -1)), (9 * 60 + 15, 9 * 60, 8 * 60 + 45));
        assert_eq!((step_start(1430, 1), step_start(0, -1)), (0, 1425));
        assert_eq!((step_len(60, 1), step_len(60, -1), step_len(100, 1), step_len(480, 1), step_len(15, -1)), (90, 45, 120, 480, 15));
    }

    #[test]
    fn a_new_events_title_says_its_day_and_time_until_the_buttons_do() {
        let today = agenda::day_num("2026-12-29").unwrap();
        let mut f = Form { title: "Dentist tomorrow 15:30".into(), day: today, start: Some(540), len: 60, ..Default::default() };
        let d = drafted(&f, today);
        assert_eq!((d.title.as_str(), d.day - today, d.start, d.remind), ("Dentist", 1, Some(930), Remind::Min10));
        (f.day_set, f.time_set, f.start) = (true, true, None);
        let d = drafted(&f, today);
        assert_eq!((d.title.as_str(), d.day - today, d.start, d.remind), ("Dentist", 0, None, Remind::None));
        f.id = Some(1);
        assert_eq!(drafted(&f, today).title, "Dentist tomorrow 15:30", "an old event's title is its own");
    }

    #[test]
    fn a_half_written_event_survives_the_island_closing() {
        let mut c = CalendarUi { view: View::Edit, pick: Some(5), ..Default::default() };
        c.form.title = "Lunch".into();
        c.reset();
        assert_eq!((c.view.clone(), c.pick), (View::Edit, Some(5)));
        c.form.title.clear();
        c.quick = "x".into();
        c.reset();
        assert_eq!((c.view, c.pick, c.quick.as_str()), (View::Day, None, "x"));
    }
}

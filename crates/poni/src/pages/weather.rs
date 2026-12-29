//! Sun & weather tab, while that add-on is on. On the left, the next of the
//! day's five moments (first light, sunrise, noon, sunset, last light) and a
//! countdown to it in hours, minutes and seconds, with its time beside it. On
//! the right, today on one arc: the five as dots, the sun or the moon where
//! the day stands now, the part gone brighter than the part to come, and each
//! one's name and time under its dot (past ones dim, the next one lit). Above
//! the arc: the moon's phase, and in one line the temperature, the sky, high
//! and low and the day's length. Then whether the pop-ups make a sound, the
//! hours and days of the forecast (in place of the arc) and the reminder.
//! "Change place" swaps in the picker.
//!
//! The sun and the moon are worked out here (`poni_core::sky`), so they work
//! offline; the forecast comes from the app (`services::weather`). Times are
//! on the place's own clock.
//!
//! The countdown ticks once a second while the page is open ([`next_wake`])
//! and someone is at the PC; nothing runs for it otherwise.

use super::weather_art as art;
use crate::commands::Command;
use crate::gfx::{TextStyle, Weight};
use crate::icons::Icon;
use crate::state::{AppState, Locate};
use crate::ui::{wid, wid_n, PillStyle, Ui, PILL_SMALL};
use poni_core::datetime::{civil_from_days, fmt_clock, weekday_from_days, LocalDateTime, MONTH_SHORT, WEEKDAY_SHORT};
use poni_core::geom::{palette, Color, Point, Rect};
use poni_core::settings::WeatherPlace;
use poni_core::sky::{self, DayKind, Moment, DAY_S, HORIZON};
use poni_core::svgpath::Seg;
use poni_core::weather::openmeteo::{CREDIT, CREDIT_URL};
use poni_core::weather::{coarse, words, Sky, Units, REFRESH_S};
use std::f32::consts::PI;
use std::time::{SystemTime, UNIX_EPOCH};

const HEIGHT: f32 = 146.0;
const EMPTY_H: f32 = 176.0;
/// The next moment's column; the arc takes the rest, at least [`SLOT_MIN`]
/// for each time under its dot (the column narrows for that on a narrow
/// island, down to [`LEFT_MIN`], where the countdown still fits).
const LEFT_W: f32 = 232.0;
const LEFT_MIN: f32 = 190.0;
const SLOT_MIN: f32 = 50.0;
const COL_GAP: f32 = 12.0;
/// The left column's rows: the name, the countdown (its time and day beside
/// it, [`AT_GAP`] after it), the place.
const NAME_H: f32 = 22.0;
const COUNT_Y: f32 = 22.0;
const COUNT_H: f32 = 38.0;
const AT_GAP: f32 = 14.0;
const PLACE_Y: f32 = 70.0;
/// The arc, from the area's top: the moon and the weather in the first row,
/// the arc's ends and its top under them, then each name and time under the
/// dots.
const INFO_H: f32 = 15.0;
/// At least this between the moon and the weather on that row.
const INFO_GAP: f32 = 12.0;
const ARC_END_Y: f32 = 56.0;
const ARC_TOP_Y: f32 = 28.0;
const LABEL_Y: f32 = 64.0;
const TIME_Y: f32 = 78.0;
/// The five sit at the middles of equal slots along the arc; the night before
/// and after runs out to its ends.
const SLOTS: [f32; 5] = [0.1, 0.3, 0.5, 0.7, 0.9];
/// The dotted line: a dot this often (DIPs), kept this clear of the moments'
/// dots and of the sun or moon.
const LINE_STEP: f32 = 6.0;
const LINE_DOT: f32 = 1.15;
const DOT_CLEAR: f32 = 11.0;
const MARK_CLEAR: f32 = 12.0;
const DOT_R: f32 = 3.5;
/// The next moment: a ring in the accent around a smaller dot, so the sun
/// reads as arriving in it as the time comes (the ring clears its glow).
const NEXT_RING: f32 = 9.5;
const NEXT_DOT: f32 = 3.0;
const SUN_R: f32 = 5.0;
const SUN_HALO: f32 = 8.0;
const MOON_R: f32 = 8.0;
const MOON_ICON: f32 = 12.0;
/// The day gone and the day to come along the line; the dots, past and later;
/// the words of past moments.
const GONE: Color = Color::white(0.42);
const TO_COME: Color = Color::white(0.16);
const PAST_DOT: Color = Color::white(0.30);
const LATER_DOT: Color = Color::white(0.62);
const PAST_TEXT: Color = Color::white(0.40);
/// The moon's lavender (the night side of the arc).
const MOON: Color = Color::hex(0xB9AEF7);
const FOOT_Y: f32 = 114.0;
const FOOT_H: f32 = 28.0;
/// The forecast in place of the arc: the hours, the days, its bottom row.
const HOURS_H: f32 = 62.0;
const DAYS_H: f32 = 52.0;
const GAP: f32 = 4.0;
/// An hour's cell is at least this wide; the strip shows whole cells.
const HOUR_W: f32 = 48.0;
const BOX: Color = Color::white(0.055);
/// The picker: the search row, two columns of results, a line under them.
const SEARCH_H: f32 = 32.0;
const RESULT_H: f32 = 26.0;
/// Typing rests this long before a search goes out.
const DEBOUNCE_S: f64 = 0.45;
/// Where location is allowed for Notchera: Windows' Settings › Privacy &
/// security › Location, or the Mac's System Settings › Privacy & Security ›
/// Location Services.
const LOCATION_SETTINGS: &str =
    if cfg!(windows) { "ms-settings:privacy-location" } else { "x-apple.systempreferences:com.apple.preference.security?Privacy_LocationServices" };
const DENIED_HINT: &str = if cfg!(windows) {
    "Windows' location is off for Notchera. Turn it on, or search for your place."
} else {
    "Location Services is off for Notchera. Turn it on, or search for your place."
};
const UNKNOWN_HINT: &str = "The location couldn't be found. Search for your place instead.";
/// What a place is called until the nearest city's name is known.
pub const MY_LOCATION: &str = "My location";

pub fn height(st: &AppState) -> f32 {
    if st.weather.picking || st.settings.weather.place.is_none() {
        EMPTY_H
    } else {
        HEIGHT
    }
}

/// The countdown's next second, or the search's turn, on the app's clock
/// (mono seconds). The app asks only while the page is open and someone is at
/// the PC.
pub fn next_wake(st: &AppState) -> Option<f64> {
    if st.weather.picking {
        let (typed, at) = &st.weather.typed;
        return (typed.trim().chars().count() >= 2 && *typed != st.weather.asked).then_some(at + DEBOUNCE_S);
    }
    st.settings.weather.place.as_ref()?;
    if st.weather.forecast_open && st.forecast().is_some() {
        return None;
    }
    // Right after the wall clock's next whole second, so each frame shows a new one.
    let into = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| f64::from(d.subsec_micros()) / 1e6);
    Some(crate::clock::mono() + 1.0 - into)
}
// ------------------------------------------------------------------ place

/// `place` becomes the place shown; its coordinates are kept rounded.
pub fn set_place(st: &mut AppState, mut place: WeatherPlace) {
    place.lat = coarse(place.lat);
    place.lng = coarse(place.lng);
    let moved = st.settings.weather.place.as_ref().is_none_or(|p| (p.lat, p.lng) != (place.lat, place.lng));
    if moved {
        // A new place: its forecast is fetched now, and nothing that already
        // passed there pops up.
        st.weather.failures = 0;
        st.weather.last_try = None;
        st.weather.sun_due = None;
        st.weather.remind = None;
        st.weather.scroll = [0.0; 2];
    }
    st.settings.weather.place = Some(place);
    st.cmd(Command::SaveSettings);
}

/// The place's clock, seconds east of UTC: the forecast's, else the one kept
/// with the place, else this PC's.
pub fn offset_s(st: &AppState) -> i64 {
    if let Some(f) = st.forecast() {
        return i64::from(f.offset_s);
    }
    let min = st.settings.weather.place.as_ref().and_then(|p| p.offset_min).unwrap_or_else(|| st.pc_offset_min());
    i64::from(min) * 60
}

fn local(unix: i64, offset: i64) -> LocalDateTime {
    let t = unix + offset;
    let (year, month, day) = civil_from_days(t.div_euclid(DAY_S));
    let s = t.rem_euclid(DAY_S);
    LocalDateTime { year, month, day, hour: (s / 3600) as u8, minute: (s / 60 % 60) as u8, second: (s % 60) as u8 }
}

/// A moment on the place's clock, to the nearest minute.
pub fn clock(st: &AppState, unix: i64, offset: i64) -> String {
    fmt_clock(&local((unix + 30).div_euclid(60) * 60, offset), st.settings.use_24h)
}

fn hour_label(st: &AppState, unix: i64, offset: i64) -> String {
    let t = local(unix, offset);
    if st.settings.use_24h {
        format!("{:02}:00", t.hour)
    } else {
        let h = match t.hour % 12 {
            0 => 12,
            h => h,
        };
        format!("{h} {}", if t.hour < 12 { "AM" } else { "PM" })
    }
}

/// "UTC+5", "UTC+5:30", "UTC\u{2212}3": the place's clock, named where it
/// isn't the PC's.
fn zone_label(offset_s: i64) -> String {
    let sign = if offset_s < 0 { '\u{2212}' } else { '+' };
    let m = offset_s.abs() / 60;
    match m % 60 {
        0 => format!("UTC{sign}{}", m / 60),
        rest => format!("UTC{sign}{}:{rest:02}", m / 60),
    }
}

// ------------------------------------------------------------------ the sun

/// The sun's day at the place shown.
#[derive(Clone, Debug)]
pub struct SunView {
    key: (u64, u64, i64),
    /// Today's five moments ([`Moment::ALL`]).
    today: [Option<i64>; 5],
    kind: DayKind,
    length_s: i64,
    next: Option<(Moment, i64)>,
}

/// Works the sun's day out again when the place or the date changed, and the
/// next moment once it has passed.
fn sun_view(st: &mut AppState) -> Option<SunView> {
    let p = st.settings.weather.place.as_ref()?;
    let (lat, lng) = (p.lat, p.lng);
    let (now, off) = (st.weather_now(), offset_s(st));
    let start = (now + off).div_euclid(DAY_S) * DAY_S - off;
    let key = (lat.to_bits(), lng.to_bits(), start);
    if st.weather.sun.as_ref().is_none_or(|v| v.key != key) {
        let day = sky::day(lat, lng, start);
        st.weather.sun = Some(SunView {
            key,
            today: sky::moments(lat, lng, start),
            kind: day.kind,
            length_s: day.length_s,
            next: sky::next_moment(lat, lng, now, off),
        });
    }
    let v = st.weather.sun.as_mut()?;
    if v.next.is_some_and(|(_, at)| at <= now) {
        v.next = sky::next_moment(lat, lng, now, off);
    }
    Some(v.clone())
}

/// "01:24:59": hours, minutes and seconds to go.
fn countdown(secs: i64) -> String {
    let s = secs.max(0);
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

/// The day's length, or that the sun doesn't set or rise.
fn day_length(kind: DayKind, secs: i64) -> String {
    let m = (secs + 30) / 60;
    match kind {
        DayKind::PolarDay => "Polar day".to_string(),
        DayKind::PolarNight => "Polar night".to_string(),
        DayKind::Normal => format!("Day {} h {:02} m", m / 60, m % 60),
    }
}

/// Where `now` sits along the day's arc, 0 (the place's midnight, the left
/// end) to 1 (the next midnight, the right end): each moment at the middle of
/// its slot ([`SLOTS`]), the time between two spread evenly between their
/// dots. A moment that doesn't happen is passed over.
fn day_pos(now: i64, midnight: i64, at: [Option<i64>; 5]) -> f32 {
    let (mut t0, mut p0) = (midnight, 0.0f32);
    let marks = at.iter().zip(SLOTS).filter_map(|(t, p)| t.map(|t| (t, p)));
    let last = at.iter().flatten().copied().max().map_or(0, |t| t + 1);
    for (t1, p1) in marks.chain([((midnight + DAY_S).max(last), 1.0)]) {
        if now < t1 {
            let k = ((now - t0) as f32 / (t1 - t0).max(1) as f32).clamp(0.0, 1.0);
            return p0 + (p1 - p0) * k;
        }
        (t0, p0) = (t1, p1);
    }
    1.0
}

/// The left column's width on an island `w` wide: [`LEFT_W`], less on a
/// narrow island so each moment keeps [`SLOT_MIN`] on the arc.
fn left_width(w: f32) -> f32 {
    (w - COL_GAP - 5.0 * SLOT_MIN).clamp(LEFT_MIN, LEFT_W)
}

// ------------------------------------------------------------------ page

pub fn draw(ui: &mut Ui, st: &mut AppState, area: Rect) {
    if st.weather.picking {
        picker(ui, st, area);
        return;
    }
    let Some(sun) = sun_view(st) else {
        no_place(ui, st, area);
        return;
    };
    if st.weather.forecast_open && st.forecast().is_some() {
        forecast_view(ui, st, area);
        return;
    }
    let accent = st.accent;
    let left_w = left_width(area.w);
    next_column(ui, st, Rect::new(area.x, area.y, left_w, FOOT_Y), &sun);

    // ---- Right: the moon and the weather, then today on its arc.
    let gx = area.x + left_w + COL_GAP;
    let arc = Rect::new(gx, area.y, area.right() - gx, FOOT_Y);
    info_row(ui, st, Rect::new(gx, area.y, arc.w, INFO_H), &sun);
    draw_day(ui, st, arc, &sun, accent);

    // ---- Footer. Left: Change place. Right, under the arc: the pop-ups'
    // sound, the forecast, the reminder.
    let fy = area.y + FOOT_Y;
    let py = fy + (FOOT_H - PILL_SMALL) / 2.0;
    let change_w = ui.pill_width("Change place", false, true);
    if ui.pill(wid("weather.change"), Rect::new(area.x, py, change_w, PILL_SMALL), "Change place", None, PillStyle::Utility).clicked {
        open_picker(st);
    }
    let names = ["Tone", "Silent"];
    // Never over the pill when the column narrows.
    let sx = gx.max(area.x + change_w + COL_GAP);
    if let Some(i) = super::settings::picker(ui, "weather.sound", sx, fy + 2.0, 24.0, &names, usize::from(st.settings.weather.silent)) {
        st.settings.weather.silent = i == 1;
        st.cmd(Command::SaveSettings);
    }
    let before = "10 min before";
    let bw = ui.c.measure(before, &TextStyle::body(), 200.0).0.ceil() + 10.0 + 30.0;
    let on = st.settings.weather.remind_before;
    if super::settings::switch_row(ui, wid("weather.before"), Rect::new(area.right() - bw, fy, bw, FOOT_H), before, Some(on), accent) {
        st.settings.weather.remind_before = !on;
        st.cmd(Command::SaveSettings);
    }
    // Only where there's a forecast to show and room for it.
    if st.forecast().is_some() {
        let fx = sx + super::settings::picker_width(ui, &names) + 8.0;
        let fw = ui.pill_width("Forecast", false, true);
        if fx + fw + 8.0 <= area.right() - bw && ui.pill(wid("weather.forecast"), Rect::new(fx, py, fw, PILL_SMALL), "Forecast", None, PillStyle::Utility).clicked {
            st.weather.forecast_open = true;
        }
    }
}

/// The next moment, the time to it, its time and day; the place under them.
fn next_column(ui: &mut Ui, st: &AppState, r: Rect, sun: &SunView) {
    let Some(p) = st.settings.weather.place.as_ref() else { return };
    let (now, off) = (st.weather_now(), offset_s(st));
    let dim = TextStyle::caption().color(palette::TEXT_DIM);
    if let Some((moment, at)) = sun.next {
        ui.c.text(moment.name(), Rect::new(r.x, r.y, r.w, NAME_H), &TextStyle::value().color(st.accent));
        let count = countdown(at - now);
        let cs = TextStyle::display().weight(Weight::Medium).tabular();
        let cw = ui.c.measure(&count, &cs, r.w).0.ceil();
        ui.c.text(&count, Rect::new(r.x, r.y + COUNT_Y, cw + 2.0, COUNT_H), &cs);
        let ax = r.x + cw + AT_GAP;
        let aw = (r.right() - ax).max(0.0);
        let day = |t: i64| (t + off).div_euclid(DAY_S);
        let when = match day(at) - day(now) {
            0 => "today".to_string(),
            1 => "tomorrow".to_string(),
            _ => {
                let (_, month, date) = civil_from_days(day(at));
                format!("{date} {}", MONTH_SHORT[usize::from(month - 1)])
            }
        };
        ui.c.text(&clock(st, at, off), Rect::new(ax, r.y + COUNT_Y + 2.0, aw, 19.0), &TextStyle::headline().tabular());
        ui.c.text(&when, Rect::new(ax, r.y + COUNT_Y + 21.0, aw, 15.0), &dim);
    }
    let name_style = TextStyle::footnote().weight(Weight::Semibold);
    ui.c.text(&p.name, Rect::new(r.x, r.y + PLACE_Y, r.w, 17.0), &name_style);
    let after = r.x + ui.c.measure(&p.name, &name_style, r.w).0.ceil() + 6.0;
    if !p.region.is_empty() && after < r.right() - 40.0 {
        ui.c.text(&p.region, Rect::new(after, r.y + PLACE_Y, r.right() - after, 17.0), &TextStyle::footnote().color(palette::TEXT_DIM));
    }
    let mut line = place_line(st).to_string();
    if off != i64::from(st.pc_offset_min()) * 60 {
        line = format!("{line} \u{b7} {} time", zone_label(off));
    }
    ui.c.text(&line, Rect::new(r.x, r.y + PLACE_Y + 17.0, r.w, 16.0), &dim);
}

/// How the place was chosen, under its name.
fn place_line(st: &AppState) -> &'static str {
    if !st.settings.weather.follow_location {
        return "Picked by you";
    }
    match st.weather.locate {
        Locate::Asking => "Finding your location",
        Locate::Denied => "Location is off",
        Locate::Unknown => "Your last location",
        _ => "From your location",
    }
}

/// The row above the arc. Left: the moon's phase. Right: the weather in one
/// quiet line (a click opens the hours and days) with the day's length; only
/// the length while there is no forecast.
fn info_row(ui: &mut Ui, st: &mut AppState, r: Rect, sun: &SunView) {
    let Some(p) = st.settings.weather.place.as_ref() else { return };
    let now = st.weather_now();
    let moon = sky::moon(now);
    let style = TextStyle::caption();
    let dim = TextStyle::caption().color(palette::TEXT_DIM);
    art::moon(ui.c, Point::new(r.x + 5.0, r.y + r.h / 2.0), 5.0, moon.phase as f32, p.lat < 0.0);

    let units = st.settings.weather.units(&st.region);
    let length = day_length(sun.kind, sun.length_s);
    let reading = st.forecast().and_then(|f| {
        let c = f.current(now)?;
        let range = f.today(now).map(|d| format!("H {}  L {}", units.degrees(d.high), units.degrees(d.low)));
        Some((Sky::of(c.code), units.degrees(c.temp), words(c.code), range))
    });
    let night = sky::altitude(p.lat, p.lng, now) < HORIZON;
    let line = |with_words: bool| {
        let mut parts = Vec::new();
        if let Some((_, temp, sky_words, range)) = &reading {
            parts.push(if with_words { format!("{temp} {sky_words}") } else { temp.clone() });
            parts.extend(range.clone());
        }
        parts.push(length.clone());
        parts.join(" \u{b7} ")
    };
    // The sky's little picture stands before the line.
    let art_w = if reading.is_some() { 17.0 } else { 0.0 };
    let name = moon.name();
    let name_w = 14.0 + ui.c.measure(name, &style, r.w).0.ceil() + INFO_GAP;
    // The words go first where the row is short, then the moon's name.
    let fits = |ui: &mut Ui, text: &str, room: f32| ui.c.measure(text, &dim, 900.0).0.ceil() + art_w <= room;
    let (text, named) = [(true, true), (false, true), (true, false)]
        .into_iter()
        .map(|(w, n)| (line(w), n))
        .find(|(text, named)| fits(ui, text, r.w - if *named { name_w } else { 14.0 }))
        .unwrap_or_else(|| (line(false), false));
    if named {
        ui.c.text(name, Rect::new(r.x + 14.0, r.y, name_w - 14.0, r.h), &style);
    }
    let tw = ui.c.measure(&text, &dim, 900.0).0.ceil().min(r.w - 14.0 - art_w);
    let tx = r.right() - tw;
    ui.c.text(&text, Rect::new(tx, r.y, tw + 1.0, r.h), &dim);
    if let Some((sky_now, ..)) = reading {
        art::sky(ui.c, sky_now, night, Point::new(tx - 10.0, r.y + r.h / 2.0), 13.0);
        if ui.button(wid("weather.now"), Rect::new(tx - art_w, r.y, tw + art_w, r.h)).clicked {
            st.weather.forecast_open = true;
        }
    }
}

/// Today along an arc in `r`: the line dotted (the day gone brighter), the
/// five moments on it, the sun or the moon where now is, and each one's name
/// and time under its dot.
fn draw_day(ui: &mut Ui, st: &AppState, r: Rect, sun: &SunView, accent: Color) {
    let Some(p) = st.settings.weather.place.as_ref() else { return };
    let (now, off) = (st.weather_now(), offset_s(st));
    let here = day_pos(now, sun.key.2, sun.today);
    let point = |pos: f32| Point::new(r.x + pos * r.w, r.y + ARC_END_Y - (ARC_END_Y - ARC_TOP_Y) * (PI * pos).sin());

    // The dotted line as two fills (the day gone, the day to come), not one
    // draw a dot. Each dot is a tiny hexagon: at this size it reads as round,
    // and a filled shape draws the same everywhere (Wine's Direct2D leaves
    // out the round ends of a hair-long line).
    let n = ((r.w / LINE_STEP).round() as usize).max(2);
    let (mut gone, mut to_come) = (Vec::new(), Vec::new());
    for i in 0..=n {
        let pos = i as f32 / n as f32;
        let near = |p: f32, d: f32| ((p - pos) * r.w).abs() < d;
        if SLOTS.iter().any(|&s| near(s, DOT_CLEAR)) || near(here, MARK_CLEAR) {
            continue;
        }
        let p = point(pos);
        let segs = if pos <= here { &mut gone } else { &mut to_come };
        for k in 0..6 {
            let a = k as f32 * PI / 3.0;
            let (x, y) = (p.x + LINE_DOT * a.cos(), p.y + LINE_DOT * a.sin());
            segs.push(if k == 0 { Seg::MoveTo(x, y) } else { Seg::LineTo(x, y) });
        }
        segs.push(Seg::Close);
    }
    for (segs, c) in [(gone, GONE), (to_come, TO_COME)] {
        if !segs.is_empty() {
            ui.c.path(&segs, Some(c), None);
        }
    }

    // The next moment may be tomorrow's (first light, after dusk): its time then.
    let next_i = sun.next.and_then(|(m, _)| Moment::ALL.iter().position(|&x| x == m));
    let slot_w = r.w / SLOTS.len() as f32;
    for (i, moment) in Moment::ALL.iter().enumerate() {
        let c = point(SLOTS[i]);
        let is_next = next_i == Some(i);
        let t = match sun.next {
            Some((_, at)) if is_next => Some(at),
            _ => sun.today[i],
        };
        // One that doesn't happen today reads as gone.
        let past = !is_next && t.is_none_or(|t| t <= now);
        if !is_next {
            ui.c.fill_circle(c, DOT_R, if past { PAST_DOT } else { LATER_DOT });
        }
        let (name_c, time_c) = match (is_next, past) {
            (true, _) => (accent, palette::TEXT),
            (false, true) => (PAST_TEXT, PAST_TEXT),
            (false, false) => (palette::TEXT_DIM, palette::TEXT),
        };
        let weight = if is_next { Weight::Semibold } else { Weight::Regular };
        let x0 = r.x + SLOTS[i] * r.w - slot_w / 2.0;
        let name_style = TextStyle::caption().weight(weight).color(name_c).center();
        let mut name = moment.name();
        // A narrow island has no room for the longer two.
        if ui.c.measure(name, &name_style, 200.0).0 > slot_w {
            name = match moment {
                Moment::FirstLight => "Dawn",
                Moment::LastLight => "Dusk",
                _ => name,
            };
        }
        ui.c.text(name, Rect::new(x0, r.y + LABEL_Y, slot_w, 14.0), &name_style);
        let time = t.map_or_else(|| "\u{2014}".to_string(), |t| clock(st, t, off));
        ui.c.text(&time, Rect::new(x0, r.y + TIME_Y, slot_w, 16.0), &TextStyle::footnote().weight(weight).tabular().color(time_c).center());
    }

    // Where the day stands: the sun while it's up, else the moon.
    let m = point(here);
    if sky::altitude(p.lat, p.lng, now) >= HORIZON {
        ui.c.fill_circle(m, SUN_HALO, art::SUN.with_alpha(0.22));
        ui.c.fill_circle(m, SUN_R, art::SUN);
    } else {
        ui.c.fill_circle(m, MOON_R, MOON.with_alpha(0.22));
        ui.c.icon(Icon::Moon, Rect::from_center(m, MOON_ICON, MOON_ICON), MOON);
    }
    // The next one's ring goes over the sun, which arrives in it.
    if let Some(i) = next_i {
        let c = point(SLOTS[i]);
        ui.c.stroke_circle(c, NEXT_RING, accent, 1.5);
        if (c.x - m.x).abs() > NEXT_RING {
            ui.c.fill_circle(c, NEXT_DOT, accent);
        }
    }
}

// ---------------------------------------------------------------- forecast

/// The next hours and seven days, in place of the arc.
fn forecast_view(ui: &mut Ui, st: &mut AppState, area: Rect) {
    hours(ui, st, Rect::new(area.x, area.y, area.w, HOURS_H));
    days(ui, st, Rect::new(area.x, area.y + HOURS_H + GAP, area.w, DAYS_H));
    footer(ui, st, Rect::new(area.x, area.bottom() - PILL_SMALL, area.w, PILL_SMALL));
}

/// The scroll of strip `k` in `r`, holding `content` wide: wheel and finger.
fn scroll(ui: &mut Ui, st: &mut AppState, k: usize, id: u64, r: Rect, content: f32) -> f32 {
    let max = (content - r.w).max(0.0);
    let resp = ui.button(id, r);
    ui.draggable(id);
    let mut at = st.weather.scroll[k];
    match resp.drag.filter(|_| resp.pressed) {
        Some((dx, _)) => {
            let from = match st.weather.drag {
                Some((s, from)) if s == k => from,
                _ => at,
            };
            st.weather.drag = Some((k, from));
            at = from - dx;
        }
        None => {
            if st.weather.drag.is_some_and(|d| d.0 == k) {
                st.weather.drag = None;
            }
        }
    }
    at = ui.scroll(r, at, max, HOUR_W * 2.0);
    let at = at.clamp(0.0, max);
    st.weather.scroll[k] = at;
    at
}

/// "40%" for rain or snow that may come, nothing for a dry outlook.
fn chance(c: Option<u8>) -> Option<String> {
    c.filter(|&c| c >= 10).map(|c| format!("{c}%"))
}

/// The next 24 hours.
fn hours(ui: &mut Ui, st: &mut AppState, r: Rect) {
    ui.c.fill_rrect(r, 12.0, BOX);
    let (now, off) = (st.weather_now(), offset_s(st));
    let units: Units = st.settings.weather.units(&st.region);
    let Some(p) = st.settings.weather.place.clone() else { return };
    let list: Vec<_> = st.forecast().map(|f| f.next_hours(now).take(24).copied().collect()).unwrap_or_default();
    let inner = Rect::new(r.x + 4.0, r.y, r.w - 8.0, r.h);
    if list.is_empty() {
        ui.c.text("The kept forecast has run out", inner, &TextStyle::footnote().color(palette::TEXT_DIM).center());
        return;
    }
    let cw = inner.w / (inner.w / HOUR_W).floor().max(1.0);
    let content = list.len() as f32 * cw;
    let at = scroll(ui, st, 0, wid("weather.hours"), inner, content);
    ui.c.clip(inner);
    for (i, h) in list.iter().enumerate() {
        let cell = Rect::new(inner.x + i as f32 * cw - at, r.y, cw, r.h);
        if cell.right() < inner.x || cell.x > inner.right() {
            continue;
        }
        let label = if i == 0 { "Now".to_string() } else { hour_label(st, h.at, off) };
        ui.c.text(&label, Rect::new(cell.x, cell.y + 3.0, cell.w, 14.0), &TextStyle::caption().color(palette::TEXT_DIM).tabular().center());
        let night = sky::altitude(p.lat, p.lng, h.at + 1800) < HORIZON;
        art::sky(ui.c, Sky::of(h.code), night, Point::new(cell.x + cell.w / 2.0, cell.y + 25.0), 19.0);
        ui.c.text(&units.degrees(h.temp), Rect::new(cell.x, cell.y + 34.0, cell.w, 15.0), &TextStyle::footnote().weight(Weight::Semibold).tabular().center());
        if let Some(c) = chance(h.chance) {
            ui.c.text(&c, Rect::new(cell.x, cell.y + 47.0, cell.w, 13.0), &TextStyle::caption().color(art::RAIN).center());
        }
    }
    ui.c.unclip();
}

/// Seven days: the name with the chance of rain or snow, the sky, high and low.
fn days(ui: &mut Ui, st: &mut AppState, r: Rect) {
    ui.c.fill_rrect(r, 12.0, BOX);
    let (now, off) = (st.weather_now(), offset_s(st));
    let units = st.settings.weather.units(&st.region);
    let Some(f) = st.forecast() else { return };
    let list: Vec<_> = f.next_days(now).take(7).copied().collect();
    if list.is_empty() {
        return;
    }
    let cw = (r.w - 8.0) / 7.0;
    for (i, d) in list.iter().enumerate() {
        let cell = Rect::new(r.x + 4.0 + i as f32 * cw, r.y, cw, r.h);
        let today = d.at <= now;
        let name = if today { "Today" } else { WEEKDAY_SHORT[weekday_from_days((d.at + off + DAY_S / 2).div_euclid(DAY_S)) as usize] };
        let ns = TextStyle::caption().weight(Weight::Semibold).color(if today { palette::TEXT } else { palette::TEXT_DIM });
        let rain = chance(d.chance).filter(|_| Sky::of(d.code).wet());
        let nw = ui.c.measure(name, &ns, cw).0.ceil();
        let rw = rain.as_ref().map_or(0.0, |t| ui.c.measure(t, &TextStyle::caption(), cw).0.ceil() + 4.0);
        let x = cell.x + ((cw - nw - rw) / 2.0).max(0.0);
        ui.c.text(name, Rect::new(x, cell.y + 3.0, nw + 2.0, 14.0), &ns);
        if let Some(t) = rain {
            ui.c.text(&t, Rect::new(x + nw + 4.0, cell.y + 3.0, rw, 14.0), &TextStyle::caption().color(art::RAIN));
        }
        art::sky(ui.c, Sky::of(d.code), false, Point::new(cell.x + cw / 2.0, cell.y + 25.0), 18.0);
        let hi = units.degrees(d.high);
        let lo = units.degrees(d.low);
        let hs = TextStyle::caption().weight(Weight::Semibold).tabular();
        let ls = TextStyle::caption().tabular().color(palette::TEXT_DIM);
        let (hw, lw) = (ui.c.measure(&hi, &hs, cw).0.ceil(), ui.c.measure(&lo, &ls, cw).0.ceil());
        let x = cell.x + ((cw - hw - lw - 5.0) / 2.0).max(0.0);
        ui.c.text(&hi, Rect::new(x, cell.y + 34.0, hw + 2.0, 14.0), &hs);
        ui.c.text(&lo, Rect::new(x + hw + 5.0, cell.y + 34.0, lw + 2.0, 14.0), &ls);
    }
}

/// How old the kept forecast is, once that matters.
fn age(st: &AppState) -> Option<String> {
    let f = st.forecast()?;
    let old = st.weather_now() - f.fetched_at;
    let offline = st.weather.failures > 0;
    if !offline && old < 2 * REFRESH_S {
        return None;
    }
    let ago = match old {
        ..=89 => "just now".to_string(),
        90..=5399 => format!("{} min ago", (old + 30) / 60),
        5400..=172_799 => format!("{} h ago", (old + 1800) / 3600),
        _ => format!("{} days ago", old / DAY_S),
    };
    Some(if offline { format!("Offline, updated {ago}") } else { format!("Updated {ago}") })
}

/// Back to the arc; wind, humidity and UV (or the forecast's age); the credit.
fn footer(ui: &mut Ui, st: &mut AppState, r: Rect) {
    let w = ui.pill_width("Back", false, true);
    if ui.pill(wid("weather.back"), Rect::new(r.x, r.y, w, PILL_SMALL), "Back", None, PillStyle::Utility).clicked {
        st.weather.forecast_open = false;
    }
    // The provider's credit, beside its data.
    let cs = TextStyle::caption();
    let cw = ui.c.measure(CREDIT, &cs, 300.0).0.ceil();
    let link = Rect::new(r.right() - cw, r.y, cw, r.h);
    let b = ui.button(wid("weather.credit"), link);
    ui.c.text(CREDIT, link, &cs.clone().color(if b.hovered { palette::TEXT } else { palette::TEXT_DIM }));
    if b.clicked {
        st.cmd(Command::OpenUrl(CREDIT_URL.into()));
    }
    let x = r.x + w + 10.0;
    let room = link.x - 10.0 - x;
    let style = TextStyle::caption().color(palette::TEXT_DIM);
    if let Some(a) = age(st) {
        ui.c.text(&a, Rect::new(x, r.y, room, r.h), &style.color(palette::ORANGE));
        return;
    }
    let units = st.settings.weather.units(&st.region);
    let Some(c) = st.forecast().and_then(|f| f.current(st.weather_now())) else { return };
    let mut parts = Vec::new();
    if let Some(v) = c.wind {
        parts.push(format!("Wind {}", units.speed(v)));
    }
    if let Some(h) = c.humidity {
        parts.push(format!("Humidity {h:.0}%"));
    }
    if let Some(u) = c.uv {
        parts.push(format!("UV {u:.0}"));
    }
    // As many as fit whole.
    while !parts.is_empty() {
        let line = parts.join("  \u{b7}  ");
        if ui.c.measure(&line, &style, 600.0).0 <= room {
            ui.c.text(&line, Rect::new(x, r.y, room, r.h), &style);
            break;
        }
        parts.pop();
    }
}

fn no_place(ui: &mut Ui, st: &mut AppState, area: Rect) {
    let cx = area.center().x;
    art::sky(ui.c, Sky::PartlyCloudy, false, Point::new(cx, area.y + 20.0), 40.0);
    ui.c.text("Where are you?", Rect::new(area.x, area.y + 44.0, area.w, 20.0), &TextStyle::headline().center());
    let dim = TextStyle::footnote().color(palette::TEXT_DIM).center();
    let line = match st.weather.locate {
        Locate::Asking => "Finding your location\u{2026}",
        Locate::Denied => DENIED_HINT,
        Locate::Unknown => UNKNOWN_HINT,
        _ => "Sunrise, sunset and the moon are worked out on this PC.",
    };
    ui.c.text(line, Rect::new(area.x, area.y + 68.0, area.w, 17.0), &dim);
    let privacy = "For the forecast, your place, rounded to about 10 km, is sent to Open-Meteo.com.";
    ui.c.text(privacy, Rect::new(area.x, area.y + 85.0, area.w, 17.0), &dim);
    ui.c.text("Nothing is sent until you choose.", Rect::new(area.x, area.y + 102.0, area.w, 17.0), &dim);

    let accent = st.accent;
    let denied = st.weather.locate == Locate::Denied;
    let first = if denied { "Location settings" } else { "Use my location" };
    let a = ui.pill_width(first, false, true);
    let b = ui.pill_width("Search a place", false, true);
    let x = cx - (a + 8.0 + b) / 2.0;
    let y = area.bottom() - PILL_SMALL - 8.0;
    if ui.pill(wid("weather.first"), Rect::new(x, y, a, PILL_SMALL), first, None, PillStyle::UtilityAccent(accent)).clicked {
        if denied {
            // Ask again once they're back.
            st.weather.locate = Locate::Idle;
            st.weather.located_at = None;
            st.cmd(Command::OpenUrl(LOCATION_SETTINGS.into()));
        } else {
            follow(st);
        }
    }
    if ui.pill(wid("weather.search-open"), Rect::new(x + a + 8.0, y, b, PILL_SMALL), "Search a place", None, PillStyle::Utility).clicked {
        open_picker(st);
    }
}

// ---------------------------------------------------------------- picker

fn open_picker(st: &mut AppState) {
    st.weather.picking = true;
    st.weather.forecast_open = false;
    st.weather.query.clear();
    st.weather.typed = Default::default();
    st.weather.asked.clear();
    st.weather.found = None;
}

fn close(st: &mut AppState) {
    st.weather.picking = false;
    st.weather.query.clear();
    st.weather.found = None;
    st.cmd(Command::BlurText);
}

/// Follow the PC's location, asking for it now.
fn follow(st: &mut AppState) {
    st.settings.weather.follow_location = true;
    st.weather.locate = Locate::Idle;
    st.weather.located_at = None;
    st.cmd(Command::SaveSettings);
}

fn picker(ui: &mut Ui, st: &mut AppState, area: Rect) {
    let accent = st.accent;
    let done_w = ui.pill_width("Done", false, true);
    let done = Rect::new(area.right() - done_w, area.y + (SEARCH_H - PILL_SMALL) / 2.0, done_w, PILL_SMALL);
    let loc_label = "Use my location";
    let loc_w = ui.pill_width(loc_label, false, true);
    let loc = Rect::new(done.x - 8.0 - loc_w, done.y, loc_w, PILL_SMALL);
    let input = Rect::new(area.x, area.y, loc.x - 12.0 - area.x, SEARCH_H);
    let resp = ui.text_input_row(wid("weather.search"), input, &mut st.weather.query, "Type a city", 40, accent, Some(Icon::Pin));
    if st.weather.typed.0 != st.weather.query {
        st.weather.typed = (st.weather.query.clone(), ui.now);
    }
    let query = st.weather.query.trim().to_string();
    let rested = ui.now - st.weather.typed.1 >= DEBOUNCE_S - 0.01;
    if query.chars().count() >= 2 && st.weather.typed.0 != st.weather.asked && (rested || resp.submitted) {
        st.weather.asked = st.weather.typed.0.clone();
        st.cmd(Command::SearchPlaces(st.weather.asked.clone()));
    }
    if ui.pill(wid("weather.locate"), loc, loc_label, None, PillStyle::UtilityAccent(accent)).clicked {
        follow(st);
        close(st);
        return;
    }
    if ui.pill(wid("weather.done"), done, "Done", None, PillStyle::Utility).clicked || resp.cancelled {
        close(st);
        return;
    }

    let top = area.y + SEARCH_H + 10.0;
    let dim = TextStyle::footnote().color(palette::TEXT_DIM);
    let line = Rect::new(area.x, top, area.w, 18.0);
    ui.c.text(
        "Names are searched on Open-Meteo.com (places from GeoNames) as you type.",
        Rect::new(area.x, area.bottom() - 16.0, area.w, 16.0),
        &TextStyle::caption().color(palette::TEXT_DIM),
    );
    if query.chars().count() < 2 {
        ui.c.text("Type at least two letters.", line, &dim);
        return;
    }
    let found = match &st.weather.found {
        Some((q, got)) if *q == st.weather.query => got.clone(),
        _ => {
            ui.c.text("Searching\u{2026}", line, &dim);
            return;
        }
    };
    let found = match found {
        Ok(f) if !f.is_empty() => f,
        Ok(_) => {
            ui.c.text("No place with that name", line, &dim);
            return;
        }
        Err(_) => {
            ui.c.text("The search can't be reached. Check the connection and type again.", line, &dim);
            return;
        }
    };
    let col_w = (area.w - 16.0) / 2.0;
    let card = super::card::pill_card(st, area);
    let mut clicked = resp.submitted.then_some(0);
    for (i, place) in found.iter().take(8).enumerate() {
        let r = Rect::new(area.x + (i / 4) as f32 * (col_w + 16.0), top + (i % 4) as f32 * RESULT_H, col_w, RESULT_H);
        let hit = Rect::new(r.x - 8.0, r.y, r.w + 8.0, r.h);
        let b = ui.button(wid_n("weather.result", i as u64), hit);
        if b.hovered || b.pressed {
            super::card::fill_box(ui, card, hit, 8.0, Color::white(if b.pressed { 0.10 } else { 0.06 }));
        }
        let lw = ui.c.measure(&place.name, &TextStyle::body(), 400.0).0.ceil();
        ui.c.text(&place.name, Rect::new(r.x, r.y, lw.min(r.w) + 2.0, r.h), &TextStyle::body());
        if lw + 12.0 < r.w {
            ui.c.text(&place.region, Rect::new(r.x + lw + 10.0, r.y, r.w - lw - 10.0, r.h), &dim);
        }
        if b.clicked {
            clicked = Some(i);
        }
    }
    if let Some(p) = clicked.and_then(|i| found.get(i)) {
        st.settings.weather.follow_location = false;
        set_place(st, WeatherPlace { name: p.name.clone(), region: p.region.clone(), lat: p.lat, lng: p.lng, offset_min: None });
        close(st);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_down_in_hours_minutes_and_seconds() {
        assert_eq!(countdown(8 * 60), "00:08:00");
        assert_eq!(countdown(2 * 3600 + 37 * 60 + 27), "02:37:27");
        assert_eq!(countdown(-3), "00:00:00");
    }

    #[test]
    fn says_the_days_length_and_the_places_clock() {
        assert_eq!(day_length(DayKind::Normal, 7 * 3600 + 42 * 60), "Day 7 h 42 m");
        assert_eq!(day_length(DayKind::PolarNight, 0), "Polar night");
        assert_eq!(zone_label(18_000), "UTC+5");
        assert_eq!(zone_label(19_800), "UTC+5:30");
        assert_eq!(zone_label(-10_800), "UTC\u{2212}3");
    }

    #[test]
    fn the_day_runs_along_the_arc_through_each_dot() {
        let mid = 1_000_000;
        let at = [430, 480, 720, 960, 1010].map(|m| Some(mid + m * 60));
        let pos = |min: i64| day_pos(mid + min * 60, mid, at);
        assert_eq!(pos(0), 0.0, "midnight: the left end");
        assert_eq!(pos(480), SLOTS[1], "sunrise on its dot");
        assert_eq!(pos(1010), SLOTS[4], "last light on its dot");
        assert_eq!(pos(24 * 60), 1.0, "the next midnight: the right end");
        assert!((pos((480 + 720) / 2) - 0.4).abs() < 0.002, "halfway between two is halfway between their dots");
        // It only ever moves on, also with moments missing (a polar day) or
        // one after midnight.
        let polar = [None, None, Some(mid + 720 * 60), None, None];
        let late = [200, 260, 800, 1430, 1500].map(|m| Some(mid + m * 60));
        for marks in [at, polar, late] {
            let mut last = -1.0;
            for m in 0..24 * 60 {
                let p = day_pos(mid + m * 60, mid, marks);
                assert!(p >= last && (0.0..=1.0).contains(&p), "{m} min: {p}");
                last = p;
            }
        }
        assert_eq!(day_pos(mid + 720 * 60, mid, polar), SLOTS[2]);
    }

    #[test]
    fn a_narrow_island_keeps_room_for_every_moment_on_the_arc() {
        assert_eq!(left_width(584.0), LEFT_W);
        let w = 444.0;
        let left = left_width(w);
        assert!(left < LEFT_W && left >= LEFT_MIN);
        assert!((w - left - COL_GAP) / 5.0 >= SLOT_MIN - 2.0, "{left}");
    }
}

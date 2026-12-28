//! Sun & weather tab, while that add-on is on. On top: the temperature now,
//! the sky in words, today's high and low, the place and a countdown to the
//! next sunrise or sunset; beside it a card of the sky with the sun's path
//! through the day (golden and blue hours, the moon once the sun is down),
//! the day's length and the moon's phase. Under them the next hours, which
//! scroll, seven days, and the wind, humidity and UV. "Change place" swaps in
//! the picker.
//!
//! The sun and the moon are worked out here (`poni_core::sky`), so they work
//! offline; the forecast comes from the app (`services::weather`).
//!
//! The countdown ticks once a second while the page is open ([`next_wake`])
//! and someone is at the PC; nothing runs for it otherwise.

use super::weather_art as art;
use crate::commands::Command;
use crate::gfx::{TextStyle, Weight};
use crate::icons::Icon;
use crate::state::{AppState, Locate};
use crate::ui::{wid, wid_n, PillStyle, Ui, PILL_SMALL};
use poni_core::datetime::{civil_from_days, fmt_clock, weekday_from_days, LocalDateTime, WEEKDAY_SHORT};
use poni_core::geom::{palette, Color, Point, Rect};
use poni_core::settings::WeatherPlace;
use poni_core::sky::{self, DayKind, SunEvent, BLUE, DAY_S, GOLDEN, HORIZON};
use poni_core::weather::openmeteo::{CREDIT, CREDIT_URL};
use poni_core::weather::{coarse, words, Sky, Units, REFRESH_S};
use std::time::{SystemTime, UNIX_EPOCH};

const HEIGHT: f32 = 292.0;
const EMPTY_H: f32 = 176.0;
/// The top block: the reading on the left, the sky card on the right.
const TOP_H: f32 = 128.0;
const LEFT_MIN: f32 = 172.0;
const LEFT_MAX: f32 = 204.0;
const GAP: f32 = 6.0;
const HOURS_H: f32 = 66.0;
const DAYS_H: f32 = 52.0;
/// An hour's cell is at least this wide; the strip shows whole cells.
const HOUR_W: f32 = 48.0;
const FOOT_H: f32 = PILL_SMALL;
/// The picker: the search row, two columns of results, a line under them.
const SEARCH_H: f32 = 32.0;
const RESULT_H: f32 = 26.0;
/// Typing rests this long before a search goes out.
const DEBOUNCE_S: f64 = 0.45;
/// The curve's samples through the day.
const SAMPLES: usize = 96;

const BOX: Color = Color::white(0.055);
const GOLD: Color = Color::hex(0xFFB84D);
const BLUE_HOUR: Color = Color::hex(0x6E8BFF);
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

// ------------------------------------------------------------------ the sun

/// The sun's day at the place shown.
#[derive(Clone, Debug)]
pub struct SunView {
    key: (u64, u64, i64),
    day: sky::Day,
    /// Today's length less yesterday's, seconds.
    change: i64,
    next: Option<(SunEvent, i64)>,
    golden: Vec<(i64, i64)>,
    blue: Vec<(i64, i64)>,
    curve: Vec<f32>,
}

/// Works the sun's day out again when the place or the date changed, and the
/// next event once it has passed.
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
            change: day.length_s - sky::day(lat, lng, start - DAY_S).length_s,
            next: sky::next_event(lat, lng, now),
            golden: sky::spans(lat, lng, start, start + DAY_S, GOLDEN),
            blue: sky::spans(lat, lng, start, start + DAY_S, BLUE),
            curve: (0..=SAMPLES).map(|i| sky::altitude(lat, lng, start + DAY_S * i as i64 / SAMPLES as i64) as f32).collect(),
            day,
        });
    }
    let v = st.weather.sun.as_mut()?;
    if v.next.is_some_and(|(_, at)| at <= now) {
        v.next = sky::next_event(lat, lng, now);
    }
    Some(v.clone())
}

/// "Sunrise in 5:58:12", or in days through a polar night or day.
fn countdown(event: SunEvent, secs: i64) -> String {
    let s = secs.max(0);
    if s >= 2 * DAY_S {
        format!("{} in {} days", event.name(), (s + DAY_S / 2) / DAY_S)
    } else {
        format!("{} in {}:{:02}:{:02}", event.name(), s / 3600, s / 60 % 60, s % 60)
    }
}

/// "7 h 42 m".
fn length(secs: i64) -> String {
    let m = (secs + 30) / 60;
    format!("{} h {:02} m", m / 60, m % 60)
}

/// "+1 m 12 s" against yesterday.
fn change(secs: i64) -> String {
    let sign = if secs < 0 { '\u{2212}' } else { '+' };
    let s = secs.abs();
    if s >= 60 {
        format!("{sign}{} m {:02} s", s / 60, s % 60)
    } else {
        format!("{sign}{s} s")
    }
}

/// The sky's colours (top, bottom) with the sun `alt` degrees up.
fn sky_colors(alt: f32) -> (Color, Color) {
    const STOPS: [(f32, u32, u32); 6] = [
        (-14.0, 0x0A0E22, 0x141A36),
        (-7.0, 0x111A44, 0x27295A),
        (-2.0, 0x222A5E, 0x6B3F5C),
        (3.0, 0x2C3F6E, 0x8A5238),
        (9.0, 0x1D4A78, 0x49718C),
        (20.0, 0x12477A, 0x2A6C9C),
    ];
    let i = STOPS.iter().position(|s| alt < s.0).unwrap_or(STOPS.len());
    let (a, b) = (STOPS[i.saturating_sub(1)], STOPS[i.min(STOPS.len() - 1)]);
    let t = if b.0 > a.0 { ((alt - a.0) / (b.0 - a.0)).clamp(0.0, 1.0) } else { 0.0 };
    (Color::lerp(Color::hex(a.1), Color::hex(b.1), t), Color::lerp(Color::hex(a.2), Color::hex(b.2), t))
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
    let left_w = (area.w * 0.35).clamp(LEFT_MIN, LEFT_MAX);
    reading(ui, st, Rect::new(area.x, area.y, left_w, TOP_H), &sun);
    let card = Rect::new(area.x + left_w + 10.0, area.y, area.w - left_w - 10.0, TOP_H);
    sky_card(ui, st, card, &sun);
    let y = area.y + TOP_H + GAP;
    let strips = Rect::new(area.x, y, area.w, HOURS_H + GAP + DAYS_H);
    if st.forecast().is_some() {
        hours(ui, st, Rect::new(area.x, y, area.w, HOURS_H));
        days(ui, st, Rect::new(area.x, y + HOURS_H + GAP, area.w, DAYS_H));
    } else {
        ui.c.fill_rrect(strips, 12.0, BOX);
        let (title, hint) = if st.weather.loading {
            ("Getting the forecast\u{2026}", "The sun and moon above are worked out on this PC")
        } else if st.weather.failures > 0 {
            ("No forecast: the weather service can't be reached", "It's tried again shortly. The sun and moon work offline")
        } else {
            ("No forecast yet", "It arrives in a moment")
        };
        let mid = strips.y + strips.h / 2.0;
        ui.c.text(title, Rect::new(strips.x, mid - 19.0, strips.w, 18.0), &TextStyle::body().weight(Weight::Semibold).center());
        ui.c.text(hint, Rect::new(strips.x, mid + 2.0, strips.w, 16.0), &TextStyle::footnote().color(palette::TEXT_DIM).center());
    }
    footer(ui, st, Rect::new(area.x, area.bottom() - FOOT_H, area.w, FOOT_H));
}

/// The left column.
fn reading(ui: &mut Ui, st: &AppState, r: Rect, sun: &SunView) {
    let dim = TextStyle::footnote().color(palette::TEXT_DIM);
    let Some(p) = st.settings.weather.place.as_ref() else { return };
    let name_style = TextStyle::body().weight(Weight::Semibold);
    ui.c.text(&p.name, Rect::new(r.x, r.y, r.w, 17.0), &name_style);
    let nw = ui.c.measure(&p.name, &name_style, r.w).0.ceil() + 6.0;
    if !p.region.is_empty() && nw + 30.0 < r.w {
        ui.c.text(&p.region, Rect::new(r.x + nw, r.y, r.w - nw, 17.0), &dim);
    }
    let now = st.weather_now();
    let units = st.settings.weather.units(&st.region);
    let current = st.forecast().and_then(|f| f.current(now));
    let big = TextStyle::new(46.0).weight(Weight::Medium);
    let temp = current.map_or_else(|| "\u{2014}".to_string(), |c| units.degrees(c.temp));
    let tw = ui.c.measure(&temp, &big, r.w).0.ceil();
    ui.c.text(&temp, Rect::new(r.x - 1.0, r.y + 18.0, tw + 4.0, 52.0), &big);
    let alt = sky::altitude(p.lat, p.lng, now);
    if let Some(c) = current {
        art::sky(ui.c, Sky::of(c.code), alt < HORIZON, Point::new(r.x + tw + 30.0, r.y + 45.0), 36.0);
        ui.c.text(words(c.code), Rect::new(r.x, r.y + 70.0, r.w, 18.0), &TextStyle::body().weight(Weight::Semibold));
        let mut line = Vec::new();
        if let Some(f) = c.feels {
            line.push(format!("Feels {}", units.degrees(f)));
        }
        if let Some(d) = st.forecast().and_then(|f| f.today(now)) {
            line.push(format!("H {}  L {}", units.degrees(d.high), units.degrees(d.low)));
        }
        ui.c.text(&line.join("  \u{b7}  "), Rect::new(r.x, r.y + 88.0, r.w, 16.0), &dim);
    } else {
        ui.c.text("No reading", Rect::new(r.x, r.y + 70.0, r.w, 18.0), &dim);
    }
    let next = match sun.next {
        Some((e, at)) => countdown(e, at - now),
        None => "No sunrise or sunset soon".to_string(),
    };
    let y = r.bottom() - 18.0;
    art::sun(ui.c, Point::new(r.x + 5.5, y + 9.0), 2.8);
    ui.c.text(&next, Rect::new(r.x + 17.0, y, r.w - 17.0, 18.0), &TextStyle::footnote().weight(Weight::Semibold).tabular().color(GOLD));
}

/// The sky card: today's sun from midnight to midnight.
fn sky_card(ui: &mut Ui, st: &AppState, r: Rect, sun: &SunView) {
    let Some(p) = st.settings.weather.place.as_ref() else { return };
    let (now, off) = (st.weather_now(), offset_s(st));
    let day = &sun.day;
    let alt = sky::altitude(p.lat, p.lng, now) as f32;
    let (top, bottom) = sky_colors(alt);
    art::gradient_box(ui.c, r, 14.0, top, bottom);

    let soft = TextStyle::caption().color(Color::white(0.72));
    // The moon: its shape tonight, its name and how much is lit.
    let moon = sky::moon(now);
    art::moon(ui.c, Point::new(r.x + 18.0, r.y + 17.0), 8.0, moon.phase as f32, p.lat < 0.0);
    let lit = format!("{} {:.0}%", moon.name(), moon.lit * 100.0);
    ui.c.text(&lit, Rect::new(r.x + 32.0, r.y + 9.0, r.w * 0.5 - 32.0, 16.0), &soft);
    // The day's length and how it changed.
    let len = match day.kind {
        DayKind::PolarDay => "Polar day".to_string(),
        DayKind::PolarNight => "Polar night".to_string(),
        DayKind::Normal => format!("Day {}  {}", length(day.length_s), change(sun.change)),
    };
    ui.c.text(&len, Rect::new(r.x + r.w * 0.5, r.y + 9.0, r.w * 0.5 - 12.0, 16.0), &soft.clone().tabular().right());

    // The plot: the horizon, the bands, the sun's height through the day.
    let (x0, w) = (r.x + 14.0, r.w - 28.0);
    let horizon = r.y + 82.0;
    let (up, down) = (50.0, 17.0);
    let high = sun.curve.iter().copied().fold(1.0f32, f32::max);
    let low = sun.curve.iter().copied().fold(-1.0f32, f32::min);
    // A low winter sun looks low: the full height is a sun well up in the sky.
    let rise_h = up * (high / 50.0).clamp(0.42, 1.0);
    let y_of = |a: f32| if a >= 0.0 { horizon - a / high * rise_h } else { horizon + a / low * down };
    let x_of = |t: i64| x0 + w * ((t - day.start) as f32 / DAY_S as f32).clamp(0.0, 1.0);
    for (spans, color) in [(&sun.blue, BLUE_HOUR), (&sun.golden, GOLD)] {
        for &(a, b) in spans.iter() {
            let (a, b) = (x_of(a), x_of(b));
            // A glow on the horizon that dies away above and below.
            let w = (b - a).max(1.0);
            for (band, from, to) in [(Rect::new(a, horizon - 24.0, w, 24.0), 0.0, 0.40), (Rect::new(a, horizon, w, down), 0.40, 0.0)] {
                ui.c.fill_path_fade(&super::card::rrect_segments(band, [0.0; 4]), color, band.y, band.bottom(), from, to);
            }
        }
    }
    ui.c.line(Point::new(x0, horizon), Point::new(x0 + w, horizon), Color::white(0.22), 1.0);
    let t_now = ((now - day.start) as f32 / DAY_S as f32).clamp(0.0, 1.0);
    let at = |i: usize| (x0 + w * i as f32 / SAMPLES as f32, y_of(sun.curve[i]));
    for i in 0..SAMPLES {
        let (a, b) = (at(i), at(i + 1));
        let above = sun.curve[i] + sun.curve[i + 1] >= 0.0;
        let gone = (i as f32 + 0.5) / SAMPLES as f32 <= t_now;
        let color = match (above, gone) {
            (true, true) => Color::white(0.95),
            (true, false) => Color::white(0.45),
            (false, true) => Color::white(0.36),
            (false, false) => Color::white(0.18),
        };
        ui.c.line(Point::new(a.0, a.1), Point::new(b.0, b.1), color, if above { 1.8 } else { 1.3 });
    }

    // Sunrise, solar noon and sunset, marked and timed.
    let label_y = r.bottom() - 19.0;
    let mut taken: Vec<(f32, f32)> = Vec::new();
    let marks = [(day.rise, true), (day.set, true), ((day.kind != DayKind::PolarNight).then_some(day.noon), false)];
    for (t, on_horizon) in marks {
        let Some(t) = t else { continue };
        let x = x_of(t);
        let text = clock(st, t, off);
        let text = if on_horizon { text } else { format!("Noon {text}") };
        if on_horizon {
            ui.c.fill_circle(Point::new(x, horizon), 2.4, GOLD);
        } else {
            let peak = y_of(day.noon_alt as f32);
            ui.c.line(Point::new(x, peak - 5.0), Point::new(x, peak - 1.0), Color::white(0.6), 1.0);
        }
        let style = if on_horizon { TextStyle::caption().tabular() } else { soft.clone().tabular() };
        let tw = ui.c.measure(&text, &style, 120.0).0.ceil();
        let lx = (x - tw / 2.0).clamp(r.x + 8.0, r.right() - 8.0 - tw);
        if taken.iter().all(|&(a, b)| lx + tw + 6.0 < a || lx > b + 6.0) {
            taken.push((lx, lx + tw));
            ui.c.text(&text, Rect::new(lx, label_y, tw + 2.0, 15.0), &style);
        }
    }

    // Where the sun is now, or the moon once it's down.
    let m = Point::new(x0 + w * t_now, y_of(alt));
    if f64::from(alt) >= HORIZON {
        ui.c.fill_circle(m, 10.0, art::SUN.with_alpha(0.18));
        ui.c.fill_circle(m, 7.5, art::SUN.with_alpha(0.22));
        ui.c.fill_circle(m, 5.0, art::SUN);
    } else {
        ui.c.fill_circle(m, 9.0, art::MOONLIGHT.with_alpha(0.14));
        art::moon(ui.c, m, 5.5, moon.phase as f32, p.lat < 0.0);
    }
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
    at -= ui.wheel_in(r) * HOUR_W * 2.0;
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
        art::sky(ui.c, Sky::of(h.code), night, Point::new(cell.x + cell.w / 2.0, cell.y + 27.0), 20.0);
        ui.c.text(&units.degrees(h.temp), Rect::new(cell.x, cell.y + 37.0, cell.w, 15.0), &TextStyle::footnote().weight(Weight::Semibold).tabular().center());
        if let Some(c) = chance(h.chance) {
            ui.c.text(&c, Rect::new(cell.x, cell.y + 50.0, cell.w, 13.0), &TextStyle::caption().color(art::RAIN).center());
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

/// Change place; wind, humidity and UV (or the forecast's age); the credit.
fn footer(ui: &mut Ui, st: &mut AppState, r: Rect) {
    let w = ui.pill_width("Change place", false, true);
    if ui.pill(wid("weather.change"), Rect::new(r.x, r.y, w, PILL_SMALL), "Change place", None, PillStyle::Utility).clicked {
        open_picker(st);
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
    fn counts_down_to_the_sun() {
        assert_eq!(countdown(SunEvent::Sunrise, 5 * 3600 + 58 * 60 + 12), "Sunrise in 5:58:12");
        assert_eq!(countdown(SunEvent::Sunset, 59), "Sunset in 0:00:59");
        assert_eq!(countdown(SunEvent::Sunrise, 23 * DAY_S + 100), "Sunrise in 23 days");
        assert_eq!(countdown(SunEvent::Sunset, -3), "Sunset in 0:00:00");
    }

    #[test]
    fn says_the_day_and_its_change() {
        assert_eq!(length(7 * 3600 + 42 * 60), "7 h 42 m");
        assert_eq!(change(72), "+1 m 12 s");
        assert_eq!(change(-42), "\u{2212}42 s");
    }

    #[test]
    fn the_sky_darkens_as_the_sun_goes() {
        let bright = |a: f32| {
            let (t, b) = sky_colors(a);
            t.r + t.g + t.b + b.r + b.g + b.b
        };
        assert!(bright(30.0) > bright(-7.0));
        assert!(bright(-7.0) > bright(-30.0));
    }
}

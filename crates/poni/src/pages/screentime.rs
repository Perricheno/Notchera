//! Screen time page: how long the PC was used today and over the last seven
//! days, by hour or by day, and the apps used most.

use crate::commands::Command;
use crate::gfx::{TextStyle, Weight};
use crate::icons::Icon;
use crate::services::screentime::{self as service, View};
use crate::state::AppState;
use crate::ui::{wid, PillStyle, Ui, PILL_GAP, PILL_REGULAR};
use poni_core::datetime::WEEKDAY_SHORT;
use poni_core::geom::{palette, Color, Point, Rect};
use poni_core::screentime::{fmt_span, Baseline, Used};
use std::cell::RefCell;
use std::rc::Rc;

const HEIGHT: f32 = 248.0;
const COL_GAP: f32 = 18.0;
/// The chart's column, as a share of the width.
const LEFT: f32 = 0.56;
const SWITCH_W: f32 = 66.0;
const ROW_H: f32 = 34.0;
const ICON: f32 = 18.0;
/// App icons arrive with some air around them (`services::imaging`).
const ICON_FILL: f32 = 0.72;
/// "Tap again to clear" waits this long.
const CONFIRM_S: f64 = 4.0;

#[derive(Default)]
struct Page {
    week: bool,
    /// The list's scroll, in DIPs.
    scroll: f32,
    /// A first tap on Clear history waits for the second until then.
    armed_until: f64,
    /// What was read last: the service's revision and the day.
    cache: Option<(u64, String, Rc<View>)>,
}

thread_local! {
    // Pages only run on the UI thread.
    static PAGE: RefCell<Page> = RefCell::new(Page::default());
}

pub fn height(_st: &AppState) -> f32 {
    HEIGHT
}

/// Once a minute while the page shows, sooner to drop an unanswered Clear.
pub fn next_wake(st: &AppState) -> Option<f64> {
    let armed = PAGE.with(|p| p.borrow().armed_until);
    Some(if armed > st.now { armed } else { st.now + 60.0 })
}

pub fn draw(ui: &mut Ui, st: &mut AppState, area: Rect) {
    // Fixed layout height: the island's spring may still be opening.
    let area = Rect::new(area.x, area.y, area.w, HEIGHT);
    PAGE.with(|p| draw_page(ui, st, &mut p.borrow_mut(), area));
}

fn read(page: &mut Page) -> Rc<View> {
    let today = crate::clock::local_shown();
    let (rev, day) = (service::revision(), today.day_key());
    match &page.cache {
        Some((r, d, v)) if *r == rev && *d == day => v.clone(),
        _ => {
            let v = Rc::new(service::view(&today));
            page.cache = Some((rev, day, v.clone()));
            v
        }
    }
}

fn draw_page(ui: &mut Ui, st: &mut AppState, page: &mut Page, area: Rect) {
    let view = read(page);
    if view.week.iter().all(|d| d.1 == 0) {
        return draw_empty(ui, st, &view, area);
    }
    let left = Rect::new(area.x, area.y, ((area.w - COL_GAP) * LEFT).floor(), area.h);
    let right = Rect::new(left.right() + COL_GAP, area.y, area.right() - left.right() - COL_GAP, area.h);
    draw_totals(ui, st, page, &view, left);
    draw_apps(ui, st, page, &view, right);
}

fn draw_empty(ui: &mut Ui, st: &mut AppState, view: &View, area: Rect) {
    let top = Rect::new(area.x, area.y, area.w, area.h - 60.0);
    let (title, hint) = if view.paused {
        ("Counting is paused", "Nothing is recorded until you resume.")
    } else {
        ("No screen time yet", "Counting is on. It all stays on this computer.")
    };
    super::empty_state(ui, top, Icon::Hourglass, title, hint);
    let label = if view.paused { "Resume counting" } else { "Pause counting" };
    let w = ui.pill_width(label, true, false);
    pause_button(ui, st, view, Rect::new(area.center().x - w / 2.0, top.bottom(), w, PILL_REGULAR), label);
}

fn pause_button(ui: &mut Ui, st: &mut AppState, view: &View, r: Rect, label: &str) {
    let (icon, style) = if view.paused { (Icon::Play, PillStyle::Primary(st.accent)) } else { (Icon::Pause, PillStyle::Neutral) };
    if ui.pill(wid("screentime.pause"), r, label, Some(icon), style).clicked {
        service::set_paused(!view.paused);
    }
}

// ------------------------------------------------------------------ totals and chart

fn draw_totals(ui: &mut Ui, st: &mut AppState, page: &mut Page, view: &View, r: Rect) {
    for (i, (label, week)) in [("Today", false), ("Week", true)].into_iter().enumerate() {
        let b = Rect::new(r.right() - (2 - i) as f32 * SWITCH_W - (1 - i) as f32 * 4.0, r.y, SWITCH_W, 32.0);
        let style = if page.week == week { PillStyle::Primary(st.accent) } else { PillStyle::Utility };
        if ui.pill(wid(if week { "screentime.week" } else { "screentime.today" }), b, label, None, style).clicked && page.week != week {
            page.week = week;
            page.scroll = 0.0;
        }
    }
    let week_total: u64 = view.week.iter().map(|d| d.1).sum();
    let total = if page.week { week_total } else { view.week[6].1 };
    let head_w = (r.w - 2.0 * SWITCH_W - 12.0).max(0.0);
    ui.c.text(&fmt_span(total), Rect::new(r.x, r.y - 2.0, head_w, 34.0), &TextStyle::display().tabular());

    let chart = Rect::new(r.x, r.y + 60.0, r.w, r.h - 60.0);
    let hovered = draw_chart(ui, st.accent, view, page.week, chart);
    let line = hovered.unwrap_or_else(|| {
        if view.paused {
            "Counting is paused".to_string()
        } else if st.power.saver {
            "Counting rests on battery saver".to_string()
        } else if page.week {
            let days = view.week.iter().filter(|d| d.1 > 0).count().max(1) as u64;
            format!("Counting is on  \u{b7}  {} a day on average", fmt_span(week_total / days))
        } else {
            format!("Counting is on  \u{b7}  {}", compare(total, view.baseline))
        }
    });
    ui.c.text(&line, Rect::new(r.x, r.y + 36.0, r.w, 18.0), &TextStyle::footnote().color(palette::TEXT_DIM));
}

/// "32 min more than yesterday".
fn compare(today: u64, baseline: Option<Baseline>) -> String {
    let (other, than) = match baseline {
        Some(Baseline::Yesterday(ms)) => (ms, "yesterday"),
        Some(Baseline::Average(ms)) => (ms, "your daily average"),
        None => return "Today".to_string(),
    };
    let diff = today.abs_diff(other);
    if diff < 60_000 {
        format!("Same as {than}")
    } else {
        format!("{} {} than {than}", fmt_span(diff), if today > other { "more" } else { "less" })
    }
}

/// Bars by hour (today) or by day (week); returns what the pointed bar says.
fn draw_chart(ui: &mut Ui, accent: Color, view: &View, week: bool, r: Rect) -> Option<String> {
    let values: Vec<u64> = if week { view.week.iter().map(|d| d.1).collect() } else { view.hours.to_vec() };
    // An hour's bar is out of an hour; a day's out of the longest day.
    let top = if week { values.iter().copied().max().unwrap_or(0).max(3_600_000) } else { 3_600_000 };
    let plot = Rect::new(r.x, r.y, r.w, r.h - 18.0);
    for k in [0.0, 0.5, 1.0] {
        let y = (plot.bottom() - k * plot.h).round();
        ui.c.line(Point::new(r.x, y), Point::new(r.right(), y), Color::white(if k == 0.0 { 0.16 } else { 0.07 }), 1.0);
    }
    let slot = r.w / values.len() as f32;
    let gap = if week { 14.0 } else { 3.0 };
    let label = TextStyle::caption().color(palette::TEXT_FAINT);
    let mut said = None;
    for (i, &ms) in values.iter().enumerate() {
        let x = r.x + i as f32 * slot;
        let pointed = ui.hovered(Rect::new(x, r.y, slot, r.h));
        if ms > 0 {
            let h = (ms as f32 / top as f32 * plot.h).clamp(3.0, plot.h);
            let bar = Rect::new(x + gap / 2.0, plot.bottom() - h, (slot - gap).max(2.0), h);
            let color = if pointed || !week || i == 6 { accent } else { accent.with_alpha(0.5) };
            ui.c.fill_rrect(bar, (bar.w / 2.0).min(4.0).min(h / 2.0), color);
        }
        let under = Rect::new(x, plot.bottom() + 3.0, slot, 14.0);
        if week {
            let day = WEEKDAY_SHORT[usize::from(view.week[i].0.weekday())];
            ui.c.text(day, under, &label.color(if i == 6 { palette::TEXT } else { palette::TEXT_FAINT }).center());
            if pointed {
                said = Some(format!("{day}: {}", fmt_span(ms)));
            }
        } else {
            if i % 6 == 0 {
                ui.c.text(&format!("{i:02}:00"), Rect::new(x, under.y, slot * 6.0, under.h), &label);
            }
            if pointed {
                said = Some(format!("{i:02}:00: {}", fmt_span(ms)));
            }
        }
    }
    said
}

// ------------------------------------------------------------------ apps

fn draw_apps(ui: &mut Ui, st: &mut AppState, page: &mut Page, view: &View, r: Rect) {
    let apps = if page.week { &view.top_week } else { &view.top_today };
    ui.c.text("Most used", Rect::new(r.x, r.y, r.w, 18.0), &TextStyle::footnote().weight(Weight::Semibold).color(palette::TEXT_DIM));
    let list = Rect::new(r.x, r.y + 22.0, r.w, r.h - 22.0 - PILL_REGULAR - 8.0);
    let max = (apps.len() as f32 * ROW_H - list.h).max(0.0);
    page.scroll = (page.scroll - ui.wheel_in(list) * ROW_H).clamp(0.0, max);
    if apps.is_empty() {
        ui.c.text("Nothing yet today", list, &TextStyle::footnote().color(palette::TEXT_FAINT).center());
    }
    let most = apps.first().map_or(1, |a| a.ms).max(1);
    ui.c.clip(list);
    for (i, app) in apps.iter().enumerate() {
        let row = Rect::new(list.x, list.y + i as f32 * ROW_H - page.scroll, list.w, ROW_H);
        if row.bottom() > list.y && row.y < list.bottom() {
            draw_app(ui, st, app, app.ms as f32 / most as f32, row);
        }
    }
    ui.c.unclip();

    let y = r.bottom() - PILL_REGULAR;
    let pause = if view.paused { "Resume" } else { "Pause" };
    let pw = ui.pill_width("Resume", true, false);
    pause_button(ui, st, view, Rect::new(r.x, y, pw, PILL_REGULAR), pause);
    let armed = page.armed_until > st.now;
    let (label, style) = if armed { ("Tap again to clear", PillStyle::UtilityAccent(palette::RED)) } else { ("Clear history", PillStyle::Utility) };
    let cw = (r.w - pw - PILL_GAP).max(0.0);
    if ui.pill(wid("screentime.clear"), Rect::new(r.x + pw + PILL_GAP, y, cw, PILL_REGULAR), label, Some(Icon::Trash), style).clicked {
        if armed {
            page.armed_until = 0.0;
            page.scroll = 0.0;
            service::clear();
        } else {
            page.armed_until = st.now + CONFIRM_S;
        }
    }
}

fn draw_app(ui: &mut Ui, st: &mut AppState, app: &Used, share: f32, r: Rect) {
    let img = if app.path.is_empty() {
        None
    } else {
        match st.app_icons.get(&app.path) {
            Some(found) => found.clone(),
            None => {
                st.cmd(Command::LoadAppIcon(app.path.clone()));
                None
            }
        }
    };
    let icon = Rect::new(r.x, r.center().y - ICON / 2.0, ICON, ICON);
    match img {
        Some(img) => ui.c.image(&img, Rect::from_center(icon.center(), ICON / ICON_FILL, ICON / ICON_FILL), 0.0),
        None => ui.c.icon(Icon::App, icon, palette::TEXT_DIM),
    }
    let x = icon.right() + 9.0;
    let time = fmt_span(app.ms);
    let tst = TextStyle::footnote().tabular().right().color(palette::TEXT_DIM);
    let tw = ui.c.measure(&time, &tst, 200.0).0;
    ui.c.text(&time, Rect::new(r.right() - tw - 2.0, r.y + 5.0, tw + 2.0, 16.0), &tst);
    ui.c.text(&app.name, Rect::new(x, r.y + 5.0, (r.right() - tw - 8.0 - x).max(0.0), 16.0), &TextStyle::footnote());
    let bar = Rect::new(x, r.y + 25.0, (r.right() - x).max(0.0), 4.0);
    ui.c.fill_rrect(bar, 2.0, palette::TRACK);
    ui.c.fill_rrect(Rect::new(bar.x, bar.y, (bar.w * share.clamp(0.0, 1.0)).max(bar.h), bar.h), 2.0, st.accent);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn today_is_compared_in_words() {
        assert_eq!(compare(134 * 60_000, Some(Baseline::Yesterday(102 * 60_000))), "32 min more than yesterday");
        assert_eq!(compare(0, Some(Baseline::Average(3_600_000))), "1 h less than your daily average");
        assert_eq!(compare(60_000, Some(Baseline::Yesterday(90_000))), "Same as yesterday");
        assert_eq!(compare(60_000, None), "Today");
    }
}

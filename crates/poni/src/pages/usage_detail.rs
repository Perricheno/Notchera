//! The AI tab's first cards: Claude Code and Codex side by side (the starred
//! one first), each with its plan's limits and what it used on this computer
//! today, then a map of the days both were used. One tool alone takes the
//! whole width. What was used comes from the tools' own logs
//! (`services::usage_log` into `st.usage.used`); the other services' cards
//! follow under these.

use super::*;
use studio_usage::logs::{model_name, Day, Used, TOOLS};

/// The switch between a plan's limits.
const SWITCH: f32 = 22.0;
const BIG_H: f32 = 25.0;
const PLAN_H: f32 = SWITCH + 4.0 + BIG_H + 2.0 + BAR_H + 5.0 + WORDS_H;
/// Between the plan and today, a line in its middle.
const SPLIT: f32 = 17.0;
const ROW: f32 = 16.0;
/// Six numbers stand two to a row in a column this wide.
const PAIRED_W: f32 = 236.0;
const STAR: f32 = 24.0;
/// The map: a day's square, the gap round it, and at most a year of weeks.
const DAY: f32 = 10.0;
const DAY_GAP: f32 = 3.0;
const WEEKS_MAX: usize = 53;
const MONTHS_H: f32 = 15.0;
const KEY_H: f32 = 18.0;
/// A tool used within this many days has its card, plan or not.
const LATELY: i32 = 30;

/// Today, in days since 1970 on this computer's clock.
fn today(st: &AppState) -> i32 {
    (st.unix + offset_s(st)).div_euclid(86_400) as i32
}

/// Its logs show use in the last weeks.
pub(super) fn used_lately(st: &AppState, id: ProviderId) -> bool {
    st.usage.used.get(&id).is_some_and(|u| u.days.range(today(st) - LATELY..).next().is_some())
}

/// The tools with a column here, the starred one first.
pub(super) fn tools(st: &AppState) -> Vec<ProviderId> {
    let mut v: Vec<ProviderId> = TOOLS.into_iter().filter(|id| shown(st, *id)).collect();
    if v.get(1).is_some_and(|id| id.key() == st.settings.usage.first) {
        v.swap(0, 1);
    }
    v
}

/// A limit's name on the switch: "Opus" for "Weekly · Opus".
fn short(label: &str) -> &str {
    label.rsplit(" · ").next().unwrap_or(label)
}

/// "of 5-hour limit", "of weekly Opus limit".
fn limit_words(label: &str) -> String {
    format!("of {} limit", label.replace(" · ", " ").replace("Weekly", "weekly").replace("Monthly", "monthly").replace("Daily", "daily"))
}

/// A tool's card, laid out.
struct Tool {
    id: ProviderId,
    windows: Vec<Window>,
    /// The one that shows.
    at: usize,
    /// What the card says of the plan besides its limits.
    rest: Vec<Part>,
    plan_h: f32,
}

impl Tool {
    fn new(ui: &mut Ui, st: &AppState, id: ProviderId, w: f32) -> Tool {
        // Only the limits the plan has now: a plan that changed takes its
        // old ones with it.
        let windows: Vec<Window> = st.usage.readings.get(&id).and_then(numbers).map(|s| s.windows.iter().map(|w| w.at(st.unix)).collect()).unwrap_or_default();
        let picked = st.ui.usage.limit.iter().find(|(p, _)| *p == id).map(|(_, l)| l.as_str());
        let at = windows.iter().position(|w| Some(w.label.as_str()) == picked).unwrap_or(0);
        let gone = st.usage.readings.get(&id).is_some_and(|r| matches!(r.trouble, Some(Trouble::NotFound)));
        let rest = if gone { vec![Part::Quiet("No plan found on this computer".into())] } else { parts(st, id).into_iter().filter(|p| !matches!(p, Part::Limit(_) | Part::Tokens(_) | Part::Days(_))).collect() };
        let plan_h = if windows.is_empty() { 0.0 } else { PLAN_H + if rest.is_empty() { 0.0 } else { 6.0 } } + rest.iter().map(|p| part_h(ui, p, w)).sum::<f32>();
        Tool { id, windows, at, rest, plan_h }
    }
}

/// Everything over the other services' cards.
pub(super) struct Lead {
    tools: Vec<Tool>,
    card_h: f32,
    card_w: f32,
    /// One tool: its plan beside today, not over it.
    beside: bool,
    today_h: f32,
    note_h: f32,
    pub h: f32,
}

fn note() -> (&'static str, TextStyle) {
    let text = "Fresh tokens leave out context re-read from the cache. The API estimate uses list prices, not what you pay.";
    (text, TextStyle::caption().color(palette::TEXT_FAINT).wrap().top())
}

impl Lead {
    pub fn new(ui: &mut Ui, st: &AppState, ids: &[ProviderId], w: f32) -> Lead {
        let beside = ids.len() == 1;
        let n = ids.len().max(1) as f32;
        let card_w = ((w - (n - 1.0) * GAP) / n).floor();
        let col = column_w(card_w, beside);
        let tools: Vec<Tool> = ids.iter().map(|&id| Tool::new(ui, st, id, col)).collect();
        let plan_h = tools.iter().map(|t| t.plan_h).fold(0.0, f32::max);
        let today_h = ids.iter().map(|id| today_h(st, *id, col)).fold(0.0, f32::max);
        let body = if beside { plan_h.max(today_h) } else { plan_h + SPLIT + today_h };
        let card_h = PAD_Y + HEAD_H + HEAD_GAP + body + PAD_Y;
        let (text, style) = note();
        let note_h = ui.c.measure(text, &style, w - 2.0 * PAD_X).1.ceil();
        let h = card_h + GAP + map_h(note_h);
        Lead { tools, card_h, card_w, beside, today_h, note_h, h }
    }

    /// The card of `id` for a reveal: its top and height.
    pub fn place(&self, id: ProviderId) -> Option<(f32, f32)> {
        self.tools.iter().any(|t| t.id == id).then_some((0.0, self.card_h))
    }

    /// Draws at `top` (scrolled); pushes what the buttons asked for.
    pub fn draw(&self, ui: &mut Ui, st: &mut AppState, x: f32, top: f32, view: Rect, pill_card: Option<(Rect, f32)>, acts: &mut Vec<(ProviderId, Does)>) {
        if top + self.card_h >= view.y {
            for (i, t) in self.tools.iter().enumerate() {
                let r = Rect::new(x + i as f32 * (self.card_w + GAP), top, self.card_w, self.card_h);
                self.tool(ui, st, t, i, r, view, pill_card, acts);
            }
        }
        let y = top + self.card_h + GAP;
        if y <= view.bottom() {
            let ids: Vec<ProviderId> = self.tools.iter().map(|t| t.id).collect();
            map(ui, st, &ids, Rect::new(x, y, view.w, map_h(self.note_h)), self.note_h, view, pill_card);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn tool(&self, ui: &mut Ui, st: &mut AppState, t: &Tool, i: usize, r: Rect, view: Rect, pill_card: Option<(Rect, f32)>, acts: &mut Vec<(ProviderId, Does)>) {
        crate::pages::card::fill_box(ui, pill_card, r, CARD_R, palette::SURFACE);
        let x = r.x + PAD_X;
        let w = r.w - 2.0 * PAD_X;
        // Which comes first is a choice only between two.
        let star = self.tools.len() > 1;
        let snap = st.usage.readings.get(&t.id).and_then(numbers).cloned();
        head(ui, t.id, snap.as_ref(), Rect::new(x, r.y + PAD_Y, w - if star { STAR } else { 0.0 }, HEAD_H));
        if star {
            let first = i == 0;
            let hit = Rect::from_center(Point::new(r.right() - PAD_X - 7.0, r.y + PAD_Y + HEAD_H / 2.0), STAR + 4.0, STAR + 4.0);
            let icon = if first { Icon::StarFill } else { Icon::Star };
            let color = if first { palette::TEXT } else { palette::TEXT_FAINT };
            if inside(view, hit) {
                if ui.icon_button(wid_n("usage.first", i as u64), hit, icon, color, 14.0).clicked && !first {
                    st.settings.usage.first = t.id.key().into();
                    st.cmd(Command::SaveSettings);
                }
            } else {
                ui.c.icon(icon, Rect::from_center(hit.center(), 14.0, 14.0), color);
            }
        }
        let y = r.y + PAD_Y + HEAD_H + HEAD_GAP;
        let col = column_w(r.w, self.beside);
        self.plan(ui, st, t, Rect::new(x, y, col, t.plan_h), view, acts);
        let now = if self.beside { Rect::new(r.right() - PAD_X - col, y, col, self.today_h) } else { Rect::new(x, r.bottom() - PAD_Y - self.today_h, col, self.today_h) };
        if self.beside {
            let lx = ((x + col + now.x) / 2.0).round() + 0.5;
            ui.c.line(Point::new(lx, y), Point::new(lx, r.bottom() - PAD_Y), Color::white(0.09), 1.0);
        } else {
            let ly = (now.y - SPLIT / 2.0).round() + 0.5;
            ui.c.line(Point::new(x, ly), Point::new(x + w, ly), Color::white(0.09), 1.0);
        }
        draw_today(ui, st, t.id, now);
    }

    fn plan(&self, ui: &mut Ui, st: &mut AppState, t: &Tool, r: Rect, view: Rect, acts: &mut Vec<(ProviderId, Does)>) {
        let mut y = r.y;
        if let Some(w) = t.windows.get(t.at) {
            switch(ui, st, t, Rect::new(r.x, y, r.w, SWITCH), view);
            y += SWITCH + 4.0;
            let near = (st.settings.usage.near_pct as f32 / 100.0).clamp(0.05, 1.0);
            let fill = if w.used >= 1.0 {
                palette::RED
            } else if w.used >= near {
                palette::ORANGE
            } else {
                Color::white(0.86)
            };
            let big = TextStyle::value().weight(Weight::Semibold).tabular().color(if w.used >= 1.0 { palette::RED } else { palette::TEXT });
            let end = value(ui, &pct(w.used), &big, &limit_words(&w.label), Rect::new(r.x, y, r.w, BIG_H));
            if let Some((used, of)) = w.count.filter(|(_, of)| *of > 0) {
                let line = Rect::new(end + 8.0, y + 2.0, (r.right() - end - 8.0).max(0.0), BIG_H);
                ui.c.text(&format!("{} of {}", group(used), group(of)), line, &TextStyle::footnote().color(palette::TEXT_DIM).tabular().right());
            }
            y += BIG_H + 2.0;
            let bar = Rect::new(r.x, y, r.w, BAR_H);
            ui.c.fill_rrect(bar, BAR_H / 2.0, palette::TRACK);
            let k = w.used.clamp(0.0, 1.0);
            if k > 0.0 {
                ui.c.fill_rrect(Rect::new(bar.x, bar.y, (bar.w * k).max(BAR_H), BAR_H), BAR_H / 2.0, fill);
            }
            y += BAR_H + 5.0;
            let when = w.resets_at.map_or("Reset time not known yet".to_string(), |at| {
                let clock = resets_words(st, at).0;
                format!("Resets {} ({})", in_words(at - st.unix), clock.strip_prefix("resets ").unwrap_or(&clock))
            });
            ui.c.text(&when, Rect::new(r.x, y, r.w, WORDS_H), &TextStyle::footnote().color(palette::TEXT_DIM));
            y += WORDS_H + 6.0;
        }
        for (i, p) in t.rest.iter().enumerate() {
            let h = part_h(ui, p, r.w);
            let n = 0x1_0000 | ((TOOLS.iter().position(|x| *x == t.id).unwrap_or(0) as u64) << 8) | i as u64;
            if let Some(does) = draw_part(ui, st, p, Rect::new(r.x, y, r.w, h), view, n) {
                acts.push((t.id, does));
            }
            y += h;
        }
    }
}

/// The text column of a card `w` wide.
fn column_w(w: f32, beside: bool) -> f32 {
    let inner = w - 2.0 * PAD_X;
    if beside {
        ((inner - 2.0 * SPLIT) / 2.0).floor()
    } else {
        inner
    }
}

/// A big value and dim words after it, on one line; returns where they end.
fn value(ui: &mut Ui, big: &str, big_st: &TextStyle, words: &str, r: Rect) -> f32 {
    let vw = ui.c.measure(big, big_st, r.w).0.ceil();
    ui.c.text(big, Rect::new(r.x, r.y, vw + 1.0, r.h), big_st);
    let x = r.x + vw + 5.0;
    let st = TextStyle::footnote().color(palette::TEXT_DIM);
    let ww = ui.c.measure(words, &st, 1000.0).0.ceil().min((r.right() - x).max(0.0));
    // On the big one's baseline.
    ui.c.text(words, Rect::new(x, r.y + 2.0, ww + 1.0, r.h), &st);
    x + ww
}

/// "Plan usage" and, with more than one limit, a switch between them. The
/// limits are named by their length, as the service gives them.
fn switch(ui: &mut Ui, st: &mut AppState, t: &Tool, r: Rect, view: Rect) {
    const PAD: f32 = 9.0;
    let title = "Plan usage";
    let title_st = TextStyle::footnote().color(palette::TEXT_DIM);
    if t.windows.len() < 2 {
        ui.c.text(title, r, &title_st);
        return;
    }
    let seg = TextStyle::caption().weight(Weight::Semibold);
    let mut wide: Vec<f32> = t.windows.iter().map(|w| ui.c.measure(short(&w.label), &seg, 200.0).0.ceil() + 2.0 * PAD).collect();
    let total: f32 = wide.iter().sum();
    let tw = ui.c.measure(title, &title_st, 200.0).0.ceil();
    if tw + 10.0 + total <= r.w {
        ui.c.text(title, Rect::new(r.x, r.y, tw + 1.0, r.h), &title_st);
    }
    // More limits than fit: narrower ones, their names cut.
    let k = (r.w / total).min(1.0);
    wide.iter_mut().for_each(|w| *w *= k);
    let track = Rect::new(r.right() - total * k, r.y, total * k, r.h);
    ui.c.fill_rrect(track, r.h / 2.0, palette::SURFACE);
    let near = (st.settings.usage.near_pct as f32 / 100.0).clamp(0.05, 1.0);
    let mut x = track.x;
    for (j, w) in t.windows.iter().enumerate() {
        let s = Rect::new(x, r.y, wide[j], r.h);
        x += wide[j];
        let on = j == t.at;
        // The row's own height is small for a finger: take a little more.
        let hit = s.inset(0.0, -3.0);
        let resp = if !on && inside(view, hit) { ui.button(wid_n("usage.limit", ((TOOLS.iter().position(|p| *p == t.id).unwrap_or(0) as u64) << 8) | j as u64), hit) } else { Default::default() };
        if on {
            ui.c.fill_rrect(s.inset(2.0, 2.0), r.h / 2.0 - 2.0, Color::white(0.16));
        }
        // One that is close says so without being looked at.
        let color = if w.used >= 1.0 {
            palette::RED
        } else if w.used >= near {
            palette::ORANGE
        } else if on || resp.hovered {
            palette::TEXT
        } else {
            palette::TEXT_DIM
        };
        let pad = PAD * k;
        ui.c.text(short(&w.label), Rect::new(s.x + pad - 1.0, s.y, s.w - 2.0 * pad + 2.0, s.h), &seg.color(color).center());
        if resp.clicked {
            let picks = &mut st.ui.usage.limit;
            picks.retain(|(p, _)| *p != t.id);
            picks.push((t.id, w.label.clone()));
        }
    }
}

// ---------------------------------------------------------------- today

/// What the logs say of today.
enum Now<'a> {
    /// Not read yet.
    Counting,
    /// Nothing today; the tool's last use, if any.
    Nothing(&'a Used),
    Some(&'a Used, &'a Day),
}

fn now_of(st: &AppState, id: ProviderId) -> Now<'_> {
    match st.usage.used.get(&id) {
        None => Now::Counting,
        Some(u) => u.days.get(&today(st)).map_or(Now::Nothing(u), |d| Now::Some(u, d)),
    }
}

fn today_h(st: &AppState, id: ProviderId, w: f32) -> f32 {
    let head = WORDS_H + 2.0;
    match now_of(st, id) {
        Now::Counting => head + LINE_H,
        Now::Nothing(_) => head + 2.0 * LINE_H,
        Now::Some(..) => head + BIG_H + 1.0 + ROW * if w >= PAIRED_W { 3.0 } else { 6.0 } + 5.0 + 2.0 * ROW,
    }
}

fn draw_today(ui: &mut Ui, st: &AppState, id: ProviderId, r: Rect) {
    let dim = TextStyle::footnote().color(palette::TEXT_DIM);
    ui.c.text("Today on this PC", Rect::new(r.x, r.y, r.w, WORDS_H), &dim);
    let mut y = r.y + WORDS_H + 2.0;
    let line = |y: f32| Rect::new(r.x, y, r.w, 15.0);
    let (u, d) = match now_of(st, id) {
        Now::Counting => {
            ui.c.text("Counting…", line(y), &dim);
            return;
        }
        Now::Nothing(u) => {
            ui.c.text("Nothing used yet today", line(y), &TextStyle::footnote());
            if let Some(l) = &u.last {
                ui.c.text(&format!("{}, {}", last_words(l), ago(st.unix - l.at)), line(y + LINE_H), &dim);
            }
            return;
        }
        Now::Some(u, d) => (u, d),
    };
    value(ui, &tokens(d.fresh()), &TextStyle::value().weight(Weight::Semibold).tabular(), "fresh tokens", Rect::new(r.x, y, r.w, BIG_H));
    y += BIG_H + 1.0;
    let rows = [
        ("Input", tokens(d.input)),
        ("Cache write", tokens(d.write)),
        ("Output", tokens(d.output)),
        ("Cache read", tokens(d.read)),
        ("Processed", tokens(d.processed())),
        ("Sessions", group(d.sessions.into())),
    ];
    let cols = if r.w >= PAIRED_W { 2 } else { 1 };
    let gap = 18.0;
    let cw = (r.w - (cols - 1) as f32 * gap) / cols as f32;
    for (i, (name, n)) in rows.iter().enumerate() {
        let cell = Rect::new(r.x + (i % cols) as f32 * (cw + gap), y + (i / cols) as f32 * ROW, cw, 15.0);
        ui.c.text(name, cell, &dim);
        ui.c.text(n, cell, &TextStyle::footnote().weight(Weight::Semibold).tabular().right());
    }
    y += (rows.len() / cols) as f32 * ROW + 5.0;
    let words = cost_words(d).into_iter().find(|s| ui.c.measure(s, &TextStyle::footnote(), 1000.0).0 <= r.w);
    ui.c.text(&words.unwrap_or_else(|| cost_words(d)[1].clone()), line(y), &TextStyle::footnote());
    if let Some(l) = &u.last {
        ui.c.text(&last_words(l), line(y + ROW), &dim);
    }
}

/// "Opus 5.6 in developer-island".
fn last_words(l: &studio_usage::logs::Last) -> String {
    let model = if l.model.is_empty() { "Unknown model".into() } else { model_name(&l.model) };
    match &l.project {
        Some(p) => format!("{model} in {p}"),
        None => model,
    }
}

/// What today's tokens list for, long and short; partial when a model has
/// no listed price.
fn cost_words(d: &Day) -> [String; 2] {
    if d.unpriced >= d.processed() {
        return ["No API list price for this model".into(), "No API list price".into()];
    }
    let usd = Money { micros: d.cost / 1000, currency: "USD".into() }.fmt();
    if d.unpriced > 0 {
        [format!("{usd} partial API estimate today"), format!("{usd} partial estimate")]
    } else {
        [format!("{usd} estimated API equivalent today"), format!("{usd} API estimate")]
    }
}

// ---------------------------------------------------------------- the days' map

fn map_h(note_h: f32) -> f32 {
    PAD_Y + MONTHS_H + 7.0 * (DAY + DAY_GAP) - DAY_GAP + 7.0 + KEY_H + 4.0 + note_h + PAD_Y
}

/// How bright a day is, 0 (nothing) to 4, by its part of the busiest day,
/// bent so ordinary days stay apart when one was huge.
fn level(fresh: u64, most: u64) -> usize {
    if fresh == 0 || most == 0 {
        return 0;
    }
    ((fresh as f64 / most as f64).powf(0.7) * 4.0).ceil().clamp(1.0, 4.0) as usize
}

fn shade(accent: Color, level: usize) -> Color {
    match level {
        0 => Color::white(0.07),
        n => accent.with_alpha([0.30, 0.52, 0.76, 1.0][n.min(4) - 1]),
    }
}

/// Days since 1970 as a date.
fn date(day: i32) -> LocalDateTime {
    local_of(i64::from(day) * 86_400)
}

/// "Tue 3 Nov: 376K fresh tokens (Claude Code 300K, Codex 76K)".
fn day_words(day: i32, by: &[(ProviderId, u64)]) -> String {
    let all: u64 = by.iter().map(|b| b.1).sum();
    let date = fmt_date_short(&date(day));
    let used: Vec<String> = by.iter().filter(|b| b.1 > 0).map(|(id, n)| format!("{} {}", id.name(), tokens(*n))).collect();
    match used.len() {
        0 => format!("{date}: nothing used"),
        1 => format!("{date}: {} fresh tokens", tokens(all)),
        _ => format!("{date}: {} fresh tokens ({})", tokens(all), used.join(", ")),
    }
}

fn map(ui: &mut Ui, st: &mut AppState, ids: &[ProviderId], r: Rect, note_h: f32, view: Rect, pill_card: Option<(Rect, f32)>) {
    crate::pages::card::fill_box(ui, pill_card, r, CARD_R, palette::SURFACE);
    let x = r.x + PAD_X;
    let w = r.w - 2.0 * PAD_X;
    let fresh = |st: &AppState, day: i32| -> Vec<(ProviderId, u64)> { ids.iter().map(|id| (*id, st.usage.used.get(id).and_then(|u| u.days.get(&day)).map_or(0, Day::fresh))).collect() };
    let today = today(st);
    // Weeks from Monday, this one last, filling the width; on a wide island
    // the squares grow once a year fits.
    let weeks = (((w + DAY_GAP) / (DAY + DAY_GAP)) as usize).clamp(1, WEEKS_MAX);
    let pitch = (w + DAY_GAP) / weeks as f32;
    let row = |day: i32| (i32::from(weekday_from_days(day.into())) + 6) % 7;
    let first = today - row(today) - 7 * (weeks as i32 - 1);
    let grid = Rect::new(x, r.y + PAD_Y + MONTHS_H, w, 7.0 * (DAY + DAY_GAP) - DAY_GAP);
    let at = |day: i32| Rect::new(grid.x + ((day - first) / 7) as f32 * pitch, grid.y + row(day) as f32 * (DAY + DAY_GAP), pitch - DAY_GAP, DAY);

    // The day under the pointer, else the one tapped.
    let under = ui.input.mouse.filter(|m| grid.contains(*m) && view.contains(*m)).map(|m| {
        let (c, l) = (((m.x - grid.x) / pitch) as i32, ((m.y - grid.y) / (DAY + DAY_GAP)) as i32);
        first + 7 * c.min(weeks as i32 - 1) + l.min(6)
    });
    let under = under.filter(|d| *d <= today);
    let (top, bottom) = (grid.y.max(view.y), grid.bottom().min(view.bottom()));
    if bottom > top && ui.interact(wid("usage.map"), Rect::new(grid.x, top, grid.w, bottom - top), CursorKind::Arrow).clicked {
        let s = &mut st.ui.usage;
        s.day = if s.day == under { None } else { under };
    }
    let picked = under.or(st.ui.usage.day).filter(|d| (first..=today).contains(d));

    let days: Vec<(i32, u64)> = (first..=today).map(|d| (d, fresh(st, d).iter().map(|b| b.1).sum())).collect();
    let most = days.iter().map(|d| d.1).max().unwrap_or(0);
    let mut month_end = f32::MIN;
    let months = TextStyle::caption().color(palette::TEXT_FAINT);
    for &(d, n) in &days {
        let c = at(d);
        ui.c.fill_rrect(c, 2.5, shade(st.accent, level(n, most)));
        // A month's name over the week its first day is in.
        let t = date(d);
        if t.day == 1 {
            let name = MONTH_SHORT[(t.month.clamp(1, 12) - 1) as usize];
            let mw = ui.c.measure(name, &months, 100.0).0.ceil();
            if c.x >= month_end + 6.0 && c.x + mw <= grid.right() {
                ui.c.text(name, Rect::new(c.x, r.y + PAD_Y - 2.0, mw + 1.0, 14.0), &months);
                month_end = c.x + mw;
            }
        }
    }
    if let Some(d) = picked {
        ui.c.stroke_rrect(at(d).inset(-1.0, -1.0), 3.5, palette::TEXT, 1.0);
    }

    // The key at the right, what the map says (or the picked day) before it.
    let y = grid.bottom() + 7.0;
    let cap = TextStyle::caption().color(palette::TEXT_DIM);
    let more = ui.c.measure("More", &cap, 100.0).0.ceil();
    let less = ui.c.measure("Less", &cap, 100.0).0.ceil();
    let mut kx = r.right() - PAD_X - more;
    ui.c.text("More", Rect::new(kx, y, more + 1.0, KEY_H), &cap);
    kx -= 6.0 + 5.0 * (DAY + DAY_GAP) - DAY_GAP;
    for l in 0..5 {
        ui.c.fill_rrect(Rect::new(kx + l as f32 * (DAY + DAY_GAP), y + (KEY_H - DAY) / 2.0, DAY, DAY), 2.5, shade(st.accent, l));
    }
    kx -= 6.0 + less;
    ui.c.text("Less", Rect::new(kx, y, less + 1.0, KEY_H), &cap);
    let (text, color) = match picked {
        Some(d) => (day_words(d, &fresh(st, d)), palette::TEXT),
        None => (active_words(st, ids), palette::TEXT_DIM),
    };
    ui.c.text(&text, Rect::new(x, y, (kx - 12.0 - x).max(0.0), KEY_H), &TextStyle::footnote().color(color));
    let (text, style) = note();
    ui.c.text(text, Rect::new(x, y + KEY_H + 4.0, w, note_h + 1.0), &style);
}

/// "121 active days, shaded by fresh tokens".
fn active_words(st: &AppState, ids: &[ProviderId]) -> String {
    let used: Vec<&Used> = ids.iter().filter_map(|id| st.usage.used.get(id)).collect();
    if used.is_empty() {
        return "Counting…".into();
    }
    let days: std::collections::BTreeSet<i32> = used.iter().flat_map(|u| u.days.iter().filter(|(_, d)| d.fresh() > 0).map(|(k, _)| *k)).collect();
    match days.len() {
        0 => "No active days yet".into(),
        1 => "1 active day, shaded by fresh tokens".into(),
        n => format!("{n} active days, shaded by fresh tokens"),
    }
}

// ---------------------------------------------------------------- made-up use

/// Use for a still picture: some days of the last months, `busy` times the
/// tokens, today's by `model` in `project`.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub(super) fn made_up(st: &AppState, busy: u64, days: i32, model: &str, project: &str) -> Used {
    let mut u = Used::default();
    let today = today(st);
    for back in 0..days {
        // Weekends and some days off; the rest rise and fall.
        let mix = (back as u64).wrapping_mul(2_654_435_761) >> 7;
        if back > 0 && (matches!(weekday_from_days((today - back).into()), 0 | 6) && !mix.is_multiple_of(3) || mix.is_multiple_of(7)) {
            continue;
        }
        let k = busy * if back == 0 { 60 } else { 8 + mix % 120 };
        let d = Day { input: 310 * k, write: 4_100 * k, read: 96_000 * k, output: 1_860 * k, cost: k as i64 * 82_000_000, sessions: 3 + (mix % 4) as u32, ..Day::default() };
        u.days.insert(today - back, d);
    }
    u.last = Some(studio_usage::logs::Last { at: st.unix - 240, model: model.into(), project: Some(project.into()) });
    u
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_reads_plainly_and_names_the_tools_only_when_both_were_used() {
        let day = days_from(2026, 11, 3);
        assert_eq!(day_words(day, &[(ProviderId::Claude, 300_000), (ProviderId::Codex, 76_000)]), "Tue 3 Nov: 376K fresh tokens (Claude Code 300K, Codex 76K)");
        assert_eq!(day_words(day, &[(ProviderId::Claude, 300_000), (ProviderId::Codex, 0)]), "Tue 3 Nov: 300K fresh tokens");
        assert_eq!(day_words(day, &[(ProviderId::Claude, 0)]), "Tue 3 Nov: nothing used");
    }

    fn days_from(y: i32, m: u8, d: u8) -> i32 {
        poni_core::datetime::days_from_civil(y, m, d) as i32
    }

    #[test]
    fn shades_run_from_nothing_to_the_busiest_day() {
        assert_eq!([0, 1, 100, 300, 600, 1000].map(|n| level(n, 1000)), [0, 1, 1, 2, 3, 4]);
        assert_eq!(level(0, 0), 0);
    }

    #[test]
    fn an_estimate_says_when_it_is_partial() {
        let d = Day { input: 1_000, cost: 2_960_000_000, ..Day::default() };
        assert_eq!(cost_words(&d)[0], "$2.96 estimated API equivalent today");
        assert_eq!(cost_words(&Day { unpriced: 10, ..d.clone() })[0], "$2.96 partial API estimate today");
        assert_eq!(cost_words(&Day { unpriced: 1_000, cost: 0, ..d })[0], "No API list price for this model");
    }

    #[test]
    fn a_limit_of_one_model_goes_by_the_models_name() {
        assert_eq!((short("5-hour"), short("Weekly · Opus"), short("Monthly")), ("5-hour", "Opus", "Monthly"));
        assert_eq!((limit_words("5-hour"), limit_words("Weekly · Opus")), ("of 5-hour limit".into(), "of weekly Opus limit".into()));
    }
}

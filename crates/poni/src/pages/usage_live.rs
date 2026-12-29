//! What each agent is doing, over the AI tab's cards: a small card per
//! session, its subagents inside it, each with what it does now and the last
//! things it did, newest first (`services::agent_activity`, told only while
//! the tab is open). Nobody at work: one quiet line.
//!
//! It draws again when something new comes, and once a second for the
//! running times while one is in view ([`next_wake`]).

use super::*;
use poni_core::agent_activity::Agent;
use poni_core::agent_live::{Act, How, Mood, Panel, Step};
use std::collections::HashMap;

const LINE: f32 = 16.0;
const HEAD: f32 = 18.0;
/// Lines a session and a subagent show.
const LINES: usize = 4;
const SUB_LINES: usize = 2;
/// Subagents shown; the rest are counted.
const SUBS: usize = 8;
/// Sessions done lately, listed under the ones at work.
const DONE: usize = 3;
const ICON: f32 = 12.0;
const TEXT_X: f32 = 18.0;
/// Between a subagent's rule and its words, and between two subagents.
const RULE: f32 = 9.0;
const SUB_GAP: f32 = 8.0;
const COL_GAP: f32 = 16.0;
/// The one line while nobody works, and the room over the done sessions'.
const QUIET: f32 = 16.0;
const OVER_GAP: f32 = 6.0;

/// The agents as the page shows them.
#[derive(Clone, Debug, Default)]
pub struct LiveView {
    open: bool,
    /// None until the watcher's first word.
    panels: Option<Vec<Panel>>,
    /// Unix time less the app's own clock.
    offset: f64,
    /// A running time was in view when the page last drew.
    ticks: bool,
    cards: HashMap<u64, f32>,
    /// Where each action's line stands on its way to its place, and how
    /// clear it is, by panel.
    lines: Lines,
}

/// A line's action, its height in the list and how clear it is.
type At = (u64, f32, f32);
type Lines = HashMap<u64, Vec<At>>;

impl LiveView {
    /// The page opened or closed: a closed one keeps nothing.
    pub fn open(&mut self, on: bool) {
        if on != self.open {
            *self = Self { open: on, ..Self::default() };
        }
    }

    pub fn set(&mut self, panels: Vec<Panel>, now: f64) {
        if !self.open {
            return;
        }
        let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
        self.offset = unix - now;
        self.put(panels);
    }

    /// Self-test: change the made-up agents, as news from the watcher would.
    pub fn edit(&mut self, change: impl FnOnce(&mut Vec<Panel>)) {
        let mut panels = self.panels.take().unwrap_or_default();
        change(&mut panels);
        self.put(panels);
    }

    fn put(&mut self, panels: Vec<Panel>) {
        let ids: Vec<u64> = panels.iter().flat_map(|p| std::iter::once(p.id).chain(p.subs.iter().map(|s| s.id))).collect();
        self.cards.retain(|k, _| ids.contains(k));
        self.lines.retain(|k, _| ids.contains(k));
        self.panels = Some(panels);
    }

    /// Somebody is at work: the page has something besides its cards.
    pub(super) fn busy(&self) -> bool {
        self.panels.iter().flatten().any(at_work)
    }
}

/// The next whole second, while a running time is in view.
pub fn next_wake(st: &AppState) -> Option<f64> {
    let v = &st.agent_live;
    (v.open && v.ticks).then(|| {
        let unix = st.now + v.offset;
        st.now + (unix.floor() + 1.0 - unix)
    })
}

fn at_work(p: &Panel) -> bool {
    p.mood.active() || p.subs.iter().any(|s| s.mood.active())
}

/// A line of a panel.
#[derive(Debug, PartialEq)]
enum Row<'a> {
    Step(&'a Step),
    More(usize),
}

/// What is going on first, then what was done, at most `most` lines.
fn rows(p: &Panel, most: usize) -> Vec<Row<'_>> {
    let over = p.now.len() > most;
    let mut out: Vec<Row> = p.now.iter().take(if over { most - 1 } else { most }).map(Row::Step).collect();
    if over {
        out.push(Row::More(p.now.len() - (most - 1)));
    }
    let room = most - out.len();
    out.extend(p.done.iter().take(room).map(Row::Step));
    out
}

/// A session's card, laid out.
struct Card<'a> {
    p: &'a Panel,
    r: Rect,
    /// The subagents at work: which, and where in the card.
    subs: Vec<(&'a Panel, Rect)>,
    /// The line about the others: done, or more than fit.
    rest: Option<(String, f32)>,
    /// How wide the session's own part is.
    col: f32,
}

/// The whole block, laid out from its own top.
pub(super) struct Block {
    view: LiveView,
    panels: Option<Vec<Panel>>,
    w: f32,
    pub h: f32,
}

fn sub_h(p: &Panel) -> f32 {
    HEAD + rows(p, SUB_LINES).len() as f32 * LINE
}

fn main_h(p: &Panel) -> f32 {
    HEAD + rows(p, LINES).len() as f32 * LINE
}

/// One session in a card `w` wide at (`x`, 0).
fn card(p: &Panel, x: f32, w: f32) -> Card<'_> {
    let live: Vec<&Panel> = p.subs.iter().filter(|s| s.mood.active()).collect();
    let inner = w - 2.0 * PAD_X;
    // The session's own actions, then each subagent under the shorter column.
    let two = inner >= 2.0 * CARD_MIN_W - 2.0 * PAD_X;
    let col = if two { ((inner - COL_GAP) / 2.0).floor() } else { inner };
    let mut ends = [main_h(p), 0.0];
    let mut subs = Vec::new();
    for s in live.iter().take(SUBS) {
        let c = usize::from(two && ends[1] < ends[0]);
        let top = if ends[c] > 0.0 { ends[c] + SUB_GAP } else { 0.0 };
        let h = sub_h(s);
        subs.push((*s, Rect::new(PAD_X + c as f32 * (col + COL_GAP), PAD_Y + top, col, h)));
        ends[c] = top + h;
    }
    let mut h = ends[0].max(ends[1]);
    let done: Vec<&str> = p.subs.iter().filter(|s| !s.mood.active()).map(|s| title(s).0).collect();
    let mut words = Vec::new();
    if live.len() > SUBS {
        words.push(format!("{} more at work", live.len() - SUBS));
    }
    match done.len() {
        0 => {}
        1 => words.push(format!("Done: {}", done[0])),
        n => words.push(format!("{n} done: {}", done.iter().rev().copied().collect::<Vec<_>>().join(", "))),
    }
    let rest = (!words.is_empty()).then(|| {
        let y = PAD_Y + h + 5.0;
        h += 5.0 + LINE;
        (words.join(" · "), y)
    });
    Card { p, r: Rect::new(x, 0.0, w, h + 2.0 * PAD_Y), subs, rest, col: if live.is_empty() { inner } else { col } }
}

/// The cards of the sessions at work, from the top.
fn arrange(panels: &[Panel], w: f32) -> Vec<Card<'_>> {
    let two = w >= 2.0 * CARD_MIN_W + GAP;
    let half = ((w - GAP) / 2.0).floor();
    let busy: Vec<&Panel> = panels.iter().filter(|p| at_work(p)).collect();
    let mut out: Vec<Card> = Vec::new();
    let mut y = 0.0;
    let mut i = 0;
    while i < busy.len() {
        // Sessions without subagents at work stand side by side.
        let n = busy[i..].iter().take_while(|p| !p.subs.iter().any(|s| s.mood.active())).count();
        if n < 2 || !two {
            let mut c = card(busy[i], 0.0, w);
            c.r.y = y;
            y = c.r.bottom() + GAP;
            out.push(c);
            i += 1;
            continue;
        }
        let mut ends = [y, y];
        for p in &busy[i..i + n] {
            let c = usize::from(ends[1] < ends[0]);
            let mut k = card(p, c as f32 * (half + GAP), half);
            k.r.y = ends[c];
            ends[c] = k.r.bottom() + GAP;
            out.push(k);
        }
        y = ends[0].max(ends[1]);
        i += n;
    }
    out
}

/// What the page says when a session is over.
fn over_words(p: &Panel, unix: i64) -> String {
    match p.mood {
        Mood::Stopped(t) => format!("stopped {}", ago(unix - t as i64)),
        Mood::Finished(t) => format!("finished {}", ago(unix - t as i64)),
        _ => String::new(),
    }
}

/// Where each card stands while they grow and shrink, and where they end.
fn tops(cards: &[Card], heights: &HashMap<u64, f32>) -> (Vec<Rect>, f32) {
    let mut out: Vec<Rect> = Vec::with_capacity(cards.len());
    for c in cards {
        let over = |r: &&Rect| r.x < c.r.right() && c.r.x < r.right();
        let y = out.iter().filter(over).map(|r| r.bottom() + GAP).fold(0.0, f32::max);
        out.push(Rect::new(c.r.x, y, c.r.w, heights.get(&c.p.id).copied().unwrap_or(c.r.h)));
    }
    let end = out.iter().map(Rect::bottom).fold(0.0, f32::max);
    (out, end)
}

impl Block {
    /// None: the person switched it off.
    pub fn new(st: &mut AppState, w: f32, dt: f32, moving: &mut bool) -> Option<Block> {
        if !st.agent_live.open {
            return None;
        }
        let still = st.ui.usage.still || st.ui.usage.calm;
        let mut view = std::mem::take(&mut st.agent_live);
        let panels = view.panels.take();
        let all = panels.as_deref().unwrap_or_default();
        let cards = arrange(all, w);
        for c in &cards {
            let shown = view.cards.entry(c.p.id).or_insert(c.r.h);
            *shown = if still { c.r.h } else { glide(*shown, c.r.h, dt, 0.25, moving) };
        }
        let over = all.iter().filter(|p| !at_work(p)).take(DONE).count();
        let h = if cards.is_empty() { QUIET } else { tops(&cards, &view.cards).1 + if over > 0 { OVER_GAP + over as f32 * LINE } else { 0.0 } };
        Some(Block { view, panels, w, h })
    }

    /// Draws at (`x`, `top`), scrolled, and gives the agents back to `st`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(self, ui: &mut Ui, st: &mut AppState, x: f32, top: f32, view: Rect, pill_card: Option<(Rect, f32)>, dt: f32, moving: &mut bool) {
        let Block { view: mut v, panels, w, h } = self;
        let unix = ui.now + v.offset;
        let mut pen = Pen { dt, still: st.ui.usage.still || st.ui.usage.calm, unix, view, ticks: false };
        if let Some(all) = &panels {
            let cards = arrange(all, w);
            let (places, end) = tops(&cards, &v.cards);
            for (c, r) in cards.iter().zip(places) {
                let r = Rect::new(x + r.x, top + r.y, r.w, r.h);
                if pen.seen(r) {
                    pen.card(ui, c, r, &mut v.lines, pill_card, moving);
                }
            }
            let over: Vec<&Panel> = all.iter().filter(|p| !at_work(p)).take(DONE).collect();
            let faint = TextStyle::footnote().color(palette::TEXT_FAINT);
            if cards.is_empty() {
                let last = over.first().map(|p| format!(" · {} {}", p.name, over_words(p, unix as i64)));
                let text = fit(ui, &format!("Nobody is working right now{}", last.unwrap_or_default()), &faint, w - 4.0, false);
                ui.c.text(&text, Rect::new(x + 2.0, top, w - 4.0, h), &faint);
            } else {
                for (i, p) in over.iter().enumerate() {
                    let line = Rect::new(x + PAD_X, top + end + OVER_GAP + i as f32 * LINE, w - 2.0 * PAD_X, LINE);
                    ui.c.icon(whose(p.agent), Rect::new(line.x, line.center().y - ICON / 2.0, ICON, ICON), palette::TEXT_FAINT);
                    let words = over_words(p, unix as i64);
                    let ww = ui.c.measure(&words, &faint, 1000.0).0.ceil();
                    let name = fit(ui, &p.name, &faint, line.w - TEXT_X - ww - 6.0, true);
                    ui.c.text(&format!("{name} {words}"), Rect::new(line.x + TEXT_X, line.y, line.w - TEXT_X, line.h), &faint);
                }
            }
        }
        v.ticks = pen.ticks;
        v.panels = panels;
        st.agent_live = v;
    }
}

fn whose(a: Agent) -> Icon {
    match a {
        Agent::Claude => Icon::Claude,
        Agent::Codex => Icon::OpenAi,
    }
}

/// A subagent's name and, when it has a type of its own, its task.
fn title(p: &Panel) -> (&str, &str) {
    match (p.name.as_str(), p.about.as_str()) {
        ("", "") => ("Subagent", ""),
        ("", about) => (about, ""),
        (name, about) => (name, about),
    }
}

fn icon(a: Act) -> Icon {
    match a {
        Act::Read => Icon::File,
        Act::Edit | Act::Write => Icon::Pencil,
        Act::Run | Act::Told => Icon::Terminal,
        Act::Wait | Act::Retry => Icon::Hourglass,
        Act::Search => Icon::Search,
        Act::WebSearch | Act::Fetch => Icon::Globe,
        Act::Call | Act::Skill | Act::Tool => Icon::Addons,
        Act::Subagent => Icon::People,
        Act::Ask | Act::Answer => Icon::Message,
        Act::Plan => Icon::ListChecks,
        Act::Think | Act::Compact => Icon::Ai,
    }
}

/// "0:07", "12:40", "1:02:33": whole seconds from `a` to `b`.
fn span(a: f64, b: f64) -> String {
    let s = (b.floor() - a.floor()).max(0.0) as u64;
    match s / 3600 {
        0 => format!("{}:{:02}", s / 60, s % 60),
        h => format!("{h}:{:02}:{:02}", s / 60 % 60, s % 60),
    }
}

/// `s` in `keep` characters: cut in the middle, its ending (a file's
/// extension) kept, or at the end.
fn cut(s: &str, keep: usize, middle: bool) -> String {
    let all: Vec<char> = s.chars().collect();
    if all.len() <= keep {
        return s.to_string();
    }
    let keep = keep.saturating_sub(1);
    let tail = if middle {
        // The extension and a little before it, at most half.
        let ext = s.rfind('.').map_or(0, |i| s[i..].chars().count());
        (if ext <= 8 { ext + 3 } else { 5 }).max(keep / 3).min(keep / 2)
    } else {
        0
    };
    let head: String = all[..keep - tail].iter().collect();
    format!("{}…{}", head.trim_end(), all[all.len() - tail..].iter().collect::<String>())
}

/// `s` cut to `w` DIPs.
fn fit(ui: &mut Ui, s: &str, style: &TextStyle, w: f32, middle: bool) -> String {
    if s.is_empty() || ui.c.measure(s, style, 4000.0).0 <= w {
        return s.to_string();
    }
    let (mut lo, mut hi) = (1, s.chars().count());
    while hi - lo > 1 {
        let mid = (lo + hi) / 2;
        if ui.c.measure(&cut(s, mid, middle), style, 4000.0).0 <= w {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    cut(s, lo, middle)
}

/// The lines `keys` a moment later: a new one comes in from a little above,
/// the ones it moves down slide there. Nothing shown before: all in place.
fn slide(before: Option<&[At]>, keys: &[u64], dt: f32, moving: &mut bool) -> Vec<At> {
    let place = |(i, key): (usize, &u64)| {
        let to = i as f32 * LINE;
        let Some(b) = before else { return (*key, to, 1.0) };
        let (y, clear) = b.iter().find(|l| l.0 == *key).map_or((to - LINE / 2.0, 0.0), |l| (l.1, l.2));
        (*key, glide(y, to, dt, 0.25, moving), glide(clear, 1.0, dt, 0.02, moving))
    };
    keys.iter().enumerate().map(place).collect()
}

struct Pen {
    dt: f32,
    still: bool,
    unix: f64,
    /// The part of the page in sight.
    view: Rect,
    ticks: bool,
}

impl Pen {
    fn card(&mut self, ui: &mut Ui, c: &Card, r: Rect, lines: &mut Lines, pill_card: Option<(Rect, f32)>, moving: &mut bool) {
        crate::pages::card::fill_box(ui, pill_card, r, CARD_R, palette::SURFACE);
        ui.c.clip(r);
        let inner = r.w - 2.0 * PAD_X;
        let at = Rect::new(r.x + PAD_X, r.y + PAD_Y, c.col, main_h(c.p));
        self.head(ui, c.p, Rect::new(at.x, at.y, at.w, HEAD));
        self.steps(ui, c.p, LINES, Rect::new(at.x, at.y + HEAD, at.w, at.h - HEAD), lines, moving);
        for (p, s) in &c.subs {
            let s = Rect::new(r.x + s.x, r.y + s.y, s.w, s.h);
            ui.c.fill_rrect(Rect::new(s.x, s.y + 2.0, 1.5, s.h - 4.0), 0.75, Color::white(0.18));
            let at = Rect::new(s.x + RULE, s.y, s.w - RULE, s.h);
            self.sub_head(ui, p, Rect::new(at.x, at.y, at.w, HEAD));
            self.steps(ui, p, SUB_LINES, Rect::new(at.x, at.y + HEAD, at.w, at.h - HEAD), lines, moving);
        }
        if let Some((words, y)) = &c.rest {
            let style = TextStyle::footnote().color(palette::TEXT_FAINT);
            let line = Rect::new(r.x + PAD_X, r.y + y, inner, LINE);
            let text = fit(ui, words, &style, line.w, false);
            ui.c.text(&text, line, &style);
        }
        ui.c.unclip();
    }

    fn seen(&self, r: Rect) -> bool {
        r.bottom() > self.view.y && r.y < self.view.bottom()
    }

    /// The turn's time at the right end; what is left of `r` before it.
    fn turn(&mut self, ui: &mut Ui, p: &Panel, r: Rect) -> f32 {
        let Some((began, whole)) = p.began.filter(|_| p.mood.active()) else { return r.w };
        let text = format!("{}{}", span(began, self.unix), if whole { "" } else { "+" });
        self.ticks |= self.seen(r);
        let style = TextStyle::footnote().color(palette::TEXT_DIM).tabular();
        let w = ui.c.measure(&text, &style, 200.0).0.ceil();
        ui.c.text(&text, Rect::new(r.right() - w - 1.0, r.y, w + 1.0, r.h), &style.right());
        r.w - w - 10.0
    }

    /// Whose, its project and how it stands.
    fn head(&mut self, ui: &mut Ui, p: &Panel, r: Rect) {
        const M: f32 = 14.0;
        ui.c.icon(whose(p.agent), Rect::new(r.x, r.center().y - M / 2.0, M, M), palette::TEXT);
        let room = self.turn(ui, p, r) - TEXT_X - 2.0;
        let (state, color) = match p.mood {
            Mood::Working => ("Working".to_string(), palette::TEXT_DIM),
            Mood::Waiting => ("Waiting for you".to_string(), palette::YELLOW),
            // Only its subagents go on.
            Mood::Finished(_) => ("Subagents at work".to_string(), palette::TEXT_DIM),
            Mood::Stopped(_) => ("Stopped".to_string(), palette::TEXT_DIM),
        };
        let small = TextStyle::footnote().color(color);
        let sw = ui.c.measure(&state, &small, 400.0).0.ceil();
        let bold = TextStyle::body().weight(Weight::Semibold);
        let name = fit(ui, &p.name, &bold, (room - sw - 7.0).max(40.0), true);
        let nw = ui.c.measure(&name, &bold, 1000.0).0.ceil();
        let x = r.x + TEXT_X + 2.0;
        ui.c.text(&name, Rect::new(x, r.y, nw + 1.0, r.h), &bold);
        ui.c.text(&state, Rect::new(x + nw + 7.0, r.y + 0.5, (room - nw - 7.0).max(0.0), r.h), &small);
    }

    fn sub_head(&mut self, ui: &mut Ui, p: &Panel, r: Rect) {
        let room = self.turn(ui, p, r);
        let (name, about) = title(p);
        let bold = TextStyle::footnote().weight(Weight::Semibold);
        let name = fit(ui, name, &bold, room, false);
        ui.c.text(&name, Rect::new(r.x, r.y, room, r.h), &bold);
        let x = ui.c.measure(&name, &bold, 1000.0).0.ceil() + 6.0;
        if !about.is_empty() && room - x > 30.0 {
            let dim = TextStyle::footnote().color(palette::TEXT_DIM);
            let about = fit(ui, about, &dim, room - x, false);
            ui.c.text(&about, Rect::new(r.x + x, r.y, room - x, r.h), &dim);
        }
    }

    fn steps(&mut self, ui: &mut Ui, p: &Panel, most: usize, r: Rect, lines: &mut Lines, moving: &mut bool) {
        let before = lines.remove(&p.id).filter(|_| !self.still);
        let rows = rows(p, most);
        let keys: Vec<u64> = rows.iter().map(|r| if let Row::Step(s) = r { s.key } else { u64::MAX }).collect();
        let after = slide(before.as_deref(), &keys, self.dt, moving);
        for (row, &(_, y, clear)) in rows.iter().zip(&after) {
            let at = Rect::new(r.x, r.y + y, r.w, LINE);
            let a = ui.c.alpha();
            ui.c.set_alpha(a * clear);
            match row {
                Row::Step(s) => self.step(ui, s, at),
                Row::More(n) => ui.c.text(&format!("and {n} more"), Rect::new(at.x + TEXT_X, at.y, at.w - TEXT_X, at.h), &TextStyle::footnote().color(palette::TEXT_DIM)),
            }
            ui.c.set_alpha(a);
        }
        lines.insert(p.id, after);
    }

    /// One action: its icon, words, changed lines, and how long it took or
    /// has been going.
    fn step(&mut self, ui: &mut Ui, s: &Step, r: Rect) {
        let run = s.how == How::Running;
        let (dim, text) = if run { (palette::TEXT_DIM, palette::TEXT) } else { (palette::TEXT_FAINT, palette::TEXT_FAINT) };
        ui.c.icon(icon(s.act), Rect::new(r.x + 0.5, r.center().y - ICON / 2.0, ICON, ICON), dim);
        let small = TextStyle::footnote();
        // From the right end inward: what must stay whole, then the object.
        let mut tail: Vec<(String, TextStyle)> = Vec::new();
        if let Some((plus, minus)) = s.lines {
            let soft = if run { 1.0 } else { 0.7 };
            if plus > 0 {
                tail.push((format!("+{plus}"), small.color(palette::GREEN.mul_alpha(soft)).tabular()));
            }
            if minus > 0 {
                tail.push((format!("−{minus}"), small.color(palette::RED.mul_alpha(soft)).tabular()));
            }
        }
        match s.how {
            How::Failed => tail.push(("failed".into(), small.color(palette::RED.mul_alpha(0.85)))),
            How::Cut => tail.push(("stopped".into(), small.color(palette::TEXT_FAINT))),
            _ => {}
        }
        let took = span(s.began, s.ended.unwrap_or(self.unix));
        if run || took != "0:00" {
            self.ticks |= run && self.seen(r);
            tail.push((took, small.color(palette::TEXT_FAINT).tabular()));
        }
        let widths: Vec<f32> = tail.iter().map(|(t, st)| ui.c.measure(t, st, 400.0).0.ceil()).collect();
        let kept: f32 = widths.iter().map(|w| w + 6.0).sum();
        let mut x = r.x + TEXT_X;
        let end = r.right() - kept;
        let verb = s.act.verb(run);
        if !verb.is_empty() {
            let style = small.color(if s.what.is_empty() { text } else { dim });
            let verb = fit(ui, verb, &style, end - x, false);
            let w = ui.c.measure(&verb, &style, 1000.0).0;
            ui.c.text(&verb, Rect::new(x, r.y, w + 1.0, r.h), &style);
            x += w + 3.5;
        }
        if !s.what.is_empty() && end - x > 14.0 {
            let style = small.color(text);
            let what = fit(ui, &s.what, &style, end - x, matches!(s.act, Act::Read | Act::Edit | Act::Write | Act::Fetch));
            let w = ui.c.measure(&what, &style, 1000.0).0.ceil();
            ui.c.text(&what, Rect::new(x, r.y, w + 1.0, r.h), &style);
            x += w + 6.0;
        } else {
            x += 2.0;
        }
        for ((t, style), w) in tail.iter().zip(widths) {
            ui.c.text(t, Rect::new(x, r.y, w + 1.0, r.h), style);
            x += w + 6.0;
        }
    }
}

// ---------------------------------------------------------------- pictures

/// Made-up agents for a still picture.
pub(super) fn made_up(st: &mut AppState, shows: Picture, now: f64) {
    let unix = (st.unix as f64).floor();
    let mut n = 1000;
    let mut step = |act: Act, what: &str, from: f64, took: Option<f64>, how: How, lines: Option<(u32, u32)>| {
        n += 1;
        let began = unix - from;
        Step { key: n, act, what: what.into(), lines, began, ended: took.map(|t| began + t), how }
    };
    let mut on = |act, what: &str, from| step(act, what, from, None, How::Running, None);
    let (reading, testing, thinking, editing, asking) = (on(Act::Read, "gfx.rs", 1.0), on(Act::Run, "cargo test", 47.0), on(Act::Think, "", 6.0), on(Act::Edit, "usage_live.rs", 3.0), on(Act::Ask, "", 74.0));
    let (searching, fetching, told) = (on(Act::Search, "“fn glide”", 1.0), on(Act::Fetch, "docs.rs", 4.0), on(Act::Told, "Build the release and measure the size of every part of it", 95.0));
    let mut was = |act, what: &str, from, took, lines| step(act, what, from, Some(took), How::Done, lines);
    let mut done = vec![
        was(Act::Edit, "mail.rs", 62.0, 0.2, Some((12, 3))),
        was(Act::Read, "mail.rs", 80.0, 0.1, None),
        was(Act::Search, "“fn connect”", 91.0, 0.4, None),
        was(Act::Call, "Docs: search pages", 110.0, 5.0, None),
        was(Act::Subagent, "Find the parser", 130.0, 0.1, None),
    ];
    let codex_done = vec![was(Act::Run, "git status", 20.0, 1.0, None), was(Act::Write, "server.rs", 41.0, 0.1, Some((148, 0))), was(Act::WebSearch, "", 60.0, 3.0, None)];
    let sub_done = |s: &Step| vec![s.clone()];
    let panel = |id, agent, name: &str, about: &str, mood, turn: f64, now: Vec<Step>, done: Vec<Step>, subs| Panel { id, agent, name: name.into(), about: about.into(), mood, began: Some((unix - turn, true)), now, done, subs };
    let claude = |now, done, subs| panel(1, Agent::Claude, "developer-island", "", Mood::Working, 754.0, now, done, subs);
    let subs = || {
        vec![
            panel(11, Agent::Claude, "Explore", "Find where rows are drawn", Mood::Working, 42.0, vec![searching.clone()], sub_done(&codex_done[0]), vec![]),
            panel(12, Agent::Claude, "Code reviewer", "Check the parser", Mood::Working, 128.0, vec![reading.clone(), fetching.clone()], vec![], vec![]),
            panel(13, Agent::Claude, "", "Write the tests", Mood::Working, 95.0, vec![thinking.clone()], sub_done(&codex_done[1]), vec![]),
            panel(14, Agent::Claude, "Plan", "Plan the page", Mood::Finished(unix - 50.0), 95.0, vec![], vec![], vec![]),
        ]
    };
    let codex = || panel(2, Agent::Codex, "kite", "", Mood::Working, 63.0, vec![editing.clone()], codex_done.clone(), vec![]);
    let over = |id, name: &str, ago: f64| panel(id, Agent::Claude, name, "", Mood::Finished(unix - ago), 0.0, vec![], vec![], vec![]);
    let long = "a-project-with-a-very-long-folder-name-that-goes-on-and-on";
    let panels = match shows {
        Picture::LiveNobody => vec![over(3, "kite", 190.0)],
        Picture::LiveOne => {
            done[1].how = How::Failed;
            vec![claude(vec![testing], done, vec![]), over(3, "kite", 190.0)]
        }
        Picture::LiveMany | Picture::LiveNarrow => vec![claude(vec![testing], done, subs()), codex(), over(3, "old-lantern", 190.0)],
        Picture::LiveWaiting => {
            let mut c = claude(vec![asking], done, vec![]);
            c.mood = Mood::Waiting;
            vec![c, codex()]
        }
        Picture::LiveLong => {
            let file = |s: &Step| Step { what: "a_generated_file_with_a_name_nobody_would_ever_type_by_hand_twice.rs".into(), lines: Some((1204, 388)), ..s.clone() };
            let mut c = claude(vec![told, file(&editing)], vec![file(&done[0]), Step { how: How::Cut, what: "Github enterprise: list every open pull request of the team".into(), ..done[3].clone() }], vec![]);
            c.name = long.into();
            c.began = Some((unix - 4_000.0, false));
            let mut d = codex();
            d.name = long.into();
            d.subs = vec![panel(21, Agent::Codex, "A reviewer of very long names", "Look at every file that was changed since the last release", Mood::Working, 9.0, vec![file(&editing), reading, searching], vec![], vec![])];
            vec![c, d]
        }
        _ => {
            st.agent_live = LiveView::default();
            return;
        }
    };
    st.agent_live = LiveView { open: true, offset: st.unix as f64 - now, ..LiveView::default() };
    st.agent_live.put(panels);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(key: u64, how: How) -> Step {
        Step { key, act: Act::Read, what: "a.rs".into(), lines: None, began: 0.0, ended: None, how }
    }
    fn panel(id: u64, mood: Mood, now: usize, done: usize, subs: Vec<Panel>) -> Panel {
        let some = |n: usize, how| (0..n as u64).map(|i| step(i, how)).collect();
        Panel { id, agent: Agent::Claude, name: "kite".into(), about: String::new(), mood, began: None, now: some(now, How::Running), done: some(done, How::Done), subs }
    }

    #[test]
    fn a_long_name_keeps_its_ending() {
        assert_eq!(cut("usage.rs", 20, true), "usage.rs");
        assert_eq!(cut("a_very_long_file_name.rs", 14, true), "a_very_…ame.rs");
        assert_eq!(cut("a_very_long_file_name.rs", 14, false), "a_very_long_f…");
        for keep in 1..24 {
            assert_eq!(cut("a_very_long_file_name.rs", keep, true).chars().count(), keep);
        }
    }

    #[test]
    fn a_new_action_slides_in_and_the_rest_make_room() {
        let mut moving = false;
        let first = slide(None, &[1, 2], 0.016, &mut moving);
        assert_eq!((first.as_slice(), moving), ([(1, 0.0, 1.0), (2, LINE, 1.0)].as_slice(), false));
        let mut at = slide(Some(&first), &[3, 1], 0.016, &mut moving);
        assert!(moving && at[0].1 < 0.0 && at[0].2 < 0.5 && at[1].1 > 0.0 && at[1].1 < LINE, "{at:?}");
        let mut frames = 1;
        while std::mem::take(&mut moving) {
            at = slide(Some(&at), &[3, 1], 1.0 / 60.0, &mut moving);
            frames += 1;
        }
        // About a quarter of a second, then it rests.
        assert_eq!(at, [(3, 0.0, 1.0), (1, LINE, 1.0)]);
        assert!((8..30).contains(&frames), "{frames}");
    }

    #[test]
    fn times_are_whole_seconds() {
        assert_eq!(span(10.9, 11.1), "0:01");
        assert_eq!(span(0.0, 754.0), "12:34");
        assert_eq!(span(0.0, 3753.0), "1:02:33");
        assert_eq!(span(9.0, 2.0), "0:00");
    }

    #[test]
    fn what_goes_on_comes_first_and_too_much_of_it_is_counted() {
        let list = |now, done| rows(&panel(1, Mood::Working, now, done, vec![]), 4).iter().map(|r| matches!(r, Row::Step(s) if s.how == How::Running)).collect::<Vec<_>>();
        assert_eq!(list(1, 6), [true, false, false, false]);
        assert_eq!(list(1, 1), [true, false]);
        assert_eq!(list(4, 6), [true; 4]);
        let p = panel(1, Mood::Working, 9, 6, vec![]);
        assert_eq!(rows(&p, 4)[3], Row::More(6));
    }

    #[test]
    fn sessions_stand_side_by_side_unless_one_has_subagents() {
        let one = |id| panel(id, Mood::Working, 1, 3, vec![]);
        let with = |id| panel(id, Mood::Finished(0.0), 0, 3, vec![panel(id + 10, Mood::Working, 1, 1, vec![]), panel(id + 20, Mood::Finished(0.0), 0, 0, vec![])]);
        let widths = |p: &[Panel], w: f32| arrange(p, w).iter().map(|c| (c.p.id, c.r.x > 0.0, c.r.w > w / 2.0)).collect::<Vec<_>>();
        assert_eq!(widths(&[one(1)], 580.0), [(1, false, true)]);
        assert_eq!(widths(&[one(1), one(2)], 580.0), [(1, false, false), (2, true, false)]);
        assert_eq!(widths(&[with(1), one(2), one(3)], 580.0), [(1, false, true), (2, false, false), (3, true, false)]);
        assert_eq!(widths(&[one(1), one(2)], 300.0), [(1, false, true), (2, false, true)]);
        // A done session has no card; the done subagent is only named.
        assert!(arrange(&[panel(1, Mood::Finished(0.0), 0, 3, vec![])], 580.0).is_empty());
        let all = [with(1)];
        let c = &arrange(&all, 580.0)[0];
        assert_eq!((c.subs.len(), c.rest.as_ref().map(|r| r.0.as_str())), (1, Some("Done: kite")));
    }

    #[test]
    fn a_closed_page_keeps_nothing_and_ticks_only_while_a_time_shows() {
        let mut v = LiveView::default();
        v.set(vec![panel(1, Mood::Working, 1, 0, vec![])], 0.0);
        assert!(v.panels.is_none());
        v.open(true);
        v.set(vec![panel(1, Mood::Working, 1, 0, vec![])], 0.0);
        assert!(v.busy());
        v.open(true);
        assert!(v.busy());
        v.open(false);
        assert!(v.panels.is_none() && v.lines.is_empty());
        let mut st = AppState::new(Default::default(), Default::default());
        st.now = 5.25;
        st.agent_live = LiveView { open: true, ..LiveView::default() };
        assert_eq!(next_wake(&st), None);
        st.agent_live.ticks = true;
        assert_eq!(next_wake(&st), Some(6.0));
    }
}

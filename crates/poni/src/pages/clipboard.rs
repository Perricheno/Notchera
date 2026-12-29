//! Clipboard page: what was copied, to search, pin and copy again; and its
//! section of the Settings window.
//!
//! Only the rows in view are drawn, and only their pictures are held. Nothing
//! animates or wakes while idle, but for the "2 min ago" words twice a minute.

use super::tasks::glide;
use crate::commands::Command;
use crate::gfx::{TextStyle, Weight};
use crate::icons::Icon;
use crate::services::cliphistory::{self as service, View};
use crate::services::imaging::{self, PathKind};
use crate::settings_window::{Act, Block, ClipKey, Ctl, Item, Key};
use crate::state::AppState;
use crate::ui::{wid, wid_n, PillStyle, Ui, PILL_REGULAR, PILL_SMALL};
use poni_core::cliphistory::{self as core, Filter, Keep, Kind, Meta, ITEM_STEPS, MB_STEPS};
use poni_core::datetime::LocalDateTime;
use poni_core::geom::{palette, Color, Point, Rect};
use std::cell::RefCell;
use std::sync::Arc;

const HEIGHT: f32 = 294.0;
const TOP_H: f32 = 30.0;
const LIST_Y: f32 = TOP_H + 8.0;
const FOOT_H: f32 = PILL_SMALL;
const LIST_H: f32 = HEIGHT - LIST_Y - FOOT_H - 8.0;
const ROW_H: f32 = 44.0;
const TILE: f32 = 34.0;
/// Text starts here, from the row's left edge.
const TEXT_X: f32 = 52.0;
const ACT: f32 = 28.0;
/// The Pictures filter's cards.
const CARD_MIN_W: f32 = 132.0;
const CARD_H: f32 = 98.0;
const CARD_GAP: f32 = 8.0;
/// Room kept right of the list for the scroll bar.
const BAR_W: f32 = 8.0;
const FADE: f32 = 16.0;
/// How far the pointer moves before a file row is dragged out.
const DRAG_SLOP: f32 = 6.0;
const COPIED_S: f64 = 1.4;
const NOTE_S: f64 = 8.0;
/// "Tap again to clear" waits this long.
const CONFIRM_S: f64 = 4.0;
/// Not drawn for this long: the page was opened anew.
const AWAY_S: f64 = 5.0;
const SEARCH_ID: &str = "clipboard.search";

#[derive(Default)]
struct Page {
    filter: Filter,
    query: String,
    /// Where the list is scrolled to, and where it shows (DIPs).
    scroll: f32,
    shown: f32,
    last_draw: f64,
    /// The snapshot and which of it shows, for a revision, filter and query.
    cache: Option<Cache>,
    copied: Option<(u64, f64)>,
    armed_until: f64,
    /// The row whose buttons a long press or right click opened.
    opened: Option<u64>,
    /// A drag already started for the press being held.
    dragged: bool,
    /// File lists whose presence was asked about since the page opened.
    asked: std::collections::HashSet<String>,
    /// The self-test's pictures: what was already asked about stands.
    keep_cached: bool,
}

struct Cache {
    revision: u64,
    filter: Filter,
    query: String,
    view: Arc<View>,
    shown: Arc<Vec<usize>>,
}

thread_local! {
    // Pages only run on the UI thread.
    static PAGE: RefCell<Page> = RefCell::new(Page::default());
    static ARMED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn height(_st: &AppState) -> f32 {
    HEIGHT
}

pub fn next_wake(st: &AppState) -> Option<f64> {
    let (copied, armed) = PAGE.with(|p| {
        let p = p.borrow();
        (p.copied.map(|c| c.1 + COPIED_S), p.armed_until)
    });
    let soon = [copied, Some(armed)].into_iter().flatten().filter(|t| *t > st.now).fold(st.now + 30.0, f64::min);
    Some(soon)
}

/// The self-test's pictures: a filter, a search, and a row shown pointed at
/// and one just copied.
pub fn show(filter: Filter, query: &str, opened: Option<u64>, copied: Option<u64>) {
    PAGE.with(|p| {
        let mut p = p.borrow_mut();
        let copied = copied.map(|id| (id, f64::INFINITY));
        *p = Page { filter, query: query.to_string(), opened, copied, last_draw: f64::INFINITY, keep_cached: true, ..Page::default() };
    });
}

pub fn draw(ui: &mut Ui, st: &mut AppState, area: Rect) {
    // Fixed layout height: the island's spring may still be opening.
    let area = Rect::new(area.x, area.y, area.w, HEIGHT);
    PAGE.with(|p| draw_page(ui, st, &mut p.borrow_mut(), area));
}

/// The snapshot and the entries that match.
fn read(page: &mut Page) -> (Arc<View>, Arc<Vec<usize>>) {
    let revision = service::revision();
    let query = page.query.trim().to_lowercase();
    match &page.cache {
        Some(c) if c.revision == revision && c.filter == page.filter && c.query == query => (c.view.clone(), c.shown.clone()),
        _ => {
            let view = Arc::new(service::view());
            let shown = Arc::new(
                view.items.iter().enumerate().filter(|(_, m)| core::matches(m, page.filter, &query)).map(|(i, _)| i).collect::<Vec<_>>(),
            );
            page.cache = Some(Cache { revision, filter: page.filter, query, view: view.clone(), shown: shown.clone() });
            (view, shown)
        }
    }
}

fn draw_page(ui: &mut Ui, st: &mut AppState, page: &mut Page, area: Rect) {
    let now = st.now;
    if now - page.last_draw > AWAY_S {
        service::opened();
        page.scroll = 0.0;
        page.shown = 0.0;
        page.opened = None;
        page.asked.clear();
        page.armed_until = 0.0;
    }
    let dt = (now - page.last_draw).clamp(0.0, 0.05) as f32;
    page.last_draw = now;
    let (view, shown) = read(page);
    if !view.config.on {
        return turn_on(ui, st, area);
    }
    if view.unavailable {
        return unavailable(ui, st, area);
    }
    draw_top(ui, st, page, area);
    // The filter or the search may have changed just now.
    let (view, shown) = if page.cache.as_ref().is_some_and(|c| c.filter == page.filter && c.query == page.query.trim().to_lowercase()) {
        (view, shown)
    } else {
        read(page)
    };
    let list = Rect::new(area.x, area.y + LIST_Y, area.w, LIST_H);
    if shown.is_empty() {
        page.scroll = 0.0;
        page.shown = 0.0;
        let (title, hint) = if view.loading {
            ("Opening your history", "A moment…")
        } else if !page.query.trim().is_empty() {
            ("No matches", "Try another word.")
        } else {
            match page.filter {
                Filter::Pinned => ("Nothing pinned", "Pinned copies stay through Clear and the limits."),
                Filter::All if view.config.paused => ("Paused", "Nothing new is kept until you resume."),
                Filter::All => ("Nothing copied yet", "Copy some text, a picture or files."),
                Filter::Text => ("No text yet", "Copied text shows here."),
                Filter::Pictures => ("No pictures yet", "Copied pictures and screenshots show here."),
                Filter::Files => ("No files yet", "Files copied in Explorer show here."),
            }
        };
        super::empty_state(ui, list, Icon::Clipboard, title, hint);
        service::want_thumbs(&[]);
    } else {
        draw_list(ui, st, page, &view, &shown, list, dt);
    }
    draw_footer(ui, st, page, &view, Rect::new(area.x, area.bottom() - FOOT_H, area.w, FOOT_H));
}

// ------------------------------------------------------------------ before the list

fn turn_on(ui: &mut Ui, st: &mut AppState, area: Rect) {
    let top = Rect::new(area.x, area.y, area.w, area.h - 66.0);
    super::empty_state(ui, top, Icon::Clipboard, "Clipboard history", "Find what you copied again. It stays on this PC, encrypted.");
    let w = ui.pill_width("Turn on", false, false).max(120.0);
    let r = Rect::new(area.center().x - w / 2.0, top.bottom() - 36.0, w, PILL_REGULAR);
    if ui.pill(wid("clipboard.on"), r, "Turn on", None, PillStyle::Primary(st.accent)).clicked {
        service::turn_on();
    }
}

fn unavailable(ui: &mut Ui, st: &mut AppState, area: Rect) {
    let top = Rect::new(area.x, area.y, area.w, area.h - 66.0);
    super::empty_state(ui, top, Icon::Lock, "This history can't be opened", "Its key belongs to another Windows account or PC.");
    let w = ui.pill_width("Start over", false, false).max(120.0);
    let r = Rect::new(area.center().x - w / 2.0, top.bottom() - 36.0, w, PILL_REGULAR);
    if ui.pill(wid("clipboard.reset"), r, "Start over", None, PillStyle::UtilityAccent(st.accent)).clicked {
        service::clear_all();
    }
}

// ------------------------------------------------------------------ filters and search

fn draw_top(ui: &mut Ui, st: &mut AppState, page: &mut Page, area: Rect) {
    let label = TextStyle::footnote().weight(Weight::Semibold);
    let widths: Vec<f32> = Filter::ALL.iter().map(|f| (ui.c.measure(f.name(), &label, 200.0).0 + 22.0).ceil()).collect();
    let total: f32 = widths.iter().sum::<f32>() + 4.0;
    let track = Rect::new(area.x, area.y, total, TOP_H);
    ui.c.fill_rrect(track, TOP_H / 2.0, palette::SURFACE);
    let mut x = track.x + 2.0;
    for (i, (f, w)) in Filter::ALL.into_iter().zip(widths).enumerate() {
        let r = Rect::new(x, track.y + 2.0, w, TOP_H - 4.0);
        let resp = ui.button(wid_n("clipboard.filter", i as u64), r);
        let on = page.filter == f;
        if on {
            ui.c.fill_rrect(r, r.h / 2.0, Color::white(0.16));
        }
        let color = if on || resp.hovered { palette::TEXT } else { palette::TEXT_DIM };
        ui.c.text(f.name(), r, &label.color(color).center());
        if resp.clicked && !on {
            page.filter = f;
            page.scroll = 0.0;
            page.shown = 0.0;
        }
        x += w;
    }
    let search = Rect::new(track.right() + 10.0, area.y, (area.right() - track.right() - 10.0).max(0.0), TOP_H);
    if ui.input.focused != Some(wid(SEARCH_ID)) {
        // A faint field, so it reads as one before it is pointed at.
        ui.c.fill_rrect(search, 9.0, Color::white(0.05));
    }
    let resp = ui.text_input_row(wid(SEARCH_ID), search, &mut page.query, "Search", 100, st.accent, Some(Icon::Search));
    if resp.cancelled {
        page.query.clear();
    }
    if resp.changed || resp.cancelled {
        page.scroll = 0.0;
        page.shown = 0.0;
    }
}

// ------------------------------------------------------------------ the list

/// What a row or card asked for.
enum Do {
    Copy(u64),
    Pin(u64, bool),
    Delete(u64),
    Open(String),
    Drag(u64, Vec<String>),
    Menu(u64),
}

struct Look<'a> {
    unix: i64,
    local: LocalDateTime,
    copied: Option<u64>,
    opened: Option<u64>,
    view_rect: Rect,
    meta: &'a Meta,
}

fn draw_list(ui: &mut Ui, st: &mut AppState, page: &mut Page, view: &View, shown: &[usize], list: Rect, dt: f32) {
    let grid = page.filter == Filter::Pictures;
    let inner = Rect::new(list.x, list.y, list.w - BAR_W, list.h);
    let cols = if grid { (((inner.w + CARD_GAP) / (CARD_MIN_W + CARD_GAP)).floor() as usize).max(1) } else { 1 };
    let step = if grid { CARD_H + CARD_GAP } else { ROW_H };
    let rows = shown.len().div_ceil(cols);
    let content = rows as f32 * step - if grid { CARD_GAP } else { 0.0 };
    let max = (content - list.h).max(0.0);

    page.scroll = ui.scroll(list, page.scroll, max, ROW_H * 1.5);
    scroll_bar(ui, page, list, content, max);
    let (at, moving) = glide(page.shown, page.scroll, dt);
    page.shown = if ui.dragging_in(list) { page.scroll } else { at.clamp(0.0, max) };
    if moving {
        ui.request_anim();
    }
    if ui.input.just_pressed {
        page.dragged = false;
    }
    // Said only once the worker has written the item to the clipboard.
    if let Some(done) = view.copied.filter(|c| st.now - c.1 < COPIED_S) {
        page.copied = Some(done);
    }
    if page.copied.is_some_and(|(_, t)| st.now - t >= COPIED_S) {
        page.copied = None;
    }

    // Only what is in view.
    let first = (page.shown / step).floor() as usize;
    let last = (((page.shown + list.h) / step).ceil() as usize).min(rows);
    let mut actions = Vec::new();
    let mut pictures = Vec::new();
    ui.c.clip(list);
    for row in first..last {
        let y = list.y + row as f32 * step - page.shown;
        for col in 0..cols {
            let Some(&index) = shown.get(row * cols + col) else { break };
            let meta = &view.items[index];
            let look = Look {
                unix: st.unix,
                local: st.local,
                copied: page.copied.map(|c| c.0),
                opened: page.opened,
                view_rect: list,
                meta,
            };
            if meta.kind == Kind::Image {
                pictures.push(meta.id);
            }
            if grid {
                let w = (inner.w - (cols - 1) as f32 * CARD_GAP) / cols as f32;
                draw_card(ui, &look, Rect::new(inner.x + col as f32 * (w + CARD_GAP), y, w, CARD_H), &mut actions);
            } else {
                draw_row(ui, st, page, &look, Rect::new(inner.x, y, inner.w, ROW_H), &mut actions);
            }
        }
    }
    // Fade content out at edges that can scroll further.
    if page.shown > 0.5 {
        fade(ui, Rect::new(list.x, list.y, list.w, FADE), true);
    }
    if page.shown < max - 0.5 {
        fade(ui, Rect::new(list.x, list.bottom() - FADE, list.w, FADE), false);
    }
    ui.c.unclip();
    service::want_thumbs(&pictures);

    for a in actions {
        match a {
            Do::Copy(id) => {
                page.copied = None;
                page.opened = None;
                service::copy(id);
            }
            Do::Pin(id, on) => service::set_pinned(id, on),
            Do::Delete(id) => {
                page.opened = None;
                service::delete(id);
            }
            Do::Open(url) => st.cmd(Command::OpenUrl(url)),
            Do::Drag(id, paths) => {
                page.dragged = true;
                page.opened = Some(id).filter(|_| page.opened == Some(id));
                st.cmd(Command::DragOut(paths));
            }
            Do::Menu(id) => page.opened = (page.opened != Some(id)).then_some(id),
        }
        ui.request_repaint();
    }
}

fn scroll_bar(ui: &mut Ui, page: &mut Page, list: Rect, content: f32, max: f32) {
    if max <= 0.0 {
        return;
    }
    let h = (list.h * list.h / content).max(28.0);
    let id = wid("clipboard.bar");
    let hit = Rect::new(list.right() - BAR_W - 2.0, list.y, BAR_W + 4.0, list.h);
    let resp = ui.button(id, hit);
    ui.draggable(id);
    if resp.pressed {
        if let Some(m) = ui.input.mouse {
            page.scroll = ((m.y - list.y - h / 2.0) / (list.h - h) * max).clamp(0.0, max);
            page.shown = page.scroll;
        }
    }
    let y = list.y + (page.shown / max).clamp(0.0, 1.0) * (list.h - h);
    let w = if resp.hovered || resp.pressed { 5.0 } else { 3.0 };
    let color = Color::white(if resp.pressed { 0.42 } else if resp.hovered { 0.32 } else { 0.16 });
    ui.c.fill_rrect(Rect::new(list.right() - w, y, w, h), w / 2.0, color);
}

fn fade(ui: &mut Ui, r: Rect, up: bool) {
    const STEPS: usize = 8;
    let h = r.h / STEPS as f32;
    for i in 0..STEPS {
        let k = (i as f32 + 0.5) / STEPS as f32;
        let a = if up { 1.0 - k } else { k };
        ui.c.fill_rect(Rect::new(r.x, r.y + i as f32 * h, r.w, h + 0.3), Color::rgba(0.0, 0.0, 0.0, a * a * 0.9));
    }
}

/// The part of `r` inside `view`: what may be pointed at.
fn visible(r: Rect, view: Rect) -> Option<Rect> {
    let y0 = r.y.max(view.y);
    let y1 = r.bottom().min(view.bottom());
    (y1 > y0 + 1.0).then(|| Rect::new(r.x, y0, r.w, y1 - y0))
}

fn source_line(look: &Look) -> String {
    let when = core::ago(look.meta.used, look.unix, &look.local);
    let mut parts = Vec::new();
    if !look.meta.app.is_empty() {
        parts.push(look.meta.app.clone());
    }
    parts.push(when);
    parts.join(" · ")
}

/// The files of a list that are still there, asking the worker that looks
/// (it never blocks this thread).
fn files_there(st: &mut AppState, page: &mut Page, meta: &Meta) -> bool {
    let Some(first) = meta.files.first() else { return false };
    if !page.keep_cached && page.asked.insert(first.clone()) {
        st.shelf_thumbs.remove(first);
    }
    if !st.shelf_thumbs.contains_key(first) {
        st.cmd(Command::LoadThumb(first.clone()));
    }
    imaging::path_kind(first) != Some(PathKind::Missing)
}

fn app_icon(st: &mut AppState, path: &str) -> Option<crate::gfx::Image> {
    if path.is_empty() {
        return None;
    }
    match st.app_icons.get(path) {
        Some(found) => found.clone(),
        None => {
            st.cmd(Command::LoadAppIcon(path.to_string()));
            None
        }
    }
}

/// The square at a row's left: the picture, the file, the link or the app.
fn draw_tile(ui: &mut Ui, st: &mut AppState, meta: &Meta, r: Rect, missing: bool) {
    if let Some(img) = (meta.kind == Kind::Image).then(|| service::thumb(meta.id)).flatten() {
        ui.c.image(&img, r, 8.0);
        return;
    }
    ui.c.fill_rrect(r, 8.0, palette::SURFACE);
    let (icon, color) = match meta.kind {
        Kind::Image => (Icon::Camera, palette::TEXT_DIM),
        Kind::Files => {
            let img = meta.files.first().and_then(|f| st.shelf_thumbs.get(f).cloned().flatten());
            if let Some(img) = img.filter(|_| !missing) {
                ui.c.image(&img, r.inset(2.0, 2.0), 6.0);
                return;
            }
            (Icon::File, if missing { palette::TEXT_FAINT } else { palette::TEXT_DIM })
        }
        Kind::Text if meta.link().is_some() => (Icon::Open, st.accent),
        Kind::Text => match app_icon(st, &meta.path) {
            // App icons arrive with some air around them.
            Some(img) => {
                ui.c.image(&img, Rect::from_center(r.center(), 28.0, 28.0), 0.0);
                return;
            }
            None => (Icon::Clipboard, palette::TEXT_DIM),
        },
    };
    ui.c.icon(icon, Rect::from_center(r.center(), 16.0, 16.0), color);
}

fn draw_row(ui: &mut Ui, st: &mut AppState, page: &mut Page, look: &Look, r: Rect, actions: &mut Vec<Do>) {
    let meta = look.meta;
    let id = meta.id;
    let Some(hit) = visible(r, look.view_rect) else { return };
    let resp = ui.button(wid_n("clipboard.row", id), hit);
    let pointed = resp.hovered || look.opened == Some(id);
    let body = r.inset(0.0, 2.0);
    if resp.pressed {
        ui.c.fill_rrect(body, 10.0, palette::SURFACE_PRESSED);
    } else if pointed {
        ui.c.fill_rrect(body, 10.0, palette::SURFACE);
    }
    let missing = meta.kind == Kind::Files && !files_there(st, page, meta);
    draw_tile(ui, st, meta, Rect::new(r.x + 8.0, r.center().y - TILE / 2.0, TILE, TILE), missing);

    // The right end: buttons while pointed at, else "Copied" or the pin.
    let mut right = r.right() - 8.0;
    let cy = r.center().y;
    let link = meta.link().map(str::to_string);
    if pointed {
        let button = |ui: &mut Ui, right: &mut f32, key: &str, icon: Icon, color: Color| {
            let b = Rect::new(*right - ACT, cy - ACT / 2.0, ACT, ACT);
            *right -= ACT + 2.0;
            ui.icon_button(wid_n(key, id), b, icon, color, 14.0).clicked
        };
        if button(ui, &mut right, "clipboard.del", Icon::Trash, palette::TEXT_DIM) {
            actions.push(Do::Delete(id));
        }
        let (pin, color) = if meta.pinned { (Icon::PinFill, st.accent) } else { (Icon::Pin, palette::TEXT_DIM) };
        if button(ui, &mut right, "clipboard.pin", pin, color) {
            actions.push(Do::Pin(id, !meta.pinned));
        }
        if let Some(url) = &link {
            if button(ui, &mut right, "clipboard.open", Icon::Open, palette::TEXT_DIM) {
                actions.push(Do::Open(url.clone()));
            }
        }
    }
    if look.copied == Some(id) {
        let st_ = TextStyle::footnote().weight(Weight::Semibold).color(palette::GREEN);
        let w = ui.c.measure("Copied", &st_, 100.0).0;
        ui.c.text("Copied", Rect::new(right - w - 2.0, cy - 9.0, w + 2.0, 18.0), &st_);
        ui.c.icon(Icon::Check, Rect::new(right - w - 20.0, cy - 7.0, 14.0, 14.0), palette::GREEN);
        right -= w + 28.0;
    } else if !pointed && meta.pinned {
        ui.c.icon(Icon::PinFill, Rect::new(right - 20.0, cy - 6.0, 12.0, 12.0), palette::TEXT_FAINT);
        right -= 28.0;
    }

    let x = r.x + TEXT_X;
    let w = (right - x - 6.0).max(0.0);
    let color = if missing {
        palette::TEXT_FAINT
    } else if link.is_some() {
        st.accent
    } else {
        palette::TEXT
    };
    let title = match meta.kind {
        Kind::Image => "Picture".to_string(),
        Kind::Files => core::files_title(&meta.files),
        Kind::Text => meta.preview.clone(),
    };
    ui.c.text(&title, Rect::new(x, r.y + 5.0, w, 18.0), &TextStyle::body().color(color));
    let mut sub = source_line(look);
    match meta.kind {
        Kind::Image => sub = format!("{} × {} · {sub}", meta.width, meta.height),
        Kind::Files if missing => sub = format!("Not found · {sub}"),
        _ => {}
    }
    ui.c.text(&sub, Rect::new(x, r.y + 23.0, w, 16.0), &TextStyle::footnote().color(if missing { palette::TEXT_FAINT } else { palette::TEXT_DIM }));

    if resp.clicked && !page.dragged {
        actions.push(Do::Copy(id));
    }
    if resp.rclicked {
        actions.push(Do::Menu(id));
    }
    // A file row dragged with the mouse goes where it's dropped.
    let far = resp.drag.is_some_and(|(dx, dy)| dx.hypot(dy) > DRAG_SLOP);
    if far && meta.kind == Kind::Files && !missing && !page.dragged {
        actions.push(Do::Drag(id, meta.files.clone()));
    }
}

fn draw_card(ui: &mut Ui, look: &Look, r: Rect, actions: &mut Vec<Do>) {
    let meta = look.meta;
    let id = meta.id;
    let Some(hit) = visible(r, look.view_rect) else { return };
    let resp = ui.button(wid_n("clipboard.row", id), hit);
    let pointed = resp.hovered || look.opened == Some(id);
    ui.c.fill_rrect(r, 10.0, palette::SURFACE);
    match service::thumb(id) {
        Some(img) => ui.c.image(&img, r, 10.0),
        None => ui.c.icon(Icon::Camera, Rect::from_center(r.center(), 20.0, 20.0), palette::TEXT_FAINT),
    }
    let dark = |a| Color::rgba(0.0, 0.0, 0.0, a);
    // The words sit on their own strip, readable over any picture.
    let when = core::ago(meta.used, look.unix, &look.local);
    let small = TextStyle::caption().weight(Weight::Semibold).color(Color::white(0.95));
    let ww = ui.c.measure(&when, &small, 120.0).0;
    let chip = Rect::new(r.x + 6.0, r.bottom() - 22.0, ww + 12.0, 16.0);
    ui.c.fill_rrect(chip, 8.0, dark(0.62));
    ui.c.text(&when, chip, &small.center());
    if pointed {
        ui.c.stroke_rrect(r, 10.0, Color::white(0.5), 1.5);
        let del = Rect::new(r.right() - ACT - 4.0, r.y + 4.0, ACT, ACT);
        let pin = Rect::new(del.x - ACT - 4.0, del.y, ACT, ACT);
        for b in [del, pin] {
            ui.c.fill_rrect(b, ACT / 2.0, dark(0.66));
        }
        if ui.icon_button(wid_n("clipboard.del", id), del, Icon::Trash, palette::TEXT, 14.0).clicked {
            actions.push(Do::Delete(id));
        }
        let icon = if meta.pinned { Icon::PinFill } else { Icon::Pin };
        if ui.icon_button(wid_n("clipboard.pin", id), pin, icon, palette::TEXT, 14.0).clicked {
            actions.push(Do::Pin(id, !meta.pinned));
        }
    } else if meta.pinned {
        let badge = Rect::new(r.right() - 24.0, r.y + 6.0, 18.0, 18.0);
        ui.c.fill_rrect(badge, 9.0, dark(0.62));
        ui.c.icon(Icon::PinFill, badge.inset(4.0, 4.0), palette::TEXT);
    }
    if look.copied == Some(id) {
        ui.c.fill_rrect(r, 10.0, dark(0.6));
        ui.c.icon(Icon::Check, Rect::from_center(Point::new(r.center().x, r.center().y - 10.0), 22.0, 22.0), palette::GREEN);
        ui.c.text("Copied", Rect::new(r.x, r.center().y + 4.0, r.w, 18.0), &TextStyle::footnote().weight(Weight::Semibold).center());
    }
    if resp.clicked {
        actions.push(Do::Copy(id));
    }
    if resp.rclicked {
        actions.push(Do::Menu(id));
    }
}

// ------------------------------------------------------------------ footer

fn count_text(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn draw_footer(ui: &mut Ui, st: &mut AppState, page: &mut Page, view: &View, r: Rect) {
    let paused = view.config.paused;
    let armed = page.armed_until > st.now;
    let clear = if armed { "Tap again to clear" } else { "Clear" };
    let cw = ui.pill_width(clear, true, true);
    let pause = if paused { "Resume" } else { "Pause" };
    let pw = ui.pill_width(pause, true, true);
    let cr = Rect::new(r.right() - cw, r.y, cw, r.h);
    let pr = Rect::new(cr.x - 8.0 - pw, r.y, pw, r.h);
    let style = if armed { PillStyle::UtilityAccent(palette::RED) } else { PillStyle::Utility };
    if ui.pill(wid("clipboard.clear"), cr, clear, Some(Icon::Trash), style).clicked {
        if armed {
            page.armed_until = 0.0;
            page.scroll = 0.0;
            service::clear_all();
        } else {
            page.armed_until = st.now + CONFIRM_S;
        }
    }
    let (icon, style) = if paused { (Icon::Play, PillStyle::Primary(st.accent)) } else { (Icon::Pause, PillStyle::Utility) };
    if ui.pill(wid("clipboard.pause"), pr, pause, Some(icon), style).clicked {
        service::set_paused(!paused);
    }
    let note = view.note.as_ref().filter(|(_, at)| crate::clock::mono() - at < NOTE_S);
    let (words, color) = match note {
        Some((text, _)) => (text.clone(), palette::ORANGE),
        None if paused => ("Paused: nothing new is kept".to_string(), palette::ORANGE),
        None => {
            let n = view.items.len();
            let items = if n == 1 { "item" } else { "items" };
            (format!("{} {items} · {}", count_text(n), core::size_text(view.bytes)), palette::TEXT_FAINT)
        }
    };
    ui.c.text(&words, Rect::new(r.x + 8.0, r.y, (pr.x - r.x - 16.0).max(0.0), r.h), &TextStyle::footnote().color(color));
}

// ------------------------------------------------------------------ the Settings window

/// The programs copies came from, and those never recorded: (file name, name).
fn apps() -> Vec<(String, String)> {
    let view = service::view();
    let mut out: Vec<(String, String)> = Vec::new();
    let name_of = |exe: &str| view.items.iter().find(|m| m.exe == exe).map_or_else(|| exe.trim_end_matches(".exe").to_string(), |m| m.app.clone());
    for exe in &view.config.ignored {
        out.push((exe.clone(), name_of(exe)));
    }
    for m in view.items.iter() {
        if out.len() >= view.config.ignored.len() + 8 {
            break;
        }
        if !m.exe.is_empty() && !out.iter().any(|(e, _)| *e == m.exe) {
            out.push((m.exe.clone(), m.app.clone()));
        }
    }
    out.sort_by_key(|(exe, name)| (name.to_lowercase(), exe.clone()));
    out
}

fn mb_text(mb: u32) -> String {
    if mb >= 1024 {
        format!("{} GB", mb / 1024)
    } else {
        format!("{mb} MB")
    }
}

pub fn settings_blocks() -> Vec<Block> {
    let c = service::config();
    let row = |key: ClipKey, label: &str, sub: Option<&str>, ctl: Ctl| Item {
        key: Key::Clip(key),
        label: label.to_string(),
        sub: sub.map(str::to_string),
        ctl,
    };
    let mut blocks = Vec::new();
    if c.on {
        blocks.push(Block::Group(None, vec![row(ClipKey::Pause, "Keep new copies", Some("Off pauses the history"), Ctl::Switch(Some(!c.paused)))]));
    } else {
        blocks.push(Block::Note("Off. Turn it on from the Clipboard tab."));
    }
    let keep = Keep::ALL.iter().map(|k| k.name()).collect();
    let chosen = Keep::ALL.iter().position(|k| *k == c.keep);
    blocks.push(Block::Group(
        Some("Limits"),
        vec![
            row(ClipKey::Items, "Items", Some("The oldest unpinned go first"), Ctl::Stepper(count_text(c.max_items as usize))),
            row(ClipKey::Storage, "Space on disk", Some("A single copy over 50 MB is skipped"), Ctl::Stepper(mb_text(c.max_mb))),
            row(ClipKey::Keep, "Keep for", None, Ctl::Choice(keep, chosen)),
        ],
    ));
    let apps = apps();
    if !apps.is_empty() {
        let rows = apps
            .iter()
            .enumerate()
            .map(|(i, (exe, name))| row(ClipKey::App(i as u8), name, Some(exe), Ctl::Switch(Some(!c.ignores(exe)))))
            .collect();
        blocks.push(Block::Group(Some("Record copies from"), rows));
    }
    let clear = if ARMED.get() { "Press again" } else { "Clear" };
    blocks.push(Block::Group(
        Some("Your data"),
        vec![
            row(ClipKey::Folder, "Stored only on this PC", Some("Encrypted, in AppData\\Local\\Notchera\\clipboard"), Ctl::Button("Open")),
            row(ClipKey::Clear, "Clear history", Some("Pinned items stay"), Ctl::Button(clear)),
        ],
    ));
    blocks.push(Block::Note("Kept: copied text, pictures and file paths (not the files)."));
    blocks.push(Block::Note("Copies that password managers mark private are never kept."));
    blocks
}

fn stepped(list: &[u32], v: u32, d: i32) -> u32 {
    if d > 0 {
        list.iter().copied().find(|x| *x > v).unwrap_or(list[list.len() - 1])
    } else {
        list.iter().rev().copied().find(|x| *x < v).unwrap_or(list[0])
    }
}

pub fn apply_setting(st: &mut AppState, key: ClipKey, act: Act) {
    let mut c = service::config();
    let armed = ARMED.replace(false);
    match (key, act) {
        (ClipKey::Pause, _) => c.paused = !c.paused,
        (ClipKey::Items, Act::Step(d)) => c.max_items = stepped(&ITEM_STEPS, c.max_items, d),
        (ClipKey::Storage, Act::Step(d)) => c.max_mb = stepped(&MB_STEPS, c.max_mb, d),
        (ClipKey::Keep, Act::Pick(i)) if i < Keep::ALL.len() => c.keep = Keep::ALL[i],
        (ClipKey::App(i), _) => {
            let Some((exe, _)) = apps().into_iter().nth(usize::from(i)) else { return };
            if c.ignores(&exe) {
                c.ignored.retain(|e| !e.eq_ignore_ascii_case(&exe));
            } else {
                c.ignored.push(exe);
            }
        }
        (ClipKey::Folder, _) => {
            let dir = service::default_dir();
            let _ = std::fs::create_dir_all(&dir);
            return st.cmd(Command::OpenPath(dir.display().to_string()));
        }
        (ClipKey::Clear, _) => {
            if armed {
                service::clear_all();
            } else {
                ARMED.set(true);
            }
            return;
        }
        _ => return,
    }
    service::set_config(c);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_and_sizes_read_well() {
        assert_eq!(count_text(7), "7");
        assert_eq!(count_text(10_000), "10,000");
        assert_eq!((mb_text(500), mb_text(10_240)), ("500 MB".into(), "10 GB".into()));
        assert_eq!(stepped(&ITEM_STEPS, 1000, 1), 2000);
        assert_eq!(stepped(&ITEM_STEPS, 100, -1), 100);
    }

    /// Ten thousand entries: a frame looks at none but those in view.
    #[test]
    fn rows_out_of_view_are_not_drawn() {
        assert_eq!(LIST_H, 5.0 * ROW_H, "five whole rows");
        assert!(visible(Rect::new(0.0, 500.0, 10.0, ROW_H), Rect::new(0.0, 0.0, 10.0, LIST_H)).is_none());
    }
}

//! Control page: the switches and sliders people really flip, as in Control
//! Center. State and writes live in `services::quick`; this draws the last
//! snapshot and never waits. The content is taller than the page, so the wheel
//! scrolls it.

use crate::gfx::{ts, TextStyle, Weight};
use crate::icons::Icon;
use crate::services::quick::{self, Action, Cmd, Control, Snapshot, Value};
use crate::state::AppState;
use crate::ui::{wid, Ui, WidgetId};
use poni_core::geom::{palette, Color, Point, Rect};
use std::cell::RefCell;

/// Shown height; the rest scrolls.
const HEIGHT: f32 = 244.0;
const GAP: f32 = 8.0;
const TILE_H: f32 = 48.0;
const SLIDER_H: f32 = 30.0;
const ROUND: f32 = 34.0;
const ACTION_H: f32 = 52.0;
const POWER_H: f32 = 32.0;
/// Rows: radios, volume, brightness, switches, places, actions, power.
const WHEEL_STEP: f32 = 56.0;
/// Restart and Shut down wait this long for the second tap.
const CONFIRM_S: f64 = 4.0;
const ERROR_S: f64 = 5.0;
/// A let-go slider keeps its place until the real value is read back.
const HOLD_S: f64 = 0.7;
/// Least time between writes while a slider is dragged.
const DRAG_GAP_S: f64 = 0.1;

#[derive(Default)]
struct Page {
    scroll: f32,
    /// Restart / Shut down tapped once, and until when the second tap counts.
    armed: Option<(Action, f64)>,
    /// The failure being shown: its number and when it goes.
    error: Option<(u64, f64)>,
    volume: Slider,
    brightness: Slider,
}

#[derive(Clone, Copy, Default)]
struct Slider {
    hold: Option<(f32, f64)>,
    sent_at: f64,
}

thread_local! {
    static PAGE: RefCell<Page> = RefCell::default();
}

/// Whether this tap on a power button is the confirming one; arms it if not.
fn confirm(armed: &mut Option<(Action, f64)>, action: Action, now: f64) -> bool {
    if matches!(*armed, Some((a, until)) if a == action && now < until) {
        *armed = None;
        true
    } else {
        *armed = Some((action, now + CONFIRM_S));
        false
    }
}

fn content_height(brightness: bool) -> f32 {
    let sliders = if brightness { 2.0 } else { 1.0 };
    TILE_H * 3.0 + SLIDER_H * sliders + ACTION_H + POWER_H + GAP * (4.0 + sliders)
}

fn clamp_scroll(scroll: f32, content: f32, view: f32) -> f32 {
    scroll.clamp(0.0, (content - view).max(0.0))
}

pub fn height(_st: &AppState) -> f32 {
    HEIGHT
}

/// An armed button disarming, or an error leaving.
pub fn next_wake(st: &AppState) -> Option<f64> {
    PAGE.with(|p| {
        let p = p.borrow();
        let due = [p.armed.map(|a| a.1), p.error.map(|e| e.1), p.volume.hold.map(|h| h.1), p.brightness.hold.map(|h| h.1)];
        due.into_iter().flatten().filter(|&t| t > st.now).reduce(f64::min)
    })
}

/// What one tile shows.
struct Tile<'a> {
    id: &'static str,
    icon: Icon,
    name: &'a str,
    state: &'a str,
    on: bool,
    /// Opens Windows Settings rather than switching something.
    opens: bool,
    /// A chevron on the right that opens the settings page.
    more: bool,
    error: Option<&'a str>,
}

#[derive(Default)]
struct Tapped {
    body: bool,
    more: bool,
}

/// The part of `r` inside the page, so nothing scrolled away can be tapped.
fn shown(r: Rect, view: Rect) -> Rect {
    let top = r.y.max(view.y);
    Rect::new(r.x, top, r.w, (r.bottom().min(view.bottom()) - top).max(0.0))
}

fn tile(ui: &mut Ui, view: Rect, r: Rect, accent: Color, t: Tile) -> Tapped {
    if r.bottom() <= view.y || r.y >= view.bottom() {
        return Tapped::default();
    }
    let id = wid(t.id);
    let resp = ui.button(id, shown(r, view));
    let mut out = Tapped { body: resp.clicked, more: false };
    if resp.rclicked && t.more {
        out.more = true;
    }
    let base = if t.on { accent.with_alpha(0.26) } else { palette::SURFACE };
    let fill = if resp.pressed {
        Color::lerp(base, Color::white(1.0), 0.14).with_alpha(base.a + 0.08)
    } else if resp.hovered {
        base.with_alpha(base.a + 0.06)
    } else {
        base
    };
    ui.c.fill_rrect(r, 14.0, fill);
    let dot = Point::new(r.x + 22.0, r.center().y);
    ui.c.fill_circle(dot, 14.0, if t.on { accent } else { Color::white(0.12) });
    ui.c.icon(t.icon, Rect::from_center(dot, 16.0, 16.0), palette::TEXT);
    let right = if t.more { 28.0 } else { 6.0 };
    let tx = r.x + 41.0;
    let tw = (r.right() - right - tx).max(0.0);
    ui.c.text(t.name, Rect::new(tx, r.center().y - 16.0, tw, 16.0), &TextStyle::new(ts::FOOTNOTE).weight(Weight::Semibold));
    let (line, color) = match t.error {
        Some(e) => (e, palette::RED),
        None => (t.state, palette::TEXT_DIM),
    };
    ui.c.text(line, Rect::new(tx, r.center().y + 1.0, tw, 15.0), &TextStyle::new(ts::CAPTION).color(color));
    if t.opens {
        ui.c.icon(Icon::Open, Rect::new(r.right() - 15.0, r.y + 5.0, 10.0, 10.0), palette::TEXT_FAINT);
    }
    if t.more {
        let c = Rect::new(r.right() - 28.0, r.y, 28.0, r.h);
        let chevron = ui.button(id ^ wid("control.more"), shown(c, view));
        if chevron.hovered {
            ui.c.fill_rrect(c.inset(2.0, 8.0), 8.0, palette::SURFACE_HOVER);
        }
        ui.c.icon(Icon::ChevronRight, Rect::from_center(c.center(), 14.0, 14.0), palette::TEXT_DIM);
        out.more |= chevron.clicked;
    }
    out
}

/// A thick slider with its icon inside. Returns the position to write now.
#[allow(clippy::too_many_arguments)]
fn slider(ui: &mut Ui, view: Rect, r: Rect, id: WidgetId, real: f32, state: &mut Slider, now: f64, icon: Icon, fill: Color) -> Option<f32> {
    if state.hold.is_some_and(|(_, until)| now >= until) {
        state.hold = None;
    }
    let value = state.hold.map_or(real, |h| h.0);
    // Only a slider fully in view takes the pointer.
    let usable = r.y >= view.y - 1.0 && r.bottom() <= view.bottom() + 1.0;
    let scrub = ui.progress_bar(id, r, value, fill, usable);
    ui.c.icon(icon, Rect::new(r.x + 8.0, r.center().y - 8.0, 16.0, 16.0), Color::hex(0x6E6E73));
    if let Some(f) = scrub.released {
        state.hold = Some((f, now + HOLD_S));
        state.sent_at = now;
        return Some(f);
    }
    let f = scrub.held?;
    state.hold = Some((f, now + HOLD_S));
    if scrub.began || now - state.sent_at >= DRAG_GAP_S {
        state.sent_at = now;
        return Some(f);
    }
    None
}

fn on_off(v: Value<bool>, on: &'static str, off: &'static str) -> &'static str {
    match v {
        Value::Unknown => "…",
        Value::Absent => "Not on this PC",
        Value::Is(true) => on,
        Value::Is(false) => off,
    }
}

pub fn draw(ui: &mut Ui, st: &mut AppState, area: Rect) {
    PAGE.with(|p| draw_page(ui, st, area, &mut p.borrow_mut()));
}

fn draw_page(ui: &mut Ui, st: &mut AppState, view: Rect, page: &mut Page) {
    let s: Snapshot = quick::snapshot();
    let now = st.now;
    let accent = st.accent;

    // A new failure shows for a few seconds on its tile.
    if let Some(f) = &s.failure {
        if page.error.is_none_or(|(seq, _)| seq < f.seq) {
            page.error = Some((f.seq, now + ERROR_S));
        }
    }
    let failure = s.failure.as_ref().filter(|f| page.error.is_some_and(|(seq, until)| seq == f.seq && now < until));
    let error = |c: Control| failure.filter(|f| f.control == c).map(|f| f.text);
    if page.armed.is_some_and(|(_, until)| now >= until) {
        page.armed = None;
    }

    let brightness = s.brightness != Value::Absent;
    let content = content_height(brightness);
    page.scroll = ui.scroll(view, page.scroll, content - view.h, WHEEL_STEP);
    page.scroll = clamp_scroll(page.scroll, content, view.h);

    ui.c.clip(view);
    let third = (view.w - 2.0 * GAP) / 3.0;
    let col = |i: usize, y: f32| Rect::new(view.x + i as f32 * (third + GAP), y, third, TILE_H);
    let mut y = view.y - page.scroll;

    // Radios.
    let network = s.network.as_deref().unwrap_or("On");
    let wifi_state = if s.wifi == Value::Is(true) { network } else { on_off(s.wifi, "On", "Off") };
    let t = tile(ui, view, col(0, y), accent, Tile { id: "control.wifi", icon: Icon::Wifi, name: "Wi-Fi", state: wifi_state, on: s.wifi == Value::Is(true), opens: false, more: true, error: error(Control::Wifi) });
    if t.more {
        quick::act(Action::WifiSettings);
    } else if let (true, Some(on)) = (t.body, s.wifi.get()) {
        quick::send(Cmd::Wifi(!on));
    }
    let t = tile(ui, view, col(1, y), accent, Tile { id: "control.bluetooth", icon: Icon::Bluetooth, name: "Bluetooth", state: on_off(s.bluetooth, "On", "Off"), on: s.bluetooth == Value::Is(true), opens: false, more: true, error: error(Control::Bluetooth) });
    if t.more {
        quick::act(Action::BluetoothSettings);
    } else if let (true, Some(on)) = (t.body, s.bluetooth.get()) {
        quick::send(Cmd::Bluetooth(!on));
    }
    if tile(ui, view, col(2, y), accent, Tile { id: "control.airplane", icon: Icon::Airplane, name: "Airplane", state: "Settings", on: false, opens: true, more: false, error: None }).body {
        quick::act(Action::AirplaneMode);
    }
    y += TILE_H + GAP;

    // Sound.
    let bar = |y: f32| Rect::new(view.x + ROUND + GAP, y, view.w - ROUND - GAP - 44.0, SLIDER_H);
    let side = |y: f32| Rect::new(view.x, y + (SLIDER_H - ROUND) / 2.0, ROUND, ROUND);
    let label = |ui: &mut Ui, y: f32, text: &str, color: Color| {
        ui.c.text(text, Rect::new(view.right() - 40.0, y, 40.0, SLIDER_H), &TextStyle::new(ts::CAPTION).color(color).center());
    };
    let (level, muted) = s.volume.get().unwrap_or((0.0, false));
    let round = side(y);
    let resp = ui.button(wid("control.mute"), shown(round, view));
    ui.c.fill_circle(round.center(), ROUND / 2.0, if muted { accent } else if resp.hovered { palette::SURFACE_HOVER } else { palette::SURFACE });
    ui.c.icon(if muted { Icon::SpeakerMute } else { Icon::Speaker }, Rect::from_center(round.center(), 17.0, 17.0), palette::TEXT);
    if resp.clicked && s.volume.get().is_some() {
        quick::send(Cmd::Mute(!muted));
    }
    let fill = Color::white(if muted { 0.45 } else { 0.92 });
    if let (Some(f), Some(_)) = (slider(ui, view, bar(y), wid("control.volume"), level, &mut page.volume, now, Icon::Speaker, fill), s.volume.get()) {
        quick::send(Cmd::Volume(f));
    }
    match (error(Control::Volume), s.volume) {
        (Some(_), _) => label(ui, y, "Failed", palette::RED),
        (None, Value::Is((v, _))) => label(ui, y, &format!("{}%", quick::percent(page.volume.hold.map_or(v, |h| h.0))), palette::TEXT_DIM),
        (None, Value::Absent) => label(ui, y, "None", palette::TEXT_FAINT),
        (None, Value::Unknown) => label(ui, y, "…", palette::TEXT_FAINT),
    }
    y += SLIDER_H + GAP;

    // Brightness, where there is a built-in display.
    if brightness {
        let round = side(y);
        ui.c.fill_circle(round.center(), ROUND / 2.0, palette::SURFACE);
        ui.c.icon(Icon::Sun, Rect::from_center(round.center(), 17.0, 17.0), palette::TEXT);
        let level = f32::from(s.brightness.get().unwrap_or(0)) / 100.0;
        if let (Some(f), Some(_)) = (slider(ui, view, bar(y), wid("control.brightness"), level, &mut page.brightness, now, Icon::Sun, Color::white(0.92)), s.brightness.get()) {
            quick::send(Cmd::Brightness(quick::percent(f)));
        }
        match (error(Control::Brightness), s.brightness) {
            (Some(_), _) => label(ui, y, "Failed", palette::RED),
            (None, Value::Is(p)) => label(ui, y, &format!("{}%", page.brightness.hold.map_or(p, |h| quick::percent(h.0))), palette::TEXT_DIM),
            _ => label(ui, y, "…", palette::TEXT_FAINT),
        }
        y += SLIDER_H + GAP;
    }

    // Switches.
    let dark = s.dark == Value::Is(true);
    if tile(ui, view, col(0, y), accent, Tile { id: "control.dark", icon: Icon::Moon, name: "Dark mode", state: on_off(s.dark, "On", "Off"), on: dark, opens: false, more: false, error: error(Control::Theme) }).body {
        if let Some(on) = s.dark.get() {
            quick::send(Cmd::Dark(!on));
        }
    }
    let awake = quick::awake();
    if tile(ui, view, col(1, y), accent, Tile { id: "control.awake", icon: Icon::Coffee, name: "Keep awake", state: if awake { "On" } else { "Off" }, on: awake, opens: false, more: false, error: error(Control::Awake) }).body {
        quick::toggle_awake();
        ui.request_repaint();
    }
    let mic_off = s.mic_muted == Value::Is(true);
    let mic_icon = if mic_off { Icon::MicOff } else { Icon::Mic };
    if tile(ui, view, col(2, y), accent, Tile { id: "control.mic", icon: mic_icon, name: "Mic mute", state: on_off(s.mic_muted, "Muted", "Live"), on: mic_off, opens: false, more: false, error: error(Control::Mic) }).body {
        if let Some(on) = s.mic_muted.get() {
            quick::send(Cmd::MicMute(!on));
        }
    }
    y += TILE_H + GAP;

    // Battery and the two Windows gives no switch for.
    let battery = if !st.power.has_battery {
        "No battery".to_string()
    } else if st.power.charging {
        format!("{}%, charging", st.power.percent)
    } else if st.power.saver {
        format!("{}%, saver", st.power.percent)
    } else {
        format!("{}%", st.power.percent)
    };
    if tile(ui, view, col(0, y), accent, Tile { id: "control.battery", icon: Icon::Battery, name: "Energy", state: &battery, on: st.power.saver, opens: true, more: false, error: None }).body {
        quick::act(Action::Battery);
    }
    if tile(ui, view, col(1, y), accent, Tile { id: "control.night", icon: Icon::Sun, name: "Night light", state: "Settings", on: false, opens: true, more: false, error: None }).body {
        quick::act(Action::NightLight);
    }
    if tile(ui, view, col(2, y), accent, Tile { id: "control.dnd", icon: Icon::Bell, name: "Do not disturb", state: "Settings", on: false, opens: true, more: false, error: None }).body {
        quick::act(Action::DoNotDisturb);
    }
    y += TILE_H + GAP;

    // Quick actions.
    let actions = [
        ("control.shot", Icon::Camera, "Snip", Action::Screenshot),
        ("control.lock", Icon::Lock, "Lock", Action::Lock),
        ("control.sleep", Icon::Moon, "Sleep", Action::Sleep),
        ("control.tasks", Icon::Gauge, "Tasks", Action::TaskManager),
        ("control.desktop", Icon::Screen, "Desktop", Action::ShowDesktop),
        ("control.clip", Icon::Clipboard, "Clipboard", Action::ClipboardHistory),
        ("control.project", Icon::AppWindow, "Project", Action::Project),
        ("control.settings", Icon::Gear, "Settings", Action::Settings),
    ];
    let w = view.w / actions.len() as f32;
    for (i, (id, icon, name, action)) in actions.into_iter().enumerate() {
        let cell = Rect::new(view.x + i as f32 * w, y, w, ACTION_H);
        if cell.bottom() <= view.y || cell.y >= view.bottom() {
            continue;
        }
        let resp = ui.button(wid(id), shown(cell, view));
        let c = Point::new(cell.center().x, cell.y + ROUND / 2.0);
        let bg = if resp.pressed { palette::SURFACE_PRESSED } else if resp.hovered { palette::SURFACE_HOVER } else { palette::SURFACE };
        ui.c.fill_circle(c, ROUND / 2.0, bg);
        ui.c.icon(icon, Rect::from_center(c, 17.0, 17.0), palette::TEXT);
        ui.c.text(name, Rect::new(cell.x, cell.y + ROUND + 3.0, cell.w, 14.0), &TextStyle::new(10.0).color(palette::TEXT_DIM).center());
        if resp.clicked {
            quick::act(action);
        }
    }
    y += ACTION_H + GAP;

    // Power, behind a second tap.
    let half = (view.w - GAP) / 2.0;
    for (i, (id, name, action)) in [("control.restart", "Restart", Action::Restart), ("control.shutdown", "Shut down", Action::ShutDown)].into_iter().enumerate() {
        let r = Rect::new(view.x + i as f32 * (half + GAP), y, half, POWER_H);
        if r.bottom() <= view.y || r.y >= view.bottom() {
            continue;
        }
        let resp = ui.button(wid(id), shown(r, view));
        let armed = page.armed.is_some_and(|(a, _)| a == action);
        let bg = if armed { palette::RED.with_alpha(0.4) } else if resp.hovered { palette::SURFACE_HOVER } else { palette::SURFACE };
        ui.c.fill_rrect(r, POWER_H / 2.0, bg);
        let text = if armed { format!("Tap again to {}", name.to_lowercase()) } else { name.to_string() };
        ui.c.text(&text, r, &TextStyle::new(ts::FOOTNOTE).weight(Weight::Semibold).center());
        if resp.clicked {
            if confirm(&mut page.armed, action, now) {
                quick::act(action);
            }
            ui.request_repaint();
        }
    }
    ui.c.unclip();

    // A failed action has no tile of its own.
    if let Some(text) = error(Control::Action) {
        let r = Rect::new(view.x, view.bottom() - 18.0, view.w, 18.0);
        ui.c.fill_rrect(r, 9.0, Color::hex(0x3A1210));
        ui.c.text(text, r, &TextStyle::new(ts::CAPTION).color(palette::RED).center());
    }
    // A thumb that says there is more.
    if content > view.h {
        let h = view.h * view.h / content;
        let top = view.y + (view.h - h) * page.scroll / (content - view.h);
        ui.c.fill_rrect(Rect::new(view.right() + 5.0, top, 3.0, h), 1.5, Color::white(0.22));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn power_needs_a_second_tap_in_time() {
        let mut armed = None;
        assert!(!confirm(&mut armed, Action::Restart, 10.0));
        assert!(confirm(&mut armed, Action::Restart, 13.0));
        assert_eq!(armed, None);
        assert!(!confirm(&mut armed, Action::Restart, 20.0));
        assert!(!confirm(&mut armed, Action::Restart, 24.5), "too late: only arms again");
        assert!(!confirm(&mut armed, Action::ShutDown, 25.0), "the other button never confirms");
    }

    #[test]
    fn scroll_stays_inside_the_content() {
        let content = content_height(true);
        assert!(content > HEIGHT && HEIGHT <= 256.0);
        assert_eq!(clamp_scroll(-5.0, content, HEIGHT), 0.0);
        assert_eq!(clamp_scroll(1e4, content, HEIGHT), content - HEIGHT);
        assert_eq!(clamp_scroll(9.0, 100.0, HEIGHT), 0.0);
        assert_eq!(content - content_height(false), SLIDER_H + GAP);
    }
}

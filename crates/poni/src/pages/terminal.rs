//! Terminal page: a real shell in the island (`services::terminal`), good
//! enough for PowerShell and full-screen programs such as Claude Code.
//!
//! Click the screen to type; every key then goes to the program (Esc, Tab,
//! arrows and Ctrl+C too). Drag to select, Ctrl+C or Copy to copy, Ctrl+V to
//! paste, the wheel to look back. The bar under the screen has the keys a
//! touchscreen has no other way to press. The page redraws only when the
//! program prints something or you do something.

use crate::gfx::{ts, Canvas, TextStyle, Weight};
use crate::services::terminal as term;
use crate::state::AppState;
use crate::ui::{wid, CursorKind, PillStyle, Ui, PILL_REGULAR};
use poni_core::geom::{palette, Color, Point, Rect};
use std::cell::Cell;

pub const VIEW_ID: &str = "terminal.view";
/// The island's width on this page.
pub const WIDTH: f32 = 860.0;
const HEIGHT: f32 = 400.0;
const FONT: f32 = 13.0;
const BAR_GAP: f32 = 8.0;
/// Room round the cells.
const PAD: f32 = 6.0;
const NOTE_S: f64 = 5.0;
/// "New" closes the running shell only on a second click within this long.
const CONFIRM_S: f64 = 3.0;
/// Between buttons of the bar.
const GAP: f32 = 6.0;

const SCREEN_BG: Color = Color::hex(0x0C0C0E);
const FG: Color = Color::hex(0xE6E6E6);
const ANSI: [u32; 16] = [
    0x1C1C1E, 0xE5484D, 0x30B455, 0xD9A400, 0x3B82F6, 0xBF5AF2, 0x2BB3C0, 0xCCCCCC, //
    0x767676, 0xFF6B68, 0x4CD964, 0xFFD60A, 0x6CB0FF, 0xDA8FFF, 0x64D2FF, 0xFFFFFF,
];

thread_local! {
    /// A message under the screen, until a time.
    static NOTE: Cell<Option<(&'static str, f64)>> = const { Cell::new(None) };
    /// "New" was clicked once: waiting for the second click until then.
    static CONFIRM: Cell<Option<f64>> = const { Cell::new(None) };
    /// "Claude" asked to end a shell: waiting for the second click until then.
    static CLAUDE: Cell<Option<f64>> = const { Cell::new(None) };
    /// Wheel travel not yet worth a notch.
    static WHEEL: Cell<f32> = const { Cell::new(0.0) };
}

pub fn height(_st: &AppState) -> f32 {
    HEIGHT
}

pub fn next_wake(st: &AppState) -> Option<f64> {
    [term::resize_due(), NOTE.get().map(|n| n.1), CONFIRM.get(), CLAUDE.get(), term::input_note(st.now).map(|n| n.1)].into_iter().flatten().map(|t| t.max(st.now)).reduce(f64::min)
}

// ---------------------------------------------------------------- colours

/// The xterm 256-colour table.
fn indexed(n: u8) -> Color {
    match n {
        0..=15 => Color::hex(ANSI[n as usize]),
        16..=231 => {
            let n = u32::from(n - 16);
            let level = |v: u32| if v == 0 { 0 } else { 55 + v * 40 };
            Color::hex(level(n / 36) << 16 | level(n / 6 % 6) << 8 | level(n % 6))
        }
        _ => {
            let v = 8 + u32::from(n - 232) * 10;
            Color::hex(v << 16 | v << 8 | v)
        }
    }
}

fn colour(c: vt100::Color, default: Color) -> Color {
    match c {
        vt100::Color::Default => default,
        vt100::Color::Idx(n) => indexed(n),
        vt100::Color::Rgb(r, g, b) => Color::hex(u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Attrs {
    bold: bool,
    dim: bool,
    inverse: bool,
}

/// A cell's text colour and, unless it is the screen's own, its background.
fn colours(fg: vt100::Color, bg: vt100::Color, a: Attrs) -> (Color, Option<Color>) {
    // Bold brightens the eight basic colours, as consoles do.
    let fg = match fg {
        vt100::Color::Idx(n) if a.bold && n < 8 => vt100::Color::Idx(n + 8),
        c => c,
    };
    let mut text = colour(fg, FG);
    let mut back = (bg != vt100::Color::Default).then(|| colour(bg, SCREEN_BG));
    if a.inverse {
        let under = back.unwrap_or(SCREEN_BG);
        back = Some(text);
        text = under;
    }
    if a.dim {
        text = Color::lerp(text, back.unwrap_or(SCREEN_BG), 0.4);
    }
    (text, back)
}

// ---------------------------------------------------------------- the screen

/// Characters the mono font draws exactly one cell wide, so they can be drawn
/// a run at a time. Anything else is placed cell by cell.
fn runs_well(c: char) -> bool {
    matches!(u32::from(c), 0x20..=0x7e | 0xa0..=0x24f | 0x370..=0x52f | 0x2010..=0x2027 | 0x2190..=0x2193 | 0x2500..=0x257f)
}

/// The block elements, drawn as rectangles so neighbours meet without seams:
/// (left, top, width, height) as parts of the cell.
fn block(c: char) -> Option<(f32, f32, f32, f32)> {
    Some(match u32::from(c) {
        0x2580 => (0.0, 0.0, 1.0, 0.5),
        n @ 0x2581..=0x2588 => {
            let h = (n - 0x2580) as f32 / 8.0;
            (0.0, 1.0 - h, 1.0, h)
        }
        n @ 0x2589..=0x258f => (0.0, 0.0, (0x2590 - n) as f32 / 8.0, 1.0),
        0x2590 => (0.5, 0.0, 0.5, 1.0),
        _ => return None,
    })
}

#[derive(Clone, Copy)]
struct Grid {
    origin: Point,
    cw: f32,
    ch: f32,
    rows: u16,
    cols: u16,
    scale: f32,
}

impl Grid {
    /// Cell edges land on device pixels, so backgrounds leave no hairlines.
    fn x(&self, col: u16) -> f32 {
        ((self.origin.x + f32::from(col) * self.cw) * self.scale).round() / self.scale
    }

    fn y(&self, row: u16) -> f32 {
        ((self.origin.y + f32::from(row) * self.ch) * self.scale).round() / self.scale
    }

    fn rect(&self, row: u16, col: u16, n: u16) -> Rect {
        let (x, y) = (self.x(col), self.y(row));
        Rect::new(x, y, self.x(col + n) - x, self.y(row + 1) - y)
    }

    fn cell_at(&self, p: Point) -> (u16, u16) {
        let at = |v: f32, step: f32, n: u16| ((v / step).floor().max(0.0) as u16).min(n.saturating_sub(1));
        (at(p.y - self.origin.y, self.ch, self.rows), at(p.x - self.origin.x, self.cw, self.cols))
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Look {
    fg: Color,
    bold: bool,
    underline: bool,
}

fn style(look: Look) -> TextStyle {
    TextStyle::new(FONT).mono().color(look.fg).weight(if look.bold { Weight::Bold } else { Weight::Regular })
}

fn flush(c: &mut Canvas, g: &Grid, row: u16, run: &mut Option<(u16, u16, String, Look)>) {
    let Some((col, n, text, look)) = run.take() else { return };
    let r = g.rect(row, col, n);
    if look.underline {
        c.fill_rect(Rect::new(r.x, r.bottom() - 2.0, r.w, 1.0), look.fg);
    }
    if !text.trim().is_empty() {
        // Extra width, so rounding never makes the run end in an ellipsis.
        c.text(&text, Rect::new(r.x, r.y, r.w + 4.0 * g.cw, r.h), &style(look));
    }
}

/// One character in its own cell (two for wide ones).
fn glyph(c: &mut Canvas, g: &Grid, row: u16, col: u16, wide: bool, text: &str, look: Look) {
    let r = g.rect(row, col, if wide { 2 } else { 1 });
    let first = text.chars().next().unwrap_or(' ');
    if let Some((x, y, w, h)) = block(first) {
        c.fill_rect(Rect::new(r.x + x * r.w, r.y + y * r.h, w * r.w, h * r.h), look.fg);
    } else {
        c.text(text, Rect::new(r.x, r.y, r.w + 3.0 * g.cw, r.h), &style(look));
    }
}

fn draw_screen(canvas: &mut Canvas, g: &Grid, screen: &vt100::Screen, selection: Option<((u16, u16), (u16, u16))>, cursor: Option<bool>) {
    let (rows, cols) = screen.size();
    let (rows, cols) = (rows.min(g.rows), cols.min(g.cols));
    for row in 0..rows {
        // Backgrounds first, so a wide glyph isn't painted over.
        let mut back: Option<(u16, u16, Color)> = None;
        for col in 0..=cols {
            let bg = (col < cols).then(|| screen.cell(row, col)).flatten().and_then(|c| {
                let a = Attrs { bold: c.bold(), dim: c.dim(), inverse: c.inverse() };
                colours(c.fgcolor(), c.bgcolor(), a).1
            });
            match (&mut back, bg) {
                (Some((_, n, c)), Some(b)) if *c == b => *n += 1,
                _ => {
                    if let Some((start, n, c)) = back.take() {
                        canvas.fill_rect(g.rect(row, start, n), c);
                    }
                    back = bg.map(|b| (col, 1, b));
                }
            }
        }
        if let Some((from, to)) = selection {
            if (from.0..=to.0).contains(&row) {
                let a = if row == from.0 { from.1 } else { 0 };
                let b = if row == to.0 { to.1 + 1 } else { cols };
                if b.min(cols) > a {
                    canvas.fill_rect(g.rect(row, a, b.min(cols) - a), palette::BLUE.with_alpha(0.45));
                }
            }
        }
        let mut run: Option<(u16, u16, String, Look)> = None;
        for col in 0..cols {
            let Some(cell) = screen.cell(row, col) else { continue };
            if cell.is_wide_continuation() {
                continue;
            }
            let a = Attrs { bold: cell.bold(), dim: cell.dim(), inverse: cell.inverse() };
            let look = Look { fg: colours(cell.fgcolor(), cell.bgcolor(), a).0, bold: cell.bold(), underline: cell.underline() };
            let text = if cell.has_contents() { cell.contents() } else { " " };
            let simple = !cell.is_wide() && text.chars().all(runs_well);
            if !simple {
                flush(canvas, g, row, &mut run);
                glyph(canvas, g, row, col, cell.is_wide(), text, look);
                continue;
            }
            match &mut run {
                Some((_, n, s, l)) if *l == look => {
                    *n += 1;
                    s.push_str(text);
                }
                _ => {
                    flush(canvas, g, row, &mut run);
                    run = Some((col, 1, text.to_string(), look));
                }
            }
        }
        flush(canvas, g, row, &mut run);
    }
    if let Some(focused) = cursor {
        let (row, col) = screen.cursor_position();
        if row < rows && col < cols && !screen.hide_cursor() && screen.scrollback() == 0 {
            let cell = screen.cell(row, col);
            let wide = cell.is_some_and(|c| c.is_wide());
            let r = g.rect(row, col, if wide { 2 } else { 1 });
            if focused {
                canvas.fill_rect(r, FG);
                if let Some(c) = cell.filter(|c| c.has_contents()) {
                    glyph(canvas, g, row, col, wide, c.contents(), Look { fg: SCREEN_BG, bold: c.bold(), underline: false });
                }
            } else {
                canvas.stroke_rrect(r, 1.0, Color::white(0.5), 1.0);
            }
        }
    }
}

// ---------------------------------------------------------------- the page

fn focus(ui: &mut Ui) {
    ui.focus_text(wid(VIEW_ID), 0);
}

pub fn draw(ui: &mut Ui, st: &mut AppState, area: Rect) {
    let now = ui.now;
    // Opened by its tab: ready to type in.
    if !ui.preview && std::mem::take(&mut st.ui.focus_terminal) {
        focus(ui);
    }
    if NOTE.get().is_some_and(|n| now >= n.1) {
        NOTE.set(None);
    }
    if CONFIRM.get().is_some_and(|t| now >= t) {
        CONFIRM.set(None);
    }
    if CLAUDE.get().is_some_and(|t| now >= t) {
        CLAUDE.set(None);
    }
    let (view, bar) = area.split_top((area.h - PILL_REGULAR - BAR_GAP).max(0.0));
    let bar = Rect::new(bar.x, bar.bottom() - PILL_REGULAR, bar.w, PILL_REGULAR);

    let probe = TextStyle::new(FONT).mono();
    let (w20, line) = ui.c.measure("MMMMMMMMMMMMMMMMMMMM", &probe, 10_000.0);
    let (cw, ch) = ((w20 / 20.0).max(1.0), line.max(FONT));
    let cols = (((view.w - 2.0 * PAD) / cw).floor() as u16).max(20);
    let rows = (((view.h - 2.0 * PAD) / ch).floor() as u16).max(5);
    // Only glimpsed beside a swiping finger: no shell for that.
    if ui.preview {
        return;
    }
    term::ensure_started(rows, cols, now);
    let g = Grid { origin: Point::new(view.x + PAD, view.y + PAD), cw, ch, rows, cols, scale: ui.c.scale() };

    // Mouse first, so this frame already shows its effect.
    let id = wid(VIEW_ID);
    let resp = ui.interact(id, view, CursorKind::Text);
    ui.draggable(id);
    if resp.pressed && ui.input.just_pressed {
        term::clear_selection();
    }
    let dragged_to = ui.input.released.filter(|r| r.0 == id).map(|r| r.1).or(if resp.pressed { ui.input.mouse } else { None });
    if let (Some(a), Some(b)) = (ui.input.press_pos, dragged_to) {
        let (from, to) = (g.cell_at(a), g.cell_at(b));
        if from != to {
            term::select(from, to);
        }
    }
    if resp.clicked {
        focus(ui);
    }
    let notches = ui.wheel_in(view);
    if notches != 0.0 {
        let total = WHEEL.get() + notches;
        WHEEL.set(total.fract());
        if total.trunc() != 0.0 {
            let cell = ui.input.mouse.map_or((0, 0), |p| g.cell_at(p));
            term::wheel(total.trunc(), cell);
        }
    }

    let focused = ui.input.focused == Some(id);
    let selection = term::selection().map(|s| s.ordered());
    let exit = term::exit_code();
    let mut scrolled = 0;
    // Program colours are shown as they are, whatever the theme.
    ui.c.unthemed(|c| {
        c.fill_rrect(view, 10.0, SCREEN_BG);
        if focused {
            c.stroke_rrect(view, 10.0, Color::white(0.28), 1.0);
        }
        c.clip(view);
        term::with_screen(|screen| {
            scrolled = screen.scrollback();
            draw_screen(c, &g, screen, selection, exit.is_none().then_some(focused));
        });
        c.unclip();
    });
    // A line over the bottom of the screen: what happened, or where we are.
    let message = if let Some((note, _)) = term::input_note(now) {
        Some(note)
    } else if let Some(e) = term::error() {
        Some(format!("{e}  ·  Enter or Restart tries again"))
    } else if let Some(code) = exit {
        Some(format!("The shell ended (code {code})  ·  Enter or Restart starts a new one"))
    } else if let Some((note, _)) = NOTE.get() {
        Some(note.to_string())
    } else if scrolled > 0 {
        Some(format!("{scrolled} lines back  ·  type to return"))
    } else {
        None
    };
    if let Some(m) = message {
        let st = TextStyle::new(ts::FOOTNOTE).weight(Weight::Semibold).center();
        let w = (ui.c.measure(&m, &st, view.w).0 + 24.0).min(view.w - 2.0 * PAD);
        let r = Rect::new(view.center().x - w / 2.0, view.bottom() - 30.0, w, 24.0);
        ui.c.fill_rrect(r, 12.0, Color::hex(0x2C2C2E));
        ui.c.text(&m, r, &st);
    }

    draw_bar(ui, bar, exit.is_some() || term::error().is_some());
}

/// A pill at the left edge of `bar` (from `x` on); true when clicked.
fn button(ui: &mut Ui, bar: Rect, x: &mut f32, key: &str, label: &str, look: PillStyle) -> bool {
    let w = ui.pill_width(label, false, false).max(40.0);
    let r = Rect::new(*x, bar.y, w, bar.h);
    *x += w + GAP;
    ui.pill(wid(key), r, label, None, look).clicked
}

fn draw_bar(ui: &mut Ui, bar: Rect, ended: bool) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_ESCAPE, VK_RETURN, VK_TAB, VK_UP};
    let now = ui.now;
    let mut used = false;
    let mut x = bar.x;
    let asked = CLAUDE.get().is_some();
    let (label, look) = if asked { ("End shell for Claude?", PillStyle::Primary(palette::RED)) } else { ("Claude", PillStyle::Primary(palette::ORANGE)) };
    if button(ui, bar, &mut x, "terminal.claude", label, look) {
        used = true;
        CLAUDE.set(None);
        match term::run_claude(asked) {
            Ok(true) => {}
            Ok(false) => CLAUDE.set(Some(now + CONFIRM_S)),
            Err(why) => NOTE.set(Some((why, now + NOTE_S))),
        }
    }
    let confirming = CONFIRM.get().is_some();
    let label = if ended { "Restart" } else if confirming { "End shell?" } else { "New" };
    let look = if confirming && !ended { PillStyle::Primary(palette::RED) } else { PillStyle::Neutral };
    if button(ui, bar, &mut x, "terminal.new", label, look) {
        used = true;
        if ended || confirming {
            CONFIRM.set(None);
            term::restart();
        } else {
            CONFIRM.set(Some(now + CONFIRM_S));
        }
    }
    if button(ui, bar, &mut x, "terminal.ctrlc", "Ctrl+C", PillStyle::Utility) {
        used = true;
        // Always the interrupt: copying has its own button.
        term::tap(u16::from(b'C'), true);
    }
    if button(ui, bar, &mut x, "terminal.copy", "Copy", PillStyle::Utility) {
        used = true;
        term::copy();
    }
    if button(ui, bar, &mut x, "terminal.paste", "Paste", PillStyle::Utility) {
        used = true;
        term::paste();
    }
    // The keys a finger needs, from the right.
    let keys = [("terminal.esc", "Esc", VK_ESCAPE), ("terminal.tab", "Tab", VK_TAB), ("terminal.up", "↑", VK_UP), ("terminal.down", "↓", VK_DOWN), ("terminal.enter", "Enter", VK_RETURN)];
    let widths: Vec<f32> = keys.iter().map(|k| ui.pill_width(k.1, false, false).max(40.0)).collect();
    let mut x = bar.right() - widths.iter().sum::<f32>() - GAP * (keys.len() - 1) as f32;
    for (key, label, vk) in keys {
        if button(ui, bar, &mut x, key, label, PillStyle::Neutral) {
            used = true;
            if vk == VK_RETURN && ended {
                term::restart();
            } else {
                term::tap(vk.0, false);
            }
        }
    }
    // Pressing a button let go of the keyboard: take it back.
    if used {
        focus(ui);
        ui.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vt100::Color as C;

    #[test]
    fn the_256_colour_table() {
        assert_eq!(indexed(1), Color::hex(ANSI[1]));
        assert_eq!(indexed(16), Color::hex(0x000000));
        assert_eq!(indexed(196), Color::hex(0xFF0000));
        assert_eq!(indexed(67), Color::hex(0x5F87AF));
        assert_eq!(indexed(231), Color::hex(0xFFFFFF));
        assert_eq!(indexed(232), Color::hex(0x080808));
        assert_eq!(indexed(255), Color::hex(0xEEEEEE));
        assert_eq!(colour(C::Rgb(1, 2, 3), FG), Color::hex(0x010203));
        assert_eq!(colour(C::Default, FG), FG);
    }

    #[test]
    fn bold_dim_and_inverse() {
        let plain = Attrs::default();
        assert_eq!(colours(C::Default, C::Default, plain), (FG, None));
        assert_eq!(colours(C::Idx(1), C::Default, Attrs { bold: true, ..plain }).0, indexed(9));
        assert_eq!(colours(C::Default, C::Default, Attrs { inverse: true, ..plain }), (SCREEN_BG, Some(FG)));
        assert_eq!(colours(C::Default, C::Default, Attrs { dim: true, ..plain }).0, Color::lerp(FG, SCREEN_BG, 0.4));
    }

    #[test]
    fn blocks_and_runs() {
        assert!(runs_well('Ж') && runs_well('│') && !runs_well('世') && !runs_well('⏺'));
        assert_eq!(block('█'), Some((0.0, 0.0, 1.0, 1.0)));
        assert_eq!(block('▌'), Some((0.0, 0.0, 0.5, 1.0)));
        assert_eq!(block('▄'), Some((0.0, 0.5, 1.0, 0.5)));
        assert_eq!(block('a'), None);
    }
}

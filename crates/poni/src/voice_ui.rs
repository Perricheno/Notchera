//! Dictation as the island shows it: what the app keeps of it, and the closed
//! island's card (the level meter with the words as they come, then the
//! result with Undo and Copy). The Voice page is `pages::voice`; the work is
//! `services::voice`, driven by `app_voice.rs`.

use crate::commands::{Command, VoiceCmd};
use crate::gfx::{TextStyle, Weight};
use crate::icons::Icon;
use crate::island::Geom;
use crate::state::AppState;
use crate::ui::{wid, PillStyle, Ui, PILL_GAP, PILL_SMALL};
use poni_core::geom::{palette, Color, Point, Rect};
use poni_core::voice::{Chord, History};

const W: f32 = 440.0;
const H: f32 = 46.0;
const DONE_H: f32 = 58.0;
/// The level meter's bars, each a moment of the last second or so.
pub const BARS: usize = 12;
const BAR_W: f32 = 3.0;
const BAR_GAP: f32 = 2.0;
/// "Copied" shows this long.
pub const COPIED_S: f64 = 2.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    /// Nothing on the island.
    #[default]
    Idle,
    Listening,
    Finishing,
    Done,
    Failed,
}

/// A language pack being fetched.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum PackGet {
    #[default]
    None,
    Getting(f32),
    Failed(String),
}

#[derive(Default)]
pub struct VoiceState {
    pub phase: Phase,
    pub levels: [f32; BARS],
    /// The words so far, or the result.
    pub text: String,
    /// When listening began, and how long it lasted once over.
    pub since: f64,
    pub length: Option<f64>,
    /// How far through a file.
    pub progress: Option<f32>,
    /// Why it failed, or wasn't typed.
    pub note: String,
    /// Typed where the person was, so Undo makes sense.
    pub typed: bool,
    pub from_file: bool,
    /// Put on the clipboard ("Type it for me" off).
    pub on_clipboard: bool,
    pub copied_at: Option<f64>,
    /// The card goes away then.
    pub card_until: f64,
    pub history: History,
    /// The history's page shown on the Voice page.
    pub history_at: usize,
    /// (Windows' id, name); filled when the Voice page opens.
    pub mics: Vec<(String, String)>,
    /// The shortcut in use.
    pub key: Option<Chord>,
    /// The person's shortcut (or every one tried) is another app's.
    pub key_taken: bool,
    /// The page waits for a shortcut to be pressed; why the last press
    /// wasn't taken.
    pub capturing: bool,
    pub capture_note: Option<&'static str>,
    /// `notchera-voice.exe` isn't beside the app.
    pub no_helper: bool,
    /// The chosen pack is on this PC.
    pub pack_ready: bool,
    pub pack: PackGet,
}

impl VoiceState {
    pub fn busy(&self) -> bool {
        matches!(self.phase, Phase::Listening | Phase::Finishing)
    }

    pub fn level(&mut self, level: f32) {
        self.levels.rotate_left(1);
        self.levels[BARS - 1] = level;
    }

    pub fn elapsed(&self, now: f64) -> f64 {
        self.length.unwrap_or((now - self.since).max(0.0))
    }

    pub fn copied(&self, now: f64) -> bool {
        self.copied_at.is_some_and(|t| now - t < COPIED_S)
    }
}

pub fn clock(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

pub fn geom(st: &AppState) -> Geom {
    let h = if matches!(st.voice.phase, Phase::Done | Phase::Failed) { DONE_H } else { H };
    Geom::new(W, h, if crate::pill::on(st.settings.theme) { h / 2.0 } else { 22.0 })
}

/// The end of `text` that fits in `width`, led by an ellipsis when cut.
fn tail(ui: &mut Ui, text: &str, style: &TextStyle, width: f32) -> String {
    let mut fits = |s: &str| ui.c.measure(s, style, 4000.0).0 <= width;
    if fits(text) {
        return text.to_string();
    }
    // The words' starts; the earliest from which the rest fits.
    let starts: Vec<usize> = text.match_indices(' ').map(|(i, _)| i + 1).collect();
    let (mut lo, mut hi) = (0, starts.len());
    while lo < hi {
        let mid = (lo + hi) / 2;
        if fits(&format!("\u{2026} {}", &text[starts[mid]..])) {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    match starts.get(lo) {
        Some(&at) => format!("\u{2026} {}", &text[at..]),
        // One word wider than the card: its end.
        None => {
            let mut chars: Vec<char> = text.chars().collect();
            while chars.len() > 1 && !fits(&format!("\u{2026}{}", chars.iter().collect::<String>())) {
                chars.remove(0);
            }
            format!("\u{2026}{}", chars.iter().collect::<String>())
        }
    }
}

fn meter(ui: &mut Ui, st: &AppState, x: f32, cy: f32) -> f32 {
    for (i, &level) in st.voice.levels.iter().enumerate() {
        let h = 3.0 + level.clamp(0.0, 1.0) * 19.0;
        let color = if st.voice.phase == Phase::Listening { st.accent } else { Color::white(0.25) };
        ui.c.fill_rrect(Rect::new(x + i as f32 * (BAR_W + BAR_GAP), cy - h / 2.0, BAR_W, h), BAR_W / 2.0, color);
    }
    x + BARS as f32 * (BAR_W + BAR_GAP)
}

/// A small button against `right`; returns (clicked, its left edge).
fn button(ui: &mut Ui, id: &str, label: &str, right: f32, cy: f32, style: PillStyle) -> (bool, f32) {
    let w = ui.pill_width(label, false, true);
    let r = Rect::new(right - w, cy - PILL_SMALL / 2.0, w, PILL_SMALL);
    (ui.pill(wid(id), r, label, None, style).clicked, r.x)
}

/// The ids of the card's buttons: the app acts on them at mouse-down, so the
/// island neither opens nor moves under them.
pub const BUTTONS: [&str; 4] = ["voice.stop", "voice.undo", "voice.copy", "voice.dismiss"];

pub fn draw(ui: &mut Ui, st: &mut AppState, body: Rect) {
    let cy = body.center().y;
    let inset = if crate::pill::on(st.settings.theme) { 20.0 } else { 16.0 };
    let (left, right) = (body.x + inset, body.right() - inset);
    let dim = TextStyle::body().color(palette::TEXT_DIM);
    let text = TextStyle::body();
    match st.voice.phase {
        Phase::Idle => {}
        Phase::Listening | Phase::Finishing => {
            let listening = st.voice.phase == Phase::Listening;
            let x = meter(ui, st, left, cy) + 10.0;
            let end = if listening {
                // The square stops it: a finger needs no key.
                let r = Rect::from_center(Point::new(right - 12.0, cy), 26.0, 26.0);
                let resp = ui.button(wid("voice.stop"), r);
                ui.c.fill_circle(r.center(), 13.0, if resp.hovered { palette::RED } else { palette::RED.with_alpha(0.85) });
                ui.c.fill_rrect(Rect::from_center(r.center(), 9.0, 9.0), 2.0, Color::white(1.0));
                r.x - 10.0
            } else {
                right
            };
            let time = match st.voice.progress {
                Some(p) => format!("{:.0}%", p * 100.0),
                None => clock(st.voice.elapsed(st.now)),
            };
            let tw = 40.0;
            ui.c.text(&time, Rect::new(end - tw, body.y, tw, body.h), &dim.tabular().right());
            let width = (end - tw - 10.0 - x).max(0.0);
            let area = Rect::new(x, body.y, width, body.h);
            if st.voice.text.is_empty() {
                let hint = if listening { "Listening\u{2026}  Esc cancels" } else { "Finishing\u{2026}" };
                ui.c.text(hint, area, &dim);
            } else {
                let style = if listening { text } else { dim };
                let shown = tail(ui, &st.voice.text, &style, width - 1.0);
                ui.c.text(&shown, area, &style);
            }
        }
        Phase::Done | Phase::Failed => {
            let failed = st.voice.phase == Phase::Failed;
            let warn = failed || !st.voice.note.is_empty();
            let disc = Point::new(left + 13.0, cy);
            let tint = if warn { palette::ORANGE } else { palette::GREEN };
            ui.c.fill_circle(disc, 13.0, tint.with_alpha(0.22));
            ui.c.icon(if warn { Icon::Dictation } else { Icon::Check }, Rect::from_center(disc, 15.0, 15.0), tint);
            let mut end = right;
            let has_text = !st.voice.text.is_empty();
            if has_text {
                let label = if st.voice.copied(st.now) { "Copied" } else { "Copy" };
                let (clicked, x) = button(ui, "voice.copy", label, end, cy, PillStyle::Neutral);
                if clicked {
                    st.cmd(Command::Voice(VoiceCmd::Copy));
                }
                end = x - PILL_GAP;
            }
            if st.voice.typed {
                let (clicked, x) = button(ui, "voice.undo", "Undo", end, cy, PillStyle::Utility);
                if clicked {
                    st.cmd(Command::Voice(VoiceCmd::Undo));
                }
                end = x - PILL_GAP;
            }
            if !has_text {
                let (clicked, x) = button(ui, "voice.dismiss", "OK", end, cy, PillStyle::Utility);
                if clicked {
                    st.cmd(Command::Voice(VoiceCmd::Dismiss));
                }
                end = x - PILL_GAP;
            }
            let x = disc.x + 22.0;
            let width = (end - 4.0 - x).max(0.0);
            let title: &str = if !st.voice.note.is_empty() {
                &st.voice.note
            } else if st.voice.typed {
                "Typed"
            } else if st.voice.from_file {
                "Transcribed"
            } else if st.voice.on_clipboard {
                "On the clipboard"
            } else {
                "Ready to copy"
            };
            let head = TextStyle::footnote().weight(Weight::Semibold).color(if warn { palette::ORANGE } else { palette::TEXT_DIM });
            if has_text {
                ui.c.text(title, Rect::new(x, cy - 19.0, width, 18.0), &head);
                let title = st.voice.text.clone();
                ui.c.text(&title, Rect::new(x, cy + 1.0, width, 18.0), &text);
            } else {
                // A reason alone may take two lines.
                ui.c.text(title, Rect::new(x, body.y + 6.0, width, body.h - 12.0), &head.wrap());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_and_the_meter() {
        assert_eq!((clock(0.0), clock(7.9), clock(65.0)), ("0:00".into(), "0:07".into(), "1:05".into()));
        let mut v = VoiceState::default();
        v.level(0.5);
        v.level(1.0);
        assert_eq!(&v.levels[BARS - 2..], [0.5, 1.0]);
        v.since = 10.0;
        assert_eq!(v.elapsed(13.0), 3.0);
        v.length = Some(2.0);
        assert_eq!(v.elapsed(99.0), 2.0);
    }
}

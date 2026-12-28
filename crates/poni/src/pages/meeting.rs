//! Meeting page, the Meeting recorder add-on's (off until switched on;
//! Windows): one click records the microphone and the PC's own sound
//! together, so a call in Meet, Zoom or Teams is taken down with no bot
//! joining it. Stop saves it as a WAV file on this PC (`services::meeting`).
//! Nothing is sent anywhere.
//!
//! The page only draws and asks (`Command::Meeting`). It repaints while a
//! recording runs, and rests otherwise.

use crate::commands::{Command, MeetingCmd};
use crate::gfx::{TextStyle, Weight};
use crate::icons::Icon;
use crate::state::AppState;
use crate::ui::{wid, PillStyle, Ui, PILL_GAP, PILL_REGULAR, PILL_SMALL};
use poni_core::geom::{palette, Color, Point, Rect};
use poni_core::meeting::fmt_length;

/// Focus's height, so this page never makes the window grow.
const HEIGHT: f32 = 144.0;
/// The level bars' height and their label column.
const BAR_H: f32 = 6.0;
const LABEL_W: f32 = 96.0;

pub fn height(_st: &AppState) -> f32 {
    HEIGHT
}

/// While it records, the time and the levels move.
pub fn next_wake(st: &AppState) -> Option<f64> {
    st.meeting.since.map(|_| st.now + 0.1)
}

pub fn draw(ui: &mut Ui, st: &mut AppState, area: Rect) {
    let line = Rect::new(area.x, area.y + 2.0, area.w, 20.0);
    let note = TextStyle::footnote().color(palette::TEXT_DIM);
    if st.meeting.since.is_some() {
        let c = Point::new(area.x + 6.0, line.center().y);
        ui.c.fill_circle(c, 5.0, palette::RED);
        let time = fmt_length(st.meeting.elapsed(st.now));
        ui.c.text(&time, Rect::new(area.x + 20.0, line.y, area.w - 20.0, line.h), &TextStyle::value().tabular());
        let (mic, pc) = st.meeting.levels.get();
        for (i, (label, on, level)) in [("Microphone", st.meeting.mic, mic), ("This PC's sound", st.meeting.pc, pc)].into_iter().enumerate() {
            let row = Rect::new(area.x, area.y + 34.0 + i as f32 * 22.0, area.w, 18.0);
            ui.c.text(label, Rect::new(row.x, row.y, LABEL_W, row.h), &note);
            let bar = Rect::new(row.x + LABEL_W, row.center().y - BAR_H / 2.0, (row.w - LABEL_W).max(0.0), BAR_H);
            ui.c.fill_rrect(bar, BAR_H / 2.0, Color::white(0.14));
            // Speech peaks well under full scale: a square root makes it readable.
            let w = bar.w * level.clamp(0.0, 1.0).sqrt();
            if on && w > 0.0 {
                ui.c.fill_rrect(Rect::new(bar.x, bar.y, w.max(BAR_H), bar.h), BAR_H / 2.0, st.accent);
            }
        }
        let b = button_row(ui, area, "Stop and save", false);
        if ui.pill(wid("meeting.stop"), b, "Stop and save", None, PillStyle::Primary(palette::RED)).clicked {
            st.cmd(Command::Meeting(MeetingCmd::Stop));
        }
        return;
    }

    let (title, sub) = match (&st.meeting.error, &st.meeting.saved) {
        (Some(e), _) => ("Not recording", e.to_string()),
        (None, Some(s)) => ("Saved", format!("{} \u{b7} {}", fmt_length(s.secs), s.name())),
        (None, None) => ("Record a meeting", "Your microphone and this PC's sound, saved on this PC.".to_string()),
    };
    ui.c.text(title, line, &TextStyle::headline().weight(Weight::Semibold));
    ui.c.text(&sub, Rect::new(area.x, area.y + 26.0, area.w, 18.0), &note);
    let b = button_row(ui, area, "Record", true);
    if ui.pill(wid("meeting.record"), b, "Record", Some(Icon::Mic), PillStyle::Primary(st.accent)).clicked {
        st.cmd(Command::Meeting(MeetingCmd::Start));
    }
    let mut x = b.right() + PILL_GAP;
    let saved = st.meeting.saved.clone();
    for (id, label, cmd) in [("meeting.play", "Play", saved.as_ref().map(|_| MeetingCmd::Open)), ("meeting.folder", "Recordings folder", Some(MeetingCmd::Folder))] {
        let Some(cmd) = cmd else { continue };
        let w = ui.pill_width(label, false, true);
        let r = Rect::new(x, b.center().y - PILL_SMALL / 2.0, w, PILL_SMALL);
        if ui.pill(wid(id), r, label, None, PillStyle::Utility).clicked {
            st.cmd(Command::Meeting(cmd));
        }
        x = r.right() + PILL_GAP;
    }
}

/// The page's main button, along its foot.
fn button_row(ui: &mut Ui, area: Rect, label: &str, icon: bool) -> Rect {
    let w = ui.pill_width(label, icon, false).max(124.0);
    Rect::new(area.x, area.y + HEIGHT - PILL_REGULAR - 8.0, w, PILL_REGULAR)
}
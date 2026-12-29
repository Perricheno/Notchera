//! Settings' Calendar section and what it shows (`AppState::calendars`):
//! calendars read from a pasted link, with no account anywhere. Drawing only;
//! the links, the fetching and the timing are `app_calendars.rs`'s.
//!
//! [`Calendars::events`] is what the calendars hold for the Today page.

use crate::commands::Command;
use crate::gfx::{TextStyle, Weight};
use crate::state::AppState;
use crate::ui::{wid, wid_n, Input, PillStyle, Ui, PILL_GAP, PILL_SMALL};
use poni_core::agenda::Event;
use poni_core::geom::{palette, Color, Rect};
/// A calendar's colour.
pub const COLOURS: [Color; 8] = [Color::hex(0x0A84FF), Color::hex(0x30D158), Color::hex(0xFF9F0A), Color::hex(0xFF453A), Color::hex(0xBF5AF2), Color::hex(0xFF375F), Color::hex(0x64D2FF), Color::hex(0xFFD60A)];

const GOOGLE_HELP: &str = "https://support.google.com/calendar/answer/37648";
const ICLOUD_HELP: &str = "https://support.apple.com/guide/icloud/mm6b1a9479/icloud";
const OUTLOOK_HELP: &str = "https://support.microsoft.com/office/7ecef8ae-139c-40d9-bae2-a23977ee58d5";

/// What the section's buttons ask for.
#[derive(Clone, Debug, PartialEq)]
pub enum CalendarCmd {
    /// Add the calendar whose link is on the clipboard.
    Paste,
    Remove(u32),
    Refresh,
    Rename(u32, String),
    Recolour(u32),
    /// The calendar page shows the month whose grid starts on this day.
    Show(i64),
    /// An event's details, to the clipboard.
    Copy(String),
}
pub struct CalRow {
    pub id: u32,
    pub name: String,
    pub colour: u8,
    /// The link with everything but the site hidden.
    pub masked: String,
    /// When it was last read (unix seconds).
    pub updated: Option<i64>,
    pub error: Option<String>,
    pub busy: bool,
    /// Events in the days shown.
    pub events: usize,
}

#[derive(Default)]
pub struct Calendars {
    pub rows: Vec<CalRow>,
    /// What the last press said.
    pub note: Option<String>,
    /// Every calendar's events for the days read, by start.
    pub events: Vec<Event>,
    /// The first day of the month grid last shown (days since 1970-01-01).
    pub view: Option<i64>,
}
pub(crate) fn ago(now: i64, then: i64) -> String {
    match (now - then).max(0) / 60 {
        0 => "just now".into(),
        m @ 1..=59 => format!("{m} min ago"),
        m @ 60..=1439 => format!("{} h ago", m / 60),
        m => format!("{} days ago", m / 1440),
    }
}

// ---------------------------------------------------------------- drawing

const PAD: f32 = 14.0;
const LINE: f32 = 17.0;
pub(crate) const GAP: f32 = 12.0;

/// Where a section draws: a column of cards inside the scrolled `view`.
pub(crate) struct Col<'a, 'u, 'g> {
    pub(crate) ui: &'a mut Ui<'u, 'g>,
    pub(crate) view: Rect,
    pub(crate) card: Color,
    pub(crate) x: f32,
    pub(crate) w: f32,
    pub(crate) y: f32,
}

impl Col<'_, '_, '_> {
    pub(crate) fn seen(&self, r: Rect) -> bool {
        r.y >= self.view.y - 0.5 && r.bottom() <= self.view.bottom() + 0.5
    }

    /// A card `h` tall; returns its inside.
    pub(crate) fn card(&mut self, h: f32) -> Rect {
        let r = Rect::new(self.x, self.y, self.w, h);
        let fill = self.card;
        self.ui.c.unthemed(|c| c.fill_rrect(r, 10.0, fill));
        self.y += h + GAP;
        r.inset(PAD, 12.0)
    }

    /// A button that takes clicks only while wholly on screen.
    pub(crate) fn button(&mut self, id: u64, x: f32, y: f32, label: &str, style: PillStyle) -> (bool, f32) {
        let w = self.ui.pill_width(label, false, true);
        let r = Rect::new(x, y, w, PILL_SMALL);
        let clicked = if self.seen(r) {
            self.ui.pill(id, r, label, None, style).clicked
        } else {
            let mut none = Input::default();
            let mut hits = Vec::new();
            Ui::new(&mut *self.ui.c, &mut none, &mut hits, 0.0).pill(0, r, label, None, style);
            false
        };
        (clicked, w)
    }

    pub(crate) fn head(&mut self, text: &str, r: Rect) {
        self.ui.c.text(text, Rect::new(r.x, r.y, r.w, 19.0), &TextStyle::body().weight(Weight::Semibold));
    }

    pub(crate) fn line(&mut self, text: &str, x: f32, y: f32, w: f32, color: Color) {
        self.ui.c.text(text, Rect::new(x, y, w, LINE), &TextStyle::footnote().color(color));
    }

    pub(crate) fn lines(&mut self, lines: &[&str], x: f32, y: f32, w: f32, color: Color) {
        for (i, t) in lines.iter().enumerate() {
            self.line(t, x, y + i as f32 * LINE, w, color);
        }
    }
}

struct HowTo {
    title: &'static str,
    help: &'static str,
    steps: &'static [&'static str],
}

const HOW_TO: [HowTo; 3] = [
    HowTo {
        title: "Google Calendar",
        help: GOOGLE_HELP,
        steps: &[
            "On a computer: calendar.google.com, then the gear, Settings.",
            "Left, under \u{201c}Settings for my calendars\u{201d}, pick the calendar.",
            "Integrate calendar \u{2192} copy \u{201c}Secret address in iCal format\u{201d}.",
            "If it ever leaks, press Reset there and paste the new one here.",
        ],
    },
    HowTo {
        title: "iCloud",
        help: ICLOUD_HELP,
        steps: &[
            "icloud.com/calendar, then the \u{24d8} button by the calendar.",
            "Turn on Public Calendar, then Copy.",
            "Anyone who has this link can read that calendar.",
        ],
    },
    HowTo {
        title: "Outlook",
        help: OUTLOOK_HELP,
        steps: &["Calendar in Outlook on the web \u{2192} Settings \u{2192} Shared calendars.", "Publish a calendar, then copy the ICS link."],
    },
];

fn how_to_h(h: &HowTo) -> f32 {
    24.0 + h.steps.len() as f32 * LINE + 24.0
}

const ADD_H: f32 = 24.0 + 2.0 * LINE + 10.0 + PILL_SMALL + 24.0;
const CAL_H: f32 = 30.0 + 4.0 + 2.0 * LINE + 24.0;

pub fn calendar_height(st: &AppState) -> f32 {
    let add = ADD_H + if st.calendars.note.is_some() { LINE + 4.0 } else { 0.0 };
    let how: f32 = HOW_TO.iter().map(|h| how_to_h(h) + GAP).sum();
    add + GAP + st.calendars.rows.len() as f32 * (CAL_H + GAP) + how - GAP
}

pub fn draw_calendar(ui: &mut Ui, st: &mut AppState, at: Rect, view: Rect, card: Color) {
    let (unix, accent) = (st.unix, st.accent);
    let mut cmds = Vec::new();
    let mut col = Col { ui, view, card, x: at.x, w: at.w, y: at.y };
    let note = st.calendars.note.clone();
    let r = col.card(ADD_H + if note.is_some() { LINE + 4.0 } else { 0.0 });
    col.head("Add a calendar", r);
    col.lines(
        &["Copy the calendar\u{2019}s ICS link (https:// or webcal://), then press Paste link.", "The link stays encrypted on this PC, which reads the calendar straight from its server."],
        r.x,
        r.y + 22.0,
        r.w,
        palette::TEXT_DIM,
    );
    let by = r.y + 22.0 + 2.0 * LINE + 10.0;
    let (paste, w) = col.button(wid("calendar.paste"), r.x, by, "Paste link", PillStyle::Primary(accent));
    if paste {
        cmds.push(CalendarCmd::Paste);
    }
    if !st.calendars.rows.is_empty() {
        let label = if st.calendars.rows.iter().any(|c| c.busy) { "Refreshing\u{2026}" } else { "Refresh now" };
        if col.button(wid("calendar.refresh"), r.x + w + PILL_GAP, by, label, PillStyle::Utility).0 {
            cmds.push(CalendarCmd::Refresh);
        }
    }
    if let Some(n) = &note {
        col.line(n, r.x, by + PILL_SMALL + 4.0, r.w, palette::ORANGE);
    }
    for cal in &mut st.calendars.rows {
        let r = col.card(CAL_H);
        let id = u64::from(cal.id);
        // The colour: a click takes the next one.
        let dot = Rect::new(r.x, r.y + 6.0, 18.0, 18.0);
        if col.seen(dot) && col.ui.button(wid_n("calendar.colour", id), dot).clicked {
            cmds.push(CalendarCmd::Recolour(cal.id));
        }
        col.ui.c.unthemed(|c| c.fill_circle(dot.center(), 7.0, COLOURS[usize::from(cal.colour) % COLOURS.len()]));
        let field = Rect::new(r.x + 26.0, r.y, (r.w - 120.0).min(260.0), 30.0);
        if col.seen(field) {
            if col.ui.text_input(wid_n("calendar.name", id), field, &mut cal.name, "Name", 60).changed {
                cmds.push(CalendarCmd::Rename(cal.id, cal.name.clone()));
            }
        } else {
            col.ui.c.text(&cal.name, field.inset(10.0, 0.0), &TextStyle::body());
        }
        let bw = col.ui.pill_width("Remove", false, true);
        if col.button(wid_n("calendar.remove", id), r.right() - bw, r.y + 1.0, "Remove", PillStyle::Utility).0 {
            cmds.push(CalendarCmd::Remove(cal.id));
        }
        col.line(&cal.masked, r.x, r.y + 34.0, r.w, palette::TEXT_FAINT);
        let updated = cal.updated.map(|t| format!("Updated {}", ago(unix, t)));
        let (text, color) = match (&cal.error, updated) {
            (Some(e), Some(u)) => (format!("{e} {u}."), palette::ORANGE),
            (Some(e), None) => (e.clone(), palette::ORANGE),
            (None, Some(u)) => (format!("{u} \u{b7} {} in the next five weeks", if cal.events == 1 { "1 event".into() } else { format!("{} events", cal.events) }), palette::TEXT_DIM),
            (None, None) => ("Reading\u{2026}".into(), palette::TEXT_DIM),
        };
        col.line(&text, r.x, r.y + 34.0 + LINE, r.w, color);
    }
    for (i, how) in HOW_TO.iter().enumerate() {
        let r = col.card(how_to_h(how));
        col.head(how.title, r);
        let bw = col.ui.pill_width("Help page", false, true);
        if col.button(wid_n("calendar.help", i as u64), r.right() - bw, r.y - 4.0, "Help page", PillStyle::Utility).0 {
            st.cmds.push(Command::OpenUrl(how.help.into()));
        }
        col.lines(how.steps, r.x, r.y + 24.0, r.w, palette::TEXT_DIM);
    }
    st.cmds.extend(cmds.into_iter().map(Command::Calendar));
}

//! Settings' iPhone section and what it shows (`AppState::iphone`). Drawing
//! only; the receiver, the keys and the readings are `app_iphone.rs`'s.
//!
//! [`PhoneView::health`] is the iPhone's last seven days, for the Health page.

use super::calendars::{ago, Col, GAP};
use crate::commands::Command;
use crate::gfx::{TextStyle, Weight};
use crate::icons::Icon;
use crate::state::AppState;
use crate::ui::{wid, wid_n, PillStyle, Ui, PILL_GAP, PILL_SMALL};
use poni_core::geom::{palette, Color, Point, Rect};
use poni_core::health::{fmt_distance, fmt_steps, HealthSnapshot};
use poni_core::phonedrop::QrMatrix;

/// What the section's buttons ask for.
#[derive(Clone, Debug, PartialEq)]
pub enum IphoneCmd {
    /// Show a new phone's QR code.
    Connect,
    /// Put the QR code away.
    Done,
    Allow(u32),
    Forget(u32),
    Receive(bool),
    Goal(i32),
    /// The first press asks, the second deletes the readings.
    DeleteData,
}
pub struct PhoneRow {
    pub id: u32,
    pub label: String,
    pub confirmed: bool,
    pub last_seen: Option<i64>,
}

pub struct Pairing {
    pub qr: QrMatrix,
    pub url: String,
}

#[derive(Default)]
pub struct PhoneView {
    pub rows: Vec<PhoneRow>,
    pub pairing: Option<Pairing>,
    /// "192.168.1.20:53531" while the receiver runs.
    pub listening: Option<String>,
    pub error: Option<String>,
    /// Receiving is switched on (it may still be waiting for the network).
    pub enabled: bool,
    /// Level, charging, when (unix seconds).
    pub battery: Option<(u8, bool, i64)>,
    pub goal: u32,
    /// Days of readings kept.
    pub days: usize,
    /// The newest day's readings in words.
    pub latest: Option<String>,
    pub confirm_delete: bool,
    /// The last seven days, for the Health page.
    pub health: Option<HealthSnapshot>,
}

/// Today's line in the iPhone section.
pub fn summary(steps: Option<u32>, distance_m: Option<u32>, kcal: Option<u32>, exercise_min: Option<u32>, sleep_min: Option<u32>, heart: Option<u32>) -> String {
    let parts = [
        steps.map(|n| format!("{} steps", fmt_steps(n))),
        distance_m.map(fmt_distance),
        kcal.map(|n| format!("{} kcal", fmt_steps(n))),
        exercise_min.map(|n| format!("{n} min exercise")),
        sleep_min.map(|n| format!("slept {} h {} min", n / 60, n % 60)),
        heart.map(|n| format!("{n} bpm")),
    ];
    parts.into_iter().flatten().collect::<Vec<_>>().join(" \u{b7} ")
}

// ---------------------------------------------------------------- drawing

const LINE: f32 = 17.0;
const QR: f32 = 168.0;

const TOP_H: f32 = 24.0 + 3.0 * LINE + 10.0 + PILL_SMALL + 4.0 + LINE + 24.0;
const PAIR_H: f32 = QR + 24.0;
const ROW_H: f32 = 36.0 + 20.0;
const DATA_H: f32 = 24.0 + 2.0 * LINE + 10.0 + PILL_SMALL + 10.0 + LINE + 6.0 + PILL_SMALL + 24.0;

pub fn phone_height(st: &AppState) -> f32 {
    let p = &st.iphone;
    TOP_H + if p.pairing.is_some() { GAP + PAIR_H } else { 0.0 } + p.rows.len() as f32 * (GAP + ROW_H) + GAP + DATA_H
}

pub fn draw_phone(ui: &mut Ui, st: &mut AppState, at: Rect, view: Rect, card: Color) {
    let (unix, accent) = (st.unix, st.accent);
    let p = &st.iphone;
    let mut cmds = Vec::new();
    let mut col = Col { ui, view, card, x: at.x, w: at.w, y: at.y };

    let r = col.card(TOP_H);
    col.head("Your iPhone, over your own Wi-Fi", r);
    col.lines(
        &[
            "Apple\u{2019}s Shortcuts app sends Apple Health, battery and links straight to this PC.",
            "No account and no server in between. It is plain HTTP, not encrypted: someone else",
            "on the same network could read it. Use it on a network you trust.",
        ],
        r.x,
        r.y + 22.0,
        r.w,
        palette::TEXT_DIM,
    );
    let by = r.y + 22.0 + 3.0 * LINE + 10.0;
    let (connect, w) = col.button(wid("iphone.connect"), r.x, by, "Connect iPhone", PillStyle::Primary(accent));
    if connect {
        cmds.push(IphoneCmd::Connect);
    }
    if !p.rows.is_empty() {
        let (label, on) = if p.enabled { ("Stop receiving", false) } else { ("Start receiving", true) };
        if col.button(wid("iphone.receive"), r.x + w + PILL_GAP, by, label, PillStyle::Utility).0 {
            cmds.push(IphoneCmd::Receive(on));
        }
    }
    let (status, color) = match (&p.error, &p.listening) {
        (Some(e), _) => (e.clone(), palette::ORANGE),
        (None, Some(a)) => (format!("Listening on {a}"), palette::GREEN),
        (None, None) => ("Off: nothing is listening.".into(), palette::TEXT_FAINT),
    };
    col.line(&status, r.x, by + PILL_SMALL + 4.0, r.w, color);

    if let Some(pair) = &p.pairing {
        let r = col.card(PAIR_H);
        draw_qr(col.ui, &pair.qr, Rect::new(r.x, r.y, QR, QR));
        let (x, w) = (r.x + QR + 16.0, r.w - QR - 16.0);
        col.head("Scan with the iPhone\u{2019}s camera", Rect::new(x, r.y, w, 19.0));
        col.lines(
            &["The page has this PC\u{2019}s address, the phone\u{2019}s own key", "and the steps. The key is shown only now.", "Your first send must be allowed here on the PC."],
            x,
            r.y + 26.0,
            w,
            palette::TEXT_DIM,
        );
        // Two halves: the whole link is wider than the card.
        let mid = pair.url.len() / 2;
        col.lines(&[&pair.url[..mid], &pair.url[mid..]], x, r.y + 86.0, w, palette::TEXT_FAINT);
        if col.button(wid("iphone.done"), x, r.y + QR - PILL_SMALL, "Done", PillStyle::Utility).0 {
            cmds.push(IphoneCmd::Done);
        }
    }

    for row in &p.rows {
        let r = col.card(ROW_H);
        let id = u64::from(row.id);
        col.head(&row.label, r);
        let heard = match (row.confirmed, row.last_seen) {
            (false, _) => "Waiting for you to allow it".to_string(),
            (true, Some(t)) => format!("Last heard {}", ago(unix, t)),
            (true, None) => "Allowed".to_string(),
        };
        col.line(&heard, r.x, r.y + 20.0, r.w - 200.0, if row.confirmed { palette::TEXT_DIM } else { palette::ORANGE });
        let bw = col.ui.pill_width("Remove", false, true);
        let x = r.right() - bw;
        if col.button(wid_n("iphone.forget", id), x, r.y + 2.0, "Remove", PillStyle::Utility).0 {
            cmds.push(IphoneCmd::Forget(row.id));
        }
        if !row.confirmed {
            let aw = col.ui.pill_width("Allow", false, true);
            if col.button(wid_n("iphone.allow", id), x - PILL_GAP - aw, r.y + 2.0, "Allow", PillStyle::Primary(accent)).0 {
                cmds.push(IphoneCmd::Allow(row.id));
            }
        }
    }

    let r = col.card(DATA_H);
    col.head("Readings", r);
    col.line(p.latest.as_deref().unwrap_or("Nothing from the phone yet."), r.x, r.y + 22.0, r.w, palette::TEXT);
    let battery = p.battery.map_or("Battery: not sent yet.".to_string(), |(level, charging, t)| format!("Battery {level} %{} \u{b7} {}", if charging { ", charging" } else { "" }, ago(unix, t)));
    col.line(&battery, r.x, r.y + 22.0 + LINE, r.w, palette::TEXT_DIM);
    let gy = r.y + 22.0 + 2.0 * LINE + 10.0;
    col.ui.c.text("Daily step goal", Rect::new(r.x, gy, 140.0, PILL_SMALL), &TextStyle::body());
    let mut x = r.x + 140.0;
    for (i, (icon, d)) in [(Icon::Minus, -1), (Icon::Plus, 1)].into_iter().enumerate() {
        let b = Rect::new(x, gy + 1.0, 26.0, 26.0);
        col.ui.c.fill_circle(b.center(), 13.0, palette::SURFACE);
        col.ui.c.icon(icon, Rect::from_center(b.center(), 12.0, 12.0), palette::TEXT);
        if col.seen(b) && col.ui.button(wid_n("iphone.goal", i as u64), b).clicked {
            cmds.push(IphoneCmd::Goal(d));
        }
        x += 26.0;
        if i == 0 {
            col.ui.c.text(&fmt_steps(p.goal), Rect::new(x, gy, 70.0, PILL_SMALL), &TextStyle::body().weight(Weight::Semibold).tabular().center());
            x += 70.0;
        }
    }
    let ky = gy + PILL_SMALL + 10.0;
    col.line(&format!("{} of the last 90 days kept, encrypted, on this PC only.", p.days), r.x, ky, r.w, palette::TEXT_DIM);
    let label = if p.confirm_delete { "Press again to delete" } else { "Delete readings" };
    if col.button(wid("iphone.delete"), r.x, ky + LINE + 6.0, label, PillStyle::Utility).0 {
        cmds.push(IphoneCmd::DeleteData);
    }
    st.cmds.extend(cmds.into_iter().map(Command::Iphone));
}

/// Black on white with its quiet zone, whatever the theme: cameras need it.
fn draw_qr(ui: &mut Ui, qr: &QrMatrix, r: Rect) {
    let scale = ui.c.scale().max(0.5);
    let n = qr.size + 4;
    let module = ((r.w * scale) / n as f32).floor().max(1.0) / scale;
    let side = module * n as f32;
    let origin = Point::new(r.x + 2.0 * module, r.y + 2.0 * module);
    ui.c.unthemed(|c| {
        c.fill_rrect(Rect::new(r.x, r.y, side, side), 6.0, Color::white(1.0));
        for y in 0..qr.size {
            for x in (0..qr.size).filter(|x| qr.get(*x, y)) {
                c.fill_rect(Rect::new(origin.x + x as f32 * module, origin.y + y as f32 * module, module, module), Color::hex(0x000000));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words() {
        assert_eq!(summary(Some(6420), Some(4710), None, None, Some(445), Some(61)), "6,420 steps \u{b7} 4.7 km \u{b7} slept 7 h 25 min \u{b7} 61 bpm");
        assert_eq!(summary(None, None, None, None, None, None), "");
    }
}
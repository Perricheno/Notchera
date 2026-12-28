//! The one-time code's card on the closed island: who sent it, the code in
//! large grouped digits and a copy mark. A click anywhere copies the code
//! (`app_mail.rs`). The rows on the Notifications page draw here too.

use crate::gfx::{TextStyle, Weight};
use crate::icons::Icon;
use crate::island::Geom;
use crate::state::{AppState, NoticeAction};
use crate::ui::{wid, Ui};
use poni_core::codes::grouped;
use poni_core::geom::{palette, Point, Rect};
use poni_core::mail::{CodeEntry, CodeShow};

const W: f32 = 340.0;
const H: f32 = 56.0;
/// "Copied" shows this long.
pub const COPIED_S: f64 = 2.0;

/// The code the notice on the island is for.
pub fn on_island(st: &AppState) -> Option<u32> {
    match st.notice.as_ref()?.action {
        Some(NoticeAction::CopyCode(id)) => Some(id),
        _ => None,
    }
}

pub fn geom(st: &AppState) -> Option<Geom> {
    on_island(st).map(|_| Geom::new(W, H, if crate::pill::on(st.settings.theme) { H / 2.0 } else { 24.0 }))
}

/// The code as written out, or dots while it is hidden.
fn shown(st: &AppState, c: &CodeEntry, hovered: bool) -> String {
    let code = grouped(c.code());
    if st.settings.codes == CodeShow::Hover && !hovered {
        code.chars().map(|ch| if ch == ' ' { ' ' } else { '\u{2022}' }).collect()
    } else {
        code
    }
}

fn just_copied(st: &AppState, c: &CodeEntry) -> bool {
    c.copied_at.is_some_and(|t| st.now - t < COPIED_S)
}

/// The sender on the left, the code and its copy mark against the right.
fn line(ui: &mut Ui, st: &AppState, c: &CodeEntry, hovered: bool, r: Rect, size: f32) {
    let cy = r.center().y;
    let copied = just_copied(st, c);
    let end = if copied {
        let style = TextStyle::footnote().weight(Weight::Semibold).color(palette::GREEN);
        let w = ui.c.measure("Copied", &style, 120.0).0.ceil();
        ui.c.icon(Icon::Check, Rect::from_center(Point::new(r.right() - w - 11.0, cy), 14.0, 14.0), palette::GREEN);
        ui.c.text("Copied", Rect::new(r.right() - w, cy - 8.0, w + 1.0, 16.0), &style);
        r.right() - w - 30.0
    } else {
        let tint = if hovered { palette::TEXT } else { palette::TEXT_DIM };
        ui.c.icon(Icon::Copy, Rect::from_center(Point::new(r.right() - 8.0, cy), 16.0, 16.0), tint);
        r.right() - 28.0
    };
    let code = shown(st, c, hovered);
    let style = TextStyle::new(size).weight(Weight::Semibold);
    let w = ui.c.measure(&code, &style, r.w).0.ceil() + 1.0;
    let code_x = end - w;
    ui.c.text(&code, Rect::new(code_x, cy - size * 0.7, w, size * 1.4), &style);
    ui.c.text(&c.sender, Rect::new(r.x, cy - 10.0, (code_x - r.x - 12.0).max(0.0), 20.0), &TextStyle::headline());
}

/// The card, in `body`. False: the notice isn't a code's.
pub fn draw(ui: &mut Ui, st: &mut AppState, body: Rect) -> bool {
    let Some(id) = on_island(st) else { return false };
    let Some(c) = st.codes.codes.get(id) else { return true };
    let hovered = ui.button(wid("notice"), body).hovered;
    let disc = Point::new(body.x + 30.0, body.center().y);
    ui.c.fill_circle(disc, 15.0, st.accent.with_alpha(0.22));
    ui.c.icon(Icon::Lock, Rect::from_center(disc, 16.0, 16.0), st.accent);
    let x = disc.x + 25.0;
    line(ui, st, c, hovered, Rect::new(x, body.y, (body.right() - 20.0 - x).max(0.0), body.h), 22.0);
    true
}

/// One code's row on the Notifications page. True when it was clicked.
pub fn row(ui: &mut Ui, st: &AppState, c: &CodeEntry, r: Rect) -> bool {
    let resp = ui.button(crate::ui::wid_n("code.row", u64::from(c.id)), r);
    if resp.hovered {
        ui.c.fill_rrect(r, 8.0, palette::SURFACE_PRESSED);
    }
    line(ui, st, c, resp.hovered, Rect::new(r.x + 8.0, r.y, r.w - 16.0, r.h), 17.0);
    resp.clicked
}

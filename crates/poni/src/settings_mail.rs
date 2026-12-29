//! Settings' Mail section: the Gmail address and app password, where the
//! connection stands, and how to make an app password. What is shown of codes
//! is a row under it (`settings_window.rs`).

use super::{fill_group, Surfaces, GROUP_TITLE_H, ROW_PAD};
use crate::commands::{Command, MailCmd};
use crate::gfx::{TextStyle, Weight};
use crate::state::AppState;
use crate::ui::{wid, PillStyle, Ui, PILL_SMALL};
use poni_core::geom::{palette, Rect};
use poni_core::mail::MailStatus;

/// The app password's field: what is pasted into it is a secret.
pub const PASSWORD_ID: &str = "mail.password";
/// Google's page for app passwords; opened only by its button.
pub const APP_PASSWORDS_URL: &str = "https://myaccount.google.com/apppasswords";

const FIELD_H: f32 = 30.0;
const GAP: f32 = 8.0;
const FORM_H: f32 = 14.0 + FIELD_H + GAP + FIELD_H + 10.0 + PILL_SMALL + 14.0;
const ACCOUNT_H: f32 = 58.0;
const STEPS_H: f32 = 118.0;
const BETWEEN: f32 = 12.0;

const STEPS: &str = "1.  Turn on 2-Step Verification in your Google Account.\n\
    2.  Create an app password and paste it above. Spaces are fine.\n\
    Work and school accounts, Advanced Protection and sign-in with only security keys may not offer one. \
    Changing your Google password ends it.";

/// The sign-in form shows with no account, and again once it was refused.
fn form(st: &AppState) -> bool {
    st.codes.account.is_none() || st.codes.status == MailStatus::Refused
}

pub fn height(st: &AppState) -> f32 {
    GROUP_TITLE_H + if form(st) { FORM_H } else { ACCOUNT_H } + BETWEEN + STEPS_H
}

pub fn draw(ui: &mut Ui, st: &mut AppState, r: Rect, sf: &Surfaces) {
    let caption = TextStyle::footnote().weight(Weight::Semibold).color(palette::TEXT_DIM);
    ui.c.text("Gmail", Rect::new(r.x + 2.0, r.y, r.w, GROUP_TITLE_H - 6.0), &caption);
    let y = r.y + GROUP_TITLE_H;
    let show_form = form(st);
    let card = Rect::new(r.x, y, r.w, if show_form { FORM_H } else { ACCOUNT_H });
    fill_group(ui, card, sf.group);
    let inner = Rect::new(card.x + ROW_PAD, card.y, card.w - 2.0 * ROW_PAD, card.h);

    let accent = st.accent;
    let status = st.codes.note.unwrap_or_else(|| st.codes.status.words());
    let trouble = st.codes.note.is_some() || matches!(st.codes.status, MailStatus::Offline | MailStatus::Insecure | MailStatus::Refused);
    let status_style = TextStyle::footnote().color(if trouble { palette::ORANGE } else { palette::TEXT_DIM });
    let mut ask = None;

    if show_form {
        let mut row = Rect::new(inner.x, card.y + 14.0, inner.w, FIELD_H);
        let address = ui.text_input(wid("mail.address"), row, &mut st.codes.address, "you@gmail.com", 254);
        row.y += FIELD_H + GAP;
        let password = ui.secret_input(wid(PASSWORD_ID), row, &mut st.codes.password, "App password (16 letters)", 64);
        if address.changed || password.changed {
            st.codes.note = None;
        }
        if address.submitted || password.submitted {
            ask = Some(MailCmd::Connect);
        }
        let by = row.bottom() + 10.0;
        let w = ui.pill_width("Connect", false, true);
        let mut right = inner.right();
        let b = Rect::new(right - w, by, w, PILL_SMALL);
        if ui.pill(wid("mail.connect"), b, "Connect", None, PillStyle::Primary(accent)).clicked {
            ask = Some(MailCmd::Connect);
        }
        right = b.x - GAP;
        // An account the server refuses can still be erased.
        if st.codes.account.is_some() {
            let w = ui.pill_width("Disconnect", false, true);
            let d = Rect::new(right - w, by, w, PILL_SMALL);
            if ui.pill(wid("mail.disconnect"), d, "Disconnect", None, PillStyle::Utility).clicked {
                ask = Some(MailCmd::Disconnect);
            }
            right = d.x - GAP;
        }
        let words = Rect::new(inner.x, by - 3.0, (right - inner.x).max(0.0), PILL_SMALL + 14.0);
        ui.c.text(status, words, &status_style.wrap().top());
    } else {
        let w = ui.pill_width("Disconnect", false, true);
        let b = Rect::new(inner.right() - w, card.center().y - PILL_SMALL / 2.0, w, PILL_SMALL);
        if ui.pill(wid("mail.disconnect"), b, "Disconnect", None, PillStyle::Utility).clicked {
            ask = Some(MailCmd::Disconnect);
        }
        let tw = (b.x - inner.x - 12.0).max(0.0);
        let cy = card.center().y;
        let address = st.codes.account.as_deref().unwrap_or_default();
        ui.c.text(address, Rect::new(inner.x, cy - 19.0, tw, 20.0), &TextStyle::headline());
        ui.c.text(status, Rect::new(inner.x, cy + 2.0, tw, 16.0), &status_style);
    }
    if let Some(cmd) = ask {
        st.cmd(Command::Mail(cmd));
    }

    let steps = Rect::new(r.x, card.bottom() + BETWEEN, r.w, STEPS_H);
    ui.c.text(STEPS, Rect::new(steps.x + 2.0, steps.y, steps.w - 4.0, 80.0), &TextStyle::footnote().color(palette::TEXT_DIM).wrap().top());
    let label = "Open app passwords page";
    let w = ui.pill_width(label, false, true);
    let b = Rect::new(steps.x, steps.bottom() - PILL_SMALL - 2.0, w, PILL_SMALL);
    if ui.pill(wid("mail.howto"), b, label, None, PillStyle::Utility).clicked {
        st.cmd(Command::OpenUrl(APP_PASSWORDS_URL.into()));
    }
}

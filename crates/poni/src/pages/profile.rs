//! Profile tab: the person's own card, to show others. On the left, a round
//! photo with the name and two short lines; on the right, a QR code a phone
//! can scan and a button for each place they can be found (only the filled
//! ones), the handle under the code with Copy. A click enlarges the code.
//! Edit swaps in the form, which the Settings window shows too.
//!
//! What a code says is built in `poni_core::profile`; the photo is read,
//! cropped and kept by the app (`services::profile`). Nothing here goes
//! online. Nothing runs for the page: it draws when it changes.

use crate::commands::Command;
use crate::gfx::{Image, ImageData, TextStyle, Weight};
use crate::icons::Icon;
use crate::state::AppState;
use crate::ui::{wid, wid_n, PillStyle, Ui, PILL_SMALL};
use poni_core::geom::{palette, Color, Rect};
use poni_core::phonedrop::QrMatrix;
use poni_core::profile::{code, filled, Code, Network, INPUT_MAX, LINE_MAX, NAME_MAX};

const HEIGHT: f32 = 212.0;
const EMPTY_H: f32 = 150.0;
const LARGE_H: f32 = 344.0;
/// The person's column, the code's white square and the gaps.
const LEFT_W: f32 = 150.0;
const GAP: f32 = 14.0;
const CARD: f32 = 184.0;
const BIG: f32 = 300.0;
const PHOTO: f32 = 80.0;
/// The light border a code needs to scan, in modules.
const QUIET: u32 = 4;
/// A network's button, and the narrowest one with its name.
const CHIP_H: f32 = PILL_SMALL;
const CHIP_GAP: f32 = 4.0;
const CHIP_NAMED_W: f32 = 100.0;
/// The form: rows of two fields, a line on what the code will say, buttons.
const FIELD_H: f32 = 30.0;
const ROW_GAP: f32 = 2.0;
const NOTE_H: f32 = 18.0;
const FIELDS: usize = 3 + Network::ALL.len();
const ROWS: usize = FIELDS.div_ceil(2);
pub const FORM_H: f32 = ROWS as f32 * (FIELD_H + ROW_GAP) + 4.0 + NOTE_H + 6.0 + PILL_SMALL;
const STAYS: &str = "Everything stays on this PC. Only what is in a code leaves it, when someone scans it.";

/// What the app is asked to do. Its text is never shown in a log.
#[derive(Clone, PartialEq, Eq)]
pub enum ProfileCmd {
    /// Read the kept photo.
    Load,
    Pick,
    Remove,
    /// Fill in from the Windows account: its name and picture.
    Windows,
    Copy(String),
}

impl std::fmt::Debug for ProfileCmd {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            ProfileCmd::Load => "Load",
            ProfileCmd::Pick => "Pick",
            ProfileCmd::Remove => "Remove",
            ProfileCmd::Windows => "Windows",
            ProfileCmd::Copy(_) => "Copy",
        })
    }
}

#[derive(Clone, Default)]
pub enum Photo {
    #[default]
    Unread,
    Reading,
    None,
    Here(Image),
}

/// The page's state (the card itself is `settings.profile`).
#[derive(Clone, Default)]
pub struct ProfileState {
    pub editing: bool,
    /// The code fills the page.
    pub large: bool,
    pub photo: Photo,
    /// What went wrong with the last picture.
    pub note: Option<&'static str>,
    /// The payload last copied: its button says so.
    pub copied: Option<String>,
    /// The drawn code: what it says, its side in pixels, the bitmap.
    qr: Option<(String, u32, Image)>,
}

fn icon(net: Network) -> Icon {
    match net {
        Network::Telegram => Icon::Send,
        Network::Whatsapp => Icon::Message,
        Network::Instagram => Icon::PhotoCamera,
        Network::Website => Icon::Globe,
        Network::Contact => Icon::Contact,
        Network::Email => Icon::Envelope,
        Network::Github => Icon::Brackets,
        Network::Tiktok => Icon::Music,
        Network::Youtube => Icon::Video,
        Network::Vk => Icon::People,
    }
}

/// Nothing to show yet.
fn blank(st: &AppState) -> bool {
    st.settings.profile.is_empty() && !matches!(st.profile.photo, Photo::Here(_))
}

/// The network whose code shows: the chosen one while it is filled in, else
/// the first that is.
fn chosen(codes: &[(Network, Code)], selected: &str) -> Option<usize> {
    codes.iter().position(|(n, _)| n.key() == selected).or((!codes.is_empty()).then_some(0))
}

pub fn height(st: &AppState) -> f32 {
    if st.profile.editing {
        FORM_H
    } else if blank(st) {
        EMPTY_H
    } else if st.profile.large && !filled(&st.settings.profile).is_empty() {
        LARGE_H
    } else {
        HEIGHT
    }
}

/// Ask for the kept photo, once. Not from a page drawn beside the one on
/// screen mid-swipe: what it asks for is dropped, and the photo would stay
/// "being read" for good.
fn load_photo(ui: &Ui, st: &mut AppState) {
    if !ui.preview && matches!(st.profile.photo, Photo::Unread) {
        st.profile.photo = Photo::Reading;
        st.cmd(Command::Profile(ProfileCmd::Load));
    }
}

pub fn draw(ui: &mut Ui, st: &mut AppState, area: Rect) {
    load_photo(ui, st);
    if st.profile.editing {
        let done = form(ui, st, area, true);
        if done {
            st.profile.editing = false;
            st.cmd(Command::BlurText);
        }
        return;
    }
    if blank(st) {
        super::empty_state(ui, Rect::new(area.x, area.y, area.w, area.h - PILL_SMALL), Icon::Person, "Your card", "A photo, your name and a QR code to find you by. It stays on this PC.");
        let w = ui.pill_width("Set up", false, true);
        let r = Rect::new(area.center().x - w / 2.0, area.bottom() - PILL_SMALL, w, PILL_SMALL);
        if ui.pill(wid("profile.setup"), r, "Set up", None, PillStyle::UtilityAccent(st.accent)).clicked {
            st.profile.editing = true;
        }
        return;
    }
    let codes = filled(&st.settings.profile);
    let at = chosen(&codes, &st.settings.profile.selected);
    match at {
        Some(i) if st.profile.large => large(ui, st, area, &codes[i]),
        _ => card(ui, st, area, &codes, at),
    }
}

fn card(ui: &mut Ui, st: &mut AppState, area: Rect, codes: &[(Network, Code)], at: Option<usize>) {
    person(ui, st, Rect::new(area.x, area.y, LEFT_W, area.h));
    let right = Rect::new(area.x + LEFT_W + GAP, area.y, area.w - LEFT_W - GAP, area.h);
    let Some(at) = at else {
        ui.c.text("Add a handle or a number to get its code", right, &TextStyle::footnote().color(palette::TEXT_DIM).center());
        return;
    };
    let (net, shown) = &codes[at];
    let qr = Rect::new(area.right() - CARD, area.y, CARD, CARD);
    if draw_qr(ui, st, &shown.payload, qr) && ui.button(wid("profile.qr"), qr).clicked {
        st.profile.large = true;
    }

    // Under the code: the handle and Copy.
    let y = qr.bottom() + (area.h - CARD - PILL_SMALL).max(0.0);
    let label = if st.profile.copied.as_deref() == Some(shown.payload.as_str()) { "Copied" } else { "Copy" };
    let w = ui.pill_width(label, false, true);
    if ui.pill(wid("profile.copy"), Rect::new(qr.right() - w, y, w, PILL_SMALL), label, None, PillStyle::Utility).clicked {
        st.profile.copied = Some(shown.payload.clone());
        st.cmd(Command::Profile(ProfileCmd::Copy(shown.copy.clone())));
    }
    ui.c.text(&shown.handle, Rect::new(qr.x + 2.0, y, qr.w - w - 8.0, PILL_SMALL), &TextStyle::footnote().weight(Weight::Semibold));

    // The buttons, between the person and the code.
    let space = Rect::new(right.x, area.y, qr.x - GAP - right.x, CARD);
    let named = (space.w - CHIP_GAP) / 2.0 >= CHIP_NAMED_W;
    let (cw, cols) = if named { ((space.w - CHIP_GAP) / 2.0, 2) } else { (CHIP_H, (((space.w + CHIP_GAP) / (CHIP_H + CHIP_GAP)) as usize).max(1)) };
    let rows = codes.len().div_ceil(cols);
    let h = rows as f32 * CHIP_H + rows.saturating_sub(1) as f32 * CHIP_GAP;
    let top = space.y + ((space.h - h) / 2.0).max(0.0);
    let accent = st.accent;
    for (i, (n, _)) in codes.iter().enumerate() {
        let r = Rect::new(space.x + (i % cols) as f32 * (cw + CHIP_GAP), top + (i / cols) as f32 * (CHIP_H + CHIP_GAP), cw, CHIP_H);
        let style = if n == net { PillStyle::Primary(accent) } else { PillStyle::Utility };
        let title = if named { n.title() } else { "" };
        if ui.pill(wid_n("profile.net", i as u64), r, title, Some(icon(*n)), style).clicked && n != net {
            st.settings.profile.selected = n.key().to_string();
            st.profile.copied = None;
            st.cmd(Command::SaveSettings);
        }
    }
}

/// The photo, the name, the two lines and Edit.
fn person(ui: &mut Ui, st: &mut AppState, r: Rect) {
    let photo = Rect::new(r.center().x - PHOTO / 2.0, r.y, PHOTO, PHOTO);
    face(ui, st, photo);
    let p = &st.settings.profile;
    ui.c.text(&p.name, Rect::new(r.x, r.y + PHOTO + 6.0, r.w, 20.0), &TextStyle::headline().center());
    let dim = TextStyle::caption().color(palette::TEXT_DIM).center();
    let mut y = r.y + PHOTO + 28.0;
    for line in [&p.line1, &p.line2] {
        if !line.is_empty() {
            ui.c.text(line, Rect::new(r.x, y, r.w, 16.0), &dim);
            y += 17.0;
        }
    }
    let w = ui.pill_width("Edit", false, true);
    let b = Rect::new(r.center().x - w / 2.0, r.bottom() - PILL_SMALL, w, PILL_SMALL);
    if ui.pill(wid("profile.edit"), b, "Edit", None, PillStyle::Utility).clicked {
        st.profile.editing = true;
        st.profile.note = None;
    }
}

fn face(ui: &mut Ui, st: &AppState, r: Rect) {
    match &st.profile.photo {
        Photo::Here(img) => ui.c.image(img, r, r.w / 2.0),
        _ => {
            ui.c.fill_circle(r.center(), r.w / 2.0, palette::SURFACE);
            ui.c.icon(Icon::Person, Rect::from_center(r.center(), r.w * 0.5, r.w * 0.5), Color::white(0.45));
        }
    }
}

/// The code alone, as big as the island gets; a click goes back.
fn large(ui: &mut Ui, st: &mut AppState, area: Rect, (net, shown): &(Network, Code)) {
    let qr = Rect::new(area.center().x - BIG / 2.0, area.y, BIG, BIG);
    draw_qr(ui, st, &shown.payload, qr);
    let line = format!("{} \u{b7} {}", net.title(), shown.handle);
    ui.c.text(&line, Rect::new(area.x, qr.bottom() + 10.0, area.w, 20.0), &TextStyle::headline().center());
    if ui.button(wid("profile.shrink"), area).clicked {
        st.profile.large = false;
    }
}

/// The code on its white square, each module a whole number of device pixels.
/// The square is part of the bitmap: themes repaint drawn greys but leave
/// images alone, and a code needs its light border. False when `payload`
/// doesn't fit a code.
fn draw_qr(ui: &mut Ui, st: &mut AppState, payload: &str, r: Rect) -> bool {
    let scale = ui.c.scale().max(0.5);
    let px = (r.w * scale).round().max(1.0) as u32;
    let kept = st.profile.qr.as_ref().filter(|(p, side, _)| p == payload && *side == px).map(|k| k.2.clone());
    let img = match kept {
        Some(img) => img,
        None => {
            let Some(qr) = QrMatrix::encode(payload) else { return false };
            let img = ImageData::new(px, px, qr_pixels(&qr, px));
            st.profile.qr = Some((payload.to_string(), px, img.clone()));
            img
        }
    };
    // One device pixel per bitmap pixel, on the pixel grid.
    let side = px as f32 / scale;
    let snap = |v: f32| (v * scale).round() / scale;
    ui.c.image(&img, Rect::new(snap(r.center().x - side / 2.0), snap(r.center().y - side / 2.0), side, side), 12.0);
    true
}

/// A white square `side` pixels wide with the code's modules in its middle.
fn qr_pixels(qr: &QrMatrix, side: u32) -> Vec<u8> {
    let n = qr.size as u32;
    let module = (side / (n + 2 * QUIET)).max(1);
    let off = side.saturating_sub(n * module) / 2;
    let mut px = vec![255u8; (side * side * 4) as usize];
    for y in 0..n {
        for x in 0..n {
            if !qr.get(x as usize, y as usize) {
                continue;
            }
            for row in off + y * module..(off + (y + 1) * module).min(side) {
                for col in off + x * module..(off + (x + 1) * module).min(side) {
                    let at = ((row * side + col) * 4) as usize;
                    px[at..at + 3].fill(0);
                }
            }
        }
    }
    px
}

// ------------------------------------------------------------------ form

/// Field `i`: the name, the two lines, then the networks.
fn field(i: usize) -> (Option<Network>, &'static str, Icon, usize) {
    match i {
        0 => (None, "Your name", Icon::Person, NAME_MAX),
        1 => (None, "A line: what you do", Icon::Script, LINE_MAX),
        2 => (None, "Another: your city", Icon::Pin, LINE_MAX),
        _ => {
            let n = Network::ALL[i - 3];
            (Some(n), n.hint(), icon(n), INPUT_MAX)
        }
    }
}

/// The card's fields, what the focused one will encode, and the photo's
/// buttons; with `done`, a button that closes the form (true once pressed).
pub fn form(ui: &mut Ui, st: &mut AppState, r: Rect, done: bool) -> bool {
    load_photo(ui, st);
    let accent = st.accent;
    let col_w = (r.w - 8.0) / 2.0;
    let mut focused = None;
    let mut next = None;
    let mut closed = false;
    let mut changed = false;
    for i in 0..FIELDS {
        let (net, hint, glyph, max) = field(i);
        let p = &st.settings.profile;
        let mut text = match (i, net) {
            (0, _) => p.name.clone(),
            (1, _) => p.line1.clone(),
            (2, _) => p.line2.clone(),
            (_, Some(n)) => p.links.get(n.key()).cloned().unwrap_or_default(),
            _ => String::new(),
        };
        let at = Rect::new(r.x + (i % 2) as f32 * (col_w + 8.0), r.y + (i / 2) as f32 * (FIELD_H + ROW_GAP), col_w, FIELD_H);
        let resp = ui.text_input_row(wid_n("profile.field", i as u64), at, &mut text, hint, max, accent, Some(glyph));
        if resp.focused {
            focused = Some((net, text.clone()));
        }
        if resp.submitted {
            next = Some(i + 1);
        }
        closed |= resp.cancelled;
        if resp.changed {
            changed = true;
            let p = &mut st.settings.profile;
            match (i, net) {
                (0, _) => p.name = text,
                (1, _) => p.line1 = text,
                (2, _) => p.line2 = text,
                (_, Some(n)) if text.is_empty() => {
                    p.links.remove(n.key());
                }
                (_, Some(n)) => {
                    p.links.insert(n.key().to_string(), text);
                }
                _ => {}
            }
        }
    }
    if changed {
        st.profile.copied = None;
        st.cmd(Command::SaveSettings);
    }
    if let Some(i) = next.filter(|&i| i < FIELDS) {
        let len = field(i).0.and_then(|n| st.settings.profile.links.get(n.key())).map_or(0, |s| s.chars().count());
        ui.focus_text(wid_n("profile.field", i as u64), len);
    }

    // What the focused field's code will say, or why there is none.
    let y = r.y + ROWS as f32 * (FIELD_H + ROW_GAP) + 4.0;
    let (note, bad) = match (&focused, st.profile.note) {
        (Some((Some(net), text)), _) if !text.trim().is_empty() => match code(*net, text, &st.settings.profile) {
            Ok(c) if *net == Network::Contact => (format!("The code is a contact card: your name, {}, email and website", c.copy), false),
            Ok(c) => (format!("The code will say {}", c.payload), false),
            Err(why) => (why.to_string(), true),
        },
        (_, Some(why)) => (why.to_string(), true),
        _ => (STAYS.to_string(), false),
    };
    let style = TextStyle::footnote().color(if bad { palette::ORANGE } else { palette::TEXT_DIM });
    ui.c.text(&note, Rect::new(r.x + 4.0, y, r.w - 8.0, NOTE_H), &style);

    let y = y + NOTE_H + 6.0;
    let mut x = r.x;
    let has_photo = matches!(st.profile.photo, Photo::Here(_));
    let buttons = [("Choose photo", ProfileCmd::Pick, true), ("Remove photo", ProfileCmd::Remove, has_photo), ("Use my Windows name and photo", ProfileCmd::Windows, true)];
    for (i, (label, cmd, shown)) in buttons.into_iter().enumerate() {
        if !shown {
            continue;
        }
        let w = ui.pill_width(label, false, true);
        if ui.pill(wid_n("profile.photo", i as u64), Rect::new(x, y, w, PILL_SMALL), label, None, PillStyle::Utility).clicked {
            st.profile.note = None;
            st.cmd(Command::Profile(cmd));
        }
        x += w + 6.0;
    }
    if done {
        let w = ui.pill_width("Done", false, true);
        closed |= ui.pill(wid("profile.done"), Rect::new(r.right() - w, y, w, PILL_SMALL), "Done", None, PillStyle::UtilityAccent(accent)).clicked;
    }
    closed
}

#[cfg(test)]
mod tests {
    use super::*;
    use poni_core::profile::Profile;

    #[test]
    fn the_chosen_network_shows_while_it_is_filled_in() {
        let mut p = Profile::default();
        assert_eq!(chosen(&filled(&p), "github"), None);
        p.links.insert("telegram".into(), "sample".into());
        p.links.insert("github".into(), "sample".into());
        let codes = filled(&p);
        assert_eq!(chosen(&codes, "github"), Some(1));
        assert_eq!(chosen(&codes, "vk"), Some(0));
    }

    #[test]
    fn a_code_keeps_its_quiet_zone() {
        let qr = QrMatrix::encode("https://t.me/sample_user").unwrap();
        let side = CARD as u32;
        let px = qr_pixels(&qr, side);
        let module = side / (qr.size as u32 + 2 * QUIET);
        assert!(module >= 4, "{module} px a module at 100 %");
        let white = |x: u32, y: u32| px[((y * side + x) * 4) as usize] == 255;
        for i in 0..side {
            for edge in 0..QUIET * module {
                assert!(white(i, edge) && white(edge, i) && white(i, side - 1 - edge) && white(side - 1 - edge, i));
            }
        }
    }
}

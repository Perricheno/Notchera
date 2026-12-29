//! Profile tab: the person's own card, to show others. Three columns (the
//! photo, name and two lines; round buttons over the contacts, each copied by
//! a tap; a QR code) over a row of actions: show the contact card's code or
//! the guest Wi-Fi's, copy the card as a picture, copy it all as text. The
//! pencil by the name swaps in the form, which the Settings window shows too.
//!
//! What a code says is built in `poni_core::profile`; the photo and the
//! Wi-Fi password are read and kept by the app. Nothing here goes online.
//! Nothing runs for the page: it draws when it changes, and once more when a
//! tick goes.

use crate::commands::Command;
use crate::gfx::{Canvas, Image, ImageData, TextStyle, Weight};
use crate::icons::Icon;
use crate::state::AppState;
use crate::ui::{wid, wid_n, PillStyle, Ui, WidgetId, PILL_SMALL};
use poni_core::geom::{palette, Color, Rect};
use poni_core::phonedrop::QrMatrix;
use poni_core::profile::{code, filled, wifi_code, Code, Network, INPUT_MAX, LINE_MAX, NAME_MAX, WIFI_NAME_MAX, WIFI_PASS_MAX};

const EMPTY_H: f32 = 150.0;
const LARGE_H: f32 = 344.0;
/// The page's width beside the island's own margins.
const MARGINS: f32 = 36.0;
const PHOTO: f32 = 46.0;
/// The QR code's white square, small and enlarged.
const QR: f32 = 104.0;
const BIG: f32 = 300.0;
/// The light border a code needs to scan, in modules. The small square is too
/// tight for four around a long link; three still scan.
const QUIET: u32 = 3;
/// A round button, the gap between them (and the tightest one).
const ICON: f32 = 26.0;
const ICON_GAP: f32 = 5.0;
const ICON_GAP_MIN: f32 = 3.0;
const UNDER_ICONS: f32 = 7.0;
/// A contact's row in the panel, and the most of them.
const ROW: f32 = 24.0;
const MAX_ROWS: usize = 3;
/// The actions' row.
const UNDER_TOP: f32 = 8.0;
const ACT_H: f32 = 26.0;
const ACT_GAP: f32 = 6.0;
/// How long a tick stays, and how long the picture can still be saved.
const TICK_S: f64 = 1.4;
const SAVE_S: f64 = 6.0;
/// The picture of the card, in DIPs, and the pixels per DIP it is drawn at.
pub const CARD_W: f32 = 380.0;
pub const CARD_H: f32 = 232.0;
pub const CARD_SCALE: f32 = 3.0;
/// Where the picture's code sits.
pub const CARD_QR: Rect = Rect { x: CARD_W - 132.0, y: CARD_H - 132.0, w: 112.0, h: 112.0 };
const PANEL: Color = Color { r: 0.078, g: 0.078, b: 0.078, a: 1.0 };
/// The form: rows of two fields, a line on what the code will say, buttons.
const FIELD_H: f32 = 30.0;
const ROW_GAP: f32 = 2.0;
const NOTE_H: f32 = 18.0;
/// The name, the two lines, the networks, a gap, the Wi-Fi's name and
/// password.
const WIFI_NAME: usize = 14;
const WIFI_PASS: usize = 15;
const FIELDS: usize = 16;
const PHONE_FIELD: usize = 3 + 4;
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
    /// Unseal the Wi-Fi password, or seal a new one.
    LoadWifi,
    SaveWifi(String),
    /// The card as a picture: to the clipboard, or to a file.
    CopyCard,
    SaveCard,
}

impl std::fmt::Debug for ProfileCmd {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            ProfileCmd::Load => "Load",
            ProfileCmd::Pick => "Pick",
            ProfileCmd::Remove => "Remove",
            ProfileCmd::Windows => "Windows",
            ProfileCmd::Copy(_) => "Copy",
            ProfileCmd::LoadWifi => "LoadWifi",
            ProfileCmd::SaveWifi(_) => "SaveWifi",
            ProfileCmd::CopyCard => "CopyCard",
            ProfileCmd::SaveCard => "SaveCard",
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

/// What fills the page as a big code.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Large {
    /// The chosen network's.
    Chosen,
    Contact,
    Wifi,
}

/// What shows a tick.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tick {
    Row(usize),
    All,
    /// The picture is on the clipboard: the button now saves it.
    Card,
    CardFailed,
}

/// The page's state (the card itself is `settings.profile`).
#[derive(Clone, Default)]
pub struct ProfileState {
    pub editing: bool,
    pub large: Option<Large>,
    /// The small code is the Wi-Fi's.
    pub wifi: bool,
    /// The Wi-Fi password, only while something shows it. `None`: not read.
    pub wifi_pass: Option<String>,
    pub wifi_asked: bool,
    /// The form shows the password.
    pub reveal: bool,
    pub photo: Photo,
    /// What went wrong with the last picture.
    pub note: Option<&'static str>,
    /// What shows a tick, and until when.
    pub tick: Option<(Tick, f64)>,
    /// The drawn code: what it says, its side in pixels, the bitmap.
    qr: Option<(String, u32, Image)>,
}

impl ProfileState {
    /// Nobody is looking: the Wi-Fi code closes.
    pub fn hide_wifi(&mut self) {
        self.wifi = false;
        if self.large == Some(Large::Wifi) {
            self.large = None;
        }
    }

    /// Let go of the password itself.
    pub fn forget_wifi(&mut self) {
        self.reveal = false;
        self.wifi_asked = false;
        self.wifi_pass = None;
        if self.qr.as_ref().is_some_and(|k| k.0.starts_with("WIFI:")) {
            self.qr = None;
        }
    }

    fn ticked(&self, what: Tick, now: f64) -> bool {
        self.tick.is_some_and(|(t, until)| t == what && now < until)
    }

    pub fn show_tick(&mut self, what: Tick, now: f64) {
        let stays = if what == Tick::Card { SAVE_S } else { TICK_S };
        self.tick = Some((what, now + stays));
    }
}

/// When the page next changes by itself: a tick going.
pub fn next_wake(st: &AppState) -> Option<f64> {
    st.profile.tick.map(|t| t.1).filter(|&until| until > st.now)
}

fn icon(net: Network) -> Icon {
    match net {
        Network::Telegram => Icon::Send,
        Network::Whatsapp => Icon::Message,
        Network::Instagram => Icon::PhotoCamera,
        Network::Website => Icon::Globe,
        Network::Contact => Icon::Person,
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

/// The round buttons' networks: the filled ones, the contact card last.
fn buttons(codes: &[(Network, Code)]) -> Vec<Network> {
    let has = codes.iter().any(|c| c.0 == Network::Contact);
    codes.iter().map(|c| c.0).filter(|&n| n != Network::Contact).chain(has.then_some(Network::Contact)).collect()
}

/// A contact: what it is, how it reads and what a tap copies.
#[derive(Debug, PartialEq)]
struct Line {
    icon: Icon,
    title: &'static str,
    shown: String,
    copy: String,
}

/// The chosen one first (the Wi-Fi's name while its code shows), then the
/// phone and the email, each once and only if filled in.
fn lines(st: &AppState, codes: &[(Network, Code)], at: Option<usize>, wifi: bool) -> Vec<Line> {
    let p = &st.settings.profile;
    let line = |net: Network, c: &Code| {
        // The number reads as it was typed, spaces and all.
        let typed = p.links.get(net.key()).map(|s| s.trim().to_string());
        let (title, icon, shown) = match net {
            Network::Contact => ("Phone", Icon::Phone, typed.unwrap_or_else(|| c.handle.clone())),
            _ => (net.title(), icon(net), c.handle.clone()),
        };
        Line { icon, title, shown, copy: c.copy.clone() }
    };
    let mut out: Vec<Line> = Vec::new();
    if wifi && !p.wifi_name.is_empty() {
        out.push(Line { icon: Icon::Wifi, title: "Wi-Fi", shown: p.wifi_name.clone(), copy: p.wifi_name.clone() });
    } else if let Some((net, c)) = at.map(|i| &codes[i]) {
        out.push(line(*net, c));
    }
    for want in [Network::Contact, Network::Email] {
        if let Some((net, c)) = codes.iter().find(|c| c.0 == want) {
            let next = line(*net, c);
            if !out.iter().any(|l| l.copy == next.copy || l.shown == next.shown) {
                out.push(next);
            }
        }
    }
    out.truncate(MAX_ROWS);
    out
}

/// The left and middle columns' widths and the gap, on a page `w` wide.
fn columns(w: f32) -> (f32, f32, f32) {
    let (left, gap) = if w >= 540.0 { (124.0, 16.0) } else { (108.0, 12.0) };
    (left, (w - left - QR - 2.0 * gap).max(ICON), gap)
}

/// How `n` round buttons sit in `w`: a tighter gap before a second row.
/// Returns (in a row, gap, rows).
fn icon_grid(n: usize, w: f32) -> (usize, f32, usize) {
    let fits = |gap: f32| (((w + gap) / (ICON + gap)) as usize).max(1);
    if fits(ICON_GAP) >= n {
        (n.max(1), ICON_GAP, 1)
    } else if fits(ICON_GAP_MIN) >= n {
        (n, ICON_GAP_MIN, 1)
    } else {
        let per = fits(ICON_GAP);
        (per, ICON_GAP, n.div_ceil(per))
    }
}

fn page_height(st: &AppState, width: f32) -> f32 {
    // Every filled network's button, and Wi-Fi's.
    let n = buttons(&filled(&st.settings.profile)).len() + 1;
    let rows = icon_grid(n, columns(width).1).2;
    let middle = rows as f32 * ICON + (rows - 1) as f32 * ICON_GAP + UNDER_ICONS + MAX_ROWS as f32 * ROW;
    middle.max(QR) + UNDER_TOP + ACT_H
}

pub fn height(st: &AppState) -> f32 {
    if st.profile.editing {
        FORM_H
    } else if blank(st) {
        EMPTY_H
    } else if st.profile.large.is_some() {
        LARGE_H
    } else {
        page_height(st, st.settings.expanded_width - MARGINS)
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

/// Ask for the sealed password, once.
fn load_wifi(ui: &Ui, st: &mut AppState) {
    if !ui.preview && st.profile.wifi_pass.is_none() && !st.profile.wifi_asked {
        st.profile.wifi_asked = true;
        st.cmd(Command::Profile(ProfileCmd::LoadWifi));
    }
}

pub fn draw(ui: &mut Ui, st: &mut AppState, area: Rect) {
    load_photo(ui, st);
    if st.profile.editing {
        if form(ui, st, area, true) {
            st.profile.editing = false;
            st.profile.reveal = false;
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
    if st.profile.wifi || st.profile.large == Some(Large::Wifi) {
        load_wifi(ui, st);
    }
    if st.profile.large.is_some() {
        large(ui, st, area);
    } else {
        card(ui, st, area);
    }
}

/// What a code says and the line under it when large.
fn payload(st: &AppState, which: Large) -> Option<(String, String)> {
    let p = &st.settings.profile;
    let codes = filled(p);
    let at = match which {
        Large::Wifi => {
            let text = wifi_code(&p.wifi_name, st.profile.wifi_pass.as_deref()?).ok()?;
            return Some((text, format!("Wi-Fi \u{b7} {}", p.wifi_name)));
        }
        Large::Contact => codes.iter().position(|c| c.0 == Network::Contact),
        Large::Chosen => chosen(&codes, &p.selected),
    }?;
    let (net, c) = &codes[at];
    let title = if *net == Network::Contact { "Save my contact" } else { net.title() };
    Some((c.payload.clone(), format!("{title} \u{b7} {}", c.handle)))
}

/// What the picture's code says: the chosen network's, never the Wi-Fi's.
pub fn card_payload(st: &AppState) -> Option<String> {
    payload(st, Large::Chosen).map(|p| p.0)
}

fn card(ui: &mut Ui, st: &mut AppState, area: Rect) {
    let codes = filled(&st.settings.profile);
    let at = chosen(&codes, &st.settings.profile.selected);
    let (left, mid, gap) = columns(area.w);
    person(ui, st, Rect::new(area.x, area.y, left, area.h - UNDER_TOP - ACT_H));

    // The round buttons: the networks, the contact card, the Wi-Fi.
    let nets = buttons(&codes);
    let n = nets.len() + 1;
    let (per, igap, rows) = icon_grid(n, mid);
    let mx = area.x + left + gap;
    let mut hovered: Option<(Rect, &str)> = None;
    let mut y = area.y;
    for i in 0..n {
        let r = Rect::new(mx + (i % per) as f32 * (ICON + igap), area.y + (i / per) as f32 * (ICON + ICON_GAP), ICON, ICON);
        y = r.bottom();
        // Touch reaches past the drawing: half the gap each side, more above
        // and below where nothing else is.
        let above = if i < per { 6.0 } else { ICON_GAP / 2.0 };
        let below = if i / per + 1 == rows { 3.0 } else { ICON_GAP / 2.0 };
        let hit = Rect::new(r.x - igap / 2.0, r.y - above, r.w + igap, r.h + above + below);
        let net = nets.get(i).copied();
        let on = match net {
            Some(net) => !st.profile.wifi && at.is_some_and(|a| codes[a].0 == net),
            None => st.profile.wifi,
        };
        let (glyph, title) = net.map_or((Icon::Wifi, "Guest Wi-Fi"), |net| (icon(net), net.title()));
        let resp = ui.button(wid_n("profile.net", i as u64), hit);
        let (fill, ink) = if on {
            (st.accent.with_alpha(0.22), st.accent)
        } else if resp.hovered || resp.pressed {
            (Color::white(if resp.pressed { 0.22 } else { 0.15 }), palette::TEXT)
        } else {
            (Color::white(0.09), palette::TEXT_DIM)
        };
        ui.c.fill_circle(r.center(), ICON / 2.0, fill);
        ui.c.icon(glyph, Rect::from_center(r.center(), 13.0, 13.0), ink);
        if resp.hovered {
            hovered = Some((r, title));
        }
        if resp.clicked {
            st.profile.tick = None;
            match net {
                Some(net) => {
                    st.profile.wifi = false;
                    st.settings.profile.selected = net.key().to_string();
                    st.cmd(Command::SaveSettings);
                }
                None if wifi_ready(st) => st.profile.wifi = true,
                None => open_form(ui, st, WIFI_NAME),
            }
        }
    }

    // The contacts.
    let lines = lines(st, &codes, at, st.profile.wifi);
    let panel = Rect::new(mx, y + UNDER_ICONS, mid, lines.len().max(1) as f32 * ROW);
    ui.c.fill_rrect(panel, 10.0, PANEL);
    if lines.is_empty() {
        ui.c.text("Add a handle or a number", panel, &TextStyle::footnote().color(palette::TEXT_DIM).center());
        if ui.button(wid("profile.add"), panel).clicked {
            open_form(ui, st, 3);
        }
    }
    for (i, line) in lines.iter().enumerate() {
        let r = Rect::new(panel.x, panel.y + i as f32 * ROW, panel.w, ROW);
        let resp = ui.button(wid_n("profile.row", i as u64), r);
        if resp.hovered || resp.pressed {
            ui.c.fill_rrect(r, 10.0, Color::white(if resp.pressed { 0.14 } else { 0.07 }));
        }
        let small = |x: f32| Rect::new(x, r.center().y - 6.5, 13.0, 13.0);
        ui.c.icon(line.icon, small(r.x + 9.0), palette::TEXT);
        ui.c.text(&line.shown, Rect::new(r.x + 30.0, r.y, (r.w - 58.0).max(0.0), r.h), &TextStyle::footnote());
        let done = st.profile.ticked(Tick::Row(i), ui.now);
        ui.c.icon(if done { Icon::Check } else { Icon::Copy }, small(r.right() - 22.0), if done { st.accent } else { palette::TEXT_FAINT });
        if resp.clicked {
            st.profile.show_tick(Tick::Row(i), ui.now);
            st.cmd(Command::Profile(ProfileCmd::Copy(line.copy.clone())));
        }
    }

    // The code.
    let qr = Rect::new(area.right() - QR, area.y, QR, QR);
    let which = if st.profile.wifi { Large::Wifi } else { Large::Chosen };
    match payload(st, which) {
        Some((text, _)) => {
            if draw_qr(ui.c, &mut st.profile.qr, &text, qr, 9.0) && ui.button(wid("profile.qr"), qr).clicked {
                st.profile.large = Some(which);
            }
        }
        None => {
            ui.c.fill_rrect(qr, 9.0, PANEL);
            // The Wi-Fi's password is still on its way: nothing to add.
            if which == Large::Chosen {
                ui.c.icon(Icon::Plus, Rect::from_center(qr.center(), 20.0, 20.0), palette::TEXT_FAINT);
                if ui.button(wid("profile.qr.add"), qr).clicked {
                    open_form(ui, st, 3);
                }
            } else if st.profile.wifi_pass.is_some() {
                // A password no network can have: to the form.
                st.profile.wifi = false;
                open_form(ui, st, WIFI_PASS);
                ui.request_repaint();
            }
        }
    }

    actions(ui, st, Rect::new(area.x, area.bottom() - ACT_H, area.w, ACT_H));

    // Over everything: what a round button is.
    if let Some((r, title)) = hovered {
        let style = TextStyle::caption();
        let w = ui.c.measure(title, &style, 200.0).0 + 14.0;
        let x = (r.center().x - w / 2.0).clamp(area.x, area.right() - w);
        let tip = Rect::new(x, r.bottom() + 3.0, w, 19.0);
        ui.c.fill_rrect(tip, 7.0, Color::rgba(0.2, 0.2, 0.2, 1.0));
        ui.c.text(title, tip, &style.center());
    }
}

/// The photo, the name with its pencil and the two lines.
fn person(ui: &mut Ui, st: &mut AppState, r: Rect) {
    face(ui.c, st, Rect::new(r.center().x - PHOTO / 2.0, r.y, PHOTO, PHOTO));
    let p = &st.settings.profile;
    let style = TextStyle::body().weight(Weight::Semibold);
    let shown = if p.name.is_empty() { "Your name" } else { p.name.as_str() };
    let room = r.w - 17.0;
    let w = ui.c.measure(shown, &style, 2000.0).0.min(room).ceil();
    let line = Rect::new(r.x + (r.w - w - 15.0) / 2.0, r.y + PHOTO + 3.0, w + 1.0, 18.0);
    ui.c.text(shown, line, &style.color(if p.name.is_empty() { palette::TEXT_DIM } else { palette::TEXT }));
    let dim = TextStyle::caption().color(palette::TEXT_DIM).center();
    let mut y = line.bottom();
    for text in [&p.line1, &p.line2] {
        if !text.is_empty() {
            ui.c.text(text, Rect::new(r.x, y, r.w, 15.0), &dim);
            y += 15.0;
        }
    }
    let resp = ui.button(wid("profile.edit"), Rect::new(r.x, line.y - 3.0, r.w, 24.0));
    let ink = if resp.hovered || resp.pressed { palette::TEXT } else { palette::TEXT_DIM };
    ui.c.icon(Icon::Pencil, Rect::new(line.right() + 3.0, line.center().y - 5.5, 11.0, 11.0), ink);
    if resp.clicked {
        open_form(ui, st, 0);
    }
}

/// The form, with the keyboard on `field` (0, the pencil: nowhere).
fn open_form(ui: &mut Ui, st: &mut AppState, field: usize) {
    st.profile.editing = true;
    st.profile.note = None;
    st.profile.tick = None;
    if field > 0 {
        ui.focus_text(wid_n("profile.field", field as u64), value(st, field).chars().count());
    }
}

/// The Wi-Fi has a name to show a code for.
fn wifi_ready(st: &AppState) -> bool {
    !st.settings.profile.wifi_name.trim().is_empty()
}

/// The actions under the card.
fn actions(ui: &mut Ui, st: &mut AppState, r: Rect) {
    let now = ui.now;
    let card = if st.profile.ticked(Tick::Card, now) {
        ("Copied \u{b7} Save as", "Save as", Icon::Download)
    } else if st.profile.ticked(Tick::CardFailed, now) {
        ("That failed", "Failed", Icon::Close)
    } else {
        ("Card as picture", "Picture", Icon::Picture)
    };
    let all = if st.profile.ticked(Tick::All, now) { ("Copied", "Copied", Icon::Check) } else { ("Copy all", "Copy all", Icon::Copy) };
    let labels = [("Save my contact", "Contact", Icon::Person), ("Guest Wi-Fi", "Wi-Fi", Icon::Wifi), card, all];
    let w = (r.w - 3.0 * ACT_GAP) / 4.0;
    let style = TextStyle::new(crate::gfx::ts::FOOTNOTE).weight(Weight::Semibold);
    // Short names together, as soon as one long one doesn't fit.
    let short = ["Save my contact", "Card as picture"].iter().any(|l| ui.c.measure(l, &style, 400.0).0 + 31.0 > w);
    for (i, (long, brief, glyph)) in labels.into_iter().enumerate() {
        let b = Rect::new(r.x + i as f32 * (w + ACT_GAP), r.y, w, r.h);
        // Touch reaches into the gap above and the margin below.
        let hit = Rect::new(b.x - ACT_GAP / 2.0, b.y - 4.0, b.w + ACT_GAP, b.h + 8.0);
        if !act(ui, wid_n("profile.act", i as u64), b, hit, if short { brief } else { long }, glyph) {
            continue;
        }
        match i {
            0 if filled(&st.settings.profile).iter().any(|c| c.0 == Network::Contact) => st.profile.large = Some(Large::Contact),
            0 => open_form(ui, st, PHONE_FIELD),
            1 if wifi_ready(st) => st.profile.large = Some(Large::Wifi),
            1 => open_form(ui, st, WIFI_NAME),
            2 if st.profile.ticked(Tick::Card, now) => st.cmd(Command::Profile(ProfileCmd::SaveCard)),
            2 => st.cmd(Command::Profile(ProfileCmd::CopyCard)),
            _ => {
                st.profile.show_tick(Tick::All, now);
                st.cmd(Command::Profile(ProfileCmd::Copy(st.settings.profile.as_text())));
            }
        }
    }
}

/// A capsule button of the actions' row. True when pressed.
fn act(ui: &mut Ui, id: WidgetId, r: Rect, hit: Rect, label: &str, glyph: Icon) -> bool {
    let resp = ui.button(id, hit);
    let fill = if resp.pressed { 0.22 } else if resp.hovered { 0.15 } else { 0.09 };
    ui.c.fill_rrect(r, r.h / 2.0, Color::white(fill));
    let style = TextStyle::new(crate::gfx::ts::FOOTNOTE).weight(Weight::Semibold);
    let w = ui.c.measure(label, &style, 400.0).0.min(r.w - 25.0);
    let x = r.x + (r.w - w - 19.0) / 2.0;
    ui.c.icon(glyph, Rect::new(x, r.center().y - 6.5, 13.0, 13.0), palette::TEXT);
    ui.c.text(label, Rect::new(x + 19.0, r.y, w + 2.0, r.h), &style);
    resp.clicked
}

fn face(c: &mut Canvas, st: &AppState, r: Rect) {
    match &st.profile.photo {
        Photo::Here(img) => c.image(img, r, r.w / 2.0),
        _ => {
            c.fill_circle(r.center(), r.w / 2.0, palette::SURFACE);
            c.icon(Icon::Person, Rect::from_center(r.center(), r.w * 0.5, r.w * 0.5), Color::white(0.45));
        }
    }
}

/// The code alone, as big as the island gets; a click goes back.
fn large(ui: &mut Ui, st: &mut AppState, area: Rect) {
    let which = st.profile.large.unwrap_or(Large::Chosen);
    let qr = Rect::new(area.center().x - BIG / 2.0, area.y, BIG, BIG);
    match payload(st, which) {
        Some((text, line)) => {
            draw_qr(ui.c, &mut st.profile.qr, &text, qr, 12.0);
            ui.c.text(&line, Rect::new(area.x, qr.bottom() + 10.0, area.w, 20.0), &TextStyle::headline().center());
        }
        // The password is on its way.
        None if which == Large::Wifi && st.profile.wifi_pass.is_none() => {}
        None => {
            st.profile.large = None;
            if which == Large::Wifi {
                open_form(ui, st, WIFI_PASS);
            }
            ui.request_repaint();
            return;
        }
    }
    if ui.button(wid("profile.shrink"), area).clicked {
        st.profile.large = None;
    }
}

/// The code on its white square, each module a whole number of device pixels.
/// The square is part of the bitmap: themes repaint drawn greys but leave
/// images alone, and a code needs its light border. False when `payload`
/// doesn't fit a code.
fn draw_qr(c: &mut Canvas, cache: &mut Option<(String, u32, Image)>, payload: &str, r: Rect, radius: f32) -> bool {
    let scale = c.scale().max(0.5);
    let px = (r.w * scale).round().max(1.0) as u32;
    let kept = cache.as_ref().filter(|(p, side, _)| p == payload && *side == px).map(|k| k.2.clone());
    let img = match kept {
        Some(img) => img,
        None => {
            let Some(qr) = QrMatrix::encode(payload) else { return false };
            let img = ImageData::new(px, px, qr_pixels(&qr, px));
            *cache = Some((payload.to_string(), px, img.clone()));
            img
        }
    };
    // One device pixel per bitmap pixel, on the pixel grid.
    let side = px as f32 / scale;
    let snap = |v: f32| (v * scale).round() / scale;
    c.image(&img, Rect::new(snap(r.center().x - side / 2.0), snap(r.center().y - side / 2.0), side, side), radius);
    true
}

/// A white square `side` pixels wide with the code's modules in its middle.
pub fn qr_pixels(qr: &QrMatrix, side: u32) -> Vec<u8> {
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

// ------------------------------------------------------------------ picture

/// The card as a picture, `CARD_W`×`CARD_H`: the person, the contacts and the
/// chosen network's code. No buttons and nothing of the Wi-Fi.
pub fn draw_card(c: &mut Canvas, st: &mut AppState) {
    c.fill_rect(Rect::new(0.0, 0.0, CARD_W, CARD_H), Color::black(1.0));
    let photo = Rect::new(20.0, 20.0, 56.0, 56.0);
    face(c, st, photo);
    let p = &st.settings.profile;
    let tx = photo.right() + 14.0;
    let tw = CARD_W - tx - 20.0;
    let texts: Vec<&String> = [&p.line1, &p.line2].into_iter().filter(|s| !s.is_empty()).collect();
    let mut y = photo.center().y - (22.0 + texts.len() as f32 * 16.0) / 2.0;
    c.text(&p.name, Rect::new(tx, y, tw, 22.0), &TextStyle::headline());
    y += 22.0;
    for text in texts {
        c.text(text, Rect::new(tx, y, tw, 16.0), &TextStyle::footnote().color(palette::TEXT_DIM));
        y += 16.0;
    }

    let codes = filled(p);
    let rows = lines(st, &codes, chosen(&codes, &p.selected), false);
    let code = card_payload(st);
    let width = if code.is_some() { CARD_QR.x - 36.0 } else { CARD_W - 40.0 };
    let mut y = CARD_H - 20.0 - rows.len() as f32 * 36.0;
    for line in rows {
        c.text(line.title, Rect::new(20.0, y + 2.0, width, 14.0), &TextStyle::caption().color(palette::TEXT_DIM));
        c.text(&line.shown, Rect::new(20.0, y + 17.0, width, 18.0), &TextStyle::body().weight(Weight::Semibold));
        y += 36.0;
    }
    if let Some(text) = code {
        draw_qr(c, &mut None, &text, CARD_QR, 10.0);
    }
}

// ------------------------------------------------------------------ form

/// Is `id` the Wi-Fi password's field? What is pasted there is a secret.
pub fn is_password_field(id: Option<WidgetId>) -> bool {
    id == Some(wid_n("profile.field", WIFI_PASS as u64))
}

/// Field `i`: the name, the two lines, then the networks and the Wi-Fi.
/// `None` leaves its place empty.
fn field(i: usize) -> Option<(Option<Network>, &'static str, Icon, usize)> {
    Some(match i {
        0 => (None, "Your name", Icon::Person, NAME_MAX),
        1 => (None, "A line: what you do", Icon::Script, LINE_MAX),
        2 => (None, "Another: your city", Icon::Pin, LINE_MAX),
        WIFI_NAME => (None, "Guest Wi-Fi: network name", Icon::Wifi, WIFI_NAME_MAX),
        WIFI_PASS => (None, "Wi-Fi password (empty: open)", Icon::Lock, WIFI_PASS_MAX),
        _ => {
            let n = *Network::ALL.get(i - 3)?;
            (Some(n), n.hint(), if n == Network::Contact { Icon::Phone } else { icon(n) }, INPUT_MAX)
        }
    })
}

/// Field `i`'s text.
fn value(st: &AppState, i: usize) -> String {
    let p = &st.settings.profile;
    match i {
        0 => p.name.clone(),
        1 => p.line1.clone(),
        2 => p.line2.clone(),
        WIFI_NAME => p.wifi_name.clone(),
        WIFI_PASS => st.profile.wifi_pass.clone().unwrap_or_default(),
        _ => field(i).and_then(|f| f.0).and_then(|n| p.links.get(n.key()).cloned()).unwrap_or_default(),
    }
}

/// The card's fields, what the focused one will encode, and the photo's
/// buttons; with `done`, a button that closes the form (true once pressed).
pub fn form(ui: &mut Ui, st: &mut AppState, r: Rect, done: bool) -> bool {
    load_photo(ui, st);
    load_wifi(ui, st);
    let accent = st.accent;
    let col_w = (r.w - 8.0) / 2.0;
    let mut focused = None;
    let mut next = None;
    let mut closed = false;
    let mut changed = false;
    for i in 0..FIELDS {
        let Some((net, hint, glyph, max)) = field(i) else { continue };
        let mut text = value(st, i);
        let mut at = Rect::new(r.x + (i % 2) as f32 * (col_w + 8.0), r.y + (i / 2) as f32 * (FIELD_H + ROW_GAP), col_w, FIELD_H);
        let id = wid_n("profile.field", i as u64);
        let resp = if i == WIFI_PASS {
            at.w -= FIELD_H + 2.0;
            let eye = Rect::new(at.right() + 2.0, at.y, FIELD_H, FIELD_H);
            let tint = if st.profile.reveal { accent } else { palette::TEXT_DIM };
            if ui.icon_button(wid("profile.reveal"), eye, Icon::Eye, tint, 15.0).clicked {
                st.profile.reveal = !st.profile.reveal;
            }
            // Not to be typed over before it has been read.
            if st.profile.wifi_pass.is_none() {
                continue;
            }
            if st.profile.reveal {
                ui.text_input_row(id, at, &mut text, hint, max, accent, Some(glyph))
            } else {
                ui.secret_input_row(id, at, &mut text, hint, max, accent, Some(glyph))
            }
        } else {
            ui.text_input_row(id, at, &mut text, hint, max, accent, Some(glyph))
        };
        if resp.focused {
            focused = Some((i, net, text.clone()));
        }
        if resp.submitted {
            next = Some(if field(i + 1).is_some() { i + 1 } else { i + 2 });
        }
        closed |= resp.cancelled;
        if resp.changed && i == WIFI_PASS {
            st.profile.wifi_pass = Some(text.clone());
            st.cmd(Command::Profile(ProfileCmd::SaveWifi(text)));
        } else if resp.changed {
            changed = true;
            let p = &mut st.settings.profile;
            match (i, net) {
                (0, _) => p.name = text,
                (1, _) => p.line1 = text,
                (2, _) => p.line2 = text,
                (WIFI_NAME, _) => p.wifi_name = text,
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
        st.profile.tick = None;
        st.cmd(Command::SaveSettings);
    }
    if let Some(i) = next.filter(|&i| i < FIELDS) {
        ui.focus_text(wid_n("profile.field", i as u64), value(st, i).chars().count());
    }

    // What the focused field's code will say, or why there is none.
    let y = r.y + ROWS as f32 * (FIELD_H + ROW_GAP) + 4.0;
    let (note, bad) = match (&focused, st.profile.note) {
        (Some((_, Some(net), text)), _) if !text.trim().is_empty() => match code(*net, text, &st.settings.profile) {
            Ok(c) if *net == Network::Contact => (format!("The code is a contact card: your name, {}, email and website", c.copy), false),
            Ok(c) => (format!("The code will say {}", c.payload), false),
            Err(why) => (why.to_string(), true),
        },
        (Some((WIFI_NAME | WIFI_PASS, ..)), _) if wifi_ready(st) => match wifi_code(&st.settings.profile.wifi_name, st.profile.wifi_pass.as_deref().unwrap_or_default()) {
            Ok(_) => ("The password is kept encrypted on this PC and only goes into the Wi-Fi code.".to_string(), false),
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
    let photo = [("Choose photo", ProfileCmd::Pick, true), ("Remove photo", ProfileCmd::Remove, has_photo), ("Use my Windows name and photo", ProfileCmd::Windows, true)];
    for (i, (label, cmd, shown)) in photo.into_iter().enumerate() {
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

    fn filled_state() -> AppState {
        let mut st = AppState::new(Default::default(), Default::default());
        let p = &mut st.settings.profile;
        for (k, v) in [("telegram", "sample"), ("phone", "+44 20 7946 0958"), ("email", "alex@example.com")] {
            p.links.insert(k.into(), v.into());
        }
        p.wifi_name = "Guest".into();
        st
    }

    fn shown(st: &AppState, selected: &str, wifi: bool) -> Vec<String> {
        let codes = filled(&st.settings.profile);
        lines(st, &codes, chosen(&codes, selected), wifi).into_iter().map(|l| l.shown).collect()
    }

    #[test]
    fn the_panel_shows_the_chosen_one_then_phone_and_email_each_once() {
        let mut st = filled_state();
        assert_eq!(shown(&st, "telegram", false), ["@sample", "+44 20 7946 0958", "alex@example.com"]);
        assert_eq!(shown(&st, "phone", false), ["+44 20 7946 0958", "alex@example.com"]);
        assert_eq!(shown(&st, "email", false), ["alex@example.com", "+44 20 7946 0958"]);
        assert_eq!(shown(&st, "telegram", true), ["Guest", "+44 20 7946 0958", "alex@example.com"]);
        st.settings.profile.links.remove("phone");
        assert_eq!(shown(&st, "telegram", false), ["@sample", "alex@example.com"]);
        assert_eq!(buttons(&filled(&st.settings.profile)), [Network::Telegram, Network::Email]);
    }

    #[test]
    fn many_buttons_tighten_and_then_wrap() {
        assert_eq!(icon_grid(6, 324.0), (6, ICON_GAP, 1));
        assert_eq!(icon_grid(11, 324.0), (11, ICON_GAP_MIN, 1));
        let (per, gap, rows) = icon_grid(11, 208.0);
        assert!(rows == 2 && per as f32 * (ICON + gap) - gap <= 208.0, "{per} {gap} {rows}");
        // The default island is as high as the drawing.
        assert_eq!(page_height(&filled_state(), 584.0), 139.0);
    }

    #[test]
    fn the_wifi_closes_and_the_password_goes() {
        let mut p = ProfileState { wifi: true, large: Some(Large::Wifi), wifi_pass: Some("sample-pass".into()), reveal: true, ..Default::default() };
        p.hide_wifi();
        assert!(!p.wifi && p.large.is_none());
        p.forget_wifi();
        assert!(p.wifi_pass.is_none() && !p.reveal);
        assert_eq!(format!("{:?}", ProfileCmd::SaveWifi("sample-pass".into())), "SaveWifi");
    }

    #[test]
    fn a_code_keeps_its_quiet_zone_and_its_modules() {
        for side in [QR as u32, (QR * 1.5) as u32] {
            let qr = QrMatrix::encode("https://t.me/sample_user").unwrap();
            let px = qr_pixels(&qr, side);
            let module = side / (qr.size as u32 + 2 * QUIET);
            assert!(module >= 3, "{module} px a module");
            let dark = |x: u32, y: u32| px[((y * side + x) * 4) as usize] == 0;
            for i in 0..side {
                for edge in 0..QUIET * module {
                    assert!(!dark(i, edge) && !dark(edge, i) && !dark(i, side - 1 - edge) && !dark(side - 1 - edge, i));
                }
            }
            let off = (side - qr.size as u32 * module) / 2;
            for y in 0..qr.size {
                for x in 0..qr.size {
                    assert_eq!(dark(off + x as u32 * module + module / 2, off + y as u32 * module + module / 2), qr.get(x, y));
                }
            }
        }
    }
}

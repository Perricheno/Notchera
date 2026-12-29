//! Expanded-island pages. Each page module exposes:
//!
//! ```ignore
//! pub fn height(st: &AppState) -> f32;                        // content height (DIPs)
//! pub fn draw(ui: &mut Ui, st: &mut AppState, area: Rect);    // draw + handle input
//! ```
//!
//! Pages mutate `AppState` directly for local state and push
//! [`crate::commands::Command`]s for side effects (media control, opening
//! files, saving, …).

pub mod addons;
pub mod caffeine;
pub mod calendars;
pub mod card;
#[cfg(windows)]
pub mod clipboard;
#[cfg(windows)]
pub mod control;
pub mod downloads;
pub mod downloads_offer;
pub mod focus;
pub mod health;
pub mod iphone;
pub mod media;
#[cfg(windows)]
pub mod meeting;
#[cfg(windows)]
pub mod player;
pub mod notifications;
#[cfg(windows)]
pub mod profile;
pub mod record;
#[cfg(windows)]
pub mod screentime;
pub mod script;
pub mod settings;
pub mod shelf;
pub mod system;
pub mod tasks;
#[cfg(windows)]
pub mod terminal;
pub mod today;
pub mod usage;
pub mod weather;
pub(crate) mod weather_art;
#[cfg(windows)]
pub mod voice;

use crate::commands::Command;
use crate::gfx::{TextStyle, Weight};
use crate::icons::Icon;
use crate::state::{AppState, Swipe};
use crate::ui::{wid, wid_n, Input, Ui};
use poni_core::datetime::{fmt_clock, fmt_date_short};
use poni_core::geom::{lerp, palette, Color, Point, Rect};

/// Height of the header band (tabs + clock) above the page content. The
/// header row itself is a fixed 36 DIPs ([`header_rect`]); the rest is the
/// 12 DIP gap between the tab pills and the first line of content.
pub const HEADER_H: f32 = 50.0;
/// Height of the header row (the 28 DIP tab pills sit centred in it).
const HEADER_ROW_H: f32 = 36.0;
/// Horizontal padding inside the expanded island, also used below the content.
pub const PAD: f32 = 18.0;

/// The header row inside the expanded island `body`. Fixed size, so changing
/// [`HEADER_H`] only moves the content, never the tabs.
pub fn header_rect(body: Rect) -> Rect {
    Rect::new(body.x + PAD - 6.0, body.y + 6.0, body.w - 2.0 * PAD + 12.0, HEADER_ROW_H)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PageKind {
    Media,
    /// Quick settings: Wi-Fi, Bluetooth, sound, brightness (`pages::control`;
    /// Windows).
    Control,
    /// A terminal in the island (`pages::terminal`; Windows).
    Terminal,
    Today,
    Shelf,
    /// What was copied before (`pages::clipboard`; Windows).
    Clipboard,
    Tasks,
    Focus,
    /// How long the PC and its apps were used (`pages::screentime`; Windows).
    ScreenTime,
    /// The person's own card with a QR code (`pages::profile`; Windows).
    Profile,
    /// AI usage: how much of each AI coding plan is left (`pages::usage`).
    /// In the row while its add-on is on.
    Ai,
    /// The Health add-on's page, while it is on ([`tabs`]): the steps from
    /// the person's phone.
    Health,
    /// The Meeting recorder add-on's page, while it is on ([`tabs`]; Windows).
    Meeting,
    /// Dictation, while that add-on is on ([`tabs`]; Windows).
    Voice,
    /// The System add-on's page, while it is on ([`tabs`]).
    System,
    /// The teleprompter: a script read under the webcam.
    Script,
    /// Screen recording with the recorder app, while its add-on is on
    /// ([`tabs`]): what to record, then the recording under way.
    Record,
    /// Sun & weather, while that add-on is on ([`tabs`]).
    Weather,
    /// The day's caffeine, while the Caffeine add-on is on ([`tabs`]).
    Caffeine,
    /// Links to save as video or sound, while the Downloader add-on is on ([`tabs`]).
    Downloads,
    /// Which apps' notifications show on the island, while Notifications is
    /// on ([`tabs`]; Windows' Store copy only).
    Notifications,
    /// The "+" at the end of the tab row: features to switch on, each of
    /// which downloads only then (`poni_core::addons`).
    Addons,
    /// Behind the gear on the right of the header, never in the tab row.
    Settings,
}

impl PageKind {
    /// The tab row's order: the island's own pages, then the add-ons' pages
    /// and the "+".
    pub const ALL: [PageKind; 23] = [
        PageKind::Media,
        PageKind::Control,
        PageKind::Terminal,
        PageKind::Today,
        PageKind::Shelf,
        PageKind::Clipboard,
        PageKind::Tasks,
        PageKind::Focus,
        PageKind::ScreenTime,
        PageKind::Profile,
        PageKind::Ai,
        PageKind::Health,
        PageKind::Meeting,
        PageKind::Voice,
        PageKind::System,
        PageKind::Script,
        PageKind::Record,
        PageKind::Weather,
        PageKind::Caffeine,
        PageKind::Downloads,
        PageKind::Notifications,
        PageKind::Addons,
        PageKind::Settings,
    ];

    pub fn key(self) -> &'static str {
        match self {
            PageKind::Media => "media",
            PageKind::Control => "control",
            PageKind::Terminal => "terminal",
            PageKind::ScreenTime => "screentime",
            PageKind::Profile => "profile",
            PageKind::Focus => "focus",
            PageKind::Ai => "ai",
            PageKind::Health => "health",
            PageKind::Meeting => "notes",
            PageKind::Voice => "voice",
            PageKind::Shelf => "shelf",
            PageKind::Clipboard => "clipboard",
            PageKind::Tasks => "tasks",
            PageKind::Today => "today",
            PageKind::System => "system",
            PageKind::Script => "script",
            PageKind::Record => "record",
            PageKind::Weather => "weather",
            PageKind::Caffeine => "caffeine",
            PageKind::Downloads => "downloads",
            PageKind::Notifications => "notifications",
            PageKind::Addons => "addons",
            PageKind::Settings => "settings",
        }
    }

    pub fn from_key(s: &str) -> PageKind {
        // Health took the Water page's place in the tab row.
        // And Sun & weather the one an earlier add-on had (`settings::OLD_TAB`).
        let s = match s.trim() {
            s if s.eq_ignore_ascii_case("water") => "health",
            s if s.eq_ignore_ascii_case(poni_core::settings::OLD_TAB) => "weather",
            s => s,
        };
        Self::ALL.into_iter().find(|p| p.key().eq_ignore_ascii_case(s)).unwrap_or(PageKind::Media)
    }

    pub fn title(self) -> &'static str {
        match self {
            PageKind::Media => "Music",
            PageKind::Control => "Control",
            PageKind::Terminal => "Terminal",
            PageKind::ScreenTime => "Screen time",
            PageKind::Profile => "Profile",
            PageKind::Focus => "Focus",
            PageKind::Ai => "AI",
            PageKind::Health => "Health",
            PageKind::Meeting => "Meeting",
            PageKind::Voice => "Voice",
            PageKind::Shelf => "Shelf",
            PageKind::Clipboard => "Clipboard",
            PageKind::Tasks => "Tasks",
            PageKind::Today => "Today",
            PageKind::System => "System",
            PageKind::Script => "Script",
            PageKind::Record => "Record",
            PageKind::Weather => "Weather",
            PageKind::Caffeine => "Caffeine",
            PageKind::Downloads => "Downloads",
            PageKind::Notifications => "Notifications",
            PageKind::Addons => "Add-ons",
            PageKind::Settings => "Settings",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            PageKind::Media => Icon::Music,
            PageKind::Control => Icon::Sliders,
            PageKind::Terminal => Icon::Terminal,
            PageKind::ScreenTime => Icon::Hourglass,
            PageKind::Profile => Icon::Person,
            PageKind::Focus => Icon::Timer,
            PageKind::Ai => Icon::Ai,
            PageKind::Health => Icon::Steps,
            PageKind::Meeting => Icon::Mic,
            PageKind::Voice => Icon::Dictation,
            PageKind::Shelf => Icon::Tray,
            PageKind::Clipboard => Icon::Clipboard,
            PageKind::Tasks => Icon::ListChecks,
            PageKind::Today => Icon::Calendar,
            PageKind::System => Icon::Gauge,
            PageKind::Script => Icon::Script,
            PageKind::Record => Icon::Recorder,
            PageKind::Weather => Icon::Sun,
            PageKind::Caffeine => Icon::Coffee,
            PageKind::Downloads => Icon::Download,
            PageKind::Notifications => Icon::Bell,
            PageKind::Addons => Icon::Addons,
            PageKind::Settings => Icon::Gear,
        }
    }

    // The Mac app's slide direction; Windows uses [`slide_dir`].
    #[cfg(any(not(windows), test))]
    fn index(self) -> usize {
        Self::ALL.iter().position(|p| *p == self).unwrap_or(0)
    }

    /// Position in the tab row (for slide direction). Settings comes last:
    /// its gear sits right of the tabs.
    #[cfg(any(not(windows), test))]
    pub fn tab_index(self) -> usize {
        self.index()
    }

    /// Has a tab in the header's row (Settings has the gear instead).
    pub fn tabbed(self) -> bool {
        self != PageKind::Settings
    }

    /// Settings can take its tab off the row: every page that has one. An
    /// add-on stays on without its tab.
    pub fn hideable(self) -> bool {
        self.tabbed()
    }

    /// The page an add-on brings.
    pub fn of_addon(self) -> bool {
        use PageKind::*;
        matches!(self, Ai | System | Health | Meeting | Weather | Voice | Script | Record | Caffeine | Downloads)
    }
}

/// The tabs in the header: every page [`offered`] but those Settings took
/// off the row; one of those still shows while its page is open (a file
/// dropped on the island opens the Shelf). Notifications' tab goes with the
/// whole of it ([`AppState::bell_tab`]).
pub fn tabs(st: &AppState) -> Vec<PageKind> {
    row(st, Some(st.page))
}

/// This copy has the page now: an add-on's only while the add-on is on,
/// Notifications only where the copy can read them.
fn offered(p: PageKind, st: &AppState) -> bool {
    match p {
        PageKind::Ai => st.ai_usage_on(),
        PageKind::System => st.system_on(),
        PageKind::Health => st.health_on(),
        PageKind::Meeting => st.meeting_on(),
        PageKind::Weather => st.weather_on(),
        PageKind::Voice => st.voice_on(),
        PageKind::Script => st.script_on(),
        PageKind::Caffeine => st.caffeine_on(),
        PageKind::Downloads => st.downloader_on(),
        PageKind::Record => st.record_on(),
        PageKind::Notifications => st.notify_can || st.bell_tab(),
        // Windows only for now.
        PageKind::Control | PageKind::Terminal | PageKind::ScreenTime | PageKind::Clipboard | PageKind::Profile => cfg!(windows),
        p => p.tabbed(),
    }
}

/// The tabs Settings can switch off now (its tabs row, and Tabs in the
/// Settings window), in the row's order.
pub fn hideable_tabs(st: &AppState) -> Vec<PageKind> {
    ordered(st).into_iter().filter(|&p| p.hideable() && offered(p, st)).collect()
}

/// p has a tab in the row, none counted for being open.
pub fn in_row(st: &AppState, p: PageKind) -> bool {
    row(st, None).contains(&p)
}

/// Where the island goes when its page leaves the row (an add-on switched
/// off, a tab hidden): the first tab, or Settings, where they come back,
/// with every one hidden.
pub fn first_tab(st: &AppState) -> PageKind {
    row(st, None).first().copied().unwrap_or(PageKind::Settings)
}
/// Every page in the person's order (`Settings::tab_order`, page keys, see
/// [`poni_core::settings::ordered`]); Add-ons last whatever it says, and
/// Settings (behind the gear) after it.
fn ordered(st: &AppState) -> Vec<PageKind> {
    // The two that never move are the last of `ALL`.
    let movable = &PageKind::ALL[..PageKind::ALL.len() - 2];
    let mut out = poni_core::settings::ordered(movable, |p| p.key(), &st.settings.tab_order);
    out.extend([PageKind::Addons, PageKind::Settings]);
    out
}
/// Which way pages slide from `from` to `to`: +1 when `to` sits to the right.
pub fn slide_dir(from: PageKind, to: PageKind, st: &AppState) -> f32 {
    let order = ordered(st);
    let at = |p| order.iter().position(|t| *t == p);
    if at(to) > at(from) {
        1.0
    } else {
        -1.0
    }
}

/// A finger's swipe across the open page, `dx` / `dy` DIPs from where it
/// landed, lifting at `vx` DIPs per second across: `Some(true)` steps to the
/// next page (swiped left), `Some(false)` to the one before, `None` stays.
/// A long swipe steps, and so does a short quick flick; flicking back before
/// lifting takes it back.
pub fn swipe_step(dx: f32, dy: f32, vx: f32) -> Option<bool> {
    const FAR: f32 = 60.0;
    const SHORT: f32 = 20.0;
    const FLICK: f32 = 500.0;
    if dx.abs() < SHORT || dx.abs() <= dy.abs() * 1.2 {
        return None;
    }
    let flick = vx.abs() >= FLICK;
    if flick && vx.signum() != dx.signum() {
        return None;
    }
    (dx.abs() >= FAR || flick).then_some(dx < 0.0)
}

fn row(st: &AppState, open: Option<PageKind>) -> Vec<PageKind> {
    hideable_tabs(st)
        .into_iter()
        .filter(|&p| (p != PageKind::Notifications || st.bell_tab()) && (!st.tab_hidden(p) || open == Some(p)))
        .collect()
}
/// The tab after (or before) `p` among [`tabs`], wrapping around.
pub fn step_tab(p: PageKind, st: &AppState, forward: bool) -> PageKind {
    let tabs = tabs(st);
    let n = tabs.len();
    let i = tabs.iter().position(|t| *t == p).unwrap_or(0);
    if n == 0 {
        return p;
    }
    tabs[if forward { (i + 1) % n } else { (i + n - 1) % n }]
}

/// The page beside page under a finger that has gone going across. A
/// swipe already under way keeps the one it shows: a hidden page just left
/// is no longer in the row to be stepped back to.
pub fn swipe_neighbour(st: &AppState, page: PageKind, going: f32) -> PageKind {
    match st.ui.swipe {
        Some(s) if s.page == page && s.other != page && s.dx != 0.0 && (s.dx < 0.0) == (going < 0.0) => s.other,
        _ => step_tab(page, st, going < 0.0),
    }
}

pub fn content_height(p: PageKind, st: &AppState) -> f32 {
    match p {
        #[cfg(windows)]
        PageKind::Media => player::height(st),
        #[cfg(not(windows))]
        PageKind::Media => media::height(st),
        #[cfg(windows)]
        PageKind::Control => control::height(st),
        #[cfg(windows)]
        PageKind::Terminal => terminal::height(st),
        #[cfg(windows)]
        PageKind::ScreenTime => screentime::height(st),
        #[cfg(windows)]
        PageKind::Clipboard => clipboard::height(st),
        #[cfg(windows)]
        PageKind::Profile => profile::height(st),
        #[cfg(not(windows))]
        PageKind::Control | PageKind::Terminal | PageKind::ScreenTime | PageKind::Clipboard | PageKind::Profile => 0.0,
        PageKind::Focus => focus::height(st),
        PageKind::Ai => usage::height(st),
        PageKind::Shelf => shelf::height(st),
        PageKind::Tasks => tasks::height(st),
        PageKind::Today => today::height(st),
        PageKind::System => system::height(st),
        PageKind::Health => health::height(st),
        #[cfg(windows)]
        PageKind::Meeting => meeting::height(st),
        #[cfg(windows)]
        PageKind::Voice => voice::height(st),
        #[cfg(not(windows))]
        PageKind::Voice => 0.0,
        #[cfg(not(windows))]
        PageKind::Meeting => 0.0,
        PageKind::Script => script::height(st),
        PageKind::Record => record::height(st),
        PageKind::Weather => weather::height(st),
        PageKind::Caffeine => caffeine::height(st),
        PageKind::Downloads => downloads::height(st),
        PageKind::Notifications => notifications::height(st),
        PageKind::Addons => addons::height(st),
        PageKind::Settings => settings::height(st),
    }
}

/// The next time (mono seconds) the expanded `page` changes on its own and
/// needs a frame without input, if any (e.g. an Undo pill expiring). Meant
/// for the app's wake timer; until it asks, such changes show on the next
/// repaint.
pub fn next_wake(page: PageKind, st: &AppState) -> Option<f64> {
    match page {
        PageKind::Tasks => tasks::next_wake(st),
        #[cfg(windows)]
        PageKind::Profile => profile::next_wake(st),
        PageKind::Today => today::next_wake(st),
        #[cfg(windows)]
        PageKind::Ai => usage::next_wake(st),
        #[cfg(windows)]
        PageKind::Meeting => meeting::next_wake(st),
        #[cfg(windows)]
        PageKind::Voice => voice::next_wake(st),
        #[cfg(windows)]
        PageKind::Control => control::next_wake(st),
        #[cfg(windows)]
        PageKind::Terminal => terminal::next_wake(st),
        #[cfg(windows)]
        PageKind::ScreenTime => screentime::next_wake(st),
        #[cfg(windows)]
        PageKind::Clipboard => clipboard::next_wake(st),
        PageKind::Shelf => shelf::next_wake(st),
        PageKind::Script => script::next_wake(st),
        PageKind::Record => record::next_wake(st),
        PageKind::Weather => weather::next_wake(st),
        PageKind::Downloads => downloads::next_wake(st),
        #[cfg(windows)]
        PageKind::Media => player::next_wake(st),
        _ => None,
    }
}

/// A page switch in progress: the page we came from, 0..1 progress, and the
/// slide direction (+1 = moving to a tab on the right).
#[derive(Clone, Copy, Debug)]
pub struct PageTransition {
    pub from: PageKind,
    pub t: f32,
    pub dir: f32,
}

/// How far (DIPs) pages slide during a switch.
const SLIDE: f32 = 20.0;
/// The old page is gone by this much of the switch...
const OUT_END: f32 = 0.4;
/// ...while the new one fades in over this window.
const IN_START: f32 = 0.1;
const IN_LEN: f32 = 0.5;
/// The header's selection pill and labels settle by this much of the switch.
const TABS_END: f32 = 0.6;

/// Draw the header and the active page inside the expanded island `body`.
/// During a page switch the old page fades out sliding away while the new
/// one fades in; the old page is drawn without input (it can't be clicked).
/// `body` is the island at its final size, so nothing reflows while it opens.
pub fn draw_expanded(ui: &mut Ui, st: &mut AppState, body: Rect, page: PageKind, transition: Option<PageTransition>) {
    if crate::pill::expanded::draw(ui, st, body, page, transition) {
        return;
    }
    let tr = transition.filter(|tr| tr.t < 1.0 && tr.from != page);
    let header = header_rect(body);
    let tip = draw_header(ui, st, header, page, tr);
    draw_pages(ui, st, body, header, page, tr);
    // Hover labels sit on top of the page, outside the content clip.
    if let Some(tip) = tip {
        draw_tip(ui, header, &tip);
    }
}

/// The page content's rect inside the expanded island `body`: below the
/// header band, `PAD` in from the sides and the bottom.
pub(crate) fn content_area(body: Rect) -> Rect {
    Rect::new(body.x + PAD, body.y + HEADER_H, body.w - 2.0 * PAD, (body.h - HEADER_H - PAD).max(0.0))
}

/// The active page in [`content_area`], clipped to the island below the
/// `header` row. During the page switch `tr` (one in progress, as
/// [`draw_expanded`] filters it) the old page fades out sliding away while
/// the new one fades in. Every theme's frame draws its pages with this, so
/// a switch moves the same in all of them.
pub(crate) fn draw_pages(ui: &mut Ui, st: &mut AppState, body: Rect, header: Rect, page: PageKind, tr: Option<PageTransition>) {
    caffeine::put_away(ui, st);
    let area = content_area(body);
    // Content may reach a little above `area` (text boxes whose cap height,
    // not their line box, sits on the content top) but never into the tabs.
    let clip_top = header.bottom() + 2.0;
    ui.c.clip(Rect::new(body.x, clip_top, body.w, (body.bottom() - clip_top).max(0.0)));
    // A swiping finger carries the page, the next one beside it; the slide
    // of a switch then stays out of it.
    if let Some(s) = st.ui.swipe.filter(|s| s.page == page) {
        draw_swiped(ui, st, body, s);
        ui.c.unclip();
        return;
    }
    match tr {
        Some(tr) => {
            // Overlapping smoothstep fades: the summed opacity stays at or
            // above about 0.5, so dense pages don't dip into a muddy grey.
            let out_a = 1.0 - smoothstep(tr.t / OUT_END);
            let in_a = smoothstep((tr.t - IN_START) / IN_LEN);
            let base = ui.c.alpha();
            // Restore (never reset) the transform: the app may be scaling the
            // whole island content while it opens.
            let m0 = ui.c.save_transform();
            if out_a > 0.0 {
                // Outgoing page: ghost UI (no input, throwaway hit list).
                let mut ghost_input = Input::default();
                let mut ghost_hits = Vec::new();
                let now = ui.now;
                let mut ghost = Ui::new(&mut *ui.c, &mut ghost_input, &mut ghost_hits, now);
                ghost.c.set_alpha(base * out_a);
                ghost.c.translate(-tr.dir * SLIDE * (1.0 - out_a), 0.0);
                draw_page(&mut ghost, st, area, tr.from);
                ghost.c.restore_transform(m0);
            }
            // The new page always draws (even fully transparent) so its hit
            // regions and animation state stay continuous.
            ui.c.set_alpha(base * in_a);
            ui.c.translate(tr.dir * SLIDE * (1.0 - in_a), 0.0);
            draw_page(ui, st, area, page);
            ui.c.restore_transform(m0);
            ui.c.set_alpha(base);
            ui.request_anim();
        }
        None => draw_page(ui, st, area, page),
    }
    ui.c.unclip();
}

/// Both pages of a swipe, each laid out at its own height.
fn draw_swiped(ui: &mut Ui, st: &mut AppState, body: Rect, s: Swipe) {
    let area = |h: f32| content_area(Rect::new(body.x, body.y, body.w, h));
    let m0 = ui.c.save_transform();
    // Beside it, a ghost: no input, nothing started, nothing asked for.
    let side = if s.dx < 0.0 { body.w } else { -body.w };
    if s.other != s.page {
        let (mut input, mut hits) = (Input::default(), Vec::new());
        let (asked, now) = (st.cmds.len(), ui.now);
        let mut ghost = Ui::new(&mut *ui.c, &mut input, &mut hits, now);
        ghost.preview = true;
        ghost.c.translate(s.dx + side, 0.0);
        draw_page(&mut ghost, st, area(s.other_h), s.other);
        ghost.c.restore_transform(m0);
        st.cmds.truncate(asked);
    }
    ui.c.translate(s.dx, 0.0);
    draw_page(ui, st, area(s.h), s.page);
    ui.c.restore_transform(m0);
}

pub(crate) fn draw_page(ui: &mut Ui, st: &mut AppState, area: Rect, page: PageKind) {
    match page {
        #[cfg(windows)]
        PageKind::Media => player::draw(ui, st, area),
        #[cfg(not(windows))]
        PageKind::Media => media::draw(ui, st, area),
        #[cfg(windows)]
        PageKind::Control => control::draw(ui, st, area),
        #[cfg(windows)]
        PageKind::Terminal => terminal::draw(ui, st, area),
        #[cfg(windows)]
        PageKind::ScreenTime => screentime::draw(ui, st, area),
        #[cfg(windows)]
        PageKind::Clipboard => clipboard::draw(ui, st, area),
        #[cfg(not(windows))]
        PageKind::Control | PageKind::Terminal | PageKind::ScreenTime | PageKind::Clipboard => {}
        PageKind::Focus => focus::draw(ui, st, area),
        #[cfg(windows)]
        PageKind::Profile => profile::draw(ui, st, area),
        #[cfg(not(windows))]
        PageKind::Profile => {}
        PageKind::Ai => usage::draw(ui, st, area),
        PageKind::Shelf => shelf::draw(ui, st, area),
        PageKind::Tasks => tasks::draw(ui, st, area),
        PageKind::Today => today::draw(ui, st, area),
        PageKind::System => system::draw(ui, st, area),
        PageKind::Health => health::draw(ui, st, area),
        #[cfg(windows)]
        PageKind::Meeting => meeting::draw(ui, st, area),
        #[cfg(windows)]
        PageKind::Voice => voice::draw(ui, st, area),
        #[cfg(not(windows))]
        PageKind::Meeting => {}
        #[cfg(not(windows))]
        PageKind::Voice => {}
        PageKind::Script => script::draw(ui, st, area),
        PageKind::Record => record::draw(ui, st, area),
        PageKind::Weather => weather::draw(ui, st, area),
        PageKind::Caffeine => caffeine::draw(ui, st, area),
        PageKind::Downloads => downloads::draw(ui, st, area),
        PageKind::Notifications => notifications::draw(ui, st, area),
        PageKind::Addons => addons::draw(ui, st, area),
        PageKind::Settings => settings::draw(ui, st, area),
    }
}

pub fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

fn smoothstep(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Round to the device-pixel grid.
pub(crate) fn snap(v: f32, scale: f32) -> f32 {
    (v * scale).round() / scale
}

// ---------------------------------------------------------------- header

const TAB_H: f32 = 28.0;
/// Inactive tabs are bare icons in a 30 DIP slot.
const TAB_W: f32 = 30.0;
const TAB_GAP: f32 = 2.0;
const TAB_ICON: f32 = 16.0;
/// The active tab's label starts this far in and ends `TAB_LABEL_END` before its edge.
const TAB_LABEL_X: f32 = 28.0;
const TAB_LABEL_END: f32 = 12.0;
/// Clock to date, and date (or clock) to the Settings button, which sits
/// right of the pin.
const DATE_GAP: f32 = 12.0;
const PIN_GAP: f32 = 10.0;
const PIN: f32 = 28.0;
const GEAR: f32 = 28.0;
const GEAR_GAP: f32 = 2.0;
/// The previous / next page buttons at the ends of the tab row, shown where
/// there is room, and when the row holds more tabs than fit.
const CHEVRON_W: f32 = 24.0;
const CHEVRON_GAP: f32 = 2.0;
/// A scrolled tab row keeps this much of the neighbouring tab in sight.
const TAB_PEEK: f32 = 24.0;
/// Hover labels: dwell, fade-in, capsule metrics.
const TIP_DELAY: f64 = 0.4;
const TIP_FADE: f64 = 0.12;
pub(crate) const TIP_H: f32 = 22.0;
pub(crate) const TIP_PAD: f32 = 8.0;
const TIP_RADIUS: f32 = 8.0;
/// White 0.16 over the black island, made opaque so page text can't show through.
pub(crate) const TIP_FILL: Color = Color::rgba(0.16, 0.16, 0.16, 1.0);
/// `tab_hover` slots of the pin and Settings buttons (tabs use their place in the row).
const PIN_SLOT: usize = PageKind::ALL.len();
const GEAR_SLOT: usize = PIN_SLOT + 1;
/// The Settings button's widget id (the self-test clicks it).
pub const GEAR_ID: &str = "header.gear";

/// A hover label waiting to be painted above the page.
pub(crate) struct Tip {
    pub(crate) anchor: Rect,
    pub(crate) text: &'static str,
    pub(crate) alpha: f32,
}

/// Tab slots (x, width) of `tabs`, with `active` showing its label.
fn tab_layout(ui: &mut Ui, x0: f32, tabs: &[PageKind], active: PageKind, label_st: &TextStyle, scale: f32) -> Vec<(f32, f32)> {
    let mut x = x0;
    tabs.iter()
        .map(|&p| {
            let w = if p == active { snap(TAB_LABEL_X + ui.c.measure(p.title(), label_st, 200.0).0 + TAB_LABEL_END, scale) } else { TAB_W };
            let slot = (snap(x, scale), w);
            x += w + TAB_GAP;
            slot
        })
        .collect()
}

/// How far a tab row `total` wide, seen through `view`, is scrolled so that
/// the tab at `x`..`x + w` (from the row's start) shows: as little as that
/// takes from `scroll`, where it is now.
fn tab_scroll(scroll: f32, x: f32, w: f32, total: f32, view: f32) -> f32 {
    let most = (total - view).max(0.0);
    let lowest = x + w + TAB_PEEK - view;
    let highest = x - TAB_PEEK;
    scroll.max(lowest).min(highest).clamp(0.0, most)
}

/// Tabs on the left; pin, date and clock on the right. During a page switch
/// the tabs re-flow, the selection pill slides and the labels cross-fade.
/// Returns the hover label to paint once the page is drawn.
pub(crate) fn draw_header(ui: &mut Ui, st: &mut AppState, r: Rect, page: PageKind, tr: Option<PageTransition>) -> Option<Tip> {
    let scale = ui.c.scale().max(0.5);
    let cy = r.center().y;
    let label_st = TextStyle::body().weight(Weight::Semibold);
    let from = tr.map_or(page, |t| t.from);
    let e = tr.map_or(1.0, |t| ease_out_cubic(t.t / TABS_END));
    let row = self::tabs(st);
    let mut lay_from = tab_layout(ui, 0.0, &row, from, &label_st, scale);
    let mut lay_to = if from == page { lay_from.clone() } else { tab_layout(ui, 0.0, &row, page, &label_st, scale) };
    // A page that isn't in the row counts as the first tab.
    let place = |p: PageKind| row.iter().position(|t| *t == p).unwrap_or(0);
    let (fi, pi) = (place(from), place(page));
    // A hidden page just left has no tab to glide or fade from.
    let from_in = row.contains(&from);

    // Right side: the clock ends on the content column's right edge (where
    // every page's trailing control ends). Today already shows the date
    // large, so the header leaves it out there; a full tab row does too.
    let right = r.right() - 6.0;
    let time = fmt_clock(&st.local, st.settings.use_24h);
    let time_st = TextStyle::body().weight(Weight::Semibold).tabular().right();
    let tw = ui.c.measure(&time, &time_st, 200.0).0;
    let date = fmt_date_short(&st.local);
    let date_st = TextStyle::footnote().color(palette::TEXT_DIM).right();
    let dw = ui.c.measure(&date, &date_st, 200.0).0;

    let width = |lay: &[(f32, f32)]| lay.last().map_or(0.0, |s| s.0 + s.1);
    let (total_from, total_to) = (width(&lay_from), width(&lay_to));
    let natural = total_from.max(total_to);
    // What the row may take beside the pin, the gear and the clock.
    let room = (right - tw - PIN_GAP - GEAR - GEAR_GAP - PIN - 10.0 - r.x).max(0.0);
    let date_fits = natural + DATE_GAP + dw <= room;
    let room = if date_fits { room - DATE_GAP - dw } else { room };
    // The previous / next buttons: where they fit, and on a row that has to
    // scroll (which they also say).
    let chevrons_w = 2.0 * (CHEVRON_W + CHEVRON_GAP);
    let chevrons = !row.is_empty() && (natural + chevrons_w <= room || natural > room);
    let view_w = if chevrons { (room - chevrons_w).max(TAB_W) } else { room };
    let view_x = snap(r.x + if chevrons { CHEVRON_W + CHEVRON_GAP } else { 0.0 }, scale);
    // Scrolled just enough to show the open page's tab (on Settings, as it was).
    let scroll_at = |lay: &[(f32, f32)], i: usize, p: PageKind, total: f32| {
        let (x, w) = lay.get(i).copied().unwrap_or((0.0, TAB_W));
        if p.tabbed() {
            tab_scroll(st.ui.tab_scroll, x, w, total, view_w)
        } else {
            st.ui.tab_scroll.clamp(0.0, (total - view_w).max(0.0))
        }
    };
    let (scroll_from, scroll_to) = (scroll_at(&lay_from, fi, from, total_from), scroll_at(&lay_to, pi, page, total_to));
    if tr.is_none() {
        st.ui.tab_scroll = scroll_to;
    }
    let scroll = snap(lerp(scroll_from, scroll_to, e), scale);
    for s in lay_from.iter_mut().chain(lay_to.iter_mut()) {
        s.0 += view_x - scroll;
    }
    let view = Rect::new(view_x, r.y, view_w.min(lerp(total_from, total_to, e)), r.h);
    let scrolls = natural > view_w;
    let tabs: Vec<Rect> =
        (0..row.len()).map(|i| Rect::new(lerp(lay_from[i].0, lay_to[i].0, e), cy - TAB_H / 2.0, lerp(lay_from[i].1, lay_to[i].1, e), TAB_H)).collect();
    let tabs_end = if chevrons { view.right() + CHEVRON_GAP + CHEVRON_W } else { view.right() };
    if chevrons {
        for (id, x, icon, forward) in [("tabs.prev", r.x, Icon::ChevronLeft, false), ("tabs.next", view.right() + CHEVRON_GAP, Icon::ChevronRight, true)] {
            let at = Rect::new(snap(x, scale), cy - TAB_H / 2.0, CHEVRON_W, TAB_H);
            if ui.icon_button(wid(id), at, icon, palette::TEXT_FAINT, 12.0).clicked {
                st.cmd(Command::SetPage(step_tab(page, st, forward)));
            }
        }
    }

    // How much the selection sits on the gear (Settings) rather than on a tab.
    let on_gear = |p: PageKind| if p.tabbed() { 0.0 } else { 1.0 };
    let gear_k = lerp(on_gear(from), on_gear(page), e);

    // Selection pill, gliding from the old tab to the new one. To or from
    // Settings it stays on its tab and fades while the gear takes it.
    let (a, b) = (if from_in { fi } else { pi }, if page.tabbed() { pi } else { fi });
    // No pill on an empty row (every tab hidden).
    let pill = lay_from.get(a).zip(lay_to.get(b)).map(|(a, b)| Rect::new(lerp(a.0, b.0, e), cy - TAB_H / 2.0, lerp(a.1, b.1, e), TAB_H));
    if scrolls {
        ui.c.clip(view);
    }
    if let Some(pill) = pill.filter(|_| gear_k < 1.0) {
        ui.c.with_alpha(1.0 - gear_k, |c| c.fill_rrect(pill, TAB_H / 2.0, Color::white(0.14)));
    }

    let mut hover: Option<(usize, Rect)> = None;
    for (i, &p) in row.iter().enumerate() {
        let tr = tabs[i];
        let (x0, x1) = (tr.x.max(view.x), tr.right().min(view.right()));
        if scrolls && x1 - x0 < 8.0 {
            continue;
        }
        let shows = if scrolls { Rect::new(x0, tr.y, x1 - x0, tr.h) } else { tr };
        let resp = ui.button(wid_n("tab", i as u64), shows);
        let active = p == page;
        if resp.hovered && !active {
            ui.c.fill_rrect(tr, TAB_H / 2.0, palette::SURFACE);
            hover = Some((i, tr));
        }
        let k = if active { e } else if from_in && i == fi { 1.0 - e } else { 0.0 };
        let ic = if resp.hovered { palette::TEXT } else { Color::lerp(palette::TEXT_FAINT, palette::TEXT, k) };
        let ix = snap(tr.x + (TAB_W - TAB_ICON) / 2.0, scale);
        ui.c.icon(p.icon(), Rect::new(ix, snap(cy - TAB_ICON / 2.0, scale), TAB_ICON, TAB_ICON), ic);
        if resp.clicked && !active {
            st.cmd(Command::SetPage(p));
            if p == PageKind::Terminal {
                st.ui.focus_terminal = true;
            }
        }
    }
    if from_in && (fi != pi || !page.tabbed()) {
        draw_tab_label(ui, from, tabs[fi], &label_st, 1.0 - e);
    }
    if page.tabbed() && !row.is_empty() {
        draw_tab_label(ui, page, tabs[pi], &label_st, e);
    }
    if scrolls {
        ui.c.unclip();
    }

    let mut left = right - tw;
    ui.c.text(&time, Rect::new(right - tw - 4.0, r.y, tw + 4.0, r.h), &time_st);

    let shows_date = |p: PageKind| if p == PageKind::Today { 0.0 } else { 1.0 };
    let date_k = lerp(shows_date(from), shows_date(page), e);
    if date_k > 0.0 && date_fits {
        let date_left = left - DATE_GAP - dw;
        let date_r = Rect::new(date_left - 2.0, r.y, dw + 2.0, r.h);
        ui.c.with_alpha(date_k, |c| c.text(&date, date_r, &date_st));
        left = lerp(left, date_left, date_k);
    }

    let gear_r = Rect::new(snap(left - PIN_GAP - GEAR, scale), cy - GEAR / 2.0, GEAR, GEAR);
    let pin_r = Rect::new(snap(gear_r.x - GEAR_GAP - PIN, scale), cy - PIN / 2.0, PIN, PIN);
    if pin_r.x > tabs_end + 8.0 {
        let pinned = st.pinned;
        let (icon, color) = if pinned { (Icon::PinFill, st.accent) } else { (Icon::Pin, palette::TEXT_FAINT) };
        let resp = ui.icon_button(wid("pin"), pin_r, icon, color, 15.0);
        if resp.hovered {
            hover = Some((PIN_SLOT, pin_r));
        }
        if resp.clicked {
            st.cmd(Command::SetPinned(!pinned));
        }
    }
    // Settings: the gear is lit like a selected tab while its page shows,
    // and a second press goes back to the page it was pressed on. The page
    // has the everyday settings; its last row opens Advanced settings, the
    // window with every setting.
    if gear_r.x > tabs_end + 8.0 {
        if gear_k > 0.0 {
            ui.c.with_alpha(gear_k, |c| c.fill_rrect(gear_r, GEAR / 2.0, Color::white(0.14)));
        }
        let color = Color::lerp(palette::TEXT_FAINT, palette::TEXT, gear_k);
        let resp = ui.icon_button(wid(GEAR_ID), gear_r, Icon::Gear, color, 16.0);
        if resp.hovered {
            hover = Some((GEAR_SLOT, gear_r));
        }
        if resp.clicked {
            if page == PageKind::Settings {
                let back = st.ui.before_settings.take().filter(|p| row.contains(p)).unwrap_or_else(|| first_tab(st));
                st.cmd(Command::SetPage(back));
            } else {
                st.ui.before_settings = Some(page);
                st.cmd(Command::SetPage(PageKind::Settings));
            }
        }
    }

    // Hover labels: after a short dwell over an inactive tab, the pin or the gear.
    let now = ui.now;
    st.ui.tab_hover = match (hover, st.ui.tab_hover) {
        (Some((i, _)), Some((j, t0))) if i == j => Some((j, t0)),
        (Some((i, _)), _) => Some((i, now)),
        (None, _) => None,
    };
    let (slot, anchor) = hover?;
    let since = now - st.ui.tab_hover.map_or(now, |h| h.1);
    if since < TIP_DELAY + TIP_FADE {
        ui.request_anim();
    }
    let alpha = ((since - TIP_DELAY) / TIP_FADE).clamp(0.0, 1.0) as f32;
    if alpha <= 0.0 {
        return None;
    }
    let text = match row.get(slot) {
        Some(p) => p.title(),
        None if slot == GEAR_SLOT && page == PageKind::Settings => "Close settings",
        None if slot == GEAR_SLOT => "Settings",
        None if st.pinned => "Unpin",
        None => "Keep open",
    };
    Some(Tip { anchor, text, alpha })
}

/// A tab's label, faded by `alpha` and cut (not ellipsized) at the tab's
/// current right edge while the tab is narrower than its settled width.
fn draw_tab_label(ui: &mut Ui, p: PageKind, tab: Rect, st: &TextStyle, alpha: f32) {
    if alpha <= 0.01 {
        return;
    }
    let lx = tab.x + TAB_LABEL_X;
    let avail = tab.right() - TAB_LABEL_END + 2.0 - lx;
    if avail <= 0.5 {
        return;
    }
    let lw = ui.c.measure(p.title(), st, 200.0).0;
    let cut = avail < lw + 1.0;
    if cut {
        ui.c.clip(Rect::new(lx, tab.y, avail, tab.h));
    }
    ui.c.with_alpha(alpha, |c| c.text(p.title(), Rect::new(lx, tab.y, lw + 2.0, tab.h), st));
    if cut {
        ui.c.unclip();
    }
}

/// A small capsule centred under the hovered tab (kept within the header's width).
fn draw_tip(ui: &mut Ui, header: Rect, tip: &Tip) {
    let scale = ui.c.scale().max(0.5);
    let st = TextStyle::footnote().center();
    let tw = ui.c.measure(tip.text, &st, 300.0).0;
    let w = snap((tw + 2.0 * TIP_PAD).ceil(), scale);
    let x = (tip.anchor.center().x - w / 2.0).clamp(header.x, (header.right() - w).max(header.x));
    let r = Rect::new(snap(x, scale), snap(header.bottom() + 4.0, scale), w, TIP_H);
    ui.c.with_alpha(tip.alpha, |c| {
        c.fill_rrect(r, TIP_RADIUS, TIP_FILL);
        c.text(tip.text, r, &st);
    });
}

/// Shared helper: a centred, dim placeholder message with an icon.
pub fn empty_state(ui: &mut Ui, area: Rect, icon: Icon, title: &str, hint: &str) {
    let c = area.center();
    ui.c.icon(icon, Rect::from_center(Point::new(c.x, c.y - 22.0), 26.0, 26.0), Color::white(0.35));
    ui.c.text(title, Rect::new(area.x, c.y - 4.0, area.w, 20.0), &TextStyle::headline().center());
    ui.c.text(hint, Rect::new(area.x, c.y + 16.0, area.w, 18.0), &TextStyle::footnote().color(palette::TEXT_DIM).center());
}

#[cfg(test)]
mod tests {
    use super::*;
    use poni_core::settings::Settings;
    use poni_core::store::Store;

    fn state() -> AppState {
        AppState::new(Settings::default(), Store::default())
    }

    #[test]
    fn the_row_is_the_island_s_own_pages_then_the_add_ons_then_the_plus() {
        use PageKind::*;
        let mut st = state();
        assert_eq!(tabs(&st), [Media, Control, Terminal, Today, Shelf, Clipboard, Tasks, Focus, ScreenTime, Profile, Addons]);
        st.settings.addons.insert("ai".into(), true);
        assert_eq!(tabs(&st), [Media, Control, Terminal, Today, Shelf, Clipboard, Tasks, Focus, ScreenTime, Profile, Ai, Addons]);
        // The other add-ons' pages come after AI, before the "+".
        for id in ["system", "script"] {
            st.addons.insert(id, poni_core::addons::Status::Ready);
        }
        assert_eq!(&tabs(&st)[10..], [Ai, System, Script, Addons]);
        assert_eq!(PageKind::from_key("clipboard"), Clipboard);
        // An island last open on a page this version doesn't have opens on Music.
        for gone in ["oyenza", "stocks"] {
            assert_eq!(PageKind::from_key(gone), Media, "{gone}");
        }
    }

    #[test]
    fn hidden_tabs_leave_the_row_but_not_while_their_page_is_open() {
        use PageKind::*;
        let mut st = state();
        st.settings.hidden_tabs = vec!["today".into(), "tasks".into(), "from-a-newer-one".into()];
        st.page = Focus;
        assert_eq!(tabs(&st), [Media, Control, Terminal, Shelf, Clipboard, Focus, ScreenTime, Profile, Addons]);
        assert_eq!(first_tab(&st), Media);
        // Opened from elsewhere (a notice opens Today): its tab shows while
        // it's open, and stepping on leaves it behind.
        st.page = Today;
        assert_eq!(tabs(&st), [Media, Control, Terminal, Today, Shelf, Clipboard, Focus, ScreenTime, Profile, Addons]);
        st.page = step_tab(Today, &st, true);
        assert_eq!(st.page, Shelf);
        assert!(!tabs(&st).contains(&Today));
        // Every one hidden, Add-ons too: Settings, with an empty row to
        // step along, and a hidden page still opens when something needs it.
        st.settings.hidden_tabs = PageKind::ALL.iter().map(|p| p.key().to_string()).collect();
        assert_eq!(first_tab(&st), Settings);
        st.page = Settings;
        assert!(tabs(&st).is_empty());
        assert_eq!(step_tab(Settings, &st, true), Settings);
        assert_eq!(step_tab(Settings, &st, false), Settings);
        st.page = Shelf;
        assert_eq!(tabs(&st), [Shelf]);
        assert_eq!(step_tab(Shelf, &st, true), Shelf);
        assert!(hideable_tabs(&st).contains(&Addons), "offered back");
        // An add-on's tab is offered only while the add-on is on, and hiding
        // it leaves the add-on on.
        assert!(!hideable_tabs(&st).contains(&Health));
        st.settings.set_addon(poni_core::addons::HEALTH.id, true);
        st.addons.insert(poni_core::addons::HEALTH.id, poni_core::addons::Status::Ready);
        assert!(hideable_tabs(&st).contains(&Health) && !tabs(&st).contains(&Health));
        assert!(st.tab_hidden(Health) && st.health_on());
        st.page = Health;
        assert_eq!(tabs(&st), [Health]);
        let mut settings = poni_core::settings::Settings::default();
        settings.set_addon(poni_core::addons::HEALTH.id, true);
        settings.start_page = "health".into();
        settings.remember_page = false;
        settings.hidden_tabs = vec!["health".into()];
        assert_eq!(AppState::new(settings.clone(), Store::default()).page, Media);
        settings.hidden_tabs = PageKind::ALL.iter().map(|p| p.key().to_string()).collect();
        assert_eq!(AppState::new(settings, Store::default()).page, Settings);        // A start on a hidden page opens on the first tab instead.
        let mut settings = poni_core::settings::Settings::default();
        settings.start_page = "today".into();
        settings.remember_page = false;
        settings.hidden_tabs = vec!["media".into(), "today".into()];
        assert_eq!(AppState::new(settings, Store::default()).page, Control);
    }
    #[test]
    fn a_swipe_with_tabs_hidden_stays_or_keeps_its_neighbour() {
        use PageKind::*;
        let mut st = state();
        st.settings.hidden_tabs = PageKind::ALL.iter().map(|p| p.key().to_string()).collect();
        // All hidden: nowhere to go, from Settings or from an open page.
        for page in [Settings, Shelf] {
            st.page = page;
            assert_eq!((swipe_neighbour(&st, page, -50.0), swipe_neighbour(&st, page, 50.0)), (page, page));
        }
        // Swiped off a hidden Today: it is still the page beside, on its side,
        // though the row no longer has it.
        st.settings.hidden_tabs = vec!["today".into()];
        st.page = Today;
        let next = swipe_neighbour(&st, Today, -50.0);
        assert_eq!(next, Shelf);
        st.page = next;
        st.ui.swipe = Some(Swipe { page: next, other: Today, dx: 200.0, vel: 0.0, h: 200.0, other_h: 200.0 });
        assert_eq!(swipe_neighbour(&st, next, 150.0), Today);
        // Dragged past its place, the other side's page from the row.
        assert_ne!(swipe_neighbour(&st, next, -20.0), Today);
    }

    #[test]
    fn a_picked_order_moves_tabs_their_slides_and_their_steps() {
        use PageKind::*;
        let mut st = state();
        // Focus and Music trade places; Add-ons and Settings stay where they
        // are whatever the list says, and unknown keys are ignored.
        st.settings.tab_order = ["addons", "focus", "nonsense", "media", "settings"].map(String::from).to_vec();
        let row = tabs(&st);
        assert_eq!(row[0], Focus);
        assert_eq!(row.iter().position(|p| *p == Media), Some(7), "{row:?}");
        assert_eq!(row.last(), Some(&Addons));
        assert_eq!(first_tab(&st), Focus);
        assert_eq!(step_tab(Focus, &st, true), Control);
        assert_eq!(step_tab(Focus, &st, false), Addons);
        assert_eq!(slide_dir(Focus, Media, &st), 1.0);
        assert_eq!(slide_dir(Media, Focus, &st), -1.0);
        assert_eq!(slide_dir(Addons, Settings, &st), 1.0);
    }

    #[test]
    fn a_long_swipe_or_a_flick_steps_one_page() {
        // Left goes on, right goes back.
        assert_eq!(swipe_step(-80.0, 5.0, 0.0), Some(true));
        assert_eq!(swipe_step(80.0, -5.0, 0.0), Some(false));
        // Short and slow stays; short and quick is a flick.
        assert_eq!(swipe_step(-40.0, 0.0, -100.0), None);
        assert_eq!(swipe_step(-40.0, 0.0, -900.0), Some(true));
        assert_eq!(swipe_step(-10.0, 0.0, -900.0), None, "a shaky tap");
        // Flicked back before lifting: never mind.
        assert_eq!(swipe_step(-120.0, 0.0, 900.0), None);
        // Mostly up or down is a scroll, not a page.
        assert_eq!(swipe_step(-80.0, 90.0, -900.0), None);
    }

    #[test]
    fn a_full_tab_row_scrolls_just_enough_to_show_the_open_tab() {
        // Ten 30 DIP tabs, 2 apart, seen through 200.
        let (total, view) = (318.0, 200.0);
        let at = |i: usize| i as f32 * 32.0;
        assert_eq!(tab_scroll(0.0, at(0), 30.0, total, view), 0.0);
        assert_eq!(tab_scroll(0.0, at(3), 30.0, total, view), 0.0, "already in sight");
        let last = tab_scroll(0.0, at(9), 30.0, total, view);
        assert_eq!(last, total - view);
        assert_eq!(tab_scroll(last, at(6), 30.0, total, view), last, "stays put while it shows");
        assert_eq!(tab_scroll(last, at(0), 30.0, total, view), 0.0);
        // Room for them all: never scrolled.
        assert_eq!(tab_scroll(50.0, at(9), 30.0, total, 400.0), 0.0);
    }

    #[test]
    fn settings_has_the_gear_not_a_tab() {
        let st = state();
        assert!(!tabs(&st).contains(&PageKind::Settings));
        // Stepping through the tabs never lands on Settings.
        let mut p = PageKind::Media;
        for _ in 0..2 * PageKind::ALL.len() {
            p = step_tab(p, &st, true);
            assert!(p.tabbed(), "stepped onto {p:?}");
        }
    }

    #[test]
    fn settings_keeps_its_key_and_slides_in_from_the_right() {
        assert_eq!(PageKind::from_key("settings"), PageKind::Settings);
        assert!(PageKind::ALL.iter().all(|p| p.tab_index() <= PageKind::Settings.tab_index()));
    }

    #[test]
    fn addons_is_the_last_tab_and_never_makes_the_window_taller() {
        let mut st = state();
        assert_eq!(tabs(&st).last(), Some(&PageKind::Addons));
        assert_eq!(PageKind::from_key("addons"), PageKind::Addons);
        // The window is as tall as the tallest page (System, laid out for
        // whether it shows or not); the add-ons' rows stay under it.
        assert!(content_height(PageKind::Addons, &st) <= content_height(PageKind::System, &st));
        assert!(content_height(PageKind::Caffeine, &st) <= content_height(PageKind::System, &st));
        // Notifications with as many apps as it lists.
        for i in 0..poni_core::notifications::MAX_APPS {
            st.settings.notifications.remember(&format!("App.{i}"), &format!("App {i}"));
        }
        assert!(content_height(PageKind::Notifications, &st) <= content_height(PageKind::System, &st));
    }

    #[test]
    fn ai_has_a_tab_only_while_switched_on_and_never_makes_the_window_taller() {
        let mut st = state();
        assert!(!tabs(&st).contains(&PageKind::Ai), "off until switched on");
        st.settings.set_addon(poni_core::addons::AI_USAGE.id, true);
        assert!(tabs(&st).contains(&PageKind::Ai));
        assert_eq!(PageKind::from_key("ai"), PageKind::Ai);
        assert!(content_height(PageKind::Ai, &st) <= content_height(PageKind::System, &st));
        // An island last open on the AI tab opens on the first tab while it's off.
        let store = Store { last_page: "ai".into(), ..Store::default() };
        let mut settings = Settings { remember_page: true, ..Settings::default() };
        assert_eq!(AppState::new(settings.clone(), store.clone()).page, PageKind::ALL[0]);
        settings.set_addon(poni_core::addons::AI_USAGE.id, true);
        assert_eq!(AppState::new(settings, store).page, PageKind::Ai);
    }

    #[test]
    fn system_and_caffeine_have_a_tab_only_while_their_add_ons_are_on() {
        for (page, addon) in [
            (PageKind::System, poni_core::addons::SYSTEM),
            (PageKind::Health, poni_core::addons::HEALTH),
            (PageKind::Meeting, poni_core::addons::MEETING_NOTES),
            (PageKind::Caffeine, poni_core::addons::CAFFEINE),
        ] {
            let mut st = state();
            assert!(!tabs(&st).contains(&page), "{} is off for everyone until switched on", addon.id);
            st.settings.set_addon(addon.id, true);
            st.addons.insert(addon.id, poni_core::addons::Status::Ready);
            assert!(tabs(&st).contains(&page));
            // An island last open on its page opens on the first tab while it's off.
            let store = Store { last_page: page.key().into(), ..Store::default() };
            let mut settings = Settings { remember_page: true, ..Settings::default() };
            assert_eq!(AppState::new(settings.clone(), store.clone()).page, PageKind::ALL[0]);
            settings.set_addon(addon.id, true);
            assert_eq!(AppState::new(settings, store).page, page);
        }
    }

    #[test]
    fn notifications_is_on_wherever_the_copy_can_read_them_until_switched_off() {
        // The download can't read other apps' notifications: no tab, nothing listens.
        let mut st = state();
        assert!(!st.notifications_on() && !tabs(&st).contains(&PageKind::Notifications));
        assert!(!hideable_tabs(&st).contains(&PageKind::Notifications), "Settings doesn't offer it");
        // The Store copy: on for everyone, without an add-on to switch on.
        st.notify_can = true;
        assert!(st.notifications_on() && tabs(&st).contains(&PageKind::Notifications));
        assert!(hideable_tabs(&st).contains(&PageKind::Notifications));
        // Its chip in Settings' tabs row switches it off, tab and all, even
        // while its page is open.
        st.settings.hidden_tabs = vec!["notifications".into()];
        st.page = PageKind::Notifications;
        assert!(!st.notifications_on() && !tabs(&st).contains(&PageKind::Notifications));
        assert_eq!(first_tab(&st), PageKind::Media);
    }

    #[test]
    fn downloads_has_a_tab_only_while_its_add_on_is_on_and_offered() {
        let (page, addon) = (PageKind::Downloads, poni_core::addons::DOWNLOADER);
        let mut st = state();
        st.settings.set_addon(addon.id, true);
        st.addons.insert(addon.id, poni_core::addons::Status::Ready);
        assert!(!tabs(&st).contains(&page), "a copy that doesn't offer it");
        st.downloader_offered = true;
        assert!(tabs(&st).contains(&page));
        st.addons.insert(addon.id, poni_core::addons::Status::Off);
        assert!(!tabs(&st).contains(&page));
    }

    #[test]
    fn weather_has_a_tab_only_while_its_add_on_is_on() {
        let mut st = AppState::new(Default::default(), Default::default());
        assert!(!tabs(&st).contains(&PageKind::Weather));
        st.addons.insert(poni_core::addons::WEATHER.id, poni_core::addons::Status::Ready);
        let row = tabs(&st);
        assert_eq!(&row[row.len() - 2..], &[PageKind::Weather, PageKind::Addons]);
        // The tab that was there before comes back as this one.
        assert_eq!(PageKind::from_key(poni_core::settings::OLD_TAB), PageKind::Weather);
    }

    #[test]
    fn script_has_a_tab_only_while_its_add_on_is_on() {
        let mut st = state();
        assert!(!tabs(&st).contains(&PageKind::Script), "off for everyone until switched on");
        st.addons.insert("script", poni_core::addons::Status::Ready);
        assert!(tabs(&st).contains(&PageKind::Script));
        assert_eq!(tabs(&st).last(), Some(&PageKind::Addons));
    }

    #[test]
    fn record_has_a_tab_once_the_recorder_is_installed() {
        let mut st = state();
        assert!(!tabs(&st).contains(&PageKind::Record), "no recorder: no tab");
        st.recorder = true;
        assert!(!tabs(&st).contains(&PageKind::Record), "a recorder that never wrote (1.0.0) can't read Record's links");
        st.store.recorder_island = true;
        let row = tabs(&st);
        if cfg!(target_os = "macos") {
            assert!(!row.contains(&PageKind::Record), "Windows only for now");
            return;
        }
        assert!(row.contains(&PageKind::Record), "installing the recorder is the switch");
        assert_eq!(row.last(), Some(&PageKind::Addons));
        st.settings.set_addon("recorder", false);
        assert!(!tabs(&st).contains(&PageKind::Record), "switched off: gone");
        st.settings.set_addon("recorder", true);
        st.addons.insert("script", poni_core::addons::Status::Ready);
        let row = tabs(&st);
        let at = |p| row.iter().position(|t| *t == p).unwrap();
        assert_eq!(at(PageKind::Record), at(PageKind::Script) + 1, "beside the Script page");
    }

    #[test]
    fn neither_the_record_page_nor_the_add_ons_make_the_window_taller() {
        let mut st = state();
        st.recorder = true;
        st.store.recorder_island = true;
        let tallest = content_height(PageKind::System, &st);
        assert!(content_height(PageKind::Record, &st) <= tallest);
        assert!(content_height(PageKind::Addons, &st) <= tallest, "{} > {tallest}", content_height(PageKind::Addons, &st));
    }

    #[test]
    fn an_island_last_on_the_script_page_opens_on_the_first_tab_once_it_is_off() {
        let store = Store { last_page: "script".into(), ..Store::default() };
        let mut settings = Settings { remember_page: true, ..Settings::default() };
        assert_eq!(AppState::new(settings.clone(), store.clone()).page, PageKind::ALL[0]);
        settings.set_addon("script", true);
        assert_eq!(AppState::new(settings, store).page, PageKind::Script);
    }

    #[test]
    fn settings_never_makes_the_window_taller() {
        // The window fits the tallest page; System is always 256 DIPs (Settings
        // has three rows of switches since Clipboard history left).
        let mut st = state();
        assert!(content_height(PageKind::Settings, &st) <= content_height(PageKind::System, &st));
        // Nor its new version's row, nor the Update sheet in its place.
        let rel = poni_core::update::Release {
            version: "9.9.9".into(),
            date: String::new(),
            headline: "Something new".into(),
            notes: String::new(),
            windows: None,
            mac: None,
        };
        st.update.offer = Some(rel);
        let row = content_height(PageKind::Settings, &st);
        st.update.sheet = true;
        let sheet = content_height(PageKind::Settings, &st);
        let tallest = content_height(PageKind::System, &st);
        assert!(row <= tallest && sheet <= tallest, "{row} {sheet} > {tallest}");
    }
}

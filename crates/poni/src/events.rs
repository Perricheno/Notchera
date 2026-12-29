//! Messages from service threads to the UI thread.
//!
//! Services hold an [`EventSink`]. `send` pushes onto an mpsc channel and posts
//! `WM_APP_EVENT` to the island window; the UI thread drains the channel.

use crate::gfx::Image;
use crate::state::{MediaSession, PowerState, SysStats};
use poni_core::lrc::Lyrics;
use poni_core::romanize::Ruby;
use poni_core::timeline::Timeline;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc::Sender;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const WM_APP_EVENT: u32 = WM_APP + 1;
pub const WM_APP_FRAME: u32 = WM_APP + 2;
pub const WM_APP_TRAY: u32 = WM_APP + 3;
pub const WM_APP_APPBAR: u32 = WM_APP + 4;

/// `wParam` of a `WM_APP_EVENT` posted by [`wake_ui`]: nothing is in the
/// channel, something on screen only wants a frame.
pub const WAKE_ONLY: usize = 1;

/// The island window, for [`wake_ui`] (0 before it exists).
static UI_WINDOW: AtomicIsize = AtomicIsize::new(0);
/// A wake is posted and no frame has been drawn since.
static WAKE_PENDING: AtomicBool = AtomicBool::new(false);

/// The window [`wake_ui`] wakes.
pub fn set_ui_window(hwnd: HWND) {
    UI_WINDOW.store(hwnd.0 as isize, Ordering::Release);
}

/// Ask the island to draw a frame, from any thread. Cheap to call thousands
/// of times a second (terminal output): at most one message is queued until
/// the island has drawn. The app ignores it while the island is closed or
/// nobody can see it; opening it draws the latest state anyway.
pub fn wake_ui() {
    let h = UI_WINDOW.load(Ordering::Acquire);
    if h == 0 || WAKE_PENDING.swap(true, Ordering::AcqRel) {
        return;
    }
    let posted = unsafe { PostMessageW(SendHwnd(h).hwnd(), WM_APP_EVENT, WPARAM(WAKE_ONLY), LPARAM(0)) };
    if posted.is_err() {
        WAKE_PENDING.store(false, Ordering::Release);
    }
}

/// The island is drawing a frame: the next [`wake_ui`] posts again.
pub fn wake_handled() {
    WAKE_PENDING.store(false, Ordering::Release);
}

/// An HWND that can cross threads (only used for PostMessage).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SendHwnd(pub isize);
unsafe impl Send for SendHwnd {}
unsafe impl Sync for SendHwnd {}

impl SendHwnd {
    pub fn new(h: HWND) -> Self {
        Self(h.0 as isize)
    }
    pub fn hwnd(self) -> HWND {
        HWND(self.0 as *mut core::ffi::c_void)
    }
}

#[derive(Clone)]
pub struct EventSink {
    tx: Sender<AppEvent>,
    hwnd: SendHwnd,
}

impl EventSink {
    pub fn new(tx: Sender<AppEvent>, hwnd: SendHwnd) -> Self {
        Self { tx, hwnd }
    }

    pub fn send(&self, ev: AppEvent) {
        if self.tx.send(ev).is_ok() {
            unsafe {
                let _ = PostMessageW(self.hwnd.hwnd(), WM_APP_EVENT, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub fn hwnd(&self) -> SendHwnd {
        self.hwnd
    }
}

/// What Apple Music said about the user's token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppleMusicStatus {
    /// The token works; Apple's synced lyrics come first from now on.
    Accepted,
    /// Apple refuses the token (expired, signed out, copied wrong).
    Rejected,
    /// Apple couldn't be reached to check; lookups will try again.
    Unreachable,
    /// The token works, but the account gets no lyrics (no subscription?).
    NoAccess,
}

#[derive(Clone, Debug)]
pub enum LyricsResult {
    /// `ruby`: each line's pieces with their readings (empty = none needed).
    /// `wants_ja_readings`: kanji went unread for want of the Japanese
    /// readings add-on (`services::romanize::Pronounced`).
    Found { lyrics: Lyrics, source: String, ruby: Vec<Vec<Ruby>>, wants_ja_readings: bool },
    /// The song is marked instrumental (no words to show).
    Instrumental,
    NotFound,
    Error(String),
}

pub enum AppEvent {
    /// From the island's own player and its workers.
    Player(poni_core::player::PlayerEvent),
    PhoneFolder(crate::services::phone_folder::Event),
    /// The current media session changed (None = nothing playing / no session).
    Media(Option<MediaSession>),
    /// Only the timeline/playback state of the current track changed.
    MediaTimeline { track_key: String, timeline: Timeline },
    /// Album art finished decoding for a track.
    MediaArt { track_key: String, art: Option<Image> },
    Lyrics { track_key: String, result: LyricsResult },
    /// The outcome of checking or using the user's Apple Music token.
    AppleMusic(AppleMusicStatus),
    /// Master volume changed (0..=1).
    Volume { level: f32, muted: bool },
    Power(PowerState),
    Bluetooth { name: String, connected: bool, battery: Option<u8>, audio: bool },
    /// A full-screen app took over (or left) the island's monitor. `true` is
    /// sent again when another window comes to the foreground while the
    /// monitor stays full-screen, so the island can be raised back on top.
    Fullscreen(bool),
    /// Another window came to the foreground on a monitor that isn't
    /// full-screen. It may have made itself topmost and now cover the island.
    Foreground,
    /// Step aside: the app windows at the top edge of the island's monitor
    /// changed (a browser maximized or restored, a window snapped or dragged
    /// to the top). Screen pixels (left, top, right, bottom), each clipped
    /// to the thin band along the edge.
    TopWindows(Vec<[i32; 4]>),
    /// Files dropped on the island.
    ShelfAdd(Vec<String>),
    /// Files are being dragged over the island (true) or left (false).
    DragHover(bool),
    ShelfThumb { path: String, image: Option<Image> },
    Stats(SysStats),
    /// The meeting recording stopped by itself: why (services::meeting).
    MeetingEnded(&'static str),
    /// The System page's latest reading and the minute behind it
    /// (`services::sysmon`, each second while the page is open).
    System(Box<poni_core::sysmon::Monitor>),
    /// Show over games: whether Windows lets Poni read frames (a check, or
    /// the one-time OK's outcome).
    FpsAccess(crate::state::FpsAccess),
    /// Phone drop's server: a phone opened the page, asked, sent, gave up.
    PhonePanel(u64, crate::services::phonedrop::Update),
    HotspotWarning(&'static str),
    Phone(u64, poni_core::phonedrop::Event),
    /// One calendar link read (services/calendars.rs).
    Calendar(crate::services::calendars::Done),
    /// The iPhone opened its setup page or sent something (phonelink).
    Iphone(poni_core::phonelink::server::Event),
    /// The Profile page's photo and Windows account (`services::profile`).
    #[cfg(windows)]
    Profile(crate::services::profile::Report),
    /// Where an add-on's files stand (`services::addons`).
    Addon { id: &'static str, status: poni_core::addons::Status },
    /// What the update file said (`services::update`).
    Update(crate::services::update::UpdateEvent),
    /// Where Windows says the PC is (`services::location`), for Sun & weather.
    Located(crate::services::location::Located),
    /// The forecast for a point, or why there is none (`services::weather`).
    Forecast { lat: f64, lng: f64, got: Result<Box<poni_core::weather::Forecast>, String> },
    /// The places a search found.
    Places { query: String, got: Result<Vec<poni_core::weather::openmeteo::Found>, String> },
    /// The city nearest a location.
    PlaceName { lat: f64, lng: f64, city: Option<poni_core::places::City> },
    /// One of yt-dlp's lines for download `id` (`services::downloader`).
    Download { id: u64, line: poni_core::ytdlp::Line },
    /// yt-dlp for download `id` ended (`ok`: it exited with 0).
    DownloadEnded { id: u64, ok: bool },
    /// Notifications: what Windows allows, and new notifications
    /// (`services::notifications`).
    Notify(crate::services::notifications::NotifyEvent),
    /// The mail watcher's reports, with which watcher sent them.
    /// Dictation: what its threads report (`app_voice.rs`).
    Voice(crate::app::VoiceReport),
    Mail(u32, crate::services::mail::Report),
    /// The AI tab's readings, typed keys and
    /// heads-up notices (`services::usage`).
    Usage(crate::services::usage::UsageEvent),
    /// Who is working now, and which watcher says so (`services::agent_activity`).
    Agents(u32, poni_core::agent_activity::Marks),
    /// What each agent does, while the AI page is open.
    AgentLive(u32, Vec<poni_core::agent_live::Panel>),
    /// Commits, pushes, pulls and lines of today, and which watcher says so
    /// (`services::code_today`).
    Code(u32, Box<crate::services::code_today::Report>),
    /// Something for a mini notice, from the watcher with this number.
    Mini(u32, poni_core::mini::Mini),
    /// The projects in the folder the person picked; `None` = they picked none.
    CodeFolder(Option<Vec<String>>),

    /// Start with Windows is on (true) or off, read for the Settings page.
    Autostart(bool),
    /// Free-form log line from a service thread.
    Log(String),
    /// The Glass theme's screen copy has new pixels (or stopped).
    Backdrop,
}

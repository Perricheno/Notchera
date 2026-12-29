//! Side effects requested by pages; executed by the app after each frame.

use crate::pages::PageKind;
use studio_usage::ProviderId;

#[derive(Clone, Debug, PartialEq)]
pub enum MediaCmd {
    PlayPause,
    Next,
    Prev,
    /// Seek to absolute position in seconds.
    Seek(f64),
    /// The pointer reached the progress bar or the back button: get ready
    /// (Apple Music's own controls are looked up before the press, not during it).
    Prepare,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sound {
    /// Gentle chime (timer finished, reminder).
    Chime,
}

/// Phone drop (the Shelf's phone panel).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhoneCmd {
    /// Start it (or try again after an error).
    Open,
    #[cfg(windows)]
    Fast,
    #[cfg(windows)]
    Joined,
    /// Stop it; files still coming in are dropped.
    Close,
    /// Answer the phone's question.
    Answer { id: u64, accept: bool },
}

/// Requests for one-time codes (`app_mail.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MailCmd {
    /// Sign in with what Settings' two fields hold.
    Connect,
    /// Stop, and erase the saved password.
    Disconnect,
    /// Copy this code.
    Copy(u32),
}

/// Requests for Notifications (`services::notifications`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotifyCmd {
    /// Ask Windows to let the island read notifications (its question).
    Ask,
    /// Look again at what Windows allows: the page opened, and the person
    /// may have changed it in Windows' settings meanwhile.
    Check,
    /// Open Windows' settings for which apps may read notifications.
    OpenWindowsSettings,
}

/// What the AI tab asks for. Hide and Show change `settings.usage`; the rest
/// go to its worker (`services::usage`).
#[derive(Clone, PartialEq)]
pub enum UsageCmd {
    /// Read every service now.
    Refresh,
    /// Keep a key typed for a service, sealed (DPAPI / the keychain), under
    /// its secret name (`usage::KeyAsk::secret`).
    SetKey { secret: &'static str, key: String },
    /// Forget a typed key.
    ClearKey(&'static str),
    /// Start a service's own sign-in on this computer (Claude Code's
    /// `claude auth login`, or the Claude app): `studio_usage::claude::sign_in`.
    SignIn(ProviderId),
    /// Take a service's card off the tab.
    Hide(ProviderId),
    /// Put it back, even when nothing of it is on this computer (a service
    /// that takes a typed key).
    Show(ProviderId),
}

/// Never shows a typed key (a command may end up in the log).
impl std::fmt::Debug for UsageCmd {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UsageCmd::Refresh => f.write_str("Refresh"),
            UsageCmd::SetKey { secret, .. } => write!(f, "SetKey({secret})"),
            UsageCmd::ClearKey(secret) => write!(f, "ClearKey({secret})"),
            UsageCmd::SignIn(id) => write!(f, "SignIn({})", id.key()),
            UsageCmd::Hide(id) => write!(f, "Hide({})", id.key()),
            UsageCmd::Show(id) => write!(f, "Show({})", id.key()),
        }
    }
}


/// The Meeting page's buttons (the Meeting recorder add-on).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeetingCmd {
    Start,
    Stop,
    /// Play the last recording, or open the folder they're in.
    Open,
    Folder,
}

/// Dictation: the Voice page and the island's card (`app_voice.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceCmd {
    /// Start listening, or stop when already listening.
    Toggle,
    Stop,
    Cancel,
    Undo,
    Copy,
    /// Put the card away.
    Dismiss,
    CopyEntry(usize),
    /// Show this page of the history.
    Page(usize),
    ClearHistory,
    NextPack,
    NextLang,
    NextMic,
    /// Wait for a shortcut to be pressed (again: stop waiting).
    CaptureKey,
    /// Leave the shortcut to the app.
    AutoKey,
    NextMode,
    ToggleInsert,
    ToggleHistory,
    /// Pick a WAV file to transcribe.
    File,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Voice(VoiceCmd),
    #[cfg(windows)]
    Profile(crate::pages::profile::ProfileCmd),
    #[cfg(windows)]
    PhoneFolder(crate::services::phone_folder::Action),
    #[cfg(windows)]
    Code(CodeCmd),
    Meeting(MeetingCmd),
    Media(MediaCmd),
    /// The island's own radio, sounds and music (`pages::player`).
    #[cfg(windows)]
    Player(poni_core::player::PlayerCmd),
    /// Open a file/folder with its default handler.
    OpenPath(String),
    /// Show a file in Explorer.
    RevealPath(String),
    /// Begin an OLE drag of these paths out of the island.
    DragOut(Vec<String>),
    /// Request a thumbnail for a shelf item (async; arrives as `AppEvent::ShelfThumb`).
    LoadThumb(String),
    /// Give the island keyboard focus for a text field.
    FocusText,
    /// The Script page's Paste: the clipboard's text, line breaks kept,
    /// becomes the script.
    ScriptPaste,
    /// The Script page's Record: the recorder app records the screen
    RecordScreen,
    /// The Record page's Record: a recording of `settings.record`'s target
    /// with its camera, microphone and system sound (`services::recorder`).
    Record,
    /// Pause, resume or stop the recording under way (the Record page).
    RecordPause,
    RecordResume,
    RecordStop,
    /// Drop keyboard focus.
    BlurText,
    /// Persist `AppState::store` soon.
    SaveStore,
    /// Persist `AppState::settings` now (after a page toggled a setting).
    SaveSettings,
    /// Open the Settings window, or bring it forward (the gear, Windows).
    OpenSettings,
    /// The Settings window, on one section: an empty page's button.
    OpenSection(crate::settings_window::Section),
    SetPage(PageKind),
    /// Keep the island open even when the cursor leaves.
    SetPinned(bool),
    Collapse,
    Play(Sound),
    /// Open a URL in the default browser.
    OpenUrl(String),
    /// Update to the version the update file offers: install it (Windows,
    /// once its Setup is downloaded), or its release page or DMG.
    Update,
    /// Install it the next time the app starts (Windows).
    InstallOnNextStart,
    /// Settings' Check now: read the update file now, as the menu's Check
    /// for updates… does (`AppState::update.said` takes the answer).
    CheckForUpdates,
    /// Start/stop the 1 Hz system-stats sampler.
    WantStats(bool),
    /// Start with Windows on or off (the Settings page's switch).
    SetAutostart(bool),
    /// Open the System page on this module (a Today ring was clicked).
    OpenSystem(poni_core::sysmon::Module),
    /// Request an app's icon for the System page (arrives in `AppState::app_icons`).
    LoadAppIcon(String),
    /// Show over games: find out whether Windows lets Poni read frames
    /// (the answer lands in `AppState::game.access`).
    CheckFps,
    /// Show over games: ask Windows once for the right to read frames.
    AllowFps,
    Phone(PhoneCmd),
    /// Search for a place by name (the answer: `AppEvent::Places`).
    SearchPlaces(String),
    /// Notifications.
    Notify(NotifyCmd),
    /// The mail account and one-time codes.
    Mail(MailCmd),
    Calendar(crate::pages::calendars::CalendarCmd),
    Iphone(crate::pages::iphone::IphoneCmd),
    Usage(UsageCmd),
    /// The Downloads page (`pages::downloads`).
    Download(DownloadCmd),
}

/// What the Downloads page asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum DownloadCmd {
    /// Download `url`'s video or sound.
    Start { url: String, mode: poni_core::ytdlp::Mode },
    /// Stop a download; one still waiting its turn leaves the list (Cancel).
    Stop(u64),
    /// Take a finished, failed or stopped job off the list.
    Remove(u64),
    ClearDone,
    /// Open the finished file, or show it in its folder.
    Open(u64),
    Reveal(u64),
    /// Put the clipboard's link in the page's link field.
    PasteLink,
}

/// What Settings' Code today section asks for.
#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodeCmd {
    /// Let the person pick a folder.
    AddFolder,
}

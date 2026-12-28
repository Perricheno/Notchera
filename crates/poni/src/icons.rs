//! Vector icons on a 24×24 grid as SVG path data: the interface's own, mostly
//! from Phosphor Icons (MIT, `icon_paths.rs`), and the marks of the services
//! the AI tab follows (theirs, see [`service`]).
//!
//! Parts are solid, filled by the non-zero rule (a hole runs the other way
//! round from the outline around it). A part with `fill` off would be a
//! round-capped stroke of [`STROKE`]. Every figure starts with `M`, also right
//! after a `Z`:
//! both renderers would start it where the last segment ended.
//! Geometry is parsed once and cached by [`crate::gfx::Gfx`].

use studio_usage::ProviderId;

pub const STROKE: f32 = 2.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    Play,
    Pause,
    Next,
    Prev,
    Music,
    Lyrics,
    Timer,
    Coffee,
    Steps,
    Tray,
    ListChecks,
    Check,
    CheckCircle,
    Circle,
    Plus,
    Minus,
    Close,
    Clipboard,
    Copy,
    Calendar,
    Clock,
    Cpu,
    Memory,
    Disk,
    Battery,
    Bolt,
    Bluetooth,
    Headphones,
    Volume,
    VolumeLow,
    VolumeMute,
    Pin,
    PinFill,
    Folder,
    File,
    Trash,
    Undo,
    Reset,
    Sliders,
    Open,
    Phone,
    /// Oyenza: show a hidden sum.
    Eye,
    /// Oyenza: money that arrived.
    MoneyIn,
    /// Oyenza: money that went out.
    MoneyOut,
    /// Oyenza: money moved between the person's own wallets.
    Transfer,
    /// Oyenza: a credit card bill.
    Card,
    /// Oyenza: the tab.
    Wallet,
    /// Oyenza: signed out.
    Unlink,
    /// The header's Settings button.
    Gear,
    /// The System tab: a dial with its needle.
    Gauge,
    /// An app whose own icon isn't known.
    App,
    /// The Windows mark, for Windows' own processes in the System page's lists.
    Windows,
    /// The Add-ons tab: three tiles and a plus where the fourth would be.
    Addons,
    /// The Script tab: lines of text with a cue arrow at the line to say.
    Script,
    /// A crescent moon: Prayer times.
    Moon,
    /// Stop (the adzan): a rounded square.
    Stop,
    /// A new version: an arrow down into a tray.
    Download,
    /// Record (Oyenza Studio Recorder): a dot that fits inside `Circle`.
    Record,
    /// The Stocks tab: a line climbing to the right, its arrowhead at the end.
    Stocks,
    /// A magnifying glass: the Stocks page's search.
    Search,
    /// The Record tab: a ring with the record dot inside.
    Recorder,
    /// The Record page's targets: a display, an app window, a dragged-out area.
    Screen,
    AppWindow,
    Area,
    /// The Record page's inputs (system sound is `Volume`).
    Camera,
    Mic,
    /// The Notifications tab: a bell.
    Bell,
    /// The Notes tab (Meeting notes): a page with a sound wave over two lines of text.
    Notes,
    /// Another app's message in a notice: a speech bubble.
    Message,
    /// The AI tab: a spark with a small one beside it.
    Ai,
    /// OpenAI's mark: the Codex card. The marks from here on are the
    /// services' own, one per service ([`service`]).
    OpenAi,
    /// Claude's spark: Claude Code.
    Claude,
    /// OpenCode Go.
    OpenCode,
    /// Gemini's spark: Gemini CLI.
    Gemini,
    /// An arch: Antigravity.
    Antigravity,
    Cursor,
    /// GitHub Copilot.
    Copilot,
    /// Kimi Code.
    Kimi,
    /// Z.ai's GLM plans.
    Zai,
    MiniMax,
    OpenRouter,
    /// The Oyenza mark (Oyen's head): Oyenza Inference. Not the Oyenza tab,
    /// which is `Wallet`.
    Oyenza,
    /// A padlock: an IELTS level not open yet. (The IELTS tab and its answer
    /// button use `Mic`, the Record page's microphone.)
    Lock,
    /// The Terminal tab.
    Terminal,
    /// Quick settings (the Control page).
    Wifi,
    Airplane,
    /// Screen brightness.
    Sun,
    Speaker,
    SpeakerMute,
    MicOff,
    Power,
    /// The Screen time tab.
    Hourglass,
    ChevronLeft,
    ChevronRight,
    ChevronUp,
    ChevronDown,
}

/// A service's mark, for its card on the AI tab and its notices.
pub fn service(id: ProviderId) -> Icon {
    match id {
        ProviderId::Codex => Icon::OpenAi,
        ProviderId::Claude => Icon::Claude,
        ProviderId::OpenCode => Icon::OpenCode,
        ProviderId::Gemini => Icon::Gemini,
        ProviderId::Antigravity => Icon::Antigravity,
        ProviderId::Cursor => Icon::Cursor,
        ProviderId::Copilot => Icon::Copilot,
        ProviderId::Kimi => Icon::Kimi,
        ProviderId::Zai => Icon::Zai,
        ProviderId::MiniMax => Icon::MiniMax,
        ProviderId::OpenRouter => Icon::OpenRouter,
        ProviderId::Oyenza => Icon::Oyenza,
    }
}

pub struct Part {
    pub d: &'static str,
    pub fill: bool,
}

const fn f(d: &'static str) -> Part {
    Part { d, fill: true }
}

include!("icon_paths.rs");

/// Builds a `&'static [Part]` (const-promoted so it can be returned).
macro_rules! p {
    ($($part:expr),* $(,)?) => {{
        const PARTS: &[Part] = &[$($part),*];
        PARTS
    }};
}

pub fn parts(icon: Icon) -> &'static [Part] {
    use Icon::*;
    match icon {
        Play => p![f(PH_PLAY)],
        Pause => p![f(PH_PAUSE)],
        Next => p![f(PH_NEXT)],
        Prev => p![f(PH_PREV)],
        Music => p![f(PH_MUSIC)],
        Lyrics => p![f(PH_LYRICS)],
        Timer => p![f(PH_TIMER)],
        Coffee => p![f(PH_COFFEE)],
        Steps => p![f(PH_STEPS)],
        Tray => p![f(PH_TRAY)],
        ListChecks => p![f(PH_LIST_CHECKS)],
        Check => p![f(PH_CHECK)],
        CheckCircle => p![f(PH_CHECK_CIRCLE)],
        Circle => p![f(PH_CIRCLE)],
        Plus => p![f(PH_PLUS)],
        Minus => p![f(PH_MINUS)],
        Close => p![f(PH_CLOSE)],
        Clipboard => p![f(PH_CLIPBOARD)],
        Copy => p![f(PH_COPY)],
        Calendar => p![f(PH_CALENDAR)],
        Clock => p![f(PH_CLOCK)],
        Cpu => p![f(PH_CPU)],
        Memory => p![f(PH_MEMORY)],
        Disk => p![f(PH_DISK)],
        Battery => p![f(PH_BATTERY)],
        Bolt => p![f(PH_BOLT)],
        Bluetooth => p![f(PH_BLUETOOTH)],
        Headphones => p![f(PH_HEADPHONES)],
        Volume => p![f(PH_VOLUME)],
        VolumeLow => p![f(PH_VOLUME_LOW)],
        VolumeMute => p![f(PH_VOLUME_MUTE)],
        Pin => p![f(PH_PIN)],
        PinFill => p![f(PH_PIN_FILL)],
        Folder => p![f(PH_FOLDER)],
        File => p![f(PH_FILE)],
        Trash => p![f(PH_TRASH)],
        Undo => p![f(PH_UNDO)],
        Reset => p![f(PH_RESET)],
        Sliders => p![f(PH_SLIDERS)],
        Open => p![f(PH_OPEN)],
        Phone => p![f(PH_PHONE)],
        Eye => p![f(PH_EYE)],
        MoneyIn => p![f(PH_MONEY_IN)],
        MoneyOut => p![f(PH_MONEY_OUT)],
        Transfer => p![f(PH_TRANSFER)],
        Card => p![f(PH_CARD)],
        Wallet => p![f(PH_WALLET)],
        Unlink => p![f(PH_UNLINK)],
        Gauge => p![f(PH_GAUGE)],
        App => p![f(PH_APP)],
        Windows => p![f("M4 4h7.5v7.5H4z"), f("M12.5 4H20v7.5h-7.5z"), f("M4 12.5h7.5V20H4z"), f("M12.5 12.5H20V20h-7.5z")],
        Gear => p![f(PH_GEAR)],
        Addons => p![f(PH_ADDONS)],
        Moon => p![f(PH_MOON)],
        Script => p![f(PH_SCRIPT)],
        Stop => p![f("M8.2 6.5h7.6a1.7 1.7 0 0 1 1.7 1.7v7.6a1.7 1.7 0 0 1-1.7 1.7H8.2a1.7 1.7 0 0 1-1.7-1.7V8.2a1.7 1.7 0 0 1 1.7-1.7z")],
        Record => p![f("M6.5 12a5.5 5.5 0 1 0 11 0a5.5 5.5 0 1 0-11 0z")],
        Recorder => p![f(PH_RECORDER)],
        Screen => p![f(PH_SCREEN)],
        AppWindow => p![f(PH_APP_WINDOW)],
        Area => p![f(PH_AREA)],
        Camera => p![f(PH_CAMERA)],
        Mic => p![f(PH_MIC)],
        Download => p![f(PH_DOWNLOAD)],
        Stocks => p![f(PH_STOCKS)],
        Search => p![f(PH_SEARCH)],
        Bell => p![f(PH_BELL)],
        Notes => p![f(PH_NOTES)],
        Message => p![f(PH_MESSAGE)],
        Ai => p![f(PH_AI)],
        OpenAi => p![f(OPENAI)],
        Claude => p![f(CLAUDE)],
        OpenCode => p![f(OPENCODE)],
        Gemini => p![f(GEMINI)],
        Antigravity => p![f(ANTIGRAVITY)],
        Cursor => p![f(CURSOR)],
        Copilot => p![f(COPILOT)],
        Kimi => p![f(KIMI)],
        Zai => p![f(ZAI)],
        MiniMax => p![f(MINIMAX)],
        OpenRouter => p![f(OPENROUTER)],
        Oyenza => p![f(OYENZA)],
        Lock => p![f(PH_LOCK)],
        Terminal => p![f(PH_TERMINAL)],
        Wifi => p![f(PH_WIFI)],
        Airplane => p![f(PH_AIRPLANE)],
        Sun => p![f(PH_SUN)],
        Speaker => p![f(PH_SPEAKER)],
        SpeakerMute => p![f(PH_SPEAKER_MUTE)],
        MicOff => p![f(PH_MIC_OFF)],
        Power => p![f(PH_POWER)],
        Hourglass => p![f(PH_HOURGLASS)],
        ChevronLeft => p![f(PH_CHEVRON_LEFT)],
        ChevronRight => p![f(PH_CHEVRON_RIGHT)],
        ChevronUp => p![f(PH_CHEVRON_UP)],
        ChevronDown => p![f(PH_CHEVRON_DOWN)],
    }
}

// The services' marks are their makers' logos, here only to say which service
// a card or a notice is about. They come from CodexBar's provider icons (MIT,
// github.com/steipete/CodexBar 0.74.1, Sources/CodexBar/Resources/
// ProviderIcon-*.svg): moved onto the grid, rounded to 0.1, holes turned round
// for the non-zero rule and OpenRouter's strokes outlined. OYENZA is the
// Oyenza mark (`poni_core::oyen::mark`) with its small cut's eyes; a test below
// keeps it the same as the mark.
const OPENAI: &str = "M20.4 10.2c.2-.6.2-1.3.2-2-.1-.7-.3-1.4-.7-2-1-1.8-3.2-2.8-5.3-2.3-.5-.7-1.3-1.1-2.1-1.4\
    c-.8-.3-1.7-.3-2.5-.1-.9.1-1.7.5-2.3 1.1-.7.6-1.1 1.3-1.4 2.1-.7.2-1.3.5-1.9.9-.5.4-1 .9-1.4 1.5\
    c-1 1.9-.8 4.2.7 5.8-.3.6-.3 1.3-.3 2 .1.7.3 1.4.7 2 1 1.8 3.2 2.8 5.3 2.3.4.5 1 .9 1.6 1.2.6.3 1.3.5 2 .4\
    c2.2.1 4.1-1.3 4.7-3.4.7-.1 1.3-.4 1.9-.8.6-.4 1-.9 1.4-1.5 1-1.9.8-4.2-.6-5.8ZM13 20.5c-.8 0-1.7-.3-2.3-.9\
    h.1l3.9-2.3c.1 0 .2-.1.2-.2.1-.1.1-.2.1-.3V11.3l1.6.9c.1.1.1.1.1.1v4.5c0 2-1.7 3.7-3.7 3.7ZM5.2 17.1\
    c-.5-.7-.6-1.6-.5-2.4h.2L8.7 17c.1 0 .2.1.4.1.1 0 .2-.1.3-.1l4.7-2.8v1.9c0 .1 0 .1 0 .1l-3.9 2.3\
    c-1.8 1-4 .4-5-1.4Zm-1-8.4c.4-.8 1.1-1.3 1.9-1.6v4.6c0 .1 0 .2.1.3 0 .1.1.2.2.2l4.7 2.7-1.6 1c0 0 0 0-.1 0\
    L5.5 13.6c-1.8-1-2.4-3.2-1.3-5Zm13.4 3.1L12.9 9l1.6-.9c0 0 .1 0 .1 0l3.9 2.3c.6.3 1.1.8 1.4 1.4\
    c.3.7.5 1.3.4 2 0 .7-.3 1.4-.7 1.9-.4.6-1 1-1.6 1.3V12.3c0-.1-.1-.2-.1-.3-.1-.1-.2-.1-.3-.2Zm1.7-2.5h-.1\
    L15.3 7c-.1 0-.2-.1-.3-.1-.2 0-.3.1-.4.1L9.9 9.7V7.9c0-.1 0-.1 0-.1l3.9-2.3c.6-.3 1.3-.5 2-.4\
    c.7 0 1.4.2 2 .6.5.4 1 1 1.2 1.6.3.6.4 1.3.3 2ZM9 12.7l-1.6-.9c-.1 0-.1-.1-.1-.1V7.2c0-.7.2-1.4.6-2\
    c.4-.6.9-1 1.5-1.3.7-.3 1.4-.4 2-.3.7.1 1.4.3 1.9.8h-.1L9.3 6.7c-.1 0-.2.1-.2.2-.1.1-.1.2-.1.3v5.5Zm.9-1.9\
    L12 9.6l2.1 1.2v2.4L12 14.4 9.9 13.2Z";
const CLAUDE: &str = "M5.8 15.4l4-2.3.1-.2-.1-.1H9.6 8.9l-2.3-.1-2-.1-1.9-.1-.5-.1-.4-.6v-.3l.4-.3.6.1 1.3.1\
    l1.9.1 1.5.1 2 .2h.4v-.1l-.1-.1-.1-.1-2-1.3L5.5 8.7 4.4 7.9l-.6-.4-.3-.4-.2-.9.6-.6h.7l.2.1.8.6L7.2 7.5\
    L9.3 9.1l.4.3.1-.1V9.2L9.7 9 8.5 6.9 7.3 4.8l-.6-.9-.1-.5c-.1-.3-.1-.4-.1-.7l.6-.8.4-.1.8.1.4.3.5 1.2.9 1.9\
    l1.3 2.6.4.7.2.8.1.2h.1V9.4L12.3 8l.2-1.8.2-2.3.1-.7.3-.7.6-.4.5.2.4.6v.4l-.3 1.5-.4 2.5L13.6 9h.1l.2-.2\
    l.9-1.1 1.4-1.8.6-.7.7-.8L18 4h.9l.6 1-.3 1-.9 1.2-.7.9-1.1 1.5-.7 1.1.1.1h.2l2.4-.5 1.3-.2 1.6-.3.7.3.1.4\
    l-.3.7-1.7.4-2 .4-2.9.7 1.3.2h.6 1.4l2.6.2.6.4.4.6v.4l-1.1.5-1.4-.3-3.2-.8-1.1-.3h-.2v.1l.9.9 1.7 1.6 2.2 2\
    l.1.5-.3.4-.3-.1-1.9-1.4-.7-.6-1.6-1.4h-.1v.1l.3.6 2 3 .1.9-.1.3-.5.2-.6-.1-1.2-1.7L14 17.1l-.9-1.7-.2.1\
    l-.5 6.2-.3.3-.6.2-.5-.3-.3-.7L11 20l.3-1.7.3-1.3.2-1.6.1-.6h-.1l-1.2 1.7L8.7 19 7.3 20.6l-.4.1-.6-.3v-.5\
    l.4-.5 2-2.6L10 15.2l.8-1-.1-.1-5.4 3.5-1 .1-.4-.4.1-.6.2-.2 1.6-1.1Z";
const OPENCODE: &str = "M18.9 20.8H5.1V3.2H18.9ZM8.5 6.7V17.1h7V6.7Z";
const GEMINI: &str = "M11.6 2.3c.1-.4.7-.4.8 0l.4 1.2c.6 1.7 1.6 3.3 2.9 4.6 1.3 1.4 2.9 2.4 4.6 3l1.3.5\
    c.4.1.4.7 0 .9l-1.3.4c-1.7.7-3.2 1.6-4.5 2.9-1.3 1.3-2.2 2.8-2.8 4.5l-.6 1.4c-.1.4-.7.4-.8 0L11 20.3\
    c-.6-1.7-1.6-3.2-2.8-4.5-1.3-1.3-2.8-2.2-4.5-2.9l-1.3-.4c-.4-.2-.4-.8 0-.9l1.4-.5c1.6-.7 3.1-1.6 4.4-2.9\
    C9.4 6.9 10.4 5.4 11 3.7Z";
const ANTIGRAVITY: &str = "M12 3.4c-.8 0-1.5.4-1.9 1.1L3.3 16.8c-1.1 1.9.3 3.8 2.3 3.8 1 0 1.8-.5 2.4-1.2 1.2-1.4 2.4-2.4 4-2.4\
    s2.8 1 4 2.4c.6.7 1.4 1.2 2.4 1.2 2 0 3.4-1.9 2.3-3.8L13.9 4.5c-.4-.7-1.1-1.1-1.9-1.1Z";
const CURSOR: &str = "M19.8 7.1 12.4 2.9c-.3-.2-.5-.2-.8 0L4.2 7.1c-.2.1-.3.4-.3.6v8.6c0 .2.1.5.3.6l7.4 4.2\
    c.3.2.5.2.8 0l7.4-4.2c.2-.1.3-.4.3-.6V7.7c0-.2-.1-.5-.3-.6Zm-.4.9-7.2 12.4c-.1.1-.2.1-.2 0V12.3\
    c0-.2-.1-.3-.2-.4L4.7 7.8c-.1 0 0-.2.1-.2H19.1c.2 0 .4.3.3.4Z";
const COPILOT: &str = "M18.3 6c1.2 1.3 1.7 2.9 1.9 5.3.5 0 1 .1 1.4.6l.6.8c.2.3.3.6.3.9v2.3c0 .2 0 .3-.1.5\
    c-.1.1-.2.2-.3.3-2.9 2.1-6.5 3.8-10.1 3.8-4 0-8.1-2.3-10.1-3.8-.1-.1-.2-.2-.3-.3-.1-.2-.1-.3-.1-.5V13.6\
    c0-.3.1-.6.3-.9l.6-.8c.4-.5.9-.6 1.4-.6.2-2.4.7-4 1.9-5.3 2.1-2.3 5-2.5 6.3-2.5 1.2 0 4.1.2 6.3 2.5ZM12 9.9\
    c-.2 0-.5 0-.8.1-.1.3-.3.7-.5 1-.4.3-.8.6-1.2.8-.5.1-1 .2-1.5.2-.5 0-1.1-.1-1.6-.4-.4.2-.9.4-.9.9\
    c0 1 0 2 0 3 0 .5 0 1-.1 1.5 0 .3.2.6.5.7 2.2 1 4.2 1.5 6.1 1.5 1.9 0 3.9-.5 6.1-1.5.1 0 .3-.1.3-.2\
    c.1-.2.2-.3.2-.5 0-1.5 0-3-.1-4.5 0-.5-.5-.7-.9-.9-.5.3-1.1.4-1.6.4-.5 0-1-.1-1.5-.2-.4-.2-.8-.5-1.2-.8\
    c-.2-.3-.4-.7-.5-1-.2-.1-.5-.1-.8-.1ZM9.8 13.5c.5 0 .8.4.8.9V16c0 .2 0 .4-.2.6-.2.1-.4.2-.6.2\
    c-.2 0-.4-.1-.6-.2-.2-.2-.3-.4-.3-.6V14.4c0-.5.4-.9.9-.9Zm4.4 0c.4 0 .8.4.8.9V16c0 .2-.1.4-.2.6\
    c-.2.1-.4.2-.6.2-.3 0-.5-.1-.6-.2-.2-.2-.3-.4-.3-.6V14.4c0-.5.4-.9.9-.9Zm-6-7.7c-.9.1-1.7.4-2.1.8\
    c-.9.9-.7 3.3-.2 3.8.5.4 1.1.6 1.8.6.5 0 1.6-.1 2.4-1 .4-.4.6-1.3.6-2.2 0-.8-.2-1.4-.5-1.7\
    c-.4-.3-1.2-.4-2-.3Zm5.6.3c-.3.3-.5.9-.5 1.7 0 .9.2 1.8.6 2.2.3.3.7.6 1.1.7.4.2.9.3 1.3.3.8 0 1.4-.2 1.8-.6\
    c.5-.5.7-2.9-.2-3.8-.4-.4-1.2-.7-2.1-.8-.8-.1-1.6 0-2 .3ZM12 8.1c-.2 0-.5 0-.7 0 0 .1 0 .3 0 .5\
    c0 .1 0 .2 0 .3.3 0 .5 0 .7 0 .2 0 .4 0 .7 0 0-.1 0-.2 0-.3 0-.2 0-.4 0-.5-.2 0-.5 0-.7 0Z";
const KIMI: &str = "M19.5 3c1 0 1.7.8 1.7 1.7 0 1-.7 1.8-1.7 1.8H18c-.1 0-.2-.1-.2-.2V4.7c0-.9.8-1.7 1.7-1.7Z\
    M10 13.1c-.1.1-.1.2 0 .3l5.1 3.7c.5.3 1.1.6 1.8.7.1 0 .1.1.1.2v2.7c0 .2-.1.2-.2.2-1-.1-2.1-.5-3.1-1.1\
    L7.9 15.5c0 0-.1 0-.2 0L5.6 17.7c-.1 0-.1.1-.1.2v2.9c0 .1-.1.2-.2.2H2.9c-.1 0-.1-.1-.1-.2V6.5\
    c0-.2 0-.3.1-.3H5.3c.1 0 .2.1.2.3v6.6c0 .2.2.3.3.2l7-7c0 0 .1-.1.1-.1h3.5c.2 0 .2.3.1.4Z";
const ZAI: &str = "M12.5 4.4 11.2 6.1c-.2.3-.5.5-.9.5H3.5V4.3c-.1.1 9 .1 9 .1Zm8.5 0L10.2 19.7H3L13.8 4.4Z\
    M11.5 19.7l1.3-1.8c.2-.3.5-.5.9-.5h6.8v2.3Z";
const MINIMAX: &str = "M15.7 3.2c1.1 0 1.9.9 1.9 1.9V16c0 .3.3.6.6.6.4 0 .7-.3.7-.6V9.5c0-.5.2-1 .5-1.3\
    c.4-.3.8-.5 1.3-.5.5 0 .9.2 1.3.5.3.3.5.8.5 1.3v5.7c0 .3-.3.6-.6.6-.1 0-.3-.1-.4-.2-.1-.1-.1-.2-.1-.4V9.5\
    c0-.2-.1-.4-.2-.5-.2-.1-.3-.2-.5-.2-.2 0-.4.1-.5.2-.1.1-.2.3-.2.5V16c0 .5-.2.9-.5 1.3-.3.3-.8.5-1.3.5\
    c-.4 0-.9-.2-1.2-.5-.4-.4-.6-.8-.6-1.3V5.1c0-.4-.3-.7-.7-.7-.3 0-.6.3-.6.7V19c-.1 1-.9 1.8-1.8 1.8\
    c-.5 0-1-.2-1.3-.6-.3-.3-.5-.8-.5-1.2V17.3c0-.3.2-.6.5-.6.4 0 .6.3.6.6V19c0 .2.1.4.3.5.2.2.5.2.7 0\
    c.2-.1.3-.3.3-.5V5.1c0-1 .8-1.8 1.8-1.8Zm-4.9 0c1 0 1.8.9 1.8 1.9v10c0 .2-.1.3-.2.4-.1.2-.2.2-.4.2\
    c-.1 0-.3 0-.4-.2-.1-.1-.1-.2-.1-.4V5.1c0-.4-.3-.7-.7-.7-.4 0-.7.3-.7.7V17.3c0 1-.8 1.8-1.8 1.8\
    c-1 0-1.8-.8-1.8-1.8V9.5c0-.2-.1-.4-.2-.5-.2-.1-.3-.2-.5-.2-.2 0-.4.1-.5.2-.1.1-.2.3-.2.5v3.3\
    c0 .5-.2.9-.5 1.3-.4.3-.8.5-1.3.5-.5 0-.9-.2-1.3-.5-.3-.4-.5-.8-.5-1.3V11.6c0-.3.3-.6.6-.6.3 0 .5.3.5.6v1.2\
    c0 .4.3.6.7.6.4 0 .7-.2.7-.6V9.5c0-1 .8-1.8 1.8-1.8 1 0 1.8.8 1.8 1.8v7.8c0 .4.3.7.7.7.3 0 .6-.3.6-.7V5.1\
    c0-1 .9-1.8 1.9-1.8Z";
const OPENROUTER: &str = "M1.9 10.2c-.1 0 0 0 .1 0 .1 0 .2 0 .3-.1.3 0 .6-.1 1-.2.6-.2 1.3-.3 1.8-.7\
    c.4-.2.9-.5 1.3-.7.3-.2.5-.4.8-.6.5-.3 1-.7 1.5-1 .4-.3.8-.6 1.3-.9.4-.2.9-.4 1.3-.5.5-.2.9-.3 1.3-.4\
    c.5 0 .9-.1 1.3-.1.8-.1 1.6-.1 2.4 0 .8 0 1.6.1 2.4.1V8.7c-.8 0-1.7-.1-2.6-.1-.6 0-1.3-.1-2 0\
    c-.5 0-1.1.1-1.6.3-.6.2-1.2.5-1.8.9-.4.4-.9.7-1.4 1.1-.3.2-.6.4-.9.6-.5.3-1 .6-1.5.9-.8.4-1.8.7-2.7 1\
    c-.4.1-.8.2-1.3.3-.3 0-.7.1-1 .1ZM22.2 6.9l-6.1 3.5V3.3ZM1.8 10.2c.3 0 .7.1 1 .1.4.1.9.2 1.3.3\
    c.9.3 1.8.6 2.7 1 .5.3 1 .6 1.5.9.3.2.6.4.9.6.5.4.9.7 1.4 1.1.6.4 1.2.7 1.8.9.5.2 1.1.3 1.6.3.7.1 1.4 0 2 0\
    c.9 0 1.7-.1 2.6-.1v3.6c-.8 0-1.6.1-2.4.1-.8.1-1.6.1-2.4 0-.4 0-.9-.1-1.3-.1-.4-.1-.9-.2-1.3-.4\
    c-.4-.1-.9-.3-1.3-.5-.5-.3-.9-.6-1.4-.9-.4-.3-.9-.7-1.4-1-.3-.2-.6-.4-.8-.6-.4-.2-.9-.5-1.3-.7\
    c-.6-.4-1.2-.5-1.9-.7-.3-.1-.6-.2-.9-.2-.1-.1-.3-.1-.4-.1 0 0-.1 0 0 0Zm20.3 6.9L16 20.7V13.6Z";
const OYENZA: &str = "M16.8 3.1q.5-.6 1.3-.4.8.2 1 .9L21 10.8q0 .1 0 .2.8 1.4.8 3.1 0 4.4-1.9 5.8\
    Q18 21.3 12 21.3q-6 0-7.9-1.4-1.9-1.4-1.9-5.8 0-1.7.8-3.1 0-.1 0-.2l.9-3.3q.1-.2.3-.4L7.9 4.8q.5-.3.8.1\
    l1.5 1.8q.1 0 .1.1 0 0 .1 0 .1.1.1.1 0 0 .1 0 .1 0 .1 0 .6-.1 1.3-.1.7 0 1.3.1 0 0 .1 0 .1 0 .1 0 0 0 .1-.1\
    q.1 0 .1 0 0-.1.1-.1ZM8.3 4.7q0 .1.1.1 0 0 .1 0 0 .1 0 .1.1.1.1.1l.7 1.6q0 .1 0 .1 0 0 0 .1.1.1.1.1\
    q0 0 0 .1 0 0 0 .1 0 0-.1 0 0 .1 0 .1 0 0 0 .1 0 .1 0 .1 0 .1-.1.1 0 .1 0 .1-.1 0-.1.1 0 .1-.1.1-.1.1-.1.1\
    q0 0-.1 0 0 0 0 .1 0 0-.1 0-.1 0-.1 0-.1 0-.1.1 0 0-.1 0-.1 0-.1 0 0 0-.1 0 0 0-.1 0l-3-.6Q5 7.5 5 7.4\
    q0 0-.1 0 0-.1-.1-.1 0 0 0-.1 0-.1 0-.1 0 0-.1-.1 0 0 .1 0 0-.1 0-.1 0 0 0-.1 0-.1.1-.1 0-.1.1-.1L7.9 4.8\
    q0 0 .1-.1 0 0 .1 0 0 0 .1 0 0 0 .1 0ZM7.08 15.22a1.51 1.51 0 1 0 3.02 0a1.51 1.51 0 1 0-3.02 0ZM13.9 15.22\
    a1.51 1.51 0 1 0 3.02 0a1.51 1.51 0 1 0-3.02 0Z";

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: &[Icon] = &[
        Icon::Play, Icon::Pause, Icon::Next, Icon::Prev, Icon::Music, Icon::Lyrics, Icon::Timer, Icon::Coffee, Icon::Steps,
        Icon::Tray, Icon::ListChecks, Icon::Check, Icon::CheckCircle, Icon::Circle, Icon::Plus, Icon::Minus,
        Icon::Close, Icon::Clipboard, Icon::Copy, Icon::Calendar, Icon::Clock, Icon::Cpu, Icon::Memory, Icon::Disk,
        Icon::Battery, Icon::Bolt, Icon::Bluetooth, Icon::Headphones, Icon::Volume, Icon::VolumeLow, Icon::VolumeMute,
        Icon::Pin, Icon::PinFill, Icon::Folder, Icon::File, Icon::Trash, Icon::Undo, Icon::Reset,
        Icon::Sliders, Icon::Open, Icon::Phone, Icon::Eye, Icon::MoneyIn, Icon::MoneyOut, Icon::Transfer, Icon::Card, Icon::Wallet,
        Icon::Unlink, Icon::Gear,
        Icon::Gauge, Icon::App, Icon::Windows, Icon::Addons, Icon::Moon, Icon::Stop, Icon::Script, Icon::Record, Icon::Download,
        Icon::Stocks, Icon::Search,
        Icon::Recorder, Icon::Screen, Icon::AppWindow, Icon::Area, Icon::Camera, Icon::Mic, Icon::Bell, Icon::Notes, Icon::Message,
        Icon::Ai, Icon::OpenAi, Icon::Claude, Icon::OpenCode, Icon::Gemini, Icon::Antigravity, Icon::Cursor, Icon::Copilot, Icon::Kimi, Icon::Zai,
        Icon::MiniMax, Icon::OpenRouter, Icon::Oyenza,
        Icon::Lock,
        Icon::Terminal, Icon::Wifi, Icon::Airplane, Icon::Sun, Icon::Speaker, Icon::SpeakerMute, Icon::MicOff,
        Icon::Power, Icon::Hourglass, Icon::ChevronLeft, Icon::ChevronRight, Icon::ChevronUp, Icon::ChevronDown,
    ];

    #[test]
    fn every_icon_parses() {
        for &i in ALL {
            for p in parts(i) {
                poni_core::svgpath::parse(p.d).unwrap_or_else(|e| panic!("{i:?}: {}", e.0));
            }
        }
    }

    #[test]
    fn every_figure_starts_with_a_move() {
        for &i in ALL {
            for p in parts(i) {
                for (at, _) in p.d.match_indices(|c| c == 'Z' || c == 'z') {
                    let next = p.d[at + 1..].trim_start().chars().next();
                    assert!(matches!(next, None | Some('M' | 'm')), "{i:?}: the figure after byte {at} has no M");
                }
            }
        }
    }

    #[test]
    fn every_service_has_a_mark_of_its_own() {
        let marks: Vec<Icon> = ProviderId::ALL.into_iter().map(service).collect();
        for (n, i) in marks.iter().enumerate() {
            assert!(!marks[..n].contains(i), "{i:?} twice");
            assert!(!parts(*i).is_empty());
        }
    }

    /// OYENZA is `mark::HEAD` and `FOLD` scaled by 3/16 about the mark's centre
    /// (x 0, y -11.04, where the Mac menu bar centres it) onto the grid's, with
    /// the small cut's eyes as circles. If the mark changes, make it again so.
    #[test]
    fn oyenza_is_the_oyenza_mark() {
        use poni_core::oyen::mark;
        use poni_core::svgpath::{parse, Seg};
        // Each figure's end points' bounds, on the grid.
        let figures = |d: &str, on_grid: bool| -> Vec<[f32; 4]> {
            let mut out: Vec<[f32; 4]> = Vec::new();
            for seg in parse(d).unwrap() {
                let (x, y) = match seg {
                    Seg::MoveTo(x, y) => {
                        out.push([f32::MAX, f32::MAX, f32::MIN, f32::MIN]);
                        (x, y)
                    }
                    Seg::LineTo(x, y) | Seg::QuadTo(_, _, x, y) | Seg::CubicTo(_, _, _, _, x, y) | Seg::ArcTo(_, _, _, _, _, x, y) => (x, y),
                    Seg::Close => continue,
                };
                let (x, y) = if on_grid { (x, y) } else { (12.0 + x * 0.1875, 12.0 + (y + 11.04) * 0.1875) };
                let b = out.last_mut().unwrap();
                *b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
            }
            out
        };
        let ours = figures(OYENZA, true);
        let theirs: Vec<[f32; 4]> = [mark::HEAD, mark::FOLD, mark::EYES_SMALL].into_iter().flat_map(|d| figures(d, false)).collect();
        assert_eq!(ours.len(), theirs.len());
        for (n, (a, b)) in ours.iter().zip(&theirs).enumerate() {
            // The eyes are circles here, whose end points sit on their middle line.
            let mid = |b: &[f32; 4]| if n >= 2 { [(b[1] + b[3]) / 2.0; 2] } else { [b[1], b[3]] };
            for (u, v) in [(a[0], b[0]), (a[2], b[2]), (mid(a)[0], mid(b)[0]), (mid(a)[1], mid(b)[1])] {
                assert!((u - v).abs() < 0.06, "figure {n}: {u} where the mark has {v}");
            }
        }
    }
}

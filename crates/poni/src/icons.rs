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
    /// A magnifying glass: the Clipboard page's search.
    Search,
    Calendar,
    #[allow(dead_code)]
    Clock,
    #[allow(dead_code)]
    Cpu,
    #[allow(dead_code)]
    Memory,
    #[allow(dead_code)]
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
    Star,
    StarFill,
    Open,
    Phone,
    Eye,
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
    /// A crescent moon: night.
    Moon,
    /// Stop: a rounded square.
    Stop,
    /// A new version: an arrow down into a tray.
    Download,
    /// Record (the recorder app): a dot that fits inside `Circle`.
    Record,
    /// The Record tab: a ring with the record dot inside.
    Recorder,
    /// The Record page's targets: a display, an app window, a dragged-out area.
    Screen,
    AppWindow,
    Area,
    /// The Record page's inputs (system sound is `Volume`).
    Camera,
    Mic,
    /// Dictation: a voice becoming text, a sound wave before a text cursor.
    Dictation,
    /// The Notifications tab: a bell.
    Bell,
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
    /// A padlock.
    Lock,
    /// Two links of a chain, a USB stick and the Caps Lock key's arrow (mini
    /// notices).
    Link,
    Usb,
    CapsLock,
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
    #[allow(dead_code)]
    Power,
    /// The Screen time tab.
    Hourglass,
    ChevronLeft,
    ChevronRight,
    ChevronUp,
    ChevronDown,
    /// The Profile tab: a head and shoulders.
    Person,
    /// The Profile page's networks and actions, as plain line drawings: a
    /// paper plane, a globe, an envelope, code brackets, a video camera, a
    /// photo camera, two people, a pencil, a picture.
    Send,
    Globe,
    Envelope,
    Brackets,
    Video,
    PhotoCamera,
    People,
    Pencil,
    Picture,
    /// Code today: a commit, a push and a pull.
    Commit,
    ArrowUp,
    ArrowDown,
    /// A liked song.
    Heart,
    HeartFill,
    /// The player: a radio, shuffle, repeat, and the ambient sounds, as line
    /// drawings.
    Radio,
    Shuffle,
    Repeat,
    Rain,
    Storm,
    Sea,
    Wind,
    Tree,
    Crickets,
    Flame,
    Fan,
    BrownNoise,
    WhiteNoise,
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
    }
}

pub struct Part {
    pub d: &'static str,
    pub fill: bool,
}

/// A line: a round-capped stroke of [STROKE].
const fn line(d: &'static str) -> Part {
    Part { d, fill: false }
}

const fn f(d: &'static str) -> Part {
    Part { d, fill: true }
}

include!("icon_paths.rs");
const STAR: &str = "M12 3.2L14.47 9.3L21.04 9.76L15.99 14L17.58 20.39L12 16.9L6.42 20.39L8.01 14L2.96 9.76L9.53 9.3Z";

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
        Person => p![line("M16 8a4 4 0 1 1-8 0a4 4 0 1 1 8 0Z"), line("M4 20c1.2-3.6 4.2-5.5 8-5.5s6.8 1.9 8 5.5")],
        Send => p![line("M21 3L3 10.5l7 2.5l2.5 7L21 3Z"), line("M10 13l4-4")],
        Globe => p![line("M21 12a9 9 0 1 1-18 0a9 9 0 1 1 18 0Z"), line("M3 12h18"), line("M12 3c5 5 5 13 0 18c-5-5-5-13 0-18Z")],
        Envelope => p![line("M3 6h18v12H3Z"), line("M3 7l9 6.5L21 7")],
        Brackets => p![line("M8 7l-5 5l5 5"), line("M16 7l5 5l-5 5")],
        PhotoCamera => p![line("M3 8h4l2-3h6l2 3h4v11H3Z"), line("M15.5 13a3.5 3.5 0 1 1-7 0a3.5 3.5 0 1 1 7 0Z")],
        Pencil => p![line("M4 20l1-4L16 5l3 3L8 19Z"), line("M14 7l3 3")],
        Picture => p![line("M3 5h18v14H3Z"), line("M3 16l5-5l5 5l3-3l5 5")],
        Video => p![line("M3 7h12v10H3Z"), line("M15 11l6-3.5v9L15 13")],
        People => p![line("M12.5 8.5a3.5 3.5 0 1 1-7 0a3.5 3.5 0 1 1 7 0Z"), line("M2.5 19c1-3 3.5-4.5 6.5-4.5s5.5 1.5 6.5 4.5"), line("M16 5.5a3.5 3.5 0 0 1 0 6.5"), line("M18 14.8c1.8.7 3 2.1 3.6 4.2")],
        Commit => p![line("M17.25 12a5.25 5.25 0 1 1-10.5 0a5.25 5.25 0 1 1 10.5 0Z"), line("M1.5 12h5.25"), line("M17.25 12h5.25")],
        ArrowUp => p![line("M12 20.5V4"), line("M5 11l7-7l7 7")],
        ArrowDown => p![line("M12 3.5V20"), line("M5 13l7 7l7-7")],
        Heart => p![line("M12 20C5 15 3 11.6 3 8.8C3 6.3 5 4.5 7.4 4.5c2 0 3.6 1.2 4.6 2.9c1-1.7 2.6-2.9 4.6-2.9C19 4.5 21 6.3 21 8.8c0 2.8-2 6.2-9 11.2Z")],
        HeartFill => p![f("M12 20C5 15 3 11.6 3 8.8C3 6.3 5 4.5 7.4 4.5c2 0 3.6 1.2 4.6 2.9c1-1.7 2.6-2.9 4.6-2.9C19 4.5 21 6.3 21 8.8c0 2.8-2 6.2-9 11.2Z")],
        Radio => p![line("M3 9h18v11H3Z"), line("M6 9l11-5.5"), line("M11 14.5a2.5 2.5 0 1 1-5 0a2.5 2.5 0 1 1 5 0Z"), line("M14 13h4"), line("M14 16.5h4")],
        Shuffle => p![line("M3 17h3.5c4.5 0 6.5-10 11-10H21"), line("M3 7h3.5c1.8 0 3.2 1.4 4.3 3.2"), line("M13.6 14.2c1 1.6 2.3 2.8 3.9 2.8H21"), line("M18.5 4.5L21 7l-2.5 2.5"), line("M18.5 14.5L21 17l-2.5 2.5")],
        Repeat => p![line("M4 12V10a3.5 3.5 0 0 1 3.5-3.5H20"), line("M17 3.5l3 3l-3 3"), line("M20 12v2a3.5 3.5 0 0 1-3.5 3.5H4"), line("M7 14.5l-3 3l3 3")],
        Rain => p![line("M7 14.5h10a3.8 3.8 0 0 0 .5-7.6a5.6 5.6 0 0 0-10.8 1A3.3 3.3 0 0 0 7 14.5Z"), line("M8.5 17.5l-1 3"), line("M13 17.5l-1 3"), line("M17.5 17.5l-1 3")],
        Storm => p![line("M7 14h1.5"), line("M15.5 14H17a3.8 3.8 0 0 0 .5-7.6a5.6 5.6 0 0 0-10.8 1A3.3 3.3 0 0 0 7 14"), line("M13 11l-3 5.5h4L11 22")],
        Sea => p![line("M3 8c2.2-2.4 4-2.4 6 0s3.8 2.4 6 0s3.8-2.4 6 0"), line("M3 13c2.2-2.4 4-2.4 6 0s3.8 2.4 6 0s3.8-2.4 6 0"), line("M3 18c2.2-2.4 4-2.4 6 0s3.8 2.4 6 0s3.8-2.4 6 0")],
        Wind => p![line("M3 8.5h10a2.5 2.5 0 1 0-2.5-2.5"), line("M3 12.5h15a2.8 2.8 0 1 1-2.8 2.8"), line("M3 16.5h7")],
        Tree => p![line("M12 3l5 7h-3l4 6H6l4-6H7Z"), line("M12 16v5")],
        Crickets => p![line("M15 5a7.5 7.5 0 1 0 4.5 11A6.2 6.2 0 0 1 15 5Z"), line("M19 4v3"), line("M17.5 5.5h3")],
        Flame => p![line("M12 3c1 4 6 5.5 6 11a6 6 0 0 1-12 0c0-2.500 1.200-4 2.500-5c.200 1.600 1 2.500 2 3C10 8.500 10.500 5.500 12 3Z"), line("M12 20a2.500 2.500 0 0 1-2.500-2.500c0-1.700 1.500-2.500 2.500-4c1 1.500 2.500 2.300 2.500 4A2.500 2.500 0 0 1 12 20Z")],
        Fan => p![line("M13.500 12a1.500 1.500 0 1 1-3 0a1.500 1.500 0 1 1 3 0Z"), line("M12 10.500C9 9 9 3.500 12 3.500s4 4 1 7.200"), line("M13.300 12.800c2.800-1.800 7.600.900 6.100 3.500s-5.500 1.700-6.800-2.400"), line("M10.700 12.800c.200 3.300-4.500 6.100-6 3.500s1.500-5.700 5.800-4.700")],
        BrownNoise => p![line("M3 12h1.500l1.500-4l2.500 8l2.500-9l2.500 10l2-7l1.500 4l1.500-2H21")],
        WhiteNoise => p![line("M4 10v4"), line("M7 6v12"), line("M10 9v6"), line("M13 4v16"), line("M16 8v8"), line("M19 11v2")],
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
        Search => p![f(PH_SEARCH)],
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
        Star => p![line(STAR)],
        StarFill => p![f(STAR), line(STAR)],
        Open => p![f(PH_OPEN)],
        Phone => p![f(PH_PHONE)],
        Eye => p![f(PH_EYE)],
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
        Dictation => p![f("M1.38 9.75a1.12 1.12 0 0 1 2.25 0v4.5a1.12 1.12 0 0 1-2.25 0Z M5.63 6a1.12 1.12 0 0 1 2.25 0v12a1.12 1.12 0 0 1-2.25 0Z M9.88 8.62a1.12 1.12 0 0 1 2.25 0v6.76a1.12 1.12 0 0 1-2.25 0Z M14.25 3h8.25v2.25h-3v13.5h3V21h-8.25v-2.25h3V5.25h-3Z")],
        Download => p![f(PH_DOWNLOAD)],
        Bell => p![f(PH_BELL)],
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
        Lock => p![f(PH_LOCK)],
        Link => p![line("M10 14a4.4 4.4 0 0 0 6.2 0l3-3a4.4 4.4 0 0 0-6.2-6.2L11.8 6"), line("M14 10a4.4 4.4 0 0 0-6.2 0l-3 3a4.4 4.4 0 0 0 6.2 6.2L12.2 18")],
        Usb => p![line("M6.5 10.5h11V18a3 3 0 0 1-3 3h-5a3 3 0 0 1-3-3Z"), line("M9 10V3.5h6V10")],
        CapsLock => p![line("M12 3.5l8 8.5h-4v4.5H8V12H4Z"), line("M8 20.5h8")],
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
// for the non-zero rule and OpenRouter's strokes outlined.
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

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: &[Icon] = &[
        Icon::Play, Icon::Pause, Icon::Next, Icon::Prev, Icon::Music, Icon::Lyrics, Icon::Timer, Icon::Coffee, Icon::Steps,
        Icon::Tray, Icon::ListChecks, Icon::Check, Icon::CheckCircle, Icon::Circle, Icon::Plus, Icon::Minus,
        Icon::Close, Icon::Clipboard, Icon::Copy, Icon::Search, Icon::Calendar, Icon::Clock, Icon::Cpu, Icon::Memory, Icon::Disk,
        Icon::Battery, Icon::Bolt, Icon::Bluetooth, Icon::Headphones, Icon::Volume, Icon::VolumeLow, Icon::VolumeMute,
        Icon::Pin, Icon::PinFill, Icon::Folder, Icon::File, Icon::Trash, Icon::Undo, Icon::Reset,
        Icon::Sliders, Icon::Star, Icon::StarFill, Icon::Open, Icon::Phone, Icon::Eye, 
        Icon::Unlink, Icon::Gear,
        Icon::Gauge, Icon::App, Icon::Windows, Icon::Addons, Icon::Moon, Icon::Stop, Icon::Script, Icon::Record, Icon::Download,
        
        Icon::Recorder, Icon::Screen, Icon::AppWindow, Icon::Area, Icon::Camera, Icon::Mic, Icon::Dictation, Icon::Bell, Icon::Message,
        Icon::Ai, Icon::OpenAi, Icon::Claude, Icon::OpenCode, Icon::Gemini, Icon::Antigravity, Icon::Cursor, Icon::Copilot, Icon::Kimi, Icon::Zai,
        Icon::MiniMax, Icon::OpenRouter,
        Icon::Lock, Icon::Link, Icon::Usb, Icon::CapsLock,
        Icon::Terminal, Icon::Wifi, Icon::Airplane, Icon::Sun, Icon::Speaker, Icon::SpeakerMute, Icon::MicOff,
        Icon::Power, Icon::Hourglass, Icon::ChevronLeft, Icon::ChevronRight, Icon::ChevronUp, Icon::ChevronDown,
        Icon::Person, Icon::Send, Icon::Globe, Icon::Envelope, Icon::Brackets, Icon::Video, Icon::PhotoCamera, Icon::People, Icon::Pencil, Icon::Picture, Icon::Commit, Icon::ArrowUp, Icon::ArrowDown, Icon::Radio, Icon::Shuffle, Icon::Repeat, Icon::Rain, Icon::Storm, Icon::Sea, Icon::Wind, Icon::Tree, Icon::Crickets, Icon::Flame, Icon::Fan, Icon::BrownNoise, Icon::WhiteNoise, Icon::Heart, Icon::HeartFill,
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
}

//! Who is working now: Claude Code's and Codex's session logs turned into
//! "working", "waiting for the person" or "just finished".
//!
//! What the tools write (looked up in real logs of Claude Code 2.1 and Codex
//! 26.12, structure only):
//!
//! - **Claude Code**, `projects/<project>/<session>.jsonl`, and a file for
//!   each subagent in `<session>/subagents/`. A `user` row with text starts a
//!   turn; `assistant` rows with `stop_reason` `tool_use` (or none) go on,
//!   with `tool_use` blocks that a `tool_result` answers later; any other
//!   `stop_reason` ends it. A subagent's last row is a `tool_result` with
//!   `toolEndsTurn`. An interrupted turn says so in a row of its own.
//! - **Claude Code's own list of running sessions**, `sessions/<pid>.json`:
//!   its process, session and `status` (`busy`, `waiting`, `idle`: the words
//!   `claude agents --json` is documented with). The desktop app's sessions
//!   are in both. This is the best sign there is, so it wins over the log.
//! - **Codex**, `sessions/<y>/<m>/<d>/rollout-*.jsonl`: `task_started`,
//!   `task_complete` and `turn_aborted` events, calls and their outputs by
//!   `call_id`. The first row names the thread, and its parent when it is a
//!   subagent. It writes nothing when it asks for an approval, so that wait
//!   can't be told from a command that runs; only its question tool shows.
//!
//! Only kinds, ids, flags and times are taken from a row. Text is looked at
//! for a few fixed words the tools write themselves and never kept. (What an
//! agent is doing is read by [`crate::agent_live`], only while a page shows it.)

use crate::agent_live::Feed;
use serde::de::{Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::Deserialize;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::io::{self, Read, Seek, SeekFrom};

/// A turn whose log is silent, with no call out: the model thinks. Long
/// thinking takes minutes; past this the turn is taken for dead (its program
/// is still open, so nothing else would ever end the mark).
pub const THINK_SILENCE_S: f64 = 15.0 * 60.0;
/// The same while a tool runs: a build or a test run may take most of an
/// hour and writes nothing until it ends.
pub const TOOL_SILENCE_S: f64 = 60.0 * 60.0;
/// A subagent behind a session that says it is idle (it runs in the
/// background). One that was stopped leaves no last row, so this is short:
/// just past the 10 minutes a tool may take by default.
pub const BACKGROUND_SILENCE_S: f64 = 11.0 * 60.0;
/// "Just finished" shows this long.
pub const FINISHED_S: f64 = 6.0;
/// A program's start and a row's time come from two clocks' roundings.
const START_SLACK_S: f64 = 2.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Agent {
    Claude,
    Codex,
}

/// Most urgent last.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum State {
    Finished,
    Working,
    Waiting,
}

/// What a log row says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// A turn begins.
    Start,
    /// It goes on.
    Work,
    /// A tool was called; `asks`: the tool is a question to the person.
    Call { id: u64, asks: bool },
    /// A tool answered.
    Return(u64),
    /// The turn is over.
    End,
    /// The person stopped it, or it failed: over, with nothing to show for it.
    Stopped,
}

/// Which log a row is from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Claude,
    ClaudeSub,
    Codex,
}

// ------------------------------------------------------------------- one row

/// Any JSON value, of which only a flag or the start of a string is taken:
/// a field that changes its type never costs the row.
#[derive(Default, PartialEq, Debug)]
enum Peek {
    #[default]
    None,
    Bool(bool),
    /// The first [`HEAD`] bytes at most.
    Str(String),
    Blocks(Vec<Block>),
    Other,
}

const HEAD: usize = 64;

impl Peek {
    fn yes(&self) -> bool {
        *self == Peek::Bool(true)
    }
    fn str(&self) -> &str {
        match self {
            Peek::Str(s) => s,
            _ => "",
        }
    }
    fn blocks(&self) -> &[Block] {
        match self {
            Peek::Blocks(b) => b,
            _ => &[],
        }
    }
}

impl<'de> Deserialize<'de> for Peek {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Peek;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("anything")
            }
            fn visit_bool<E>(self, v: bool) -> Result<Peek, E> {
                Ok(Peek::Bool(v))
            }
            fn visit_i64<E>(self, _: i64) -> Result<Peek, E> {
                Ok(Peek::Other)
            }
            fn visit_u64<E>(self, _: u64) -> Result<Peek, E> {
                Ok(Peek::Other)
            }
            fn visit_f64<E>(self, _: f64) -> Result<Peek, E> {
                Ok(Peek::Other)
            }
            fn visit_unit<E>(self) -> Result<Peek, E> {
                Ok(Peek::None)
            }
            fn visit_str<E>(self, v: &str) -> Result<Peek, E> {
                let mut end = v.len().min(HEAD);
                while !v.is_char_boundary(end) {
                    end -= 1;
                }
                Ok(Peek::Str(v[..end].to_owned()))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Peek, A::Error> {
                let mut out = Vec::new();
                while let Some(b) = a.next_element::<Block>()? {
                    out.push(b);
                }
                Ok(Peek::Blocks(out))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Peek, A::Error> {
                while a.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(Peek::Other)
            }
        }
        d.deserialize_any(V)
    }
}

/// One piece of a Claude message's content (anything else in a list: empty).
#[derive(Default, PartialEq, Debug)]
struct Block {
    kind: String,
    name: String,
    id: String,
    /// The text starts as the tool's own note about an interruption.
    interrupted: bool,
}

impl<'de> Deserialize<'de> for Block {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Block;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("anything")
            }
            fn visit_bool<E>(self, _: bool) -> Result<Block, E> {
                Ok(Block::default())
            }
            fn visit_i64<E>(self, _: i64) -> Result<Block, E> {
                Ok(Block::default())
            }
            fn visit_u64<E>(self, _: u64) -> Result<Block, E> {
                Ok(Block::default())
            }
            fn visit_f64<E>(self, _: f64) -> Result<Block, E> {
                Ok(Block::default())
            }
            fn visit_unit<E>(self) -> Result<Block, E> {
                Ok(Block::default())
            }
            fn visit_str<E>(self, _: &str) -> Result<Block, E> {
                Ok(Block::default())
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Block, A::Error> {
                while a.next_element::<IgnoredAny>()?.is_some() {}
                Ok(Block::default())
            }
            fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Block, A::Error> {
                let mut b = Block::default();
                while let Some(k) = a.next_key::<String>()? {
                    match k.as_str() {
                        "type" => b.kind = a.next_value::<Peek>()?.str().into(),
                        "name" => b.name = a.next_value::<Peek>()?.str().into(),
                        "id" | "tool_use_id" => b.id = a.next_value::<Peek>()?.str().into(),
                        "text" => b.interrupted = a.next_value::<Peek>()?.str().starts_with(INTERRUPTED),
                        _ => {
                            a.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(b)
            }
        }
        d.deserialize_any(V)
    }
}

/// How Claude Code notes an interrupted turn in the log.
const INTERRUPTED: &str = "[Request interrupted by user";
/// `user` rows that a command typed in Claude Code leaves (`/model`, `!dir`):
/// no turn starts with them (one that does goes on with `assistant` rows).
const NOT_A_PROMPT: [&str; 4] = ["<command-", "<local-command-", "<bash-", "<user-memory-"];
/// Claude Code's tools that put a question to the person and wait for it.
const CLAUDE_ASKS: [&str; 2] = ["AskUserQuestion", "ExitPlanMode"];
/// Codex's.
const CODEX_ASKS: &str = "request_user_input";

#[derive(Deserialize, Default)]
#[serde(default)]
struct Message {
    content: Peek,
    stop_reason: Peek,
}

/// A row of either log; `message` is Claude's, `payload` Codex's.
#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Row {
    #[serde(rename = "type")]
    kind: Peek,
    subtype: Peek,
    timestamp: Peek,
    is_sidechain: Peek,
    is_meta: Peek,
    is_compact_summary: Peek,
    is_visible_in_transcript_only: Peek,
    is_api_error_message: Peek,
    interrupted_by_cancel: Peek,
    tool_ends_turn: Peek,
    message: Option<Message>,
    payload: Option<Payload>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Payload {
    #[serde(rename = "type")]
    kind: Peek,
    name: Peek,
    call_id: Peek,
}

pub(crate) fn id(s: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

/// What `line` says and when (Unix seconds). Nothing for a row that is
/// broken, unknown or about something else.
pub fn row(kind: Kind, line: &[u8]) -> Option<(f64, Vec<Event>)> {
    let r: Row = serde_json::from_slice(line).ok()?;
    let at = unix_time(r.timestamp.str())?;
    let events = match kind {
        Kind::Codex => codex(&r),
        // Older versions keep a subagent's rows in its session's file: they
        // show the session at work, and don't start or end its turn.
        Kind::Claude if r.is_sidechain.yes() => claude(&r).into_iter().take(1).map(|_| Event::Work).collect(),
        _ => claude(&r),
    };
    (!events.is_empty()).then_some((at, events))
}

fn claude(r: &Row) -> Vec<Event> {
    let Some(m) = &r.message else {
        // A request that failed and is tried again.
        return if r.kind.str() == "system" && r.subtype.str() == "api_error" { vec![Event::Work] } else { vec![] };
    };
    let blocks = m.content.blocks();
    match r.kind.str() {
        "assistant" => {
            if r.is_api_error_message.yes() {
                return vec![Event::Stopped];
            }
            let calls = blocks.iter().filter(|b| b.kind == "tool_use");
            let mut out: Vec<Event> = calls.map(|b| Event::Call { id: id(&b.id), asks: CLAUDE_ASKS.contains(&b.name.as_str()) }).collect();
            if out.is_empty() {
                out.push(if matches!(m.stop_reason.str(), "" | "tool_use" | "pause_turn") { Event::Work } else { Event::End });
            }
            out
        }
        "user" => {
            if r.interrupted_by_cancel.yes() || m.content.str().starts_with(INTERRUPTED) || blocks.iter().any(|b| b.interrupted) {
                return vec![Event::Stopped];
            }
            let mut out: Vec<Event> = blocks.iter().filter(|b| b.kind == "tool_result").map(|b| Event::Return(id(&b.id))).collect();
            if !out.is_empty() {
                if r.tool_ends_turn.yes() {
                    out.push(Event::End);
                }
                return out;
            }
            let aside = r.is_meta.yes() || r.is_compact_summary.yes() || r.is_visible_in_transcript_only.yes();
            let text = m.content.str();
            if aside || NOT_A_PROMPT.iter().any(|p| text.starts_with(p)) {
                return vec![];
            }
            vec![Event::Start]
        }
        _ => vec![],
    }
}

fn codex(r: &Row) -> Vec<Event> {
    let Some(p) = &r.payload else { return vec![] };
    let call = id(p.call_id.str());
    vec![match (r.kind.str(), p.kind.str()) {
        ("event_msg", "task_started" | "turn_started") => Event::Start,
        ("event_msg", "task_complete" | "turn_complete") => Event::End,
        ("event_msg", "turn_aborted") => Event::Stopped,
        ("response_item", "function_call" | "custom_tool_call" | "local_shell_call") => Event::Call { id: call, asks: p.name.str() == CODEX_ASKS },
        ("response_item", "function_call_output" | "custom_tool_call_output") => Event::Return(call),
        ("event_msg" | "response_item", _) => Event::Work,
        _ => return vec![],
    }]
}

/// "2026-12-29T03:04:05.678Z" as Unix seconds.
pub(crate) fn unix_time(s: &str) -> Option<f64> {
    let b = s.as_bytes();
    if b.len() < 20 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' || !s.ends_with('Z') {
        return None;
    }
    let n = |a: usize, z: usize| s.get(a..z)?.parse::<u32>().ok();
    let (mo, d) = (n(5, 7)?, n(8, 10)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) {
        return None;
    }
    let days = crate::datetime::days_from_civil(n(0, 4)? as i32, mo as u8, d as u8);
    let secs: f64 = s.get(17..s.len() - 1)?.parse().ok()?;
    Some(days as f64 * 86_400.0 + f64::from(n(11, 13)? * 3600 + n(14, 16)? * 60) + secs)
}

/// The first row of a Codex log: the thread's id and its parent's, when it
/// is a subagent's.
pub fn codex_thread(line: &[u8]) -> Option<(String, Option<String>)> {
    #[derive(Deserialize)]
    struct Meta {
        #[serde(default)]
        id: Peek,
        #[serde(default)]
        parent_thread_id: Peek,
    }
    #[derive(Deserialize)]
    struct First {
        payload: Meta,
    }
    let p = serde_json::from_slice::<First>(line).ok()?.payload;
    let own = p.id.str();
    (!own.is_empty()).then(|| (own.to_string(), Some(p.parent_thread_id.str()).filter(|s| !s.is_empty()).map(str::to_string)))
}

/// Claude Code's file about one running session.
#[derive(Clone, Debug, PartialEq)]
pub struct Running {
    pub pid: u32,
    /// When that process started (Windows' 100 ns ticks), so another program
    /// given the same number later isn't taken for it.
    pub started: Option<u64>,
    pub session: String,
    pub status: Status,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Busy,
    Waiting,
    Idle,
    /// Not said, or a word this version doesn't know: the log decides.
    Unknown,
}

pub fn running(json: &[u8]) -> Option<Running> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct File {
        pid: u32,
        session_id: String,
        #[serde(default)]
        proc_start: Peek,
        #[serde(default)]
        status: Peek,
    }
    let f: File = serde_json::from_slice(json).ok()?;
    let status = match f.status.str() {
        "busy" => Status::Busy,
        "waiting" => Status::Waiting,
        "idle" => Status::Idle,
        _ => Status::Unknown,
    };
    Some(Running { pid: f.pid, started: f.proc_start.str().parse().ok(), session: f.session_id, status })
}

// ---------------------------------------------------------------- one log file

/// Where one log's turn stands.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    open: bool,
    /// Calls not answered yet, and whether each is a question.
    calls: Vec<(u64, bool)>,
    /// The last row's time.
    last: f64,
    /// When the last turn finished by itself.
    ended: Option<f64>,
    /// A turn's start or end was seen: the rows between are placed.
    placed: bool,
    /// When the open turn began; false: before that, its start wasn't read.
    began: Option<(f64, bool)>,
}

impl Track {
    pub fn apply(&mut self, kind: Kind, at: f64, ev: Event) {
        self.last = self.last.max(at);
        match ev {
            Event::Start => *self = Track { open: true, last: self.last, placed: true, began: Some((at, true)), ..Track::default() },
            Event::End => *self = Track { ended: Some(at), last: self.last, placed: true, ..Track::default() },
            Event::Stopped => *self = Track { last: self.last, placed: true, ..Track::default() },
            Event::Work | Event::Call { .. } | Event::Return(_) => {
                // Codex marks each turn's start, so rows after an end belong
                // to that end. Claude's rows after one are a new turn (one
                // it was woken for has no prompt of its own).
                if kind != Kind::Codex || !self.placed {
                    if !self.open {
                        self.began = Some((at, self.placed));
                    }
                    self.open = true;
                    self.ended = None;
                }
                match ev {
                    Event::Call { id, asks } if self.open => self.calls.push((id, asks)),
                    Event::Return(id) => self.calls.retain(|c| c.0 != id),
                    _ => {}
                }
            }
        }
    }

    fn asks(&self) -> bool {
        self.open && self.calls.iter().any(|c| c.1)
    }

    /// Until when silence still counts as work.
    fn believed_until(&self, background: bool) -> f64 {
        self.last
            + if background {
                BACKGROUND_SILENCE_S
            } else if self.calls.is_empty() {
                THINK_SILENCE_S
            } else {
                TOOL_SILENCE_S
            }
    }

    pub fn last(&self) -> f64 {
        self.last
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// When the open turn began, and whether that is its true start.
    pub fn began(&self) -> Option<(f64, bool)> {
        self.began.filter(|_| self.open)
    }
}

/// How much of a log's end is read first, and at most: tool results can put
/// megabytes between two rows that say something.
const TAILS: [u64; 3] = [256 << 10, 1 << 20, 4 << 20];

/// A log that is followed: each update reads only what was added.
#[derive(Debug)]
pub struct Follow {
    kind: Kind,
    /// Read up to here, always the start of a row.
    at: u64,
    begun: bool,
    pub track: Track,
    /// Its actions, kept only while a page shows them ([`Follow::detail`]).
    pub feed: Option<Feed>,
}

impl Follow {
    pub fn new(kind: Kind) -> Self {
        Self { kind, at: 0, begun: false, track: Track::default(), feed: None }
    }

    /// Read what's new in `f`, `len` bytes long. A row still being written
    /// waits for its end; a file cut short or replaced is read afresh.
    pub fn update(&mut self, f: &mut (impl Read + Seek), len: u64) -> io::Result<()> {
        let most = TAILS[TAILS.len() - 1];
        if self.begun && len >= self.at {
            if len - self.at <= most {
                return self.read(f, self.at, len, false);
            }
            return self.read(f, len - most, len, true);
        }
        self.begun = true;
        for tail in TAILS {
            self.track = Track::default();
            self.feed = self.feed.take().map(|_| Feed::default());
            let from = len.saturating_sub(tail);
            self.read(f, from, len, from > 0)?;
            if self.track.placed || from == 0 {
                break;
            }
        }
        Ok(())
    }

    /// Start keeping what the agent does: reads back what was already read,
    /// just enough to fill the list.
    pub fn detail(&mut self, f: &mut (impl Read + Seek)) -> io::Result<()> {
        let (track, at) = (self.track.clone(), self.at);
        for tail in [64 << 10].into_iter().chain(TAILS) {
            self.feed = Some(Feed::default());
            let from = at.saturating_sub(tail);
            let read = self.read(f, from, at, from > 0);
            // Its place and state are known: only the actions are new.
            (self.track, self.at) = (track.clone(), at);
            read?;
            if from == 0 || self.feed.as_ref().is_some_and(Feed::full) {
                break;
            }
        }
        Ok(())
    }

    /// The rows in `from..to`; `inside`: `from` may be in the middle of one.
    fn read(&mut self, f: &mut (impl Read + Seek), from: u64, to: u64, inside: bool) -> io::Result<()> {
        f.seek(SeekFrom::Start(from))?;
        let mut buf = Vec::with_capacity((to - from) as usize);
        f.take(to - from).read_to_end(&mut buf)?;
        let start = if inside { buf.iter().position(|b| *b == b'\n').map_or(buf.len(), |i| i + 1) } else { 0 };
        let end = buf.iter().rposition(|b| *b == b'\n').map_or(start, |i| i + 1).max(start);
        for line in buf[start..end].split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
            let said = row(self.kind, line);
            if let Some(feed) = &mut self.feed {
                feed.line(self.kind, line, said.as_ref());
            }
            if let Some((at, events)) = said {
                for ev in events {
                    self.track.apply(self.kind, at, ev);
                }
            }
        }
        self.at = from + end as u64;
        Ok(())
    }
}

// ------------------------------------------------------------------- sessions

/// What is known about the program behind a session.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Live {
    /// Its own process runs, and says this of itself.
    Own(Status),
    /// Only that the tool runs, since then (Unix seconds): a program started
    /// after a row was written can't be the one that wrote it.
    Tool(f64),
    /// Nothing that could be working on it runs: closed or crashed.
    Gone,
}

/// One session as it stands: its state, and when that may change by itself.
pub(crate) fn sight(main: Option<&Track>, subs: &[&Track], live: Live, now: f64) -> (Option<State>, Option<f64>) {
    let status = match live {
        Live::Own(s) => s,
        _ => Status::Unknown,
    };
    let wrote = |t: &Track| match live {
        Live::Own(_) => true,
        Live::Tool(since) => since <= t.last + START_SLACK_S,
        Live::Gone => false,
    };
    // An open turn and until when it is believed.
    let open = |t: &Track, background: bool| (t.open && wrote(t)).then(|| t.believed_until(background)).filter(|end| now < *end);
    if live != Live::Gone {
        let asks = main.is_some_and(Track::asks) && status != Status::Idle;
        if status == Status::Waiting || (asks && status != Status::Unknown) {
            return (Some(State::Waiting), None);
        }
        if let Some(end) = main.and_then(|m| open(m, false)).filter(|_| asks) {
            return (Some(State::Waiting), Some(end));
        }
        // Said by the process itself: no silence can tell otherwise.
        if status == Status::Busy {
            return (Some(State::Working), None);
        }
        // An idle session's own turn is over, whatever its log's last row.
        let own = main.filter(|_| status == Status::Unknown).and_then(|m| open(m, false));
        let ends = subs.iter().filter_map(|t| open(t, status == Status::Idle)).chain(own);
        if let Some(end) = ends.reduce(f64::max) {
            return (Some(State::Working), Some(end));
        }
        if let Some(end) = main.filter(|m| wrote(m)).and_then(|m| m.ended).map(|e| e + FINISHED_S).filter(|end| now < *end) {
            return (Some(State::Finished), Some(end));
        }
    }
    (None, None)
}

/// One tool's mark: its most urgent state and how many sessions are at it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark {
    pub state: State,
    /// Sessions working or waiting (1 for one that just finished).
    pub count: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    pub claude: Option<Mark>,
    pub codex: Option<Mark>,
}

impl Marks {
    pub fn any(&self) -> bool {
        self.claude.is_some() || self.codex.is_some()
    }
    pub fn working(&self) -> bool {
        [self.claude, self.codex].iter().flatten().any(|m| m.state == State::Working)
    }
}

/// One session as the watcher sees it: its own log if there is one, and its
/// subagents' (they count as the session working, not as more sessions).
pub struct Session<'a> {
    pub agent: Agent,
    pub main: Option<&'a Track>,
    pub subs: Vec<&'a Track>,
    pub live: Live,
}

/// What to show for `sessions`, and when to look again if nothing happens.
pub fn marks(sessions: &[Session], now: f64) -> (Marks, Option<f64>) {
    let (mut out, mut next) = (Marks::default(), None::<f64>);
    for s in sessions {
        let (state, until) = sight(s.main, &s.subs, s.live, now);
        if let Some(t) = until {
            next = Some(next.map_or(t, |n| n.min(t)));
        }
        let Some(state) = state else { continue };
        let slot = match s.agent {
            Agent::Claude => &mut out.claude,
            Agent::Codex => &mut out.codex,
        };
        let busy = usize::from(state != State::Finished);
        let m = slot.get_or_insert(Mark { state, count: 0 });
        m.state = m.state.max(state);
        m.count += busy;
    }
    for m in [&mut out.claude, &mut out.codex].into_iter().flatten() {
        m.count = m.count.max(1);
    }
    (out, next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    // Every row here is made up: the shape is the tools', the words are not.
    const T0: f64 = 1_798_502_400.0; // 2026-12-29T00:00:00Z

    fn stamp(s: f64) -> String {
        format!("2026-12-29T{:02}:{:02}:{:06.3}Z", (s / 3600.0) as u32, (s / 60.0) as u32 % 60, s % 60.0)
    }
    fn claude(s: f64, kind: &str, content: &str, extra: &str) -> String {
        format!("{{\"type\":\"{kind}\",\"timestamp\":\"{}\",\"newField\":[1,{{}}],\"message\":{{\"role\":\"{kind}\",\"content\":{content}{extra}}}}}\n", stamp(s))
    }
    fn prompt(s: f64) -> String {
        claude(s, "user", "\"sample prompt\"", "")
    }
    fn tool(s: f64, name: &str, id: &str) -> String {
        claude(s, "assistant", &format!("[{{\"type\":\"tool_use\",\"id\":\"{id}\",\"name\":\"{name}\",\"input\":{{\"a\":[1]}}}}]"), ",\"stop_reason\":\"tool_use\"")
    }
    fn result(s: f64, id: &str) -> String {
        claude(s, "user", &format!("[{{\"type\":\"tool_result\",\"tool_use_id\":\"{id}\",\"content\":[{{\"type\":\"text\",\"text\":\"x\"}}]}}]"), "")
    }
    fn end(s: f64) -> String {
        claude(s, "assistant", "[{\"type\":\"text\",\"text\":\"sample answer\"}]", ",\"stop_reason\":\"end_turn\"")
    }
    fn codex(s: f64, row: &str, payload: &str) -> String {
        format!("{{\"timestamp\":\"{}\",\"type\":\"{row}\",\"payload\":{payload}}}\n", stamp(s))
    }
    fn track(kind: Kind, log: &str) -> Track {
        let mut f = Follow::new(kind);
        f.update(&mut Cursor::new(log.as_bytes()), log.len() as u64).unwrap();
        f.track
    }
    fn state(main: &Track, live: Live, s: f64) -> Option<State> {
        sight(Some(main), &[], live, T0 + s).0
    }
    const TOOL: Live = Live::Tool(T0 - 100.0);

    #[test]
    fn times_are_read_as_utc() {
        assert_eq!(unix_time("2026-12-29T00:00:00.000Z"), Some(T0));
        assert_eq!(unix_time("2026-12-29T01:02:03.500Z"), Some(T0 + 3723.5));
        for bad in ["", "2026-12-29", "2026-99-29T00:00:00Z", "2026-12-29T00:00:0\u{e9}Z", "yesterday at noon, about Z"] {
            assert_eq!(unix_time(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_claude_turn_works_and_then_has_finished_for_a_moment() {
        let mut log = prompt(1.0);
        assert_eq!(state(&track(Kind::Claude, &log), TOOL, 2.0), Some(State::Working));
        log += &tool(3.0, "Read", "t1");
        log += &result(4.0, "t1");
        assert_eq!(state(&track(Kind::Claude, &log), TOOL, 5.0), Some(State::Working));
        log += &end(6.0);
        let t = track(Kind::Claude, &log);
        assert_eq!(state(&t, TOOL, 7.0), Some(State::Finished));
        assert_eq!(state(&t, TOOL, 6.0 + FINISHED_S), None);
        // Woken without a prompt of its own: a new turn.
        log += &tool(20.0, "Read", "t2");
        assert_eq!(state(&track(Kind::Claude, &log), TOOL, 21.0), Some(State::Working));
    }

    #[test]
    fn silence_is_work_for_longer_while_a_tool_runs() {
        let thinking = track(Kind::Claude, &prompt(0.0));
        assert_eq!(state(&thinking, TOOL, THINK_SILENCE_S - 1.0), Some(State::Working));
        assert_eq!(state(&thinking, TOOL, THINK_SILENCE_S + 1.0), None);
        let building = track(Kind::Claude, &(prompt(0.0) + &tool(1.0, "Bash", "t1")));
        assert_eq!(state(&building, TOOL, THINK_SILENCE_S + 60.0), Some(State::Working));
        assert_eq!(state(&building, TOOL, TOOL_SILENCE_S + 2.0), None);
        // A process that says it is busy is believed however long it takes.
        assert_eq!(state(&building, Live::Own(Status::Busy), 9.0 * 3600.0), Some(State::Working));
    }

    #[test]
    fn a_closed_or_restarted_tool_works_no_more() {
        let t = track(Kind::Claude, &prompt(10.0));
        assert_eq!(state(&t, Live::Gone, 11.0), None);
        assert_eq!(state(&t, Live::Tool(T0 + 60.0), 61.0), None, "that program started after the last row");
        let done = track(Kind::Claude, &(prompt(1.0) + &end(2.0)));
        assert_eq!(state(&done, Live::Gone, 3.0), None);
    }

    #[test]
    fn waiting_only_when_it_is_said() {
        let asked = track(Kind::Claude, &(prompt(0.0) + &tool(1.0, "AskUserQuestion", "q")));
        assert_eq!(state(&asked, TOOL, 5.0), Some(State::Waiting));
        assert_eq!(state(&asked, Live::Own(Status::Busy), 5.0 * 3600.0), Some(State::Waiting));
        let answered = track(Kind::Claude, &(prompt(0.0) + &tool(1.0, "AskUserQuestion", "q") + &result(9.0, "q")));
        assert_eq!(state(&answered, TOOL, 10.0), Some(State::Working));
        // A tool that takes long is not a permission prompt...
        let tool_out = track(Kind::Claude, &(prompt(0.0) + &tool(1.0, "Bash", "t")));
        assert_eq!(state(&tool_out, TOOL, 300.0), Some(State::Working));
        // ...unless the session says it waits.
        assert_eq!(state(&tool_out, Live::Own(Status::Waiting), 300.0), Some(State::Waiting));
    }

    #[test]
    fn an_idle_session_is_idle_whatever_its_logs_last_row() {
        let t = track(Kind::Claude, &(prompt(0.0) + &tool(1.0, "Bash", "t")));
        assert_eq!(state(&t, Live::Own(Status::Idle), 2.0), None);
        assert_eq!(state(&t, Live::Own(Status::Unknown), 2.0), Some(State::Working));
    }

    #[test]
    fn an_interrupted_or_failed_turn_just_goes() {
        let stop = claude(5.0, "user", "[{\"type\":\"text\",\"text\":\"[Request interrupted by user for tool use]\"}]", "");
        assert_eq!(state(&track(Kind::Claude, &(prompt(0.0) + &stop)), TOOL, 6.0), None);
        let codex_log = codex(1.0, "event_msg", "{\"type\":\"task_started\"}") + &codex(2.0, "event_msg", "{\"type\":\"turn_aborted\",\"reason\":\"interrupted\"}");
        assert_eq!(state(&track(Kind::Codex, &codex_log), TOOL, 3.0), None);
    }

    #[test]
    fn commands_and_notes_start_no_turn() {
        let rows = [
            claude(1.0, "user", "\"<command-name>/model</command-name>\"", ""),
            claude(1.0, "user", "\"<local-command-stdout>ok</local-command-stdout>\"", ""),
            claude(1.0, "user", "\"note\"", "").replace("\"newField\"", "\"isMeta\":true,\"newField\""),
            "{\"type\":\"queue-operation\",\"timestamp\":\"2026-12-29T00:00:01.000Z\"}\n".into(),
        ];
        for r in rows {
            assert_eq!(row(Kind::Claude, r.trim_end().as_bytes()), None, "{r}");
        }
    }

    #[test]
    fn a_subagent_is_its_session_working() {
        let main = track(Kind::Claude, &(prompt(0.0) + &end(3.0)));
        let sub = track(Kind::ClaudeSub, &(prompt(1.0) + &tool(2.0, "Bash", "t")));
        let session = |live| Session { agent: Agent::Claude, main: Some(&main), subs: vec![&sub, &sub], live };
        let (m, next) = marks(&[session(Live::Own(Status::Idle))], T0 + 60.0);
        assert_eq!(m.claude, Some(Mark { state: State::Working, count: 1 }));
        assert_eq!(next, Some(T0 + 2.0 + BACKGROUND_SILENCE_S));
        // One that was stopped leaves no last row: it is not believed for long.
        assert!(!marks(&[session(Live::Own(Status::Idle))], T0 + 3.0 + BACKGROUND_SILENCE_S).0.any());
        assert!(!marks(&[session(Live::Gone)], T0 + 60.0).0.any());
        // Its report ends it.
        let done = result(5.0, "t").replace("\"newField\"", "\"toolEndsTurn\":true,\"newField\"");
        let sub = track(Kind::ClaudeSub, &(prompt(1.0) + &tool(2.0, "SubagentHandback", "t") + &done));
        assert!(!sub.open);
        // Rows of a subagent inside its session's file (older versions).
        let side = end(4.0).replace("\"newField\"", "\"isSidechain\":true,\"newField\"");
        assert_eq!(row(Kind::Claude, side.trim_end().as_bytes()).unwrap().1, [Event::Work]);
    }

    #[test]
    fn a_codex_turn() {
        let mut log = codex(1.0, "event_msg", "{\"type\":\"task_started\",\"turn_id\":\"a\"}");
        log += &codex(2.0, "response_item", "{\"type\":\"function_call\",\"name\":\"exec\",\"call_id\":\"c\",\"arguments\":\"{}\"}");
        assert_eq!(state(&track(Kind::Codex, &log), TOOL, 1800.0), Some(State::Working));
        log += &codex(3.0, "response_item", "{\"type\":\"function_call_output\",\"call_id\":\"c\",\"output\":[]}");
        log += &codex(4.0, "response_item", "{\"type\":\"function_call\",\"name\":\"request_user_input\",\"call_id\":\"d\"}");
        assert_eq!(state(&track(Kind::Codex, &log), TOOL, 5.0), Some(State::Waiting));
        log += &codex(6.0, "event_msg", "{\"type\":\"task_complete\"}");
        // What it writes after the end is not a new turn.
        log += &codex(6.1, "event_msg", "{\"type\":\"token_count\",\"info\":null}");
        assert_eq!(state(&track(Kind::Codex, &log), TOOL, 7.0), Some(State::Finished));
    }

    #[test]
    fn codex_names_its_thread_and_a_subagents_parent() {
        let own = codex(0.0, "session_meta", "{\"id\":\"thread-a\",\"source\":\"exec\",\"parent_thread_id\":null}");
        assert_eq!(codex_thread(own.as_bytes()), Some(("thread-a".into(), None)));
        let sub = codex(0.0, "session_meta", "{\"id\":\"thread-b\",\"source\":{\"subagent\":{}},\"parent_thread_id\":\"thread-a\"}");
        assert_eq!(codex_thread(sub.as_bytes()), Some(("thread-b".into(), Some("thread-a".into()))));
        assert_eq!(codex_thread(b"{\"payload\":{\"id\":"), None);
    }

    #[test]
    fn claudes_own_list_of_sessions() {
        let r = running(br#"{"pid":42,"sessionId":"s","procStart":"134429619309670784","status":"busy","kind":"interactive","more":{}}"#).unwrap();
        assert_eq!(r, Running { pid: 42, started: Some(134_429_619_309_670_784), session: "s".into(), status: Status::Busy });
        assert_eq!(running(br#"{"pid":42,"sessionId":"s","status":"dreaming"}"#).unwrap().status, Status::Unknown);
        assert_eq!(running(br#"{"pid":42,"sess"#), None, "half written");
    }

    #[test]
    fn several_sessions_are_counted_and_the_most_urgent_shows() {
        let at_work = track(Kind::Claude, &prompt(0.0));
        let done = track(Kind::Claude, &(prompt(0.0) + &end(1.0)));
        let s = |agent, main, live| Session { agent, main: Some(main), subs: vec![], live };
        let (m, _) = marks(
            &[
                s(Agent::Claude, &at_work, Live::Own(Status::Busy)),
                s(Agent::Claude, &at_work, Live::Own(Status::Waiting)),
                s(Agent::Claude, &done, Live::Own(Status::Idle)),
                s(Agent::Codex, &done, TOOL),
            ],
            T0 + 2.0,
        );
        assert_eq!(m.claude, Some(Mark { state: State::Waiting, count: 2 }));
        assert_eq!(m.codex, Some(Mark { state: State::Finished, count: 1 }));
        assert!(!m.working());
    }

    #[test]
    fn a_log_is_followed_as_it_grows() {
        let mut f = Follow::new(Kind::Claude);
        let mut log = prompt(0.0).into_bytes();
        f.update(&mut Cursor::new(&log), log.len() as u64).unwrap();
        assert!(f.track.open);
        // Half a row, then the rest of it.
        let last = end(5.0).into_bytes();
        log.extend_from_slice(&last[..30]);
        f.update(&mut Cursor::new(&log), log.len() as u64).unwrap();
        assert!(f.track.open);
        log.extend_from_slice(&last[30..]);
        f.update(&mut Cursor::new(&log), log.len() as u64).unwrap();
        assert_eq!(f.track.ended, Some(T0 + 5.0));
        // Broken rows and text that isn't UTF-8 are passed over.
        log.extend_from_slice(b"{\"type\":\"user\n\xff\xfe\n[]\n7\n");
        log.extend_from_slice(prompt(9.0).as_bytes());
        f.update(&mut Cursor::new(&log), log.len() as u64).unwrap();
        assert!(f.track.open);
        // Cut short: read afresh.
        let short = (prompt(20.0) + &end(21.0)).into_bytes();
        assert!((short.len() as u64) < f.at);
        f.update(&mut Cursor::new(&short), short.len() as u64).unwrap();
        assert_eq!(f.track.ended, Some(T0 + 21.0));
        f.update(&mut Cursor::new(b""), 0).unwrap();
        assert_eq!(f.track, Track::default());
    }

    #[test]
    fn only_the_end_of_a_long_log_is_read() {
        /// Counts the bytes read.
        struct Counted(Cursor<Vec<u8>>, u64);
        impl Read for Counted {
            fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
                let n = self.0.read(b)?;
                self.1 += n as u64;
                Ok(n)
            }
        }
        impl Seek for Counted {
            fn seek(&mut self, p: SeekFrom) -> io::Result<u64> {
                self.0.seek(p)
            }
        }
        let filler = format!("{{\"type\":\"attachment\",\"x\":\"{}\"}}\n", "y".repeat(2000));
        let far = |n: usize| (filler.repeat(4000) + &prompt(3.0) + &filler.repeat(n)).into_bytes();
        let mut near = Counted(Cursor::new(far(10)), 0);
        let len = near.0.get_ref().len() as u64;
        let mut f = Follow::new(Kind::Claude);
        f.update(&mut near, len).unwrap();
        assert!(f.track.open && near.1 <= TAILS[0], "{} bytes", near.1);
        // Behind megabytes that say nothing it looks further back, not for ever.
        let mut deep = Counted(Cursor::new(far(300)), 0);
        let len = deep.0.get_ref().len() as u64;
        let mut f = Follow::new(Kind::Claude);
        f.update(&mut deep, len).unwrap();
        assert!(f.track.open && deep.1 <= TAILS[0] + TAILS[1], "{} bytes", deep.1);
    }
}

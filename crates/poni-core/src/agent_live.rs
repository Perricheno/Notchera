//! What each agent is doing right now, for the AI page while it is open:
//! the same logs as [`crate::agent_activity`], read for their tool calls.
//!
//! A row's texts are looked at only for the few fields named here (a tool's
//! name, a file, a pattern, a command, an address), turned into words by
//! [`crate::agent_words`] and dropped; a conversation, thoughts, a file's
//! contents and a tool's results are skipped unread. The one exception is an
//! edit, whose lines are counted. Nothing here is written anywhere.

use crate::agent_activity::{id, sight, unix_time, Agent, Event, Kind, Live, State, Track};
use crate::agent_words::{clean, command, file, host, mcp, server_tool, tool};
use serde::de::value::MapAccessDeserializer;
use serde::de::{Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fmt;
use std::marker::PhantomData;

/// Finished actions kept of each log.
pub const KEPT: usize = 6;
/// An agent that is done stays on the page this long.
pub const DONE_S: f64 = 10.0 * 60.0;
/// Calls out at once, at most (a log could say anything).
const MOST_OPEN: usize = 32;

/// What an action is; the page has an icon and words for each.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Act {
    Read,
    Edit,
    Write,
    /// A command, by its program.
    Run,
    /// A command, in the agent's own words for it.
    Told,
    /// Waiting for a command started before.
    Wait,
    Search,
    WebSearch,
    Fetch,
    /// A tool of an MCP server.
    Call,
    Subagent,
    Ask,
    Plan,
    Skill,
    Think,
    Answer,
    /// The service failed; asked again shortly.
    Retry,
    Compact,
    /// Any other tool, by its name.
    Tool,
}

impl Act {
    /// The words before the action's object: while it runs, and after.
    pub fn verb(self, running: bool) -> &'static str {
        let (now, then) = match self {
            Act::Read => ("Reading", "Read"),
            Act::Edit => ("Editing", "Edited"),
            Act::Write => ("Writing", "Wrote"),
            Act::Run => ("Running", "Ran"),
            Act::Told => ("", ""),
            Act::Wait => ("Waiting for a command", "Waited for a command"),
            Act::Search => ("Searching", "Searched"),
            Act::WebSearch => ("Searching the web", "Searched the web"),
            Act::Fetch => ("Fetching", "Fetched"),
            Act::Call => ("Calling", "Called"),
            Act::Subagent => ("Started subagent", "Started subagent"),
            Act::Ask => ("Asking you", "Asked you"),
            Act::Plan => ("Updating its plan", "Updated its plan"),
            Act::Skill => ("Using skill", "Used skill"),
            Act::Think => ("Thinking", "Thought"),
            Act::Answer => ("Writing the answer", "Wrote an answer"),
            Act::Retry => ("Waiting to try again", "Tried again"),
            Act::Compact => ("Shortening its memory", "Shortened its memory"),
            Act::Tool => ("Using", "Used"),
        };
        if running {
            now
        } else {
            then
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    Running,
    Done,
    Failed,
    /// The turn ended before it answered.
    Cut,
}

/// One action.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    /// The same from its start to its end, and its log's alone.
    pub key: u64,
    pub act: Act,
    /// Its object, ready to show: a file's name, a host, a program.
    pub what: String,
    /// Lines added and removed, when the log says.
    pub lines: Option<(u32, u32)>,
    /// Unix seconds.
    pub began: f64,
    pub ended: Option<f64>,
    pub how: How,
}

// ------------------------------------------------------------------- one row

/// A value of which only one shape is wanted; any other is skipped, so a
/// field that changes its type never costs the row.
trait Take: Default {
    fn text(_: &str) -> Self {
        Self::default()
    }
    fn num(_: i64) -> Self {
        Self::default()
    }
    fn seq<'de, A: SeqAccess<'de>>(mut a: A) -> Result<Self, A::Error> {
        while a.next_element::<IgnoredAny>()?.is_some() {}
        Ok(Self::default())
    }
    fn map<'de, A: MapAccess<'de>>(mut a: A) -> Result<Self, A::Error> {
        while a.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(Self::default())
    }
}

struct Any<T>(PhantomData<T>);

impl<'de, T: Take> Visitor<'de> for Any<T> {
    type Value = T;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("anything")
    }
    fn visit_bool<E>(self, v: bool) -> Result<T, E> {
        Ok(T::num(v.into()))
    }
    fn visit_i64<E>(self, v: i64) -> Result<T, E> {
        Ok(T::num(v))
    }
    fn visit_u64<E>(self, v: u64) -> Result<T, E> {
        Ok(T::num(v as i64))
    }
    fn visit_f64<E>(self, _: f64) -> Result<T, E> {
        Ok(T::default())
    }
    fn visit_unit<E>(self) -> Result<T, E> {
        Ok(T::default())
    }
    fn visit_str<E>(self, v: &str) -> Result<T, E> {
        Ok(T::text(v))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, a: A) -> Result<T, A::Error> {
        T::seq(a)
    }
    fn visit_map<A: MapAccess<'de>>(self, a: A) -> Result<T, A::Error> {
        T::map(a)
    }
}

/// A text, or a list of them.
#[derive(Default)]
struct Txt(Vec<String>);
impl Txt {
    fn s(&self) -> &str {
        self.0.first().map_or("", String::as_str)
    }
}
impl Take for Txt {
    fn text(v: &str) -> Self {
        Txt(vec![v.to_owned()])
    }
    fn seq<'de, A: SeqAccess<'de>>(mut a: A) -> Result<Self, A::Error> {
        let mut out = Vec::new();
        while let Some(t) = a.next_element::<Txt>()? {
            out.extend(t.0);
        }
        Ok(Txt(out))
    }
}
impl<'de> Deserialize<'de> for Txt {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(Any(PhantomData))
    }
}

/// A number, or a flag as 0 or 1.
#[derive(Default)]
struct Num(Option<i64>);
impl Take for Num {
    fn num(v: i64) -> Self {
        Num(Some(v))
    }
}
impl<'de> Deserialize<'de> for Num {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(Any(PhantomData))
    }
}

struct Obj<T>(Option<T>);
impl<T> Default for Obj<T> {
    fn default() -> Self {
        Obj(None)
    }
}
impl<T: for<'a> Deserialize<'a>> Take for Obj<T> {
    fn map<'de, A: MapAccess<'de>>(a: A) -> Result<Self, A::Error> {
        T::deserialize(MapAccessDeserializer::new(a)).map(|t| Obj(Some(t)))
    }
}
impl<'de, T: for<'a> Deserialize<'a>> Deserialize<'de> for Obj<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(Any(PhantomData))
    }
}

struct List<T>(Vec<T>);
impl<T> Default for List<T> {
    fn default() -> Self {
        List(Vec::new())
    }
}
impl<T: for<'a> Deserialize<'a>> Take for List<T> {
    fn seq<'de, A: SeqAccess<'de>>(mut a: A) -> Result<Self, A::Error> {
        let mut out = Vec::new();
        while let Some(o) = a.next_element::<Obj<T>>()? {
            out.extend(o.0);
        }
        Ok(List(out))
    }
}
impl<'de, T: for<'a> Deserialize<'a>> Deserialize<'de> for List<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(Any(PhantomData))
    }
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Row {
    #[serde(rename = "type")]
    kind: Txt,
    subtype: Txt,
    timestamp: Txt,
    is_sidechain: Num,
    message: Obj<Message>,
    tool_use_result: Obj<Outcome>,
    // Claude Code's note that a call began, often ahead of the call's row.
    tool_use_id: Txt,
    name: Txt,
    input: Obj<Input>,
    // Codex's.
    payload: Obj<Payload>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Message {
    content: List<Block>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Block {
    #[serde(rename = "type")]
    kind: Txt,
    name: Txt,
    id: Txt,
    tool_use_id: Txt,
    is_error: Num,
    input: Obj<Input>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Outcome {
    structured_patch: List<Hunk>,
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct Hunk {
    lines: Txt,
}

/// The fields of the tools' inputs that say what they are about.
#[derive(Deserialize, Default)]
#[serde(default)]
struct Input {
    file_path: Txt,
    notebook_path: Txt,
    path: Txt,
    command: Txt,
    cmd: Txt,
    description: Txt,
    pattern: Txt,
    url: Txt,
    skill: Txt,
    subagent_type: Txt,
    agent_type: Txt,
    old_string: Txt,
    new_string: Txt,
    replace_all: Num,
    edits: List<Edit>,
    /// A patch, to Codex's `apply_patch`.
    input: Txt,
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct Edit {
    old_string: Txt,
    new_string: Txt,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Payload {
    #[serde(rename = "type")]
    kind: Txt,
    name: Txt,
    namespace: Txt,
    call_id: Txt,
    role: Txt,
    input: Txt,
    arguments: Txt,
    action: Obj<Input>,
    item: Obj<Item>,
    started_at_ms: Num,
}
/// Something Codex finished, told once it is done.
#[derive(Deserialize, Default)]
#[serde(default)]
struct Item {
    #[serde(rename = "type")]
    kind: Txt,
    id: Txt,
    command: Txt,
    parsed_cmd: List<Parsed>,
    exit_code: Num,
    status: Txt,
    changes: Obj<BTreeMap<String, Obj<Change>>>,
    server: Txt,
    tool: Txt,
    path: Txt,
    action: Obj<Web>,
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct Parsed {
    #[serde(rename = "type")]
    kind: Txt,
    name: Txt,
    query: Txt,
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct Change {
    #[serde(rename = "type")]
    kind: Txt,
    unified_diff: Txt,
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct Web {
    url: Txt,
}

type Said = (Act, String, Option<(u32, u32)>);

fn first<'a>(all: &[&'a Txt]) -> &'a str {
    all.iter().map(|t| t.s()).find(|s| !s.trim().is_empty()).unwrap_or("")
}

/// The command a shell gets, without the shell: `["bash", "-lc", "x"]`.
fn shell_line(t: &Txt) -> &str {
    match t.0.as_slice() {
        [] => "",
        [one] => one,
        [_, .., last] if t.0[1].starts_with(['-', '/']) => last,
        [one, ..] => one,
    }
}

/// What a call of `name` with `input` is.
fn call(name: &str, i: &Input) -> Said {
    let say = |act: Act, what: String| (act, what, None);
    if let Some(m) = mcp(name) {
        return say(Act::Call, m);
    }
    let path = first(&[&i.file_path, &i.notebook_path, &i.path]);
    match name.to_ascii_lowercase().as_str() {
        "read" | "notebookread" | "view" | "view_image" | "read_file" => say(Act::Read, file(path)),
        "edit" | "multiedit" | "notebookedit" | "str_replace_editor" | "str_replace_based_edit_tool" => {
            let pairs = i.edits.0.iter().map(|e| (e.old_string.s(), e.new_string.s())).chain([(i.old_string.s(), i.new_string.s())]);
            let (plus, minus) = pairs.map(|(a, b)| changed(a, b)).fold((0, 0), |s, c| (s.0 + c.0, s.1 + c.1));
            // Replaced everywhere: how often isn't said.
            let known = i.replace_all.0 != Some(1) && plus + minus > 0;
            (Act::Edit, file(path), known.then_some((plus, minus)))
        }
        "write" | "write_file" | "create_file" => say(Act::Write, file(path)),
        "apply_patch" => patch(first(&[&i.input, &i.command])),
        "bash" | "powershell" | "shell" | "shell_command" | "local_shell" | "exec_command" | "container.exec" | "terminal" => {
            let told = clean(i.description.s());
            if told.is_empty() {
                say(Act::Run, command(shell_line(if i.command.0.is_empty() { &i.cmd } else { &i.command })))
            } else {
                say(Act::Told, told)
            }
        }
        "bashoutput" | "taskoutput" | "monitor" | "wait" | "write_stdin" => say(Act::Wait, String::new()),
        "grep" | "glob" | "search" | "file_search" | "grep_files" => say(Act::Search, quoted(i.pattern.s())),
        "ls" | "list_dir" => say(Act::Search, file(path)),
        "websearch" | "web_search" | "web__run" => say(Act::WebSearch, String::new()),
        "webfetch" | "web_fetch" => say(Act::Fetch, host(i.url.s()).unwrap_or_else(|| "a page".into())),
        "agent" | "task" | "spawn_agent" => say(Act::Subagent, clean(first(&[&i.description, &i.subagent_type, &i.agent_type]))),
        "askuserquestion" | "exitplanmode" | "request_user_input" => say(Act::Ask, String::new()),
        "todowrite" | "taskcreate" | "taskupdate" | "update_plan" | "enterplanmode" => say(Act::Plan, String::new()),
        "skill" => say(Act::Skill, clean(i.skill.s())),
        _ => say(Act::Tool, tool(name)),
    }
}

fn quoted(s: &str) -> String {
    let s = clean(s);
    if s.is_empty() {
        s
    } else {
        format!("“{s}”")
    }
}

/// Codex's way to call tools from a small script (`tools.exec_command({cmd:
/// ...})`): the one tool it names, when it names one. The script itself is
/// Codex's own and is not shown.
fn script(code: &str) -> Said {
    let mut names = code.match_indices("tools.").map(|(i, t)| {
        let rest = &code[i + t.len()..];
        &rest[..rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(rest.len())]
    });
    let one = names.next().filter(|n| !n.is_empty() && names.all(|m| m == *n));
    match one {
        Some("apply_patch") => patch(&code.replace("\\n", "\n")),
        Some("exec_command" | "view_image") | None => (Act::Run, "a script".into(), None),
        Some(n) => call(n, &Input::default()),
    }
}

/// The files a patch in Codex's format touches.
fn patch(text: &str) -> Said {
    let (mut files, mut plus, mut minus, mut new) = (Vec::new(), 0, 0, true);
    for l in text.lines() {
        let named = [("*** Update File: ", false), ("*** Add File: ", true), ("*** Delete File: ", false)].into_iter().find_map(|(p, add)| Some((l.strip_prefix(p)?, add)));
        if let Some((f, add)) = named {
            files.push(file(f));
            new &= add;
        } else if l.starts_with('+') {
            plus += 1;
        } else if l.starts_with('-') {
            minus += 1;
        }
    }
    edited(files, new, (plus, minus))
}

fn edited(files: Vec<String>, new: bool, lines: (u32, u32)) -> Said {
    let n = files.len();
    let Some(one) = files.into_iter().next() else { return (Act::Edit, "files".into(), None) };
    let what = if n > 1 { format!("{one} and {} more", n - 1) } else { one };
    (if new { Act::Write } else { Act::Edit }, what, (lines != (0, 0)).then_some(lines))
}

/// How many lines an edit adds and removes.
fn changed(old: &str, new: &str) -> (u32, u32) {
    let (a, b): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let (a, b) = (&a[head..], &b[head..]);
    let tail = a.iter().rev().zip(b.iter().rev()).take_while(|(x, y)| x == y).count();
    let (a, b) = (&a[..a.len() - tail], &b[..b.len() - tail]);
    // The longest run of lines both have; past this size the whole is
    // counted as replaced rather than compared for long.
    let mut same = 0;
    if a.len() * b.len() <= 4_000_000 {
        let mut row = vec![0u32; b.len() + 1];
        for x in a {
            let mut diagonal = 0;
            for (j, y) in b.iter().enumerate() {
                let up = row[j + 1];
                row[j + 1] = if x == y { diagonal + 1 } else { up.max(row[j]) };
                diagonal = up;
            }
        }
        same = row[b.len()];
    }
    (b.len() as u32 - same, a.len() as u32 - same)
}

// ---------------------------------------------------------------- one log

/// What the log's agent does while no tool is out.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Phase {
    act: Act,
    since: f64,
}

/// One log's actions, as far as the page shows them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Feed {
    /// Oldest first; the calls still out are among them.
    steps: Vec<Step>,
    phase: Option<Phase>,
    /// When the last turn ended, and whether by itself.
    over: Option<(f64, bool)>,
}

impl Feed {
    /// There is enough to fill the list.
    pub fn full(&self) -> bool {
        self.steps.iter().filter(|s| s.how != How::Running).count() >= KEPT
    }

    /// One row, and what [`crate::agent_activity::row`] made of it.
    pub fn line(&mut self, kind: Kind, line: &[u8], events: Option<&(f64, Vec<Event>)>) {
        for ev in events.iter().flat_map(|e| &e.1) {
            if *ev == Event::Start {
                self.close(events.map_or(0.0, |e| e.0));
                self.over = None;
                self.phase = events.map(|e| Phase { act: Act::Think, since: e.0 });
            }
        }
        if let Ok(r) = serde_json::from_slice::<Row>(line) {
            if let Some(at) = unix_time(r.timestamp.s()) {
                match kind {
                    Kind::Codex => self.codex(&r, at),
                    // (Older versions: a subagent's rows in its session's file.)
                    Kind::Claude if r.is_sidechain.0 == Some(1) => {}
                    _ => self.claude(&r, at),
                }
                self.trim();
            }
        }
        for ev in events.iter().flat_map(|e| &e.1) {
            if matches!(ev, Event::End | Event::Stopped) {
                let at = events.map_or(0.0, |e| e.0);
                self.close(at);
                self.phase = None;
                self.over = Some((at, *ev == Event::End));
            }
        }
    }

    fn claude(&mut self, r: &Row, at: f64) {
        match (r.kind.s(), r.subtype.s()) {
            ("call-started", _) => self.begin(r.tool_use_id.s(), r.name.s(), r.input.0.as_ref(), at),
            ("system", "api_error") => self.phase = Some(Phase { act: Act::Retry, since: at }),
            ("system", "compact_boundary") => self.told(Act::Compact, String::new(), at),
            ("assistant" | "user", _) => {
                for b in r.message.0.iter().flat_map(|m| &m.content.0) {
                    match b.kind.s() {
                        "tool_use" => self.begin(b.id.s(), b.name.s(), b.input.0.as_ref(), at),
                        "tool_result" => {
                            let hunks = r.tool_use_result.0.iter().flat_map(|o| &o.structured_patch.0).flat_map(|h| &h.lines.0);
                            let lines = hunks.fold((0, 0), |(p, m), l| (p + u32::from(l.starts_with('+')), m + u32::from(l.starts_with('-'))));
                            self.end(b.tool_use_id.s(), at, b.is_error.0 == Some(1), (lines != (0, 0)).then_some(lines));
                        }
                        "thinking" | "redacted_thinking" => self.phase(Act::Think, at),
                        "text" if r.kind.s() == "assistant" => self.phase(Act::Answer, at),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    fn codex(&mut self, r: &Row, at: f64) {
        let Some(p) = &r.payload.0 else { return };
        match (r.kind.s(), p.kind.s()) {
            ("response_item", "function_call") => {
                let input: Obj<Input> = serde_json::from_str(p.arguments.s()).unwrap_or_default();
                let name = if p.namespace.s().starts_with("mcp__") { format!("{}__{}", p.namespace.s().trim_end_matches('_'), p.name.s()) } else { p.name.s().into() };
                self.begin(p.call_id.s(), &name, input.0.as_ref(), at);
            }
            ("response_item", "custom_tool_call") => {
                let said = match p.name.s() {
                    "exec" => script(p.input.s()),
                    "apply_patch" => patch(p.input.s()),
                    n => call(n, &Input::default()),
                };
                self.start(p.call_id.s(), said, at);
            }
            ("response_item", "local_shell_call") => self.begin(p.call_id.s(), "shell", p.action.0.as_ref(), at),
            ("response_item", "function_call_output" | "custom_tool_call_output") => self.end(p.call_id.s(), at, false, None),
            ("response_item", "reasoning") => self.phase(Act::Think, at),
            ("response_item", "message") if p.role.s() == "assistant" => self.phase(Act::Answer, at),
            ("event_msg", "item_completed") => {
                let began = p.started_at_ms.0.map_or(at, |ms| ms as f64 / 1000.0).min(at);
                if let Some(i) = &p.item.0 {
                    self.item(i, began, at);
                }
            }
            _ => {}
        }
    }

    /// Something Codex did, told when it was done: better words for the call
    /// it belongs to, or an action of a script that is still out.
    fn item(&mut self, i: &Item, began: f64, at: f64) {
        let said: Said = match i.kind.s() {
            "CommandExecution" => match i.parsed_cmd.0.as_slice() {
                [p] if p.kind.s() == "read" && !p.name.s().is_empty() => (Act::Read, file(p.name.s()), None),
                [p] if p.kind.s() == "search" && !p.query.s().is_empty() => (Act::Search, quoted(p.query.s()), None),
                _ => (Act::Run, command(shell_line(&i.command)), None),
            },
            "FileChange" => {
                let all: Vec<_> = i.changes.0.iter().flatten().collect();
                let new = !all.is_empty() && all.iter().all(|(_, c)| c.0.as_ref().is_some_and(|c| c.kind.s() == "add"));
                let diffs = all.iter().filter_map(|(_, c)| c.0.as_ref()).flat_map(|c| c.unified_diff.s().lines());
                let lines = diffs.filter(|l| !l.starts_with("+++") && !l.starts_with("---")).fold((0, 0), |(p, m), l| (p + u32::from(l.starts_with('+')), m + u32::from(l.starts_with('-'))));
                edited(all.iter().map(|(f, _)| file(f)).collect(), new, lines)
            }
            "McpToolCall" => (Act::Call, server_tool(i.server.s(), i.tool.s()), None),
            "ImageView" => (Act::Read, file(i.path.s()), None),
            "WebSearch" | "Extension" => match i.action.0.as_ref().and_then(|a| host(a.url.s())) {
                Some(h) => (Act::Fetch, h, None),
                None if i.kind.s() == "WebSearch" || i.action.0.is_some() => (Act::WebSearch, String::new(), None),
                None => return,
            },
            "ContextCompaction" => (Act::Compact, String::new(), None),
            _ => return,
        };
        let failed = i.exit_code.0.is_some_and(|c| c != 0) || i.status.s() == "failed";
        let key = id(i.id.s());
        let (act, what, lines) = said;
        let step = Step { key, act, what, lines, began, ended: Some(at), how: if failed { How::Failed } else { How::Done } };
        match self.steps.iter_mut().find(|s| s.key == key) {
            Some(s) => *s = Step { began: s.began, ..step },
            None => {
                // The script around it says less than what it did.
                self.steps.retain(|s| !(s.how != How::Running && s.what == "a script" && s.ended.is_some_and(|e| e >= began)));
                self.steps.push(step);
            }
        }
        self.phase(Act::Think, at);
    }

    fn begin(&mut self, call_id: &str, name: &str, input: Option<&Input>, at: f64) {
        let none = Input::default();
        self.start(call_id, call(name, input.unwrap_or(&none)), at);
    }

    fn start(&mut self, call_id: &str, (act, what, lines): Said, at: f64) {
        let key = id(call_id);
        // Told twice: once as it began, once as the message ended.
        if self.steps.iter().any(|s| s.key == key) {
            return;
        }
        self.over = None;
        self.steps.push(Step { key, act, what, lines, began: at, ended: None, how: How::Running });
    }

    fn end(&mut self, call_id: &str, at: f64, failed: bool, lines: Option<(u32, u32)>) {
        let key = id(call_id);
        let Some(i) = self.steps.iter().position(|s| s.key == key) else { return };
        let s = &mut self.steps[i];
        if s.how != How::Running {
            return;
        }
        s.ended = Some(at);
        s.how = if failed { How::Failed } else { How::Done };
        s.lines = lines.or(s.lines);
        // What a script did has been told by itself.
        let began = s.began;
        if s.what == "a script" && self.steps[i + 1..].iter().any(|o| o.how != How::Running && o.began >= began - 1.0) {
            self.steps.remove(i);
        }
        if self.steps.iter().all(|s| s.how != How::Running) {
            self.phase = Some(Phase { act: Act::Think, since: at });
        }
    }

    /// An action the log tells only once it is over.
    fn told(&mut self, act: Act, what: String, at: f64) {
        self.steps.push(Step { key: id(&format!("{at}{act:?}")), act, what, lines: None, began: at, ended: Some(at), how: How::Done });
    }

    /// `act` goes on since it began, not since its last row.
    fn phase(&mut self, act: Act, at: f64) {
        if self.phase.is_none_or(|p| p.act != act) {
            self.phase = Some(Phase { act, since: at });
        }
        self.over = None;
    }

    /// No call is out any more: the turn ended, or a new one began.
    fn close(&mut self, at: f64) {
        for s in self.steps.iter_mut().filter(|s| s.how == How::Running) {
            s.ended = Some(at);
            s.how = How::Cut;
        }
    }

    fn trim(&mut self) {
        for (running, most) in [(true, MOST_OPEN), (false, KEPT)] {
            let n = self.steps.iter().filter(|s| (s.how == How::Running) == running).count();
            let mut drop = n.saturating_sub(most);
            self.steps.retain(|s| {
                let gone = drop > 0 && (s.how == How::Running) == running;
                drop -= usize::from(gone);
                !gone
            });
        }
    }
}

// ----------------------------------------------------------------- one panel

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mood {
    Working,
    Waiting,
    /// Its turn is done, since then.
    Finished(f64),
    /// Interrupted, or its program closed.
    Stopped(f64),
}

impl Mood {
    pub fn active(self) -> bool {
        matches!(self, Mood::Working | Mood::Waiting)
    }
}

/// One agent on the page. Times are Unix seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Panel {
    /// The same while its log is followed.
    pub id: u64,
    pub agent: Agent,
    /// Its project, or the subagent's type.
    pub name: String,
    /// The subagent's task, in the words it was started with.
    pub about: String,
    pub mood: Mood,
    /// The turn's start; false: it began before that, how long isn't known.
    pub began: Option<(f64, bool)>,
    /// What it does now (more than one when tools run side by side).
    pub now: Vec<Step>,
    /// What it did, newest first.
    pub done: Vec<Step>,
    pub subs: Vec<Panel>,
}

/// How one log's agent stands, and when that changes by itself. None: it has
/// been over for a while. `finished`: its own file says it is done.
pub fn mood(track: &Track, feed: &Feed, sub: bool, live: Live, finished: bool, now: f64) -> (Option<Mood>, Option<f64>) {
    let (state, next) = if finished {
        (None, None)
    } else if sub {
        sight(None, &[track], live, now)
    } else {
        sight(Some(track), &[], live, now)
    };
    match state {
        Some(State::Waiting) => return (Some(Mood::Waiting), next),
        Some(State::Working) => return (Some(Mood::Working), next),
        _ => {}
    }
    let (at, by_itself) = match feed.over {
        Some(o) if !track.is_open() => o,
        _ => (track.last(), finished),
    };
    let until = at + DONE_S;
    if at <= 0.0 || now >= until {
        return (None, None);
    }
    (Some(if by_itself { Mood::Finished(at) } else { Mood::Stopped(at) }), Some(until))
}

/// The panel's actions: what is out now, and what was done.
pub fn steps(track: &Track, feed: &Feed, mood: Mood) -> (Vec<Step>, Vec<Step>) {
    let mut now: Vec<Step> = Vec::new();
    if mood.active() {
        now = feed.steps.iter().filter(|s| s.how == How::Running).cloned().collect();
        if now.is_empty() && mood == Mood::Working {
            let p = feed.phase.unwrap_or(Phase { act: Act::Think, since: track.last() });
            now.push(Step { key: p.act as u64, act: p.act, what: String::new(), lines: None, began: p.since, ended: None, how: How::Running });
        }
        now.sort_by(|a, b| b.began.total_cmp(&a.began));
    }
    let mut done: Vec<Step> = feed.steps.iter().filter(|s| s.how != How::Running).cloned().collect();
    done.sort_by(|a, b| b.ended.unwrap_or(0.0).total_cmp(&a.ended.unwrap_or(0.0)));
    (now, done)
}

/// The folder a Claude Code log was started in, from its first rows.
pub fn claude_folder(head: &[u8]) -> Option<String> {
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct Here {
        cwd: Txt,
    }
    head.split(|b| *b == b'\n').filter_map(|l| serde_json::from_slice::<Here>(l).ok()).find(|h| !h.cwd.s().is_empty()).map(|h| h.cwd.s().into())
}

/// Claude Code's file beside a subagent's log.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Who {
    /// Its type, when that says something.
    pub kind: String,
    pub about: String,
    pub finished: bool,
}

pub fn claude_sub(json: &[u8]) -> Option<Who> {
    #[derive(Deserialize, Default)]
    #[serde(default, rename_all = "camelCase")]
    struct Meta {
        agent_type: Txt,
        description: Txt,
        finished: Num,
    }
    let m: Meta = serde_json::from_slice(json).ok()?;
    let kind = match m.agent_type.s() {
        // Its only name says nothing.
        "general-purpose" | "claude" => String::new(),
        k => tool(k.rsplit(':').next().unwrap_or(k)),
    };
    Some(Who { kind, about: clean(m.description.s()), finished: m.finished.0 == Some(1) })
}

/// Who a Codex log's first row says it is: its folder, and a subagent's name.
pub fn codex_who(line: &[u8]) -> Option<(String, Who)> {
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct First {
        payload: Obj<Meta>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct Meta {
        cwd: Txt,
        source: Obj<Source>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct Source {
        subagent: Obj<Sub>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct Sub {
        other: Txt,
        thread_spawn: Obj<Spawn>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct Spawn {
        agent_role: Txt,
        agent_nickname: Txt,
    }
    let m = serde_json::from_slice::<First>(line).ok()?.payload.0?;
    let sub = m.source.0.and_then(|s| s.subagent.0).unwrap_or_default();
    let spawn = sub.thread_spawn.0.unwrap_or_default();
    let kind = match first(&[&spawn.agent_role, &sub.other]) {
        // The one that looks over commands before they run.
        "guardian" => "Approval check".into(),
        "default" => String::new(),
        k => tool(k),
    };
    Some((m.cwd.s().into(), Who { kind, about: clean(spawn.agent_nickname.s()), finished: false }))
}

#[cfg(test)]
#[path = "agent_live_tests.rs"]
mod tests;

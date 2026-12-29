//! What Claude Code and Codex used on this computer, by day, from the session
//! logs both keep: tokens of each kind, sessions, the list price of the same
//! answers through the API ([`crate::prices`]), the last model and project.
//!
//! The logs hold whole conversations. A line is parsed only for its type,
//! time, ids, model, folder and token counts; its text is skipped by the
//! parser and never kept. What is kept ([`Books::to_json`]) holds counts, times,
//! hashes of ids and paths, the last model and the last project's folder name.
//!
//! Where the numbers are, checked against real files:
//! - Claude Code, `projects/**/*.jsonl` (subagents in files of their own): a
//!   line per piece of an answer, each repeating the whole answer's
//!   `message.usage`. `message.id` with `requestId` names the answer, also in
//!   the copies a resumed or forked session starts with. An answer still being
//!   written can carry smaller counts, so a later line may raise them. An
//!   advisor's tokens are only in `usage.iterations`, under its own model.
//! - Codex, `sessions/` and `archived_sessions/`: newer versions write one
//!   `token_usage_record` per answer, named by `response_id`. Older ones have
//!   only `token_count` events, a running total for the thread that repeats
//!   (counted by its growth), can start over (a compaction) and is copied into
//!   a fork or a subagent (written the moment the file starts: only a
//!   starting point). `input_tokens` includes the cached and written ones, and
//!   `output_tokens` the reasoning.
//!
//! Files are read from where the last look stopped; one that shrank or was
//! replaced is read again from its start, and since every answer is known by
//! its id nothing counts twice. Ids are kept for [`KEEP_DAYS`] days; earlier
//! days are closed: their totals stay, whatever happens to the logs.

use crate::prices::{cost, plain, How, Tokens};
use crate::{parse_time, Dirs, ProviderId};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// The tools whose logs are read.
pub const TOOLS: [ProviderId; 2] = [ProviderId::Claude, ProviderId::Codex];

/// How long answers' ids are kept. Claude Code deletes its logs after 30 days.
const KEEP_DAYS: i32 = 40;
const VERSION: u32 = 1;
const CHUNK: usize = 256 * 1024;
/// A line past this isn't an answer (a pasted picture, a tool's output).
const LINE_MAX: usize = 16 * 1024 * 1024;
/// How much of a file's start tells it from another put in its place.
const HEAD: u64 = 512;
const DEPTH_MAX: u32 = 12;
/// A folder's listing can lag behind a file another program keeps open, so a
/// file changed this recently is asked itself.
const LIVELY_MS: i64 = 3 * 86_400_000;
/// Answers a file may still be writing: subagents of older Claude Code
/// versions wrote into one file side by side.
const OPEN_ANSWERS: usize = 4;
/// A fork's copied history is written as the file starts; no answer comes
/// back this soon after.
const COPIED_S: i64 = 1;

// ---------------------------------------------------------------- one answer

/// One answer of a model, as a log line tells it.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    /// Names it wherever the line is copied to.
    pub id: u64,
    pub at: i64,
    pub session: u64,
    pub model: String,
    /// The folder it worked in, its name only.
    pub project: Option<String>,
    /// Asked by another agent rather than the person.
    pub side: bool,
    pub tokens: Tokens,
    pub how: How,
}

/// FNV-1a over parts, each closed by a byte no text has.
fn hash<'a>(parts: impl IntoIterator<Item = &'a str>) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for p in parts {
        for b in p.bytes().chain([0xff]) {
            h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    h
}

fn count(v: &Value) -> u64 {
    v.as_u64().unwrap_or(0)
}

/// A folder's own name; None for the person's home folder (its name is
/// theirs) and for a drive.
fn project(cwd: &str, home: &str) -> Option<String> {
    let ends: &[char] = &['/', '\\'];
    let cwd = cwd.trim().trim_end_matches(ends);
    if cwd.is_empty() || cwd.ends_with(':') || cwd.eq_ignore_ascii_case(home.trim_end_matches(ends)) {
        return None;
    }
    cwd.rsplit(ends).next().filter(|s| !s.is_empty()).map(|s| s.chars().take(80).collect())
}

/// The model as the tab says it: "Opus 5.6" from "claude-opus-5-6",
/// anything else as it is.
pub fn model_name(id: &str) -> String {
    let id = plain(id);
    let Some(rest) = id.strip_prefix("claude-") else { return id.to_string() };
    let mut words = rest.split('-');
    let family = words.next().unwrap_or("");
    let nums: Vec<&str> = words.collect();
    if family.is_empty() || !family.bytes().all(|b| b.is_ascii_alphabetic()) || nums.is_empty() || !nums.iter().all(|n| n.bytes().all(|b| b.is_ascii_digit())) {
        return id.to_string();
    }
    let (first, tail) = family.split_at(1);
    format!("{}{tail} {}", first.to_ascii_uppercase(), nums.join("."))
}

// ---------------------------------------------------------------- Claude Code

// Everything not named here is skipped unread, the conversation with it.
#[derive(Deserialize)]
struct ClaudeLine {
    #[serde(rename = "type", default)]
    kind: Value,
    #[serde(default)]
    timestamp: Value,
    #[serde(rename = "sessionId", default)]
    session: Value,
    #[serde(rename = "requestId", default)]
    request: Value,
    #[serde(default)]
    cwd: Value,
    #[serde(rename = "isSidechain", default)]
    side: Value,
    message: Option<ClaudeMessage>,
}

#[derive(Deserialize)]
struct ClaudeMessage {
    #[serde(default)]
    id: Value,
    #[serde(default)]
    model: Value,
    #[serde(default)]
    usage: Value,
}

fn claude_tokens(u: &Value) -> Tokens {
    let all = count(&u["cache_creation_input_tokens"]);
    let hour = count(&u["cache_creation"]["ephemeral_1h_input_tokens"]).min(all);
    Tokens { input: count(&u["input_tokens"]), write: all - hour, write_1h: hour, read: count(&u["cache_read_input_tokens"]), output: count(&u["output_tokens"]) }
}

/// The answers one line of a Claude Code log tells of: none, the answer, or
/// the answer and what its advisor used.
pub fn claude_line(line: &str, home: &str, out: &mut Vec<Answer>) {
    if !line.contains("\"usage\"") || !line.contains("assistant") {
        return;
    }
    let Ok(l) = serde_json::from_str::<ClaudeLine>(line) else { return };
    let (true, Some(m)) = (l.kind == "assistant", l.message) else { return };
    let Some(at) = l.timestamp.as_str().and_then(parse_time) else { return };
    let Some(id) = m.id.as_str().filter(|s| !s.is_empty()) else { return };
    let request = l.request.as_str().unwrap_or("");
    let u = &m.usage;
    let how = How { fast: u["speed"] == "fast", us: u["inference_geo"] == "us" };
    let main = Answer {
        id: hash(["c", id, request]),
        at,
        session: hash(["c", l.session.as_str().unwrap_or("")]),
        model: m.model.as_str().unwrap_or("").to_string(),
        project: l.cwd.as_str().and_then(|c| project(c, home)),
        side: l.side == true,
        tokens: claude_tokens(u),
        how,
    };
    for (i, it) in u["iterations"].as_array().into_iter().flatten().enumerate() {
        if it["type"] == "advisor_message" {
            let n = i.to_string();
            out.push(Answer { id: hash(["c", id, request, &n]), model: it["model"].as_str().unwrap_or("").to_string(), side: true, tokens: claude_tokens(it), how: How::default(), ..main.clone() });
        }
    }
    out.push(main);
}

// ---------------------------------------------------------------- Codex

/// What a Codex file has said so far, which its later lines build on.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Thread {
    id: u64,
    /// The session the thread belongs to (a subagent has its parent's).
    session: u64,
    /// Forked, or started by another thread: its file may open with a copy
    /// of the other's history.
    child: bool,
    /// Started by another thread.
    side: bool,
    began: i64,
    model: String,
    project: Option<String>,
    /// The last running total: input, cached, written, output.
    total: Option<[u64; 4]>,
    /// The file has an entry per answer: its running totals are left alone.
    records: bool,
}

#[derive(Deserialize)]
struct CodexLine {
    #[serde(rename = "type", default)]
    kind: Value,
    #[serde(default)]
    timestamp: Value,
    payload: Option<CodexPayload>,
}

#[derive(Deserialize)]
#[serde(default)]
#[derive(Default)]
struct CodexPayload {
    #[serde(rename = "type")]
    kind: Value,
    id: Value,
    session_id: Value,
    source: Value,
    forked_from_id: Value,
    parent_thread_id: Value,
    subagent_history_start_ordinal: Value,
    cwd: Value,
    model: Value,
    response_id: Value,
    usage: Value,
    info: Value,
}

fn codex_counts(u: &Value) -> Option<[u64; 4]> {
    u.is_object().then(|| [count(&u["input_tokens"]), count(&u["cached_input_tokens"]), count(&u["cache_write_input_tokens"]), count(&u["output_tokens"])])
}

fn codex_tokens([input, cached, written, output]: [u64; 4]) -> Tokens {
    let read = cached.min(input);
    let write = written.min(input - read);
    Tokens { input: input - read - write, write, write_1h: 0, read, output }
}

/// The answer one line of a Codex log tells of, if it does.
pub fn codex_line(line: &str, home: &str, th: &mut Thread) -> Option<Answer> {
    if !["token_usage_record", "token_count", "turn_context", "session_meta"].iter().any(|k| line.contains(k)) {
        return None;
    }
    let l = serde_json::from_str::<CodexLine>(line).ok()?;
    let p = l.payload?;
    let at = l.timestamp.as_str().and_then(parse_time);
    match l.kind.as_str()? {
        "session_meta" => {
            let id = p.id.as_str().or(p.session_id.as_str())?;
            let own = hash(["x", id]);
            if th.id != 0 {
                // The other thread's, copied in with its history.
                th.child |= th.id != own;
                return None;
            }
            th.id = own;
            th.session = hash(["x", p.session_id.as_str().unwrap_or(id)]);
            th.side = !p.source["subagent"].is_null() || p.parent_thread_id.is_string();
            th.child = th.side || p.forked_from_id.is_string() || p.subagent_history_start_ordinal.is_number();
            th.began = at.unwrap_or(0);
            th.project = p.cwd.as_str().and_then(|c| project(c, home));
            None
        }
        "turn_context" => {
            if let Some(m) = p.model.as_str() {
                th.model = m.to_string();
            }
            if let Some(c) = p.cwd.as_str() {
                th.project = project(c, home);
            }
            None
        }
        "token_usage_record" => {
            let id = p.response_id.as_str()?;
            let used = codex_counts(&p.usage)?;
            th.records = true;
            let at = at.filter(|t| !th.copied(*t))?;
            let model = p.model.as_str().unwrap_or(&th.model).to_string();
            Some(th.answer(hash(["x", id]), at, model, used))
        }
        "event_msg" if p.kind == "token_count" => {
            if th.records {
                return None;
            }
            let last = codex_counts(&p.info["last_token_usage"]);
            let at = at?;
            let Some(total) = codex_counts(&p.info["total_token_usage"]) else {
                // Never seen without a total; were it so, the answer's own count.
                let used = last.filter(|_| !th.copied(at))?;
                return Some(th.answer(hash(["x", &th.id.to_string(), &at.to_string(), &format!("{used:?}")]), at, th.model.clone(), used));
            };
            let before = th.total.replace(total);
            if th.copied(at) {
                return None;
            }
            let used = match before {
                // Only this answer's part of a total that began elsewhere.
                None => last.unwrap_or(total),
                Some(b) if total == b => return None,
                Some(b) if total.iter().zip(&b).all(|(t, b)| t >= b) => std::array::from_fn(|i| total[i] - b[i]),
                // Started over.
                Some(_) => last.unwrap_or(total),
            };
            let id = hash(["x", &th.id.to_string(), &format!("{total:?}"), &format!("{last:?}")]);
            Some(th.answer(id, at, th.model.clone(), used))
        }
        _ => None,
    }
}

impl Thread {
    /// Written as a forked file started: the other thread's history.
    fn copied(&self, at: i64) -> bool {
        self.child && at <= self.began + COPIED_S
    }

    fn answer(&self, id: u64, at: i64, model: String, used: [u64; 4]) -> Answer {
        Answer { id, at, session: self.session, model, project: self.project.clone(), side: self.side, tokens: codex_tokens(used), how: How::default() }
    }
}

// ---------------------------------------------------------------- the books

/// One day's use of one tool.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Day {
    pub input: u64,
    /// Written to the cache.
    pub write: u64,
    /// Read back from it.
    pub read: u64,
    pub output: u64,
    /// What its priced answers list for, in billionths of a dollar.
    pub cost: i64,
    /// Tokens of the answers with no listed price.
    pub unpriced: u64,
    pub sessions: u32,
    /// The day's sessions while it may still get more, hashed (none in what
    /// the tab gets).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub seen: Vec<u64>,
}

impl Day {
    /// Everything but what was read back from the cache.
    pub fn fresh(&self) -> u64 {
        self.input + self.write + self.output
    }

    pub fn processed(&self) -> u64 {
        self.fresh() + self.read
    }

    /// Counts an answer in (`+1`) or out again (`-1`).
    fn put(&mut self, t: &Tokens, price: Option<i64>, sign: i64) {
        let add = |n: &mut u64, by: u64| *n = n.saturating_add_signed(sign * by as i64);
        add(&mut self.input, t.input);
        add(&mut self.write, t.write + t.write_1h);
        add(&mut self.read, t.read);
        add(&mut self.output, t.output);
        match price {
            Some(c) => self.cost += sign * c,
            None => add(&mut self.unpriced, t.total()),
        }
    }
}

/// The last answer the person got.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Last {
    pub at: i64,
    pub model: String,
    pub project: Option<String>,
}

/// An answer whose counts a later line may still raise.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Open {
    id: u64,
    day: i32,
    model: String,
    tokens: Tokens,
    #[serde(default)]
    how: How,
}

/// Where the reading of one file stands.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Place {
    offset: u64,
    /// The file's size and last change at the last look.
    len: u64,
    changed: i64,
    /// Its first bytes, hashed, and how many.
    head: u64,
    head_len: u64,
    /// The bytes just before `offset`, hashed: a file cut and written on
    /// past this place again differs here.
    tail: u64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    open: Vec<Open>,
    #[serde(skip_serializing_if = "Option::is_none")]
    thread: Option<Thread>,
}

/// One tool's books.
#[derive(Clone, Debug, Default, PartialEq)]
struct Book {
    days: BTreeMap<i32, Day>,
    last: Option<Last>,
    /// Every counted answer, with its day.
    ids: HashMap<u64, i32>,
    files: HashMap<u64, Place>,
    /// Days before this one take no more answers.
    closed: Option<i32>,
}

/// [`Book`] as it is kept: the ids of a day in one string.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    days: BTreeMap<i32, Day>,
    last: Option<Last>,
    ids: BTreeMap<i32, String>,
    files: HashMap<u64, Place>,
    closed: Option<i32>,
}

/// What a look came to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Looked {
    /// Something is to be kept: numbers, or only places in files.
    pub changed: bool,
    pub files: usize,
    pub read: usize,
    pub bytes: u64,
    /// Not cut short.
    pub whole: bool,
}

/// What the tab shows of one tool.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Used {
    /// By day (days since 1970, local), only days with use.
    pub days: BTreeMap<i32, Day>,
    pub last: Option<Last>,
}

impl Book {
    fn add(&mut self, a: Answer, open: &mut Vec<Open>, day_of: &dyn Fn(i64) -> i32) {
        if a.tokens.total() == 0 {
            return;
        }
        if let Some(o) = open.iter_mut().find(|o| o.id == a.id) {
            let (t, n) = (o.tokens, a.tokens);
            let most = Tokens { input: t.input.max(n.input), write: t.write.max(n.write), write_1h: t.write_1h.max(n.write_1h), read: t.read.max(n.read), output: t.output.max(n.output) };
            if most != t {
                let d = self.days.entry(o.day).or_default();
                d.put(&t, cost(&o.model, &t, o.how), -1);
                d.put(&most, cost(&o.model, &most, o.how), 1);
                o.tokens = most;
            }
            return;
        }
        let day = day_of(a.at);
        if self.closed.is_some_and(|c| day < c) || self.ids.contains_key(&a.id) {
            return;
        }
        self.ids.insert(a.id, day);
        let d = self.days.entry(day).or_default();
        d.put(&a.tokens, cost(&a.model, &a.tokens, a.how), 1);
        if !d.seen.contains(&a.session) {
            d.seen.push(a.session);
        }
        if !a.side && self.last.as_ref().is_none_or(|l| a.at >= l.at) {
            self.last = Some(Last { at: a.at, model: a.model.clone(), project: a.project });
        }
        if open.len() == OPEN_ANSWERS {
            open.remove(0);
        }
        open.push(Open { id: a.id, day, model: a.model, tokens: a.tokens, how: a.how });
    }

    fn look(&mut self, tool: ProviderId, roots: &[PathBuf], cx: &Cx) -> Looked {
        let (mut files, listed) = list(roots);
        // The original before its copies: Codex names files by when they
        // began, Claude Code's copies keep each line's own time.
        if tool == ProviderId::Codex {
            files.sort_by(|a, b| a.path.file_name().cmp(&b.path.file_name()));
        } else {
            files.sort_by_key(|f| f.changed);
        }
        let mut out = Looked { files: files.len(), whole: true, ..Looked::default() };
        let mut here = HashSet::with_capacity(files.len());
        for f in files {
            if (cx.stop)() {
                out.whole = false;
                break;
            }
            let key = hash([&*f.path.to_string_lossy()]);
            here.insert(key);
            let known = self.files.get(&key).map(|p| (p.len, p.changed));
            let (mut len, mut changed) = (f.len, f.changed);
            if cx.now_ms - changed < LIVELY_MS {
                let Ok(m) = fs::metadata(&f.path) else { continue };
                (len, changed) = (m.len(), modified(&m));
            }
            if known == Some((len, changed)) {
                continue;
            }
            let mut place = self.files.remove(&key).unwrap_or_default();
            // A file that can't be opened now is tried again at the next look.
            if let Ok((bytes, whole)) = self.read(tool, &f.path, &mut place, cx) {
                out.read += 1;
                out.bytes += bytes;
                out.changed = true;
                if whole {
                    (place.len, place.changed) = (len, changed);
                } else {
                    out.whole = false;
                }
            }
            self.files.insert(key, place);
        }
        if out.whole && listed {
            let before = self.files.len();
            self.files.retain(|k, _| here.contains(k));
            out.changed |= self.files.len() != before;
        }
        if out.whole {
            self.close(cx.today - KEEP_DAYS);
        }
        out
    }

    /// Days before `day` are done: their ids go, their totals stay.
    fn close(&mut self, day: i32) {
        if self.closed.is_some_and(|c| c >= day) {
            return;
        }
        self.closed = Some(day);
        for d in self.days.range_mut(..day).map(|(_, d)| d) {
            d.sessions += d.seen.len() as u32;
            d.seen = Vec::new();
        }
        self.ids.retain(|_, d| *d >= day);
    }

    /// Reads what a file has gained. Returns the bytes read, and whether it
    /// got to the end.
    fn read(&mut self, tool: ProviderId, path: &Path, place: &mut Place, cx: &Cx) -> io::Result<(u64, bool)> {
        // Shared for reading, writing and deleting (Rust's default on
        // Windows), and closed again right after: the tools go on undisturbed.
        let mut f = File::open(path)?;
        if !continues(&mut f, place)? {
            *place = Place::default();
        }
        f.seek(SeekFrom::Start(place.offset))?;
        let mut thread = place.thread.take().unwrap_or_default();
        let mut open = std::mem::take(&mut place.open);
        let mut answers = Vec::new();
        let (mut buf, mut got) = (Vec::new(), 0u64);
        // Bytes dropped of a line too long to keep.
        let mut dropped = 0u64;
        let mut whole = true;
        loop {
            if (cx.stop)() {
                whole = false;
                break;
            }
            let had = buf.len();
            buf.resize(had + CHUNK, 0);
            let n = match f.read(&mut buf[had..]) {
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => 0,
                Err(_) => {
                    whole = false;
                    break;
                }
            };
            buf.truncate(had + n);
            if n == 0 {
                break;
            }
            got += n as u64;
            let mut start = 0;
            let mut from = had;
            while let Some(end) = buf[from..].iter().position(|b| *b == b'\n').map(|i| from + i) {
                if dropped == 0 {
                    if let Ok(line) = std::str::from_utf8(&buf[start..end]) {
                        if tool == ProviderId::Codex {
                            answers.extend(codex_line(line, cx.home, &mut thread));
                        } else {
                            claude_line(line, cx.home, &mut answers);
                        }
                        for a in answers.drain(..) {
                            self.add(a, &mut open, cx.day_of);
                        }
                    }
                }
                place.offset += dropped + (end + 1 - start) as u64;
                dropped = 0;
                start = end + 1;
                from = start;
            }
            // What's left is a line still being written, or cut by the piece.
            buf.drain(..start);
            if buf.len() > LINE_MAX {
                dropped += buf.len() as u64;
                buf.clear();
            }
        }
        let want = place.offset.min(HEAD);
        if place.head_len < want {
            if let Ok(Some(h)) = piece(&mut f, 0, want) {
                (place.head, place.head_len) = (h, want);
            }
        }
        // Unread, it is no hash: the next look starts the file over.
        place.tail = piece(&mut f, place.offset - want, want).ok().flatten().unwrap_or(0);
        place.open = open;
        place.thread = (tool == ProviderId::Codex).then_some(thread);
        Ok((got, whole))
    }

    fn used(&self) -> Used {
        let days = self.days.iter().filter(|(_, d)| d.processed() > 0).map(|(k, d)| (*k, Day { sessions: d.sessions + d.seen.len() as u32, seen: Vec::new(), ..d.clone() })).collect();
        Used { days, last: self.last.clone() }
    }
}

/// The file is the one read before, and longer or the same.
fn continues(f: &mut File, p: &Place) -> io::Result<bool> {
    if p.offset == 0 {
        return Ok(true);
    }
    let n = p.offset.min(HEAD);
    Ok(f.metadata()?.len() >= p.offset && piece(f, 0, p.head_len)? == Some(p.head) && piece(f, p.offset - n, n)? == Some(p.tail))
}

/// `n` bytes from `at`, hashed; None if the file has fewer.
fn piece(f: &mut File, at: u64, n: u64) -> io::Result<Option<u64>> {
    let mut b = vec![0u8; n as usize];
    f.seek(SeekFrom::Start(at))?;
    Ok(f.read_exact(&mut b).is_ok().then(|| hash([&*String::from_utf8_lossy(&b)])))
}

struct Found {
    path: PathBuf,
    len: u64,
    changed: i64,
}

fn modified(m: &fs::Metadata) -> i64 {
    m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64)
}

/// Every log under the roots, and whether every folder could be listed. A
/// link to a folder is not followed below a root.
fn list(roots: &[PathBuf]) -> (Vec<Found>, bool) {
    let (mut out, mut whole) = (Vec::new(), true);
    let mut todo: Vec<(PathBuf, u32)> = roots.iter().map(|r| (extended(r), 0)).collect();
    while let Some((dir, depth)) = todo.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(e) => e,
            Err(e) => {
                whole &= e.kind() == io::ErrorKind::NotFound;
                continue;
            }
        };
        for e in entries {
            let Ok(e) = e else {
                whole = false;
                continue;
            };
            let Ok(kind) = e.file_type() else { continue };
            let path = e.path();
            if kind.is_dir() {
                if depth < DEPTH_MAX {
                    todo.push((path, depth + 1));
                }
            } else if path.extension().is_some_and(|x| x.eq_ignore_ascii_case("jsonl")) {
                match if kind.is_symlink() { fs::metadata(&path) } else { e.metadata() } {
                    Ok(m) if m.is_file() => out.push(Found { path, len: m.len(), changed: modified(&m) }),
                    Ok(_) => {}
                    Err(_) => whole = false,
                }
            }
        }
    }
    (out, whole)
}

/// The path in Windows' extended form (`\\?\`), which has no 260-character
/// limit: Claude Code's folders are named after whole paths, and a plain
/// listing leaves the long ones out without a word.
#[cfg(windows)]
fn extended(p: &Path) -> PathBuf {
    use std::path::{Component, Prefix};
    // Built from its parts: the extended form knows no `/` and no `.`.
    let clean: PathBuf = p.components().collect();
    let rest = |n: usize| clean.components().skip(n).collect::<PathBuf>();
    match clean.components().next() {
        Some(Component::Prefix(x)) if clean.is_absolute() => match x.kind() {
            Prefix::Disk(_) => {
                let mut s = std::ffi::OsString::from(r"\\?\");
                s.push(&clean);
                s.into()
            }
            Prefix::UNC(server, share) => {
                let mut s = std::ffi::OsString::from(r"\\?\UNC\");
                s.push(server);
                s.push(r"\");
                s.push(share);
                s.push(r"\");
                s.push(rest(2));
                s.into()
            }
            _ => clean,
        },
        _ => clean,
    }
}

#[cfg(not(windows))]
fn extended(p: &Path) -> PathBuf {
    p.to_path_buf()
}

/// Where a tool keeps its logs: its folder at home and, when its variable
/// names another, that one too.
pub fn roots(tool: ProviderId, dirs: &Dirs) -> Vec<PathBuf> {
    let (var, folder, below): (_, _, &[&str]) = match tool {
        ProviderId::Claude => ("CLAUDE_CONFIG_DIR", ".claude", &["projects"]),
        ProviderId::Codex => ("CODEX_HOME", ".codex", &["sessions", "archived_sessions"]),
        _ => return Vec::new(),
    };
    let mut bases = vec![dirs.home_join(&[folder])];
    if let Some(v) = dirs.var(var).map(PathBuf::from).filter(|v| v.is_absolute()) {
        let same = |a: &Path, b: &Path| a.components().collect::<PathBuf>().to_string_lossy().eq_ignore_ascii_case(&b.components().collect::<PathBuf>().to_string_lossy());
        if !same(&v, &bases[0]) {
            bases.push(v);
        }
    }
    bases.iter().flat_map(|b| below.iter().map(|x| dirs.join(b, &[x]))).collect()
}

/// What a look goes by.
pub struct Cx<'a> {
    /// The person's home folder, whose name is never kept as a project.
    pub home: &'a str,
    /// Today, in days since 1970 on this computer's clock.
    pub today: i32,
    /// Unix milliseconds.
    pub now_ms: i64,
    /// The local day of a unix time.
    pub day_of: &'a dyn Fn(i64) -> i32,
    /// The look should end now (it goes on from there the next time).
    pub stop: &'a dyn Fn() -> bool,
}

/// Both tools' books.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Books {
    claude: Book,
    codex: Book,
}

#[derive(Serialize, Deserialize)]
struct KeptBooks {
    version: u32,
    #[serde(default)]
    claude: Kept,
    #[serde(default)]
    codex: Kept,
}

impl Books {
    fn book(&self, tool: ProviderId) -> &Book {
        if tool == ProviderId::Codex {
            &self.codex
        } else {
            &self.claude
        }
    }

    /// Reads what `tool`'s logs under `roots` have gained.
    pub fn look(&mut self, tool: ProviderId, roots: &[PathBuf], cx: &Cx) -> Looked {
        let b = if tool == ProviderId::Codex { &mut self.codex } else { &mut self.claude };
        b.look(tool, roots, cx)
    }

    pub fn used(&self, tool: ProviderId) -> Used {
        self.book(tool).used()
    }

    pub fn to_json(&self) -> String {
        let keep = |b: &Book| {
            let mut ids: BTreeMap<i32, String> = BTreeMap::new();
            for (id, day) in &b.ids {
                ids.entry(*day).or_default().push_str(&format!("{id:016x}"));
            }
            Kept { days: b.days.clone(), last: b.last.clone(), ids, files: b.files.clone(), closed: b.closed }
        };
        serde_json::to_string(&KeptBooks { version: VERSION, claude: keep(&self.claude), codex: keep(&self.codex) }).unwrap_or_default()
    }

    /// What was kept, or None if it can't be read (the logs are then read anew).
    pub fn from_json(s: &str) -> Option<Books> {
        let k: KeptBooks = serde_json::from_str(s).ok().filter(|k: &KeptBooks| k.version == VERSION)?;
        let open = |k: Kept| {
            let ids = k.ids.iter().flat_map(|(day, s)| s.as_bytes().chunks(16).filter_map(|c| u64::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok()).map(|id| (id, *day)).collect::<Vec<_>>()).collect();
            Book { days: k.days, last: k.last, ids, files: k.files, closed: k.closed }
        };
        Some(Books { claude: open(k.claude), codex: open(k.codex) })
    }
}

#[cfg(test)]
#[path = "logs_tests.rs"]
mod tests;

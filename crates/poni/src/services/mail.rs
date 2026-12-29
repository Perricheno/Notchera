//! Codes from mail over IMAP: one connection sitting in IDLE, woken by the
//! server when mail arrives. The mailbox is opened with EXAMINE and read with
//! BODY.PEEK, so nothing is ever marked read, moved or deleted, and only mail
//! that arrives after connecting is looked at. The thread exists only while
//! an account is set and the PC is awake and unlocked (`app_mail.rs`).
//!
//! What the server sends is hostile input: sizes are limited, nothing in it
//! is opened or fetched, and neither it nor the password is logged.

use poni_core::codes::find_code;
use poni_core::mail::{self, parse_values, MailStatus, Value};
use std::io;
use std::path::Path;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

pub const GMAIL_HOST: &str = "imap.gmail.com";
pub const IMAPS_PORT: u16 = 993;

/// One response line with its literals, and one literal.
const MAX_RESPONSE: usize = 256 * 1024;
const MAX_LITERAL: usize = 128 * 1024;
/// How much of a message's text part is fetched.
const TEXT_BYTES: usize = 64 * 1024;
/// Responses to one command before the server is taken to be broken.
const MAX_UNTAGGED: usize = 500;
/// The newest messages looked at when several arrived together.
const MAX_NEW: usize = 5;

// ---------------------------------------------------------------- the account

/// An address and its app password. It has no `Debug`, so it can't be logged.
#[derive(Clone)]
pub struct Account {
    pub host: String,
    pub port: u16,
    pub address: String,
    password: String,
}

impl Account {
    /// A Gmail account from what was typed; spaces in a pasted app password
    /// are dropped. The error says what is wrong, never what was typed.
    pub fn gmail(address: &str, password: &str) -> Result<Self, &'static str> {
        Self::new(GMAIL_HOST, IMAPS_PORT, address, password)
    }

    pub fn new(host: &str, port: u16, address: &str, password: &str) -> Result<Self, &'static str> {
        let address = address.trim();
        let password: String = password.chars().filter(|c| !c.is_whitespace()).collect();
        let plain = |s: &str| !s.is_empty() && s.len() <= 254 && s.chars().all(|c| c.is_ascii_graphic());
        if !plain(address) || !address.contains('@') {
            return Err("Enter your full email address.");
        }
        if !plain(&password) {
            return Err("Paste the app password Google showed you.");
        }
        if !plain(host) || port == 0 {
            return Err("That mail server isn't valid.");
        }
        Ok(Self { host: host.into(), port, address: address.into(), password })
    }

    /// Sealed with DPAPI, like the app's other secrets.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let mut all = format!("{}\n{}\n{}\n{}", self.host, self.port, self.address, self.password);
        let saved = crate::services::secret::save(path, &all);
        mail::wipe(std::mem::take(&mut all));
        saved
    }

    pub fn load(path: &Path) -> Option<Self> {
        let all = crate::services::secret::load(path)?;
        let mut l = all.lines();
        let account = Self::new(l.next()?, l.next()?.parse().ok()?, l.next()?, l.next()?).ok();
        mail::wipe(all);
        account
    }
}

impl Drop for Account {
    fn drop(&mut self) {
        mail::wipe(std::mem::take(&mut self.password));
    }
}

// ---------------------------------------------------------------- the wire

/// Why a connection ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// The watcher was dropped.
    Stopped,
    /// Can't be reached, dropped, or too slow.
    Offline,
    /// The certificate or TLS failed.
    Insecure,
    /// The address or password was refused.
    Refused,
    /// The server said something that makes no sense.
    Protocol,
}

pub enum Signal {
    /// Something the connection waits for is done.
    Wake,
    Stop,
}

/// The watcher thread's one place to sleep: the connection wakes it, and so
/// does being stopped.
pub struct Waiter {
    pub tx: Sender<Signal>,
    rx: Receiver<Signal>,
    stopped: bool,
}

impl Waiter {
    pub(super) fn new() -> Self {
        let (tx, rx) = channel();
        Self { tx, rx, stopped: false }
    }

    /// Sleeps until woken or `t` passed; `Err` once stopped.
    pub fn wait(&mut self, t: Duration) -> Result<(), Trouble> {
        if !self.stopped {
            match self.rx.recv_timeout(t) {
                Ok(Signal::Wake) | Err(RecvTimeoutError::Timeout) => {}
                Ok(Signal::Stop) | Err(RecvTimeoutError::Disconnected) => self.stopped = true,
            }
        }
        if self.stopped {
            Err(Trouble::Stopped)
        } else {
            Ok(())
        }
    }

    /// Sleeps the whole of `t`, unless stopped.
    fn sleep(&mut self, t: Duration) -> Result<(), Trouble> {
        let until = Instant::now() + t;
        loop {
            self.wait(until.saturating_duration_since(Instant::now()))?;
            if Instant::now() >= until {
                return Ok(());
            }
        }
    }
}

/// A connection: TLS (`mail_tls.rs`) in the app, plain TCP to the tests' own
/// server.
pub trait Conn {
    fn send(&mut self, bytes: &[u8], waiter: &mut Waiter) -> Result<(), Trouble>;
    /// Some bytes as they come; `None` when nothing came within `timeout`.
    fn recv(&mut self, timeout: Duration, waiter: &mut Waiter) -> Result<Option<Vec<u8>>, Trouble>;
}

pub type Connector = fn(&str, u16, &mut Waiter) -> Result<Box<dyn Conn>, Trouble>;

// ---------------------------------------------------------------- watching

#[derive(Clone, Copy)]
pub struct Timing {
    /// The longest a command may take.
    pub command: Duration,
    /// IDLE is begun again this often. Gmail ends it near 29 minutes; a
    /// shorter turn also finds a dead connection sooner.
    pub idle: Duration,
    pub backoff_min: Duration,
    pub backoff_max: Duration,
    /// A connection that idled this long starts the back-off over.
    pub stable: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            command: Duration::from_secs(30),
            idle: Duration::from_secs(9 * 60),
            backoff_min: Duration::from_secs(5),
            backoff_max: Duration::from_secs(300),
            stable: Duration::from_secs(60),
        }
    }
}

pub enum Report {
    Status(MailStatus),
    /// The address and password were accepted.
    SignedIn,
    Code { sender: String, code: String },
}

/// The watching thread; dropping it stops it.
pub struct Watcher {
    stop: Sender<Signal>,
}

impl Drop for Watcher {
    fn drop(&mut self) {
        let _ = self.stop.send(Signal::Stop);
    }
}

pub fn watch(account: Account, connect: Connector, timing: Timing, report: impl Fn(Report) + Send + 'static) -> io::Result<Watcher> {
    let waiter = Waiter::new();
    let stop = waiter.tx.clone();
    std::thread::Builder::new().name("mail".into()).spawn(move || run(account, connect, timing, waiter, &report))?;
    Ok(Watcher { stop })
}

/// Where the reading of the mailbox got to.
#[derive(Clone, Copy)]
struct Mark {
    validity: u64,
    next: u64,
    /// Times message `next` has been asked for without arriving.
    tries: u8,
}

/// A message that fails this many times is passed over.
const MAX_TRIES: u8 = 3;

fn run(account: Account, connect: Connector, timing: Timing, mut waiter: Waiter, report: &dyn Fn(Report)) {
    let mut mark = None;
    let mut delay = timing.backoff_min;
    loop {
        report(Report::Status(MailStatus::Connecting));
        let mut idled_since = None;
        let trouble = session(&account, connect, timing, &mut waiter, &mut mark, &mut idled_since, report).err();
        let status = match trouble {
            Some(Trouble::Stopped) => return,
            Some(Trouble::Refused) => {
                // Asking again with the same password gets the account locked.
                report(Report::Status(MailStatus::Refused));
                return;
            }
            Some(Trouble::Insecure) => MailStatus::Insecure,
            _ => MailStatus::Offline,
        };
        crate::pwarn!("mail: connection ended ({trouble:?})");
        report(Report::Status(status));
        if idled_since.is_some_and(|t: Instant| t.elapsed() >= timing.stable) {
            delay = timing.backoff_min;
        }
        if waiter.sleep(delay).is_err() {
            return;
        }
        delay = (delay * 2).min(timing.backoff_max);
    }
}

struct Session<'a> {
    conn: Box<dyn Conn>,
    waiter: &'a mut Waiter,
    timing: Timing,
    buf: Vec<u8>,
    tag: u32,
    /// The server said the mailbox's size changed.
    exists: bool,
}

/// A tagged reply's verdict, and the untagged responses before it.
struct Reply {
    ok: bool,
    text: String,
    untagged: Vec<Vec<u8>>,
}

/// How long one complete response is at the start of `buf`: its line, and the
/// literals the line announces. `None` while it is still arriving.
fn complete(buf: &[u8]) -> Result<Option<usize>, Trouble> {
    let mut from = 0;
    loop {
        let Some(end) = buf[from..].windows(2).position(|w| w == b"\r\n") else {
            return if buf.len() > MAX_RESPONSE { Err(Trouble::Protocol) } else { Ok(None) };
        };
        let end = from + end;
        let literal = buf[from..end].strip_suffix(b"}").and_then(|line| {
            let open = line.iter().rposition(|&b| b == b'{')?;
            let digits = &line[open + 1..];
            (!digits.is_empty() && digits.iter().all(u8::is_ascii_digit))
                .then(|| std::str::from_utf8(digits).ok().and_then(|d| d.parse::<usize>().ok()).unwrap_or(usize::MAX))
        });
        let Some(n) = literal else {
            return Ok(Some(end + 2));
        };
        if n > MAX_LITERAL || end + 2 + n > MAX_RESPONSE {
            return Err(Trouble::Protocol);
        }
        from = end + 2 + n;
        if from > buf.len() {
            return Ok(None);
        }
    }
}

fn words(line: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(&line[..line.len().min(4096)]).split_whitespace().map(str::to_ascii_uppercase).collect()
}

fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The number in a response code, `[UIDNEXT 42]`.
fn response_code(line: &[u8], name: &str) -> Option<u64> {
    let w = words(line);
    let tag = format!("[{name}");
    let at = w.iter().position(|x| *x == tag)?;
    w.get(at + 1)?.trim_end_matches(']').parse().ok()
}

impl Session<'_> {
    /// The next response, or `None` when none began within `timeout`.
    fn response(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, Trouble> {
        let until = Instant::now() + timeout;
        loop {
            if let Some(n) = complete(&self.buf)? {
                let line: Vec<u8> = self.buf.drain(..n).collect();
                let w = words(&line);
                if w.first().is_some_and(|x| x == "*") {
                    if w.get(1).is_some_and(|x| x == "BYE") {
                        return Err(Trouble::Offline);
                    }
                    if w.get(2).is_some_and(|x| x == "EXISTS") {
                        self.exists = true;
                    }
                }
                return Ok(Some(line));
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            if let Some(bytes) = self.conn.recv(left, self.waiter)? {
                self.buf.extend_from_slice(&bytes);
            }
        }
    }

    fn expect(&mut self) -> Result<Vec<u8>, Trouble> {
        self.response(self.timing.command)?.ok_or(Trouble::Offline)
    }

    fn next_tag(&mut self) -> String {
        self.tag += 1;
        format!("a{}", self.tag)
    }

    /// Reads to the reply tagged `tag`.
    fn reply(&mut self, tag: &str) -> Result<Reply, Trouble> {
        let until = Instant::now() + self.timing.command;
        let mut untagged = Vec::new();
        let mut size = 0;
        loop {
            let line = self.expect()?;
            if Instant::now() > until {
                return Err(Trouble::Offline);
            }
            let w = words(&line);
            if w.first().is_some_and(|x| x.eq_ignore_ascii_case(tag)) {
                let ok = w.get(1).is_some_and(|x| x == "OK");
                return Ok(Reply { ok, text: w.join(" "), untagged });
            }
            size += line.len();
            untagged.push(line);
            if untagged.len() > MAX_UNTAGGED || size > 4 * MAX_RESPONSE {
                return Err(Trouble::Protocol);
            }
        }
    }

    fn command(&mut self, command: &str) -> Result<Reply, Trouble> {
        let tag = self.next_tag();
        self.conn.send(format!("{tag} {command}\r\n").as_bytes(), self.waiter)?;
        self.reply(&tag)
    }

    fn login(&mut self, account: &Account) -> Result<(), Trouble> {
        let mut command = format!("LOGIN {} {}", quoted(&account.address), quoted(&account.password));
        let reply = self.command(&command);
        mail::wipe(std::mem::take(&mut command));
        let reply = reply?;
        if reply.ok {
            return Ok(());
        }
        // The server's own trouble, not the password's.
        let passing = ["[UNAVAILABLE]", "[SERVERBUG]", "[INUSE]", "[LIMIT]", "[CONTACTADMIN]"];
        Err(if passing.iter().any(|c| reply.text.contains(c)) { Trouble::Offline } else { Trouble::Refused })
    }

    /// Opens the inbox for reading only.
    fn examine(&mut self) -> Result<Mark, Trouble> {
        let reply = self.command("EXAMINE INBOX")?;
        if !reply.ok {
            return Err(Trouble::Protocol);
        }
        let find = |name| reply.untagged.iter().find_map(|l| response_code(l, name));
        let next = match find("UIDNEXT") {
            Some(n) => n,
            None => self.fetch("*", "(UID)", "UID")?.and_then(|f| number(&f, "UID")).map_or(1, |u| u + 1),
        };
        Ok(Mark { validity: find("UIDVALIDITY").unwrap_or(0), next, tries: 0 })
    }

    /// `UID FETCH`: the list of the answer that holds `wanted`.
    fn fetch(&mut self, uid: &str, what: &str, wanted: &str) -> Result<Option<Vec<Value>>, Trouble> {
        let reply = self.command(&format!("UID FETCH {uid} {what}"))?;
        if !reply.ok && uid != "*" {
            return Err(Trouble::Protocol);
        }
        for line in &reply.untagged {
            if words(line).get(2).is_none_or(|w| w != "FETCH") {
                continue;
            }
            let Some(mut values) = parse_values(line) else { continue };
            if let Some(Value::List(list)) = values.pop() {
                if mail::item(&list, wanted).is_some() {
                    return Ok(Some(list));
                }
            }
        }
        Ok(None)
    }

    /// Looks at what arrived since `mark`.
    fn new_mail(&mut self, mark: &mut Mark, report: &dyn Fn(Report)) -> Result<(), Trouble> {
        let reply = self.command(&format!("UID SEARCH UID {}:*", mark.next))?;
        let mut uids: Vec<u64> = reply
            .untagged
            .iter()
            .filter(|l| words(l).get(1).is_some_and(|w| w == "SEARCH"))
            .flat_map(|l| words(l).into_iter().skip(2).filter_map(|w| w.parse().ok()).collect::<Vec<u64>>())
            // "n:*" holds the last message even when it is older than n.
            .filter(|&u| u >= mark.next && u < u64::MAX)
            .collect();
        uids.sort_unstable();
        uids.dedup();
        let skip = uids.len().saturating_sub(MAX_NEW);
        for &uid in &uids[skip..] {
            // Moved past only once it has arrived, or after enough tries: one
            // that breaks the connection every time is not met for ever.
            if mark.next != uid {
                (mark.next, mark.tries) = (uid, 0);
            }
            if mark.tries < MAX_TRIES {
                mark.tries += 1;
                self.message(uid, report)?;
            }
            (mark.next, mark.tries) = (uid + 1, 0);
        }
        Ok(())
    }

    fn message(&mut self, uid: u64, report: &dyn Fn(Report)) -> Result<(), Trouble> {
        let uid = uid.to_string();
        let what = "(BODYSTRUCTURE BODY.PEEK[HEADER.FIELDS (FROM SUBJECT)])";
        let Some(head) = self.fetch(&uid, what, "BODYSTRUCTURE")? else { return Ok(()) };
        let header = mail::item(&head, "BODY[HEADER").map(Value::bytes).unwrap_or_default();
        let (sender, subject) = mail::from_and_subject(header);
        let mut text = String::new();
        if let Some(part) = mail::item(&head, "BODYSTRUCTURE").and_then(mail::text_part) {
            let what = format!("(BODY.PEEK[{}]<0.{TEXT_BYTES}>)", part.section);
            if let Some(body) = self.fetch(&uid, &what, "BODY[")? {
                text = mail::decode_part(&part, mail::item(&body, "BODY[").map(Value::bytes).unwrap_or_default());
            }
        }
        if let Some(code) = find_code(&sender, &subject, &text) {
            report(Report::Code { sender, code });
        }
        Ok(())
    }

    /// Waits in IDLE for the mailbox to change, at most one turn.
    fn idle(&mut self) -> Result<(), Trouble> {
        let tag = self.next_tag();
        self.conn.send(format!("{tag} IDLE\r\n").as_bytes(), self.waiter)?;
        loop {
            let line = self.expect()?;
            if line.first() == Some(&b'+') {
                break;
            }
            if line.first() != Some(&b'*') {
                return Err(Trouble::Protocol);
            }
        }
        let until = Instant::now() + self.timing.idle;
        let mut seen = 0;
        while !self.exists {
            let left = until.saturating_duration_since(Instant::now());
            match self.response(left)? {
                None => break,
                Some(line) if line.first() == Some(&b'*') => seen += 1,
                Some(_) => return Err(Trouble::Protocol),
            }
            if seen > MAX_UNTAGGED {
                return Err(Trouble::Protocol);
            }
        }
        self.conn.send(b"DONE\r\n", self.waiter)?;
        if !self.reply(&tag)?.ok {
            return Err(Trouble::Protocol);
        }
        Ok(())
    }
}

fn number(list: &[Value], name: &str) -> Option<u64> {
    std::str::from_utf8(mail::item(list, name)?.bytes()).ok()?.parse().ok()
}

fn session(
    account: &Account,
    connect: Connector,
    timing: Timing,
    waiter: &mut Waiter,
    mark: &mut Option<Mark>,
    idled_since: &mut Option<Instant>,
    report: &dyn Fn(Report),
) -> Result<(), Trouble> {
    let conn = connect(&account.host, account.port, waiter)?;
    let mut s = Session { conn, waiter, timing, buf: Vec::new(), tag: 0, exists: false };
    let greeting = words(&s.expect()?);
    if greeting.first().is_none_or(|w| w != "*") || greeting.get(1).is_none_or(|w| w != "OK") {
        return Err(Trouble::Protocol);
    }
    s.login(account)?;
    report(Report::SignedIn);
    let opened = s.examine()?;
    // Back after a dropped connection: go on from where it was.
    let mut at = mark.filter(|m| m.validity == opened.validity).unwrap_or(opened);
    *mark = Some(at);
    report(Report::Status(MailStatus::Connected));
    loop {
        s.exists = false;
        let looked = s.new_mail(&mut at, report);
        *mark = Some(at);
        looked?;
        if !s.exists {
            idled_since.get_or_insert_with(Instant::now);
            s.idle()?;
        }
    }
}

#[cfg(test)]
#[path = "mail_tests.rs"]
mod tests;

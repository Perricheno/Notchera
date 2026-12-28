//! The receiver: a small HTTP server for the person's own iPhone, on this PC's
//! address on their own network. It runs only while iPhone receiving is on.
//! One thread sleeps in `accept`; each request gets a short-lived one.
//!
//! | Request | What it does |
//! |---|---|
//! | `GET /setup/<key>` | the setup page, only while that key's QR code is up |
//! | `GET /v1/ping` | says whether the key works |
//! | `POST /v1/health`, `/v1/battery`, `/v1/share` | takes a small JSON body |
//!
//! Everything under `/v1` needs `Authorization: Bearer <key>`. Peers outside
//! the private network are dropped unanswered, wrong keys and floods are shut
//! out for a while, and every request has a deadline and a size limit.

use super::{parse, Payload, ROUTES};
use crate::phonedrop::{device_label, http, token};
use serde_json::json;
use std::collections::{HashMap, VecDeque};
use std::io::{self, Read};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub const SETUP_PAGE: &str = include_str!("page.html");
/// Largest body: a day's readings take a few hundred bytes.
pub const MAX_BODY: u64 = 32 * 1024;
const MAX_CONNECTIONS: usize = 8;
/// A whole request must arrive within this.
const DEADLINE: Duration = Duration::from_secs(10);
/// Requests from one address a minute.
const PER_MINUTE: usize = 60;
/// Wrong keys from one address before it is shut out, and for how long.
const MAX_FAILS: usize = 10;
const FAIL_WINDOW: Duration = Duration::from_secs(5 * 60);
/// How long a QR code's setup page answers.
pub const SETUP_FOR: Duration = Duration::from_secs(10 * 60);
const MAX_ADDRESSES: usize = 256;

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The phone opened its setup page.
    Setup { phone: u32, label: &'static str },
    /// A phone sent something. `confirmed`: it was allowed at the PC.
    Data { phone: u32, confirmed: bool, payload: Payload },
}

/// A key the server accepts.
#[derive(Clone)]
pub struct Key {
    pub phone: u32,
    /// [`super::key_hash`] of the key.
    pub hash: String,
    pub confirmed: bool,
}

#[derive(Default)]
struct Peer {
    requests: VecDeque<Instant>,
    fails: VecDeque<Instant>,
}

#[derive(Default)]
struct State {
    keys: Vec<Key>,
    /// The phone being set up, its key, and until when.
    setup: Option<(u32, String, Instant)>,
    peers: HashMap<IpAddr, Peer>,
}

type Sink = Box<dyn Fn(Event) + Send + Sync>;

struct Shared {
    addr: SocketAddr,
    pc_name: String,
    sink: Sink,
    stop: AtomicBool,
    connections: AtomicUsize,
    state: Mutex<State>,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub struct Server {
    shared: Arc<Shared>,
    accept: Option<JoinHandle<()>>,
}

/// An address on the person's own network (or this PC, for the tests).
pub fn local_peer(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
        IpAddr::V6(ip) => ip.is_loopback(),
    }
}

impl Server {
    pub fn start(bind: SocketAddr, pc_name: String, sink: impl Fn(Event) + Send + Sync + 'static) -> io::Result<Server> {
        let listener = TcpListener::bind(bind)?;
        let shared = Arc::new(Shared { addr: listener.local_addr()?, pc_name, sink: Box::new(sink), stop: AtomicBool::new(false), connections: AtomicUsize::new(0), state: Mutex::default() });
        let s = shared.clone();
        let accept = thread::Builder::new().name("iphone-link".into()).spawn(move || accept_loop(listener, s))?;
        Ok(Server { shared, accept: Some(accept) })
    }

    pub fn addr(&self) -> SocketAddr {
        self.shared.addr
    }

    /// The keys it takes from now on: a removed one stops working at once.
    pub fn set_keys(&self, keys: Vec<Key>) {
        self.shared.state().keys = keys;
    }

    /// Serve `phone`'s setup page (None: stop serving one). `token` is its key.
    pub fn set_setup(&self, setup: Option<(u32, String)>) {
        self.shared.state().setup = setup.map(|(phone, token)| (phone, token, Instant::now() + SETUP_FOR));
    }

    pub fn setup_url(&self, token: &str) -> String {
        format!("http://{}/setup/{token}", self.shared.addr)
    }

    fn shutdown(&mut self) {
        if self.shared.stop.swap(true, Ordering::SeqCst) {
            return;
        }
        // Wake the blocking accept() with a connection of our own.
        let _ = TcpStream::connect_timeout(&self.shared.addr, Duration::from_millis(500));
        if let Some(h) = self.accept.take() {
            let _ = h.join();
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn accept_loop(listener: TcpListener, shared: Arc<Shared>) {
    for conn in listener.incoming() {
        if shared.stop.load(Ordering::SeqCst) {
            break;
        }
        let Ok(stream) = conn else {
            thread::sleep(Duration::from_millis(100));
            continue;
        };
        let Ok(peer) = stream.peer_addr() else { continue };
        if !local_peer(peer.ip()) || shared.connections.load(Ordering::SeqCst) >= MAX_CONNECTIONS {
            let _ = stream.shutdown(Shutdown::Both);
            continue;
        }
        shared.connections.fetch_add(1, Ordering::SeqCst);
        let s = shared.clone();
        let spawned = thread::Builder::new().name("iphone-link-conn".into()).spawn(move || {
            serve(&s, stream, peer.ip());
            s.connections.fetch_sub(1, Ordering::SeqCst);
        });
        if spawned.is_err() {
            shared.connections.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

/// The stream with the request's deadline on every read, so a sender that
/// dribbles bytes can't hold a connection.
struct Timed<'a> {
    stream: &'a TcpStream,
    until: Instant,
}

impl Read for Timed<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let left = self.until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.stream.set_read_timeout(Some(left))?;
        let mut s = self.stream;
        s.read(buf)
    }
}

/// Notes a request from `ip`; false when it has to wait.
fn admit(shared: &Shared, ip: IpAddr) -> bool {
    let now = Instant::now();
    let mut st = shared.state();
    if st.peers.len() >= MAX_ADDRESSES && !st.peers.contains_key(&ip) {
        st.peers.retain(|_, p| p.requests.back().is_some_and(|t| now - *t < FAIL_WINDOW));
        if st.peers.len() >= MAX_ADDRESSES {
            return false;
        }
    }
    let p = st.peers.entry(ip).or_default();
    p.requests.retain(|t| now - *t < Duration::from_secs(60));
    p.fails.retain(|t| now - *t < FAIL_WINDOW);
    if p.fails.len() >= MAX_FAILS || p.requests.len() >= PER_MINUTE {
        return false;
    }
    p.requests.push_back(now);
    true
}

fn failed(shared: &Shared, ip: IpAddr) {
    shared.state().peers.entry(ip).or_default().fails.push_back(Instant::now());
}

fn reply(mut w: &TcpStream, status: u16, message: &str) {
    let body = json!({ "ok": status < 300, "message": message }).to_string();
    let reason = match status {
        202 => "Accepted",
        401 => "Unauthorized",
        429 => "Too Many Requests",
        s => http::reason(s),
    };
    let head = format!("HTTP/1.1 {status} {reason}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n", body.len());
    let _ = io::Write::write_all(&mut w, (head + &body).as_bytes());
}

fn serve(shared: &Shared, stream: TcpStream, ip: IpAddr) {
    let _ = stream.set_write_timeout(Some(DEADLINE));
    let mut reader = Timed { stream: &stream, until: Instant::now() + DEADLINE };
    let Ok((head, already)) = http::read_head(&mut reader) else { return };
    if !admit(shared, ip) {
        reply(&stream, 429, "Too many requests. Try again in a few minutes.");
    } else {
        route(shared, &stream, &mut reader, &head, already, ip);
    }
    // Take what is left of the body, so closing doesn't reset the connection
    // before the answer is read.
    let _ = stream.shutdown(Shutdown::Write);
    let mut sink = [0u8; 4096];
    let mut drained = 0;
    reader.until = reader.until.min(Instant::now() + Duration::from_secs(1));
    while drained < 256 * 1024 {
        match reader.read(&mut sink) {
            Ok(n) if n > 0 => drained += n,
            _ => break,
        }
    }
}

fn route(shared: &Shared, stream: &TcpStream, reader: &mut Timed, head: &http::Head, already: Vec<u8>, ip: IpAddr) {
    let parts = head.segments();
    if let ["setup", given] = parts.as_slice() {
        let found = shared.state().setup.as_ref().filter(|(_, t, until)| token::same(t, given) && Instant::now() < *until).map(|(p, t, _)| (*p, t.clone()));
        let Some((phone, key)) = found else {
            failed(shared, ip);
            return reply(stream, 404, "This code is no longer shown on the PC. Press Connect iPhone again.");
        };
        if head.method != "GET" {
            return reply(stream, 405, "Open this address in Safari.");
        }
        let page = SETUP_PAGE.replace("{{PC}}", &escape(&shared.pc_name)).replace("{{BASE}}", &format!("http://{}", shared.addr)).replace("{{KEY}}", &key);
        let csp = "Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'\r\n";
        let mut w = stream;
        let _ = http::respond(&mut w, 200, "text/html; charset=utf-8", page.as_bytes(), csp);
        (shared.sink)(Event::Setup { phone, label: device_label(head.header("user-agent").unwrap_or("")) });
        return;
    }
    let ["v1", name] = parts.as_slice() else { return reply(stream, 404, "There is nothing at this address.") };
    let given = head.header("authorization").and_then(|v| v.split_once(' ')).filter(|(s, _)| s.eq_ignore_ascii_case("bearer")).map(|(_, k)| k.trim()).filter(|k| !k.is_empty() && k.len() <= 128);
    let found = given.and_then(|k| {
        let hash = super::key_hash(k);
        // Every key is compared, so the time says nothing about which.
        shared.state().keys.iter().fold(None, |found, key| if token::same(&key.hash, &hash) { Some((key.phone, key.confirmed)) } else { found })
    });
    let Some((phone, confirmed)) = found else {
        failed(shared, ip);
        return reply(stream, 401, "The key is wrong or was removed. Press Connect iPhone on the PC for a new one.");
    };
    if *name == "ping" && head.method == "GET" {
        return reply(stream, 200, if confirmed { "Connected." } else { "The key works. Allow this iPhone on the PC." });
    }
    if !ROUTES.contains(name) {
        return reply(stream, 404, "There is nothing at this address.");
    }
    if head.method != "POST" {
        return reply(stream, 405, "Use POST.");
    }
    let len = match head.content_length() {
        Ok(_) if head.chunked() => return reply(stream, 411, "The body needs a length."),
        Ok(0) => return reply(stream, 411, "The body is empty."),
        Ok(n) if n > MAX_BODY => return reply(stream, 413, "That's too much in one go."),
        Ok(n) => n as usize,
        Err(()) => return reply(stream, 400, "Bad Content-Length."),
    };
    if head.expects_continue() {
        let mut w = stream;
        let _ = io::Write::write_all(&mut w, b"HTTP/1.1 100 Continue\r\n\r\n");
    }
    let Ok(body) = http::read_body(reader, already, len) else { return };
    match parse(name, &body) {
        Ok(payload) => {
            (shared.sink)(Event::Data { phone, confirmed, payload });
            if confirmed {
                reply(stream, 200, "Received.");
            } else {
                reply(stream, 202, "Waiting for you to allow this iPhone on the PC.");
            }
        }
        Err(why) => reply(stream, 400, &why),
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::super::{key_hash, Reading};
    use super::*;
    use std::io::Write;
    use std::sync::mpsc::{channel, Receiver};

    const KEY: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

    fn start() -> (Server, Receiver<Event>) {
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        let s = Server::start("127.0.0.1:0".parse().unwrap(), "Test <PC>".into(), move |e| {
            let _ = tx.lock().unwrap().send(e);
        })
        .unwrap();
        s.set_keys(vec![Key { phone: 1, hash: key_hash(KEY), confirmed: true }]);
        (s, rx)
    }

    fn send(s: &Server, raw: &[u8]) -> String {
        let mut c = TcpStream::connect(s.addr()).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        let _ = c.write_all(raw);
        let mut out = String::new();
        let _ = c.read_to_string(&mut out);
        out
    }

    fn post(s: &Server, route: &str, key: &str, body: &str) -> String {
        send(s, format!("POST /v1/{route} HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {key}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes())
    }

    fn status(answer: &str) -> u16 {
        answer.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0)
    }

    const DAY: &str = r#"{"date":"2026-12-29","steps":100}"#;

    #[test]
    fn end_to_end_over_loopback() {
        let (s, rx) = start();
        assert_eq!(status(&send(&s, format!("GET /v1/ping HTTP/1.1\r\nAuthorization: Bearer {KEY}\r\n\r\n").as_bytes())), 200);
        assert_eq!(status(&post(&s, "health", KEY, DAY)), 200);
        let want = Payload::Health { date: "2026-12-29".into(), reading: Reading { steps: Some(100), ..Reading::default() } };
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), Event::Data { phone: 1, confirmed: true, payload: want });
        assert_eq!(status(&post(&s, "battery", KEY, r#"{"level":50}"#)), 200);
        assert_eq!(status(&post(&s, "share", KEY, r#"{"text":"hi"}"#)), 200);
        assert_eq!(rx.try_iter().count(), 2);
        // The first send of a phone not yet allowed is held, and says so.
        s.set_keys(vec![Key { phone: 2, hash: key_hash(KEY), confirmed: false }]);
        let a = post(&s, "health", KEY, DAY);
        assert_eq!(status(&a), 202);
        assert!(a.contains("allow this iPhone"), "{a}");
        assert!(matches!(rx.recv_timeout(Duration::from_secs(5)), Ok(Event::Data { phone: 2, confirmed: false, .. })));
    }

    #[test]
    fn wrong_and_removed_keys() {
        let (s, rx) = start();
        assert_eq!(status(&post(&s, "health", "WRONG", DAY)), 401);
        assert_eq!(status(&send(&s, b"POST /v1/health HTTP/1.1\r\nContent-Length: 2\r\n\r\n{}")), 401);
        assert_eq!(status(&send(&s, format!("GET /v1/ping?key={KEY} HTTP/1.1\r\n\r\n").as_bytes())), 401);
        s.set_keys(Vec::new());
        assert_eq!(status(&post(&s, "health", KEY, DAY)), 401);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn oversized_and_malformed() {
        let (s, rx) = start();
        assert_eq!(status(&send(&s, format!("POST /v1/health HTTP/1.1\r\nAuthorization: Bearer {KEY}\r\nContent-Length: 10000000\r\n\r\n").as_bytes())), 413);
        assert_eq!(status(&send(&s, format!("POST /v1/health HTTP/1.1\r\nAuthorization: Bearer {KEY}\r\nTransfer-Encoding: chunked\r\n\r\n").as_bytes())), 411);
        assert_eq!(status(&post(&s, "health", KEY, "")), 411);
        assert_eq!(status(&post(&s, "health", KEY, "{nope")), 400);
        assert_eq!(status(&post(&s, "health", KEY, r#"{"date":"2026-12-29","steps":1,"x":1}"#)), 400);
        assert_eq!(status(&post(&s, "files", KEY, "{}")), 404);
        assert_eq!(send(&s, b"garbage\r\n\r\n"), "");
        let mut huge = b"GET /v1/ping HTTP/1.1\r\nX: ".to_vec();
        huge.resize(huge.len() + 40_000, b'a');
        assert_eq!(status(&send(&s, &huge)), 0);
        assert_eq!(status(&send(&s, b"GET / HTTP/1.1\r\n\r\n")), 404);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn guessing_is_shut_out_even_with_the_right_key() {
        let (s, _rx) = start();
        for _ in 0..MAX_FAILS {
            assert_eq!(status(&post(&s, "health", "WRONG", DAY)), 401);
        }
        assert_eq!(status(&post(&s, "health", "WRONG", DAY)), 429);
        assert_eq!(status(&post(&s, "health", KEY, DAY)), 429);
    }

    #[test]
    fn floods_are_limited_and_the_receiver_survives() {
        let (s, rx) = start();
        let answers: Vec<u16> = (0..PER_MINUTE + 20).map(|_| status(&post(&s, "health", KEY, DAY))).collect();
        assert_eq!(answers.iter().filter(|s| **s == 200).count(), PER_MINUTE);
        assert!(answers[PER_MINUTE..].iter().all(|s| *s == 429));
        assert_eq!(rx.try_iter().count(), PER_MINUTE);
        // Many silent connections at once: the extra ones are dropped.
        let held: Vec<TcpStream> = (0..40).map(|_| TcpStream::connect(s.addr()).unwrap()).collect();
        drop(held);
        thread::sleep(Duration::from_millis(500));
        assert_eq!(status(&post(&s, "health", KEY, DAY)), 429);
    }

    #[test]
    fn the_setup_page_only_while_its_code_is_up() {
        let (s, rx) = start();
        let get = |key: &str| send(&s, format!("GET /setup/{key} HTTP/1.1\r\nUser-Agent: Mozilla/5.0 (iPhone)\r\n\r\n").as_bytes());
        assert_eq!(status(&get("NEWKEY")), 404);
        s.set_setup(Some((7, "NEWKEY".into())));
        let page = get("NEWKEY");
        assert_eq!(status(&page), 200);
        assert!(page.contains("NEWKEY") && page.contains("Test &lt;PC&gt;") && page.contains(&format!("http://{}", s.addr())));
        assert!(!page.contains("{{"));
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), Event::Setup { phone: 7, label: "iPhone" });
        assert_eq!(status(&get("OTHER")), 404);
        s.set_setup(None);
        assert_eq!(status(&get("NEWKEY")), 404);
    }

    #[test]
    fn only_the_local_network() {
        for ok in ["192.168.1.4", "10.1.2.3", "172.20.0.9", "127.0.0.1", "169.254.1.1", "::1"] {
            assert!(local_peer(ok.parse().unwrap()), "{ok}");
        }
        for bad in ["8.8.8.8", "100.101.1.1", "172.32.0.1", "2001:db8::1"] {
            assert!(!local_peer(bad.parse().unwrap()), "{bad}");
        }
    }
}

//! The mail watcher against an IMAP server of the tests' own, on this PC.
//! Every account, password, message and code here is made up.

use super::*;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;

const WAIT: Duration = Duration::from_secs(10);

/// Plain TCP, only for the tests' server.
struct Tcp(TcpStream);

impl Conn for Tcp {
    fn send(&mut self, bytes: &[u8], _: &mut Waiter) -> Result<(), Trouble> {
        self.0.write_all(bytes).map_err(|_| Trouble::Offline)
    }

    fn recv(&mut self, timeout: Duration, waiter: &mut Waiter) -> Result<Option<Vec<u8>>, Trouble> {
        let until = Instant::now() + timeout;
        self.0.set_read_timeout(Some(Duration::from_millis(10))).map_err(|_| Trouble::Offline)?;
        let mut buf = [0; 1024];
        loop {
            waiter.wait(Duration::ZERO)?;
            match self.0.read(&mut buf) {
                Ok(0) => return Err(Trouble::Offline),
                Ok(n) => return Ok(Some(buf[..n].to_vec())),
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {}
                Err(_) => return Err(Trouble::Offline),
            }
            if Instant::now() >= until {
                return Ok(None);
            }
        }
    }
}

fn tcp(host: &str, port: u16, _: &mut Waiter) -> Result<Box<dyn Conn>, Trouble> {
    Ok(Box::new(Tcp(TcpStream::connect((host, port)).map_err(|_| Trouble::Offline)?)))
}

/// One connection, seen from the server.
struct Peer {
    out: TcpStream,
    lines: BufReader<TcpStream>,
    log: mpsc::Sender<String>,
}

impl Peer {
    fn say(&mut self, text: &str) {
        let _ = self.out.write_all(text.as_bytes());
    }

    fn hear(&mut self) -> String {
        let mut line = String::new();
        let _ = self.lines.read_line(&mut line);
        let line = line.trim_end().to_string();
        let _ = self.log.send(line.clone());
        line
    }

    /// The next command, which must hold `what`; its tag.
    fn expect(&mut self, what: &str) -> String {
        let line = self.hear();
        assert!(line.contains(what), "wanted {what}, heard {line:?}");
        line.split(' ').next().unwrap_or_default().to_string()
    }

    fn ok(&mut self, what: &str, untagged: &str) {
        let tag = self.expect(what);
        self.say(&format!("{untagged}{tag} OK done\r\n"));
    }

    /// Greeting, sign-in and the inbox, its next message `next`.
    fn sign_in(&mut self, next: u64) {
        self.say("* OK test server ready\r\n");
        let tag = self.expect("LOGIN \"someone@example.com\" \"abcdefghijklmnop\"");
        self.say(&format!("{tag} OK signed in\r\n"));
        self.ok("EXAMINE INBOX", &format!("* 3 EXISTS\r\n* OK [UIDVALIDITY 7] ok\r\n* OK [UIDNEXT {next}] ok\r\n"));
    }

    fn search(&mut self, from: u64, found: &str) {
        self.ok(&format!("UID SEARCH UID {from}:*"), &format!("* SEARCH {found}\r\n"));
    }

    fn idle(&mut self) -> String {
        let tag = self.expect("IDLE");
        self.say("+ idling\r\n");
        tag
    }

    /// Serves message `uid`: a plain text part saying `text`.
    fn message(&mut self, uid: u64, from: &str, text: &str) {
        let head = format!("From: {from}\r\nSubject: Sign in\r\n\r\n");
        let structure = "(\"TEXT\" \"PLAIN\" (\"CHARSET\" \"UTF-8\") NIL NIL \"7BIT\" 40 2)";
        self.ok(
            &format!("UID FETCH {uid} (BODYSTRUCTURE BODY.PEEK[HEADER.FIELDS (FROM SUBJECT)])"),
            &format!("* 4 FETCH (UID {uid} BODYSTRUCTURE {structure} BODY[HEADER.FIELDS (FROM SUBJECT)] {{{}}}\r\n{head})\r\n", head.len()),
        );
        self.ok(
            &format!("UID FETCH {uid} (BODY.PEEK[1]<0.65536>)"),
            &format!("* 4 FETCH (UID {uid} BODY[1]<0> {{{}}}\r\n{text})\r\n", text.len()),
        );
    }

    /// Holds the connection until the other end closes it.
    fn linger(&mut self) {
        let mut line = String::new();
        while self.lines.read_line(&mut line).is_ok_and(|n| n > 0) {}
    }
}

struct Server {
    port: u16,
    heard: mpsc::Receiver<String>,
    thread: std::thread::JoinHandle<()>,
}

/// A server that handles one connection per script, in turn.
fn serve(scripts: Vec<Box<dyn FnOnce(&mut Peer) + Send>>) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (log, heard) = mpsc::channel();
    let thread = std::thread::spawn(move || {
        for script in scripts {
            let (stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(WAIT)).unwrap();
            let mut peer = Peer { lines: BufReader::new(stream.try_clone().unwrap()), out: stream, log: log.clone() };
            script(&mut peer);
        }
    });
    Server { port, heard, thread }
}

fn script(f: impl FnOnce(&mut Peer) + Send + 'static) -> Box<dyn FnOnce(&mut Peer) + Send> {
    Box::new(f)
}

fn quick() -> Timing {
    Timing {
        command: Duration::from_secs(5),
        idle: Duration::from_secs(5),
        backoff_min: Duration::from_millis(20),
        backoff_max: Duration::from_millis(80),
        stable: Duration::from_secs(1),
    }
}

fn start(port: u16, timing: Timing) -> (Watcher, mpsc::Receiver<Report>) {
    let account = Account::new("127.0.0.1", port, "someone@example.com", "abcd efgh ijkl mnop").unwrap();
    let (tx, rx) = mpsc::channel();
    let watcher = watch(account, tcp, timing, move |r| {
        let _ = tx.send(r);
    })
    .unwrap();
    (watcher, rx)
}

fn next_code(reports: &mpsc::Receiver<Report>) -> (String, String) {
    // Status reports keep coming while it reconnects, so the wait has an end.
    let until = std::time::Instant::now() + WAIT;
    loop {
        assert!(std::time::Instant::now() < until, "a code");
        if let Report::Code { sender, code } = reports.recv_timeout(WAIT).expect("a code") {
            return (sender, code);
        }
    }
}

fn wait_status(reports: &mpsc::Receiver<Report>, want: MailStatus) {
    loop {
        match reports.recv_timeout(WAIT) {
            Ok(Report::Status(s)) if s == want => return,
            Ok(Report::Code { .. }) => panic!("no code expected before {want:?}"),
            Ok(_) => {}
            Err(_) => panic!("never {want:?}"),
        }
    }
}

#[test]
fn signs_in_idles_and_reads_new_mail_without_touching_it() {
    let server = serve(vec![script(|p| {
        p.sign_in(10);
        // "10:*" answers with the last old message too.
        p.search(10, "9");
        let tag = p.idle();
        p.say("* 4 EXISTS\r\n");
        p.expect("DONE");
        p.say(&format!("{tag} OK idle done\r\n"));
        p.search(10, "10");
        p.message(10, "Steam Support <noreply@example.com>", "Your Steam Guard code is\r\n\r\nR7K2M\r\n");
        p.idle();
        p.linger();
    })]);
    let (watcher, reports) = start(server.port, quick());
    assert_eq!(next_code(&reports), ("Steam Support".into(), "R7K2M".into()));
    drop(watcher);
    server.thread.join().unwrap();
    let heard: Vec<String> = server.heard.try_iter().collect();
    for bad in ["SELECT", "STORE", "COPY", "MOVE", "EXPUNGE", "APPEND", "BODY[", "RFC822"] {
        assert!(!heard.iter().any(|l| l.contains(&format!(" {bad}"))), "{bad} in {heard:?}");
    }
    // Stopped: the watcher let go of everything.
    assert!(loop {
        match reports.recv_timeout(WAIT) {
            Ok(_) => {}
            Err(e) => break e == mpsc::RecvTimeoutError::Disconnected,
        }
    });
}

#[test]
fn idle_is_begun_again_before_the_server_ends_it() {
    let server = serve(vec![script(|p| {
        p.sign_in(10);
        p.search(10, "");
        for _ in 0..2 {
            let tag = p.idle();
            p.expect("DONE");
            p.say(&format!("{tag} OK idle done\r\n"));
            p.search(10, "");
        }
        p.idle();
        p.linger();
    })]);
    let timing = Timing { idle: Duration::from_millis(60), ..quick() };
    let (watcher, _reports) = start(server.port, timing);
    let mut idles = 0;
    while idles < 3 {
        idles += usize::from(server.heard.recv_timeout(WAIT).unwrap().ends_with("IDLE"));
    }
    drop(watcher);
    server.thread.join().unwrap();
}

#[test]
fn a_message_that_failed_to_arrive_is_asked_for_again_but_not_for_ever() {
    let cut_off = || {
        script(|p| {
            p.sign_in(10);
            p.search(10, "11");
            p.expect("UID FETCH 11");
        })
    };
    let again = |p: &mut Peer| {
        p.sign_in(12);
        p.search(11, "11");
    };
    // Once: the next connection gets it.
    let server = serve(vec![
        cut_off(),
        script(move |p| {
            again(p);
            p.message(11, "Example <a@example.com>", "Your code: 482913\r\n");
            p.idle();
            p.linger();
        }),
    ]);
    let (watcher, reports) = start(server.port, quick());
    assert_eq!(next_code(&reports).1, "482913");
    drop(watcher);
    server.thread.join().unwrap();

    // Every time: after three tries it is left, and the watcher goes on.
    let fail = move || {
        script(move |p| {
            again(p);
            p.expect("UID FETCH 11");
        })
    };
    let server = serve(vec![
        cut_off(),
        fail(),
        fail(),
        script(move |p| {
            again(p);
            p.idle();
            p.linger();
        }),
    ]);
    let (watcher, _reports) = start(server.port, quick());
    while !server.heard.recv_timeout(WAIT).expect("it goes idle").ends_with("IDLE") {}
    drop(watcher);
    server.thread.join().unwrap();
}

#[test]
fn reconnects_after_a_drop_and_catches_up() {
    let server = serve(vec![
        script(|p| {
            p.sign_in(10);
            p.search(10, "");
            p.idle();
            // Gone without a word.
        }),
        script(|p| {
            p.sign_in(12);
            // From where it was, not from the new UIDNEXT.
            p.search(10, "11");
            p.message(11, "Example <a@example.com>", "Your code: 482913\r\n");
            p.idle();
            p.linger();
        }),
    ]);
    let (watcher, reports) = start(server.port, quick());
    wait_status(&reports, MailStatus::Offline);
    assert_eq!(next_code(&reports).1, "482913");
    drop(watcher);
    server.thread.join().unwrap();
}

#[test]
fn a_wrong_password_is_told_and_not_retried() {
    let server = serve(vec![script(|p| {
        p.say("* OK ready\r\n");
        let tag = p.expect("LOGIN");
        p.say(&format!("{tag} NO [AUTHENTICATIONFAILED] Invalid credentials (Failure)\r\n"));
        p.linger();
    })]);
    let (_watcher, reports) = start(server.port, quick());
    wait_status(&reports, MailStatus::Refused);
    // The thread is over: no second try.
    assert!(matches!(reports.recv_timeout(WAIT), Err(mpsc::RecvTimeoutError::Disconnected)));
    server.thread.join().unwrap();
}

#[test]
fn broken_input_only_ends_the_connection() {
    let server = serve(vec![
        script(|p| p.say("HTTP/1.1 400 nonsense\r\n")),
        script(|p| p.say("* BYE go away\r\n")),
        // A literal far too large.
        script(|p| {
            p.say("* OK {999999999999999999999}\r\n");
            p.linger();
        }),
        // A line with no end.
        script(|p| {
            p.say(&"x".repeat(MAX_RESPONSE + 2000));
            p.linger();
        }),
        // Nonsense where the message should be: skipped, and not met again.
        script(|p| {
            p.sign_in(10);
            p.search(10, "10 garbage 99999999999999999999999");
            p.ok("UID FETCH 10", "* 4 FETCH (((((( \"\r\n");
            p.idle();
            p.linger();
        }),
    ]);
    let (watcher, reports) = start(server.port, quick());
    for _ in 0..4 {
        wait_status(&reports, MailStatus::Offline);
    }
    wait_status(&reports, MailStatus::Connected);
    while !server.heard.recv_timeout(WAIT).unwrap().ends_with("IDLE") {}
    drop(watcher);
    server.thread.join().unwrap();
}

#[test]
fn responses_are_measured_with_their_literals() {
    assert_eq!(complete(b"* OK\r\n"), Ok(Some(6)));
    assert_eq!(complete(b"* OK"), Ok(None));
    assert_eq!(complete(b"* 1 X {4}\r\nab\r\n"), Ok(None));
    assert_eq!(complete(b"* 1 X {4}\r\nab\r\n)\r\nmore"), Ok(Some(18)));
    assert_eq!(complete(b"* {999999}\r\n"), Err(Trouble::Protocol));
}

#[test]
fn accounts_are_checked_and_sealed() {
    assert!(Account::gmail("someone@example.com", "abcd efgh\u{a0}ijkl mnop").is_ok_and(|a| a.password == "abcdefghijklmnop"));
    for (address, password) in [("someone", "abcd"), ("a@example.com", "   "), ("a@example.com\r\nA1 X", "abcd"), ("a@example.com", "pässword")] {
        let error = Account::gmail(address, password).err().expect("refused");
        assert!(!error.contains(password.trim()) || password.trim().is_empty());
    }
    let dir = std::env::temp_dir().join(format!("notchera-mail-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("mail-account.bin");
    let account = Account::gmail("someone@example.com", "abcd efgh ijkl mnop").unwrap();
    account.save(&path).unwrap();
    let on_disk = std::fs::read(&path).unwrap();
    for secret in ["abcdefghijklmnop", "someone@example.com"] {
        assert!(!on_disk.windows(secret.len()).any(|w| w == secret.as_bytes()), "sealed");
    }
    let back = Account::load(&path).unwrap();
    assert_eq!((back.host.as_str(), back.port, back.address.as_str()), (GMAIL_HOST, 993, "someone@example.com"));
    assert_eq!(back.password, "abcdefghijklmnop");
    crate::services::secret::delete(&path).unwrap();
    assert!(Account::load(&path).is_none());
    let _ = std::fs::remove_dir(&dir);
}

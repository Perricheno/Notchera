//! The mail connection's TLS: Windows' own StreamSocket, which checks the
//! server's certificate and its name. Nothing here turns a check off, so no
//! TLS library of our own is carried.

use super::mail::{Conn, Signal, Trouble, Waiter};
use std::time::{Duration, Instant};
use windows::core::{Error, HSTRING};
use windows::Foundation::{AsyncActionCompletedHandler, AsyncOperationWithProgressCompletedHandler, AsyncStatus};
use windows::Networking::HostName;
use windows::Networking::Sockets::{SocketError, SocketErrorStatus, SocketProtectionLevel, StreamSocket};
use windows::Storage::Streams::{Buffer, DataReader, DataWriter, IBuffer, IInputStream, IOutputStream, InputStreamOptions};

const CONNECT: Duration = Duration::from_secs(30);
const SEND: Duration = Duration::from_secs(30);
const CHUNK: u32 = 16 * 1024;

type Reading = windows::Foundation::IAsyncOperationWithProgress<IBuffer, u32>;

struct Tls {
    socket: StreamSocket,
    input: IInputStream,
    output: IOutputStream,
    /// A read still under way: IDLE's turn ended before anything came.
    reading: Option<Reading>,
}

impl Drop for Tls {
    fn drop(&mut self) {
        // Ends whatever is under way.
        let _ = self.socket.Close();
    }
}

fn trouble(e: &Error) -> Trouble {
    let hr = e.code().0 as u32;
    // SSPI (0x8009....) and certificate (0x800B....) errors.
    let certificate = matches!(hr >> 16, 0x8009 | 0x800B)
        || SocketError::GetStatus(e.code().0).is_ok_and(|s| {
            [
                SocketErrorStatus::CertificateUntrustedRoot,
                SocketErrorStatus::CertificateRevoked,
                SocketErrorStatus::CertificateExpired,
                SocketErrorStatus::CertificateWrongUsage,
                SocketErrorStatus::CertificateCommonNameIsIncorrect,
                SocketErrorStatus::CertificateIsInvalid,
                SocketErrorStatus::CertificateNoRevocationCheck,
                SocketErrorStatus::CertificateRevocationServerOffline,
            ]
            .contains(&s)
        });
    crate::pwarn!("mail: socket error 0x{hr:08X}");
    if certificate {
        Trouble::Insecure
    } else {
        Trouble::Offline
    }
}

/// Sleeps until `done`, woken by the operation's end.
fn until(done: impl Fn() -> bool, timeout: Duration, waiter: &mut Waiter) -> Result<bool, Trouble> {
    let end = Instant::now() + timeout;
    while !done() {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(false);
        }
        waiter.wait(left)?;
    }
    Ok(true)
}

pub fn connect(host: &str, port: u16, waiter: &mut Waiter) -> Result<Box<dyn Conn>, Trouble> {
    open(host, port, SocketProtectionLevel::Tls12, waiter)
}

fn open(host: &str, port: u16, level: SocketProtectionLevel, waiter: &mut Waiter) -> Result<Box<dyn Conn>, Trouble> {
    let lost = |e: Error| trouble(&e);
    let socket = StreamSocket::new().map_err(lost)?;
    let name = HostName::CreateHostName(&HSTRING::from(host)).map_err(lost)?;
    let op = socket
        .ConnectWithProtectionLevelAsync(&name, &HSTRING::from(port.to_string()), level)
        .map_err(lost)?;
    let wake = waiter.tx.clone();
    op.SetCompleted(&AsyncActionCompletedHandler::new(move |_, _| {
        let _ = wake.send(Signal::Wake);
        Ok(())
    }))
    .map_err(lost)?;
    let ended = until(|| op.Status().is_ok_and(|s| s != AsyncStatus::Started), CONNECT, waiter);
    if !matches!(ended, Ok(true)) {
        let _ = op.Cancel();
        let _ = socket.Close();
        return Err(ended.err().unwrap_or(Trouble::Offline));
    }
    op.GetResults().map_err(lost)?;
    let input = socket.InputStream().map_err(lost)?;
    let output = socket.OutputStream().map_err(lost)?;
    Ok(Box::new(Tls { socket, input, output, reading: None }))
}

impl Conn for Tls {
    fn send(&mut self, bytes: &[u8], waiter: &mut Waiter) -> Result<(), Trouble> {
        let lost = |e: Error| trouble(&e);
        let writer = DataWriter::new().map_err(lost)?;
        writer.WriteBytes(bytes).map_err(lost)?;
        let buffer = writer.DetachBuffer().map_err(lost)?;
        let op = self.output.WriteAsync(&buffer).map_err(lost)?;
        let wake = waiter.tx.clone();
        // No progress handler: setting one while the write ends corrupts memory
        // inside Windows.Networking.dll (it took the whole app down).
        op.SetCompleted(&AsyncOperationWithProgressCompletedHandler::new(move |_, _| {
            let _ = wake.send(Signal::Wake);
            Ok(())
        }))
        .map_err(lost)?;
        if !until(|| op.Status().is_ok_and(|s| s != AsyncStatus::Started), SEND, waiter)? {
            return Err(Trouble::Offline);
        }
        op.GetResults().map_err(lost)?;
        Ok(())
    }

    fn recv(&mut self, timeout: Duration, waiter: &mut Waiter) -> Result<Option<Vec<u8>>, Trouble> {
        let lost = |e: Error| trouble(&e);
        if self.reading.is_none() {
            let buffer = Buffer::Create(CHUNK).map_err(lost)?;
            let op = self.input.ReadAsync(&buffer, CHUNK, InputStreamOptions::Partial).map_err(lost)?;
            let wake = waiter.tx.clone();
            op.SetCompleted(&AsyncOperationWithProgressCompletedHandler::new(move |_, _| {
                let _ = wake.send(Signal::Wake);
                Ok(())
            }))
            .map_err(lost)?;
            self.reading = Some(op);
        }
        let Some(op) = &self.reading else { return Ok(None) };
        if !until(|| op.Status().is_ok_and(|s| s != AsyncStatus::Started), timeout, waiter)? {
            return Ok(None);
        }
        let read = op.GetResults();
        self.reading = None;
        let buffer = read.map_err(lost)?;
        let n = buffer.Length().map_err(lost)?;
        if n == 0 {
            // The server closed the connection.
            return Err(Trouble::Offline);
        }
        let mut bytes = vec![0; n as usize];
        DataReader::FromBuffer(&buffer).and_then(|r| r.ReadBytes(&mut bytes)).map_err(lost)?;
        Ok(Some(bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn greet(host: &str, port: u16) -> Result<Vec<u8>, Trouble> {
        let mut waiter = Waiter::new();
        let mut conn = connect(host, port, &mut waiter)?;
        conn.recv(Duration::from_secs(20), &mut waiter).map(Option::unwrap_or_default)
    }

    /// Reaches real servers, so only by hand: `cargo test -- --ignored tls_greets`.
    /// No account and no password: the greeting, and bad certificates refused.
    #[test]
    #[ignore = "needs the network"]
    fn tls_greets_and_refuses_bad_certificates() {
        let hello = greet("imap.gmail.com", 993).expect("Gmail greets");
        assert!(hello.starts_with(b"* OK"), "{}", String::from_utf8_lossy(&hello));
        for bad in ["expired.badssl.com", "wrong.host.badssl.com", "self-signed.badssl.com"] {
            assert_eq!(greet(bad, 443), Err(Trouble::Insecure), "{bad}");
        }
    }

    /// Windows once crashed in the middle of a write: many short exchanges
    /// with a server here, woken all the time for no reason. By hand:
    /// `cargo test -- --ignored many_exchanges`.
    #[test]
    #[ignore = "takes 20 seconds"]
    fn many_exchanges_with_needless_wakes() {
        use std::io::{Read, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for s in server.incoming() {
                let Ok(mut s) = s else { continue };
                std::thread::spawn(move || {
                    let _ = s.set_nodelay(true);
                    let mut b = [0; 256];
                    while let Ok(n @ 1..) = s.read(&mut b) {
                        if s.write_all(&b[..n]).is_err() {
                            break;
                        }
                    }
                });
            }
        });
        let end = Instant::now() + Duration::from_secs(20);
        let clients: Vec<_> = (0..4)
            .map(|_| {
                std::thread::spawn(move || {
                    let mut rounds = 0u32;
                    while Instant::now() < end {
                        let mut waiter = Waiter::new();
                        let wake = waiter.tx.clone();
                        std::thread::spawn(move || {
                            while wake.send(Signal::Wake).is_ok() {
                                for _ in 0..200 {
                                    std::hint::spin_loop();
                                }
                            }
                        });
                        let mut c = open("127.0.0.1", port, SocketProtectionLevel::PlainSocket, &mut waiter).expect("connects");
                        for _ in 0..200 {
                            c.send(b"0123456789", &mut waiter).expect("sends");
                            let mut got = 0;
                            while got < 10 {
                                got += c.recv(Duration::from_secs(5), &mut waiter).expect("reads").expect("in time").len();
                            }
                            rounds += 1;
                        }
                    }
                    rounds
                })
            })
            .collect();
        let rounds: u32 = clients.into_iter().map(|c| c.join().unwrap()).sum();
        println!("{rounds} exchanges");
    }
}
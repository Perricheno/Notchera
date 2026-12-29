//! A blocking `accept` that another thread can end.
//!
//! The servers here sleep in `accept` and used to be woken by connecting to
//! their own address. When that address is gone (the Wi-Fi dropped) the
//! connection fails, the thread never wakes, and whoever waits for it hangs.
//! On Windows the socket is closed instead, which ends the wait whatever the
//! network is doing.

use std::io;
use std::mem::ManuallyDrop;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};

pub struct Listener {
    /// Closed by `close` or on drop, whichever comes first.
    socket: ManuallyDrop<TcpListener>,
    open: AtomicBool,
}

impl Listener {
    pub fn bind(addr: SocketAddr) -> io::Result<Listener> {
        Ok(Listener::from(TcpListener::bind(addr)?))
    }

    pub fn from(listener: TcpListener) -> Listener {
        Listener { socket: ManuallyDrop::new(listener), open: AtomicBool::new(true) }
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }

    /// The socket, for a caller that waits on an event of its own instead of
    /// calling `accept`. Not to be used after `close`.
    pub fn socket(&self) -> &TcpListener {
        &self.socket
    }

    /// The next connection. None once closed.
    pub fn accept(&self) -> Option<io::Result<TcpStream>> {
        if !self.open.load(Ordering::SeqCst) {
            return None;
        }
        let got = self.socket.accept().map(|(stream, _)| stream);
        self.open.load(Ordering::SeqCst).then_some(got)
    }

    /// Stop listening and end a pending `accept`. Never waits for the network.
    pub fn close(&self) {
        if self.open.swap(false, Ordering::SeqCst) {
            close_socket(&self.socket);
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        if *self.open.get_mut() || cfg!(not(windows)) {
            // Still open (`close` closes it on Windows only), so this is the
            // one and only close.
            unsafe { ManuallyDrop::drop(&mut self.socket) };
        }
    }
}

#[cfg(windows)]
fn close_socket(listener: &TcpListener) {
    use std::os::windows::io::AsRawSocket;
    #[link(name = "ws2_32")]
    extern "system" {
        fn closesocket(socket: usize) -> i32;
    }
    // The handle is given up: `drop` leaves a closed listener alone.
    unsafe { closesocket(listener.as_raw_socket() as usize) };
}

/// Elsewhere (the tests on another system): wake it by connecting.
#[cfg(not(windows))]
fn close_socket(listener: &TcpListener) {
    if let Ok(addr) = listener.local_addr() {
        let _ = TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(500));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{mpsc, Arc};
    use std::time::Duration;

    #[test]
    fn closing_ends_a_waiting_accept_and_frees_the_port() {
        let listener = Arc::new(Listener::bind("127.0.0.1:0".parse().unwrap()).unwrap());
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = mpsc::channel();
        let waiting = listener.clone();
        std::thread::spawn(move || tx.send(waiting.accept().is_none()));
        std::thread::sleep(Duration::from_millis(100));
        listener.close();
        listener.close();
        assert!(rx.recv_timeout(Duration::from_secs(5)).expect("accept still waiting"));
        assert!(listener.accept().is_none());
        // Elsewhere `close` only wakes the wait: the socket goes with the listener.
        if cfg!(windows) {
            TcpListener::bind(addr).expect("the port is free again");
        }
    }
}

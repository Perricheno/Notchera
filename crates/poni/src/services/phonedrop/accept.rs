//! Accept sleeps on an event. Setting it also releases the listener when the
//! adapter has already disappeared and connecting to our own IP would hang.
use poni_core::phonedrop::server::AcceptSignal;
use std::io;
use std::net::{TcpListener, TcpStream};
use std::os::windows::io::{AsRawHandle, AsRawSocket, FromRawHandle, OwnedHandle};
use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows::Win32::Networking::WinSock::{WSAEnumNetworkEvents, WSAEventSelect, FD_ACCEPT, SOCKET, WSAEVENT, WSANETWORKEVENTS};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject, INFINITE};

pub(super) struct Signal(OwnedHandle);

impl Signal {
    pub(super) fn new() -> io::Result<Self> {
        // SAFETY: successful creation transfers ownership of one event.
        let event = unsafe { CreateEventW(None, true, false, None) }.map_err(io::Error::other)?;
        Ok(Self(unsafe { OwnedHandle::from_raw_handle(event.0) }))
    }
    fn handle(&self) -> HANDLE {
        HANDLE(self.0.as_raw_handle())
    }
    fn event(&self) -> WSAEVENT {
        WSAEVENT(self.0.as_raw_handle() as isize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use poni_core::phonedrop::{Config, Server};
    use std::sync::Arc;
    #[test]
    fn event_listener_serves_parallel_requests_then_closes() {
        let inbox = std::env::temp_dir().join(format!("phone-event-{}", std::process::id()));
        let config = Config::new("127.0.0.1:0".parse().unwrap(), "TEST".into(), "PC".into(), inbox.clone());
        let server = Server::start_with_signal(config, |_| {}, Some(Arc::new(Signal::new().unwrap()))).unwrap();
        let url = server.url();
        std::thread::scope(|scope| {
            for _ in 0..3 {
                scope.spawn(|| {
                    for _ in 0..8 {
                        assert!(crate::selftest::fetch_phone_page(&url).0);
                    }
                });
            }
        });
        server.stop();
        std::fs::remove_dir(inbox).unwrap();
    }
}

impl AcceptSignal for Signal {
    fn arm(&self, listener: &TcpListener) -> io::Result<()> {
        let socket = SOCKET(listener.as_raw_socket() as usize);
        if unsafe { WSAEventSelect(socket, self.event(), FD_ACCEPT as i32) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn accept(&self, listener: &TcpListener) -> io::Result<TcpStream> {
        let socket = SOCKET(listener.as_raw_socket() as usize);
        let mut events = WSANETWORKEVENTS::default();
        // WSAEnumNetworkEvents atomically consumes the notification. A manual
        // wake without a connection returns WouldBlock to the stop check.
        unsafe {
            if WaitForSingleObject(self.handle(), INFINITE) != WAIT_OBJECT_0 || WSAEnumNetworkEvents(socket, self.event(), &mut events) != 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        let (stream, _) = listener.accept()?;
        // Accepted sockets inherit both the event and nonblocking mode.
        let child = SOCKET(stream.as_raw_socket() as usize);
        if unsafe { WSAEventSelect(child, WSAEVENT::default(), 0) } != 0 {
            return Err(io::Error::last_os_error());
        }
        stream.set_nonblocking(false)?;
        Ok(stream)
    }

    fn wake(&self) {
        let _ = unsafe { SetEvent(self.handle()) };
    }
}

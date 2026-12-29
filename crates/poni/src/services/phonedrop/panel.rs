//! One short-lived worker owns both the listener and (optionally) the AP.
//! Closing never waits for WinRT on the UI thread. On process exit we drain
//! the outstanding cleanup before returning from the message loop.
use super::{hotspot, lan_ipv4, PhoneDrop};
use crate::events::{AppEvent, EventSink};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, RecvTimeoutError, Sender},
    Arc, Mutex,
};
use std::io::{self, ErrorKind};
use std::thread::{Builder, JoinHandle};
use std::time::{Duration, Instant};

pub enum Update {
    Ready { url: String, wifi: Option<(String, &'static str)> },
    Band(&'static str),
    Joined,
    Failed(&'static str),
    Idle,
}

pub(super) enum Control {
    Answer(u64, bool),
    Offer(Vec<PathBuf>),
    Close,
    Network,
}

#[derive(Default)]
pub struct Panel {
    pub generation: u64,
    /// The running worker: its inbox, its cancel flag, and whether it is Fast.
    active: Option<(Sender<Control>, Arc<AtomicBool>, bool)>,
    jobs: Vec<JoinHandle<()>>,
}

// A quick Close/Open must not bind a new server or recover a marker until
// the previous session has finished restoring the owner's settings.
static EXCLUSIVE: Mutex<()> = Mutex::new(());

impl Panel {
    pub fn recover(&mut self, sink: EventSink) {
        if !hotspot::recovery_path().exists() {
            return;
        }
        if let Ok(job) = Builder::new().name("phone-recovery".into()).spawn(move || {
            let _guard = EXCLUSIVE.lock().unwrap_or_else(|e| e.into_inner());
            if let Err(e) = hotspot::recover() {
                sink.send(AppEvent::HotspotWarning(e));
            }
        }) {
            self.jobs.push(job);
        }
    }

    /// A Fast mode worker is waiting, starting or serving: another click must
    /// not stop the hotspot just to start it again.
    pub fn fast_pending(&self) -> bool {
        matches!(self.active, Some((_, _, true)))
    }

    /// Take over from the running worker. None for a repeated Fast click.
    fn claim(&mut self, fast: bool) -> Option<(Sender<Control>, Receiver<Control>, Arc<AtomicBool>)> {
        if fast && self.fast_pending() {
            return None;
        }
        self.close();
        let (tx, rx) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        self.active = Some((tx.clone(), cancelled.clone(), fast));
        Some((tx, rx, cancelled))
    }

    pub fn open(&mut self, sink: EventSink, offer: Vec<PathBuf>, fast: bool) -> Result<(), String> {
        let Some((tx, rx, cancelled)) = self.claim(fast) else { return Ok(()) };
        let s = Session { generation: self.generation, tx, rx, cancelled, sink, offer };
        let job = Builder::new()
            .name("phone-panel".into())
            .spawn(move || {
                let _guard = EXCLUSIVE.lock().unwrap_or_else(|e| e.into_inner());
                if s.closed() {
                    return;
                }
                let result = if fast {
                    hotspot::run(&s)
                } else {
                    lan_ipv4().ok_or("Connect this PC to Wi-Fi or Ethernet.").and_then(|ip| s.serve(ip, None, None, || Ok(("", false))))
                };
                if let Err(e) = result {
                    crate::pwarn!("phone drop: {e}");
                    if s.closed() && fast {
                        s.sink.send(AppEvent::HotspotWarning(e));
                    } else {
                        s.post(Update::Failed(e));
                    }
                }
            })
            .map_err(|_| {
                self.active = None;
                "Can’t start the Phone drop worker.".to_string()
            })?;
        self.jobs.push(job);
        Ok(())
    }
    pub fn answer(&self, id: u64, yes: bool) {
        self.send(Control::Answer(id, yes));
    }
    pub fn offer(&self, files: Vec<PathBuf>) {
        self.send(Control::Offer(files));
    }
    pub fn check_link(&self) {
        self.send(Control::Network);
    }
    fn send(&self, msg: Control) {
        if let Some((tx, ..)) = &self.active {
            let _ = tx.send(msg);
        }
    }
    pub fn close(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        if let Some((tx, cancelled, _)) = self.active.take() {
            cancelled.store(true, Ordering::Release);
            let _ = tx.send(Control::Close);
        }
        self.jobs.retain(|j| !j.is_finished());
    }
    pub fn shutdown(&mut self) {
        self.close();
        for j in self.jobs.drain(..) {
            let _ = j.join();
        }
    }
}

pub(super) struct Session {
    generation: u64,
    pub(super) tx: Sender<Control>,
    rx: Receiver<Control>,
    cancelled: Arc<AtomicBool>,
    sink: EventSink,
    offer: Vec<PathBuf>,
}

impl Session {
    fn post(&self, update: Update) {
        self.sink.send(AppEvent::PhonePanel(self.generation, update));
    }
    pub(super) fn closed(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
    pub(super) fn serve(
        &self,
        ip: Ipv4Addr,
        wifi: Option<(String, &'static str)>,
        // The hotspot's setup limit: a new address may not bind at once.
        until: Option<Instant>,
        check: impl Fn() -> Result<(&'static str, bool), &'static str>,
    ) -> Result<(), &'static str> {
        if self.closed() {
            return Ok(());
        }
        let started = bind_within(
            until,
            || self.closed(),
            std::thread::sleep,
            || PhoneDrop::start(self.sink.clone(), self.offer.clone(), ip, self.generation),
        );
        // Cancelled while waiting for the address: nothing to report.
        if started.is_err() && self.closed() {
            return Ok(());
        }
        let (service, url) = started.map_err(|e| {
            crate::pwarn!("phone drop: bind failed: {e}");
            if e.kind() == ErrorKind::AddrNotAvailable {
                "The hotspot’s address never became ready. Try again."
            } else {
                "Can’t open the inbox or network port."
            }
        })?;
        let mut band = wifi.as_ref().map(|v| v.1);
        self.post(Update::Ready { url, wifi });
        let mut joined = false;
        // Sleep until the ten-minute idle deadline or a command/OS notification.
        // /info and /speed polls never postpone it. No periodic worker tick.
        const IDLE: f64 = 600.0;
        while !self.closed() {
            let mut left = IDLE - service.idle_secs();
            if left <= 0.0 {
                if !service.busy() {
                    self.post(Update::Idle);
                    break;
                }
                left = IDLE;
            }
            match self.rx.recv_timeout(Duration::from_secs_f64(left)) {
                Ok(Control::Answer(id, yes)) => service.answer(id, yes),
                Ok(Control::Offer(paths)) => service.set_offer(paths),
                Ok(Control::Network) if band.is_some() => {
                    let (current, connected) = check()?;
                    if connected && !joined {
                        self.post(Update::Joined);
                        joined = true;
                    }
                    if band != Some(current) {
                        band = Some(current);
                        self.post(Update::Band(current));
                    }
                }
                Ok(Control::Network) | Err(RecvTimeoutError::Timeout) => (),
                Ok(Control::Close) | Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        service.stop();
        Ok(())
    }
}

/// Try again while the address isn't usable yet (os error 10049), up to
/// `until`. Anything else, a closed panel or no limit ends it at once.
fn bind_within<T>(
    until: Option<Instant>,
    closed: impl Fn() -> bool,
    mut pause: impl FnMut(Duration),
    mut open: impl FnMut() -> io::Result<T>,
) -> io::Result<T> {
    loop {
        match open() {
            Err(e) if e.kind() == ErrorKind::AddrNotAvailable && !closed() && until.is_some_and(|t| Instant::now() < t) => {
                pause(Duration::from_millis(200));
            }
            result => return result,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_an_address_that_cannot_be_bound_yet() {
        let limit = Some(Instant::now() + Duration::from_secs(8));
        let mut tries = 0;
        let got = bind_within(limit, || false, |_| (), || {
            tries += 1;
            if tries < 3 {
                Err(io::Error::from_raw_os_error(10049))
            } else {
                Ok(tries)
            }
        });
        assert_eq!(got.unwrap(), 3);
        // No limit (ordinary Wi-Fi), or another error: one try.
        let mut tries = 0;
        for (limit, code) in [(None, 10049), (limit, 10013)] {
            assert!(bind_within(limit, || false, |_| panic!(), || {
                tries += 1;
                Err::<(), _>(io::Error::from_raw_os_error(code))
            })
            .is_err());
        }
        assert_eq!(tries, 2);
    }

    #[test]
    fn a_second_fast_click_is_ignored_while_one_runs() {
        let mut panel = Panel::default();
        let first = panel.claim(true).unwrap();
        let generation = panel.generation;
        assert!(panel.claim(true).is_none());
        assert_eq!(panel.generation, generation);
        assert!(!first.2.load(Ordering::Acquire));
        panel.close();
        assert!(panel.claim(true).is_some());
    }
}

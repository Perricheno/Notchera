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
use std::thread::{Builder, JoinHandle};
use std::time::Duration;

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
    active: Option<(Sender<Control>, Arc<AtomicBool>)>,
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

    pub fn open(&mut self, sink: EventSink, offer: Vec<PathBuf>, fast: bool) -> Result<(), String> {
        self.close();
        let (tx, rx) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let s = Session { generation: self.generation, tx: tx.clone(), rx, cancelled: cancelled.clone(), sink, offer };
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
                    lan_ipv4().ok_or("Connect this PC to Wi-Fi or Ethernet.").and_then(|ip| s.serve(ip, None, || Ok(("", false))))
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
            .map_err(|_| "Can’t start the Phone drop worker.".to_string())?;
        self.active = Some((tx, cancelled));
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
        if let Some((tx, _)) = &self.active {
            let _ = tx.send(msg);
        }
    }
    pub fn close(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        if let Some((tx, cancelled)) = self.active.take() {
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
        check: impl Fn() -> Result<(&'static str, bool), &'static str>,
    ) -> Result<(), &'static str> {
        if self.closed() {
            return Ok(());
        }
        let (service, url) = PhoneDrop::start(self.sink.clone(), self.offer.clone(), ip, self.generation).map_err(|e| {
            crate::pwarn!("phone drop: {e}");
            "Can’t open the inbox or network port."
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

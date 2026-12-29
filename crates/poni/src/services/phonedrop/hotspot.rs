//! Only a worker with a recovery record may change Mobile hotspot. Keep the
//! lifecycle independent of WinRT so tests never touch a real radio.
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::net::Ipv4Addr;
use std::time::{Duration, Instant};

mod windows;
pub(super) use windows::{recover, recovery_path, run};

type Result<T> = std::result::Result<T, &'static str>;
const EXISTING: &str = "Mobile hotspot is already on. Left unchanged.";
const NO_BAND: &str = "This adapter can’t host a 5 GHz network.";
const LOST: &str = "The PC lost its home network. Try Ethernet.";
const CHANGED: &str = "The hotspot changed. Check Windows Settings.";
const BUSY: &str = "Windows is changing the hotspot. Try again.";
const RESTORE: &str = "Check Mobile hotspot in Settings. Cleanup failed.";

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Config {
    ssid: String,
    key: String,
    band: i32,
}

#[derive(Clone, Serialize, Deserialize)]
struct Record {
    profile: String,
    ours: Config,
    original: Option<Config>,
    may_stop: bool,
    /// Our own Start succeeded in this run and nothing has shown since that
    /// the hotspot stopped being ours. Never saved: after a crash only the
    /// configuration can prove ownership.
    #[serde(skip)]
    started: Cell<bool>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Link {
    address: Ipv4Addr,
    band: &'static str,
    joined: bool,
    /// When setting up must be done by (the address may still be settling).
    until: Instant,
}

trait Hotspot {
    fn on(&self) -> Result<bool>;
    fn current(&self) -> Result<Config>;
    fn session_supported(&self) -> Result<bool>;
    fn supports_five(&self) -> Result<bool>;
    fn remember(&mut self, record: &Record) -> Result<()>;
    fn forget(&mut self) -> Result<()>;
    fn configure(&mut self, config: &Config) -> Result<()>;
    fn start(&mut self, session: Option<&Config>) -> Result<()>;
    fn stop(&mut self) -> Result<()>;
    fn link(&self) -> Result<Link>;
}

fn matches(record: &Record, actual: &Config) -> bool {
    record.ours.ssid == actual.ssid && record.ours.key == actual.key
}

/// Wait until the hotspot is neither starting nor stopping. `read` says
/// whether it is on, or None while it is changing.
fn settled(limit: Duration, mut pause: impl FnMut(Duration), mut read: impl FnMut() -> Result<Option<bool>>) -> Result<bool> {
    let step = Duration::from_millis(100);
    let mut waited = Duration::ZERO;
    loop {
        if let Some(on) = read()? {
            return Ok(on);
        }
        if waited >= limit {
            return Err(BUSY);
        }
        pause(step);
        waited += step;
    }
}

/// Whether the running hotspot is ours. Windows can refuse to say what it is
/// running; then only our own successful Start counts.
fn owns(radio: &dyn Hotspot, record: &Record) -> Option<bool> {
    match radio.current() {
        Ok(actual) => Some(matches(record, &actual)),
        Err(_) => record.started.get().then_some(true),
    }
}

fn check(radio: &dyn Hotspot, record: &Record) -> Result<Link> {
    if !radio.on()? || owns(radio, record) != Some(true) {
        record.started.set(false);
        return Err(CHANGED);
    }
    radio.link()
}

// On crash recovery the user may already have started another hotspot.
// Neither the mere existence of a file nor the adapter address proves ownership.
fn undo(radio: &mut impl Hotspot, record: &Record) -> Result<()> {
    if radio.on()? {
        if !record.may_stop {
            return Err(CHANGED);
        }
        match owns(radio, record) {
            Some(true) => (),
            Some(false) => return Err(CHANGED),
            // Can't tell whose it is: leave it on and say so.
            None => return Err(RESTORE),
        }
        radio.stop()?;
        if radio.on()? {
            return Err(RESTORE);
        }
    }
    if let Some(original) = &record.original {
        let current = radio.current()?;
        if matches(record, &current) {
            radio.configure(original)?;
            if radio.current()? != *original {
                return Err(RESTORE);
            }
        } else if current != *original {
            return Err(CHANGED);
        }
    }
    radio.forget()
}

fn with_hotspot(
    radio: &mut impl Hotspot,
    profile: String,
    ours: Config,
    serve: impl FnOnce(&dyn Hotspot, &Record, Link) -> Result<()>,
) -> Result<()> {
    if radio.on()? {
        return Err(EXISTING);
    }
    if !radio.supports_five()? {
        return Err(NO_BAND);
    }
    let original = if radio.session_supported()? { None } else { Some(radio.current()?) };
    let mut record = Record { profile, ours, original, may_stop: false, started: Cell::new(false) };
    // Persist before the first mutation, including legacy ConfigureAccessPointAsync.
    radio.remember(&record)?;
    if radio.on()? {
        radio.forget()?;
        return Err(EXISTING);
    }
    let result = (|| {
        if let Some(previous) = &record.original {
            if radio.current()? != *previous {
                return Err(CHANGED);
            }
            radio.configure(&record.ours)?;
            if radio.on()? {
                return Err(EXISTING);
            }
            if !matches(&record, &radio.current()?) {
                return Err(CHANGED);
            }
            record.may_stop = true;
            radio.remember(&record)?;
            radio.start(None)?;
        } else {
            record.may_stop = true;
            radio.remember(&record)?;
            radio.start(Some(&record.ours))?;
        }
        record.started.set(true);
        let link = check(radio, &record)?;
        serve(radio, &record, link)
    })();
    // Another program can win the race between the Off check and Start.
    // Never call Stop on AlreadyOn. Leave any pending legacy restore for
    // recovery after that session ends.
    if result == Err(EXISTING) {
        if record.original.is_none() {
            radio.forget()?;
        } else {
            record.may_stop = false;
            radio.remember(&record)?;
        }
        return result;
    }
    // A failed operation can still have altered the persistent configuration.
    undo(radio, &record).map_err(|_| RESTORE)?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(name: &str) -> Config {
        Config { ssid: name.into(), key: format!("pass-{name}"), band: 2 }
    }

    struct Fake {
        on: bool,
        session: bool,
        five: bool,
        fail: bool,
        raced: bool,
        saved: Config,
        active: Option<Config>,
        record: Option<Record>,
        starts: usize,
        stops: usize,
        writes: usize,
        link: Result<Link>,
        /// Windows answers E_FAIL when asked for the configuration.
        unreadable: bool,
    }
    impl Default for Fake {
        fn default() -> Self {
            Self {
                on: false,
                session: true,
                five: true,
                fail: false,
                raced: false,
                saved: config("home"),
                active: None,
                record: None,
                starts: 0,
                stops: 0,
                writes: 0,
                link: Ok(Link { address: Ipv4Addr::LOCALHOST, band: "5 GHz", joined: false, until: Instant::now() }),
                unreadable: false,
            }
        }
    }
    impl Hotspot for Fake {
        fn on(&self) -> Result<bool> {
            Ok(self.on)
        }
        fn current(&self) -> Result<Config> {
            if self.unreadable {
                return Err(BUSY);
            }
            Ok(self.active.clone().unwrap_or_else(|| self.saved.clone()))
        }
        fn session_supported(&self) -> Result<bool> {
            Ok(self.session)
        }
        fn supports_five(&self) -> Result<bool> {
            Ok(self.five)
        }
        fn remember(&mut self, r: &Record) -> Result<()> {
            self.record = Some(r.clone());
            Ok(())
        }
        fn forget(&mut self) -> Result<()> {
            self.record = None;
            Ok(())
        }
        fn configure(&mut self, c: &Config) -> Result<()> {
            assert!(self.record.is_some() && !self.on);
            self.saved = c.clone();
            self.writes += 1;
            Ok(())
        }
        fn start(&mut self, c: Option<&Config>) -> Result<()> {
            assert!(self.record.is_some() && !self.on);
            self.starts += 1;
            if self.raced {
                self.on = true;
                return Err(EXISTING);
            }
            if self.fail {
                return Err(BUSY);
            }
            self.on = true;
            self.active = c.cloned();
            Ok(())
        }
        fn stop(&mut self) -> Result<()> {
            self.on = false;
            self.active = None;
            self.stops += 1;
            Ok(())
        }
        fn link(&self) -> Result<Link> {
            self.link
        }
    }

    #[test]
    fn normal_close_and_bind_failure_restore_both_versions() {
        for session in [true, false] {
            for result in [Ok(()), Err("bind failed")] {
                let mut f = Fake { session, ..Fake::default() };
                assert_eq!(
                    with_hotspot(&mut f, "id".into(), config("new"), |radio, _, link| {
                        assert!(radio.on()? && radio.current()? == config("new"));
                        assert_eq!(link.address, Ipv4Addr::LOCALHOST);
                        result
                    }),
                    result
                );
                assert_eq!((f.starts, f.stops, f.writes), (1, 1, if session { 0 } else { 2 }));
                assert!(!f.on && f.record.is_none() && f.saved == config("home"));
            }
        }
    }

    #[test]
    fn leave_existing_and_unsupported_alone() {
        for mut f in [Fake { on: true, ..Fake::default() }, Fake { five: false, ..Fake::default() }] {
            assert!(with_hotspot(&mut f, "id".into(), config("new"), |_, _, _| panic!()).is_err());
            assert_eq!((f.starts, f.stops, f.writes), (0, 0, 0));
        }
    }

    #[test]
    fn another_program_won_the_start_race() {
        for session in [true, false] {
            let mut f = Fake { session, raced: true, ..Default::default() };
            assert_eq!(with_hotspot(&mut f, "id".into(), config("new"), |_, _, _| panic!()), Err(EXISTING));
            assert!(f.on && f.stops == 0);
            if let Some(record) = f.record.clone() {
                assert_eq!(undo(&mut f, &record), Err(CHANGED));
                assert_eq!(f.stops, 0);
                f.on = false;
                undo(&mut f, &record).unwrap();
                assert!(f.saved == config("home"));
            }
        }
    }

    #[test]
    fn failed_start_and_lost_uplink_unwind() {
        for fail in [true, false] {
            let mut f = Fake { session: false, fail, link: Err(LOST), ..Fake::default() };
            assert_eq!(with_hotspot(&mut f, "id".into(), config("new"), |_, _, _| panic!()), Err(if fail { BUSY } else { LOST }));
            assert!(!f.on && f.record.is_none() && f.saved == config("home"));
        }
    }

    #[test]
    fn an_unreadable_configuration_does_not_block_a_session_start_or_stop() {
        // Unreadable before, after the start and at the end.
        let mut f = Fake { unreadable: true, ..Fake::default() };
        assert_eq!(with_hotspot(&mut f, "id".into(), config("new"), |radio, record, _| check(radio, record).map(|_| ())), Ok(()));
        assert_eq!((f.starts, f.stops, f.writes), (1, 1, 0));
        assert!(!f.on && f.record.is_none());
    }

    #[test]
    fn an_unreadable_configuration_blocks_older_windows_untouched() {
        let mut f = Fake { unreadable: true, session: false, ..Fake::default() };
        assert!(with_hotspot(&mut f, "id".into(), config("new"), |_, _, _| panic!()).is_err());
        assert_eq!((f.starts, f.stops, f.writes), (0, 0, 0));
    }

    #[test]
    fn unreadable_is_not_proof_after_a_crash_or_after_ours_went_off() {
        let record = |started| Record { profile: "id".into(), ours: config("ours"), original: None, may_stop: true, started: Cell::new(started) };
        let r = record(false);
        let mut f = Fake { on: true, unreadable: true, record: Some(r.clone()), ..Fake::default() };
        assert_eq!(undo(&mut f, &r), Err(RESTORE));
        assert!(f.on && f.stops == 0 && f.record.is_some());

        // Ours was seen off; whatever runs later isn't ours to stop.
        let r = record(true);
        f.on = false;
        assert_eq!(check(&f, &r).err(), Some(CHANGED));
        f.on = true;
        assert_eq!(undo(&mut f, &r), Err(RESTORE));
        assert_eq!(f.stops, 0);
    }

    #[test]
    fn a_hotspot_still_stopping_is_waited_for() {
        let mut left = 3;
        let off = settled(Duration::from_secs(8), |_| (), || {
            left -= 1;
            Ok((left == 0).then_some(false))
        });
        assert_eq!(off, Ok(false));
        let mut waited = Duration::ZERO;
        assert_eq!(settled(Duration::from_secs(8), |d| waited += d, || Ok(None)), Err(BUSY));
        assert_eq!(waited, Duration::from_secs(8));
    }

    #[test]
    fn crash_recovery_matches_credentials_before_stopping() {
        let r =
            Record { profile: "id".into(), ours: config("ours"), original: Some(config("home")), may_stop: true, started: Cell::new(false) };
        let mut f = Fake { on: true, saved: config("ours"), record: Some(r.clone()), ..Fake::default() };
        f.saved.key = "different".into();
        assert_eq!(undo(&mut f, &r), Err(CHANGED));
        assert_eq!((f.stops, f.writes), (0, 0));
        f.saved = r.ours.clone();
        undo(&mut f, &r).unwrap();
        assert_eq!((f.stops, f.writes), (1, 1));
        assert!(!f.on && f.saved == config("home") && f.record.is_none());
    }
}

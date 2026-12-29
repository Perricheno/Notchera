//! One local SMB share. The durable receipt precedes the UAC request. A
//! cancelled removal, interrupted helper or failed rollback must leave a
//! route back to Off, including after a restart.
use serde::{Deserialize, Serialize};
use std::net::Ipv4Addr;

/// The exact LAN identity checked again before activation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Endpoint {
    pub index: u32,
    pub ip: Ipv4Addr,
}

impl Endpoint {
    pub fn address(self) -> String {
        format!("smb://{}/Notchera", self.ip)
    }
}

pub struct Adapter {
    pub endpoint: Endpoint,
    pub physical: bool,
    pub private: bool,
    pub gateway: bool,
    pub metric: u32,
}

/// Choose the primary physical LAN before checking its trust level. A
/// lower-metric tunnel, or a secondary Private network, cannot lend its
/// category to a Public home connection.
pub fn select_lan(adapters: &[Adapter]) -> Option<Endpoint> {
    let lan = adapters
        .iter()
        .filter(|a| a.physical && a.endpoint.index != 0 && a.endpoint.ip.is_private())
        .min_by_key(|a| (!a.gateway, a.metric, a.endpoint.index, a.endpoint.ip))?;
    lan.private.then_some(lan.endpoint)
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Folder {
    pub path: String,
    pub write: bool,
    pub unencrypted: bool,
}

/// The iPhone can put files in unless the owner says otherwise (it can't be
/// changed while sharing is on).
impl Default for Folder {
    fn default() -> Self {
        Folder { path: String::new(), write: true, unencrypted: false }
    }
}

/// Whether what is left of a setup is only this user's receipt, to be
/// forgotten without asking for administrator approval. The machine journal
/// is written before anything else and deleted last: without it nothing was
/// created. `cleaning`: Clean up was chosen (otherwise only an unfinished
/// setup, `pending`, is let go).
pub fn only_a_receipt(journal: bool, receipt: bool, pending: bool, cleaning: bool) -> bool {
    !journal && receipt && (cleaning || pending)
}

/// Only ordinary names below the owner's local data folders. The helper
/// independently checks the real profile and filesystem, including links.
pub fn allowed(profile: &str, path: &str) -> bool {
    let Some(root) = path.get(..profile.len()) else { return false };
    if !profile.as_bytes().get(1..3).is_some_and(|p| p == b":\\") || !root.eq_ignore_ascii_case(profile) || path.encode_utf16().count() > 220 {
        return false;
    }
    let Some(tail) = path[profile.len()..].strip_prefix('\\') else {
        return false;
    };
    if tail.eq_ignore_ascii_case("Notchera") {
        return true;
    }
    let Some((base, rest)) = tail.split_once('\\') else { return false };
    if base.eq_ignore_ascii_case("Documents")
        && rest
            .split('\\')
            .next()
            .is_some_and(|s| s.eq_ignore_ascii_case("WindowsPowerShell") || s.eq_ignore_ascii_case("PowerShell"))
    {
        return false;
    }
    ["Documents", "Downloads", "Pictures", "Music", "Videos", "Desktop"]
        .iter()
        .any(|s| base.eq_ignore_ascii_case(s))
        && rest.split('\\').all(|p| {
            let name = p.split('.').next().unwrap_or_default().to_ascii_uppercase();
            !p.is_empty()
                && !p.starts_with('.')
                && !p.ends_with(['.', ' '])
                && !p.chars().any(|c| c.is_control() || r#"/:*?"<>|~[]"#.contains(c))
                && !matches!(name.as_str(), "NUL" | "CON" | "AUX" | "PRN")
                && !(name.len() == 4 && (name.starts_with("COM") || name.starts_with("LPT")))
        })
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Operation {
    Enable,
    Remove,
}

pub enum Outcome {
    Success,
    /// No changes made, or the helper confirmed complete rollback.
    Refused(&'static str),
    /// Could have left resources behind.
    Incomplete,
}

pub trait Admin {
    fn apply(&self, op: Operation, id: &str) -> Outcome;
}

pub trait Journal {
    fn save(&self, pending: bool) -> bool;
    fn forget(&self) -> bool;
}

#[derive(Debug, PartialEq)]
pub enum State {
    Off,
    On,
    Recover,
}

pub const RECOVER: &str = "Setup interrupted. Choose Clean up to remove any remaining changes.";
pub const PRIVATE: &str = "Off on Public or unknown networks. Use Private Wi-Fi or Ethernet.";

pub fn change(admin: &impl Admin, journal: &impl Journal, id: &str, op: Operation, private: bool) -> (State, &'static str) {
    let enabling = op == Operation::Enable;
    if enabling {
        if !private {
            return (State::Off, PRIVATE);
        }
        if !journal.save(true) {
            return (State::Off, "Could not save the protected password.");
        }
    }
    match admin.apply(op, id) {
        Outcome::Success if enabling => {
            if journal.save(false) {
                return (State::On, "");
            }
        }
        Outcome::Success => {
            if journal.forget() {
                return (State::Off, "");
            }
        }
        Outcome::Refused(reason) if enabling => {
            if journal.forget() {
                return (State::Off, reason);
            }
        }
        Outcome::Refused(reason) => return (State::Recover, reason),
        Outcome::Incomplete => {}
    }
    (State::Recover, RECOVER)
}

#[cfg(test)]
mod tests {
    use super::*;
    const HOME: Endpoint = Endpoint {
        index: 12,
        ip: Ipv4Addr::new(192, 168, 1, 20),
    };
    fn networks(home: bool, vpn: bool) -> [Adapter; 2] {
        [
            Adapter {
                endpoint: Endpoint {
                    index: 3,
                    ip: Ipv4Addr::new(10, 1, 0, 8),
                },
                physical: false,
                private: vpn,
                gateway: true,
                metric: 1,
            },
            Adapter {
                endpoint: HOME,
                physical: true,
                private: home,
                gateway: true,
                metric: 20,
            },
        ]
    }
    #[test]
    fn never_the_hotspot_network() {
        // Phone drop's hotspot: virtual, private address, no gateway.
        let mut all = Vec::from(networks(true, false));
        let hotspot = || Adapter { endpoint: Endpoint { index: 3, ip: "192.168.137.1".parse().unwrap() }, physical: false, private: true, gateway: false, metric: 1 };
        all.push(hotspot());
        assert_eq!(select_lan(&all), select_lan(&networks(true, false)));
        assert_eq!(select_lan(&[hotspot()]), None);
    }

    #[test]
    fn home_private_vpn_public() {
        assert_eq!(select_lan(&networks(true, false)), Some(HOME));
        assert_eq!(select_lan(&networks(true, true)), Some(HOME));
    }
    #[test]
    fn home_public_vpn_private() {
        assert_eq!(select_lan(&networks(false, true)), None);
    }
    #[test]
    fn both_public() {
        assert_eq!(select_lan(&networks(false, false)), None);
    }
    #[test]
    fn no_network() {
        assert_eq!(select_lan(&[]), None);
        assert_eq!(select_lan(&networks(true, true)[..1]), None);
    }
    use std::cell::{Cell, RefCell};

    #[test]
    fn only_profile_data_children() {
        let root = r"C:\Users\Sam";
        for bad in [
            r"C:\",
            root,
            r"C:\Windows",
            r"C:\Users\Sam2\Documents\x",
            r"\\server\share",
            r"C:\Users\Sam\AppData\Local",
            r"C:\Users\Sam\Documents",
            r"C:\Users\Sam\Downloads\..\AppData",
            r"C:\Users\Sam\Documents\con.txt",
            r"C:\Users\Sam\Documents\PowerShell\Modules",
            r"C:\Users\Sam\Pictures\x:stream",
            r"C:\Users\Sam\Desktop\x.\y",
        ] {
            assert!(!allowed(root, bad), "{bad}");
        }
        assert!(allowed(root, r"c:\users\sam\Notchera"));
        assert!(allowed(root, r"C:\Users\Sam\Documents\Trip photos\夏"));
    }

    #[test]
    fn the_iphone_can_write_unless_told_not_to() {
        assert!(Folder::default().write);
    }

    #[test]
    fn a_setup_that_made_nothing_is_only_forgotten() {
        // Interrupted before the journal: forgotten on its own.
        assert!(only_a_receipt(false, true, true, false));
        assert!(only_a_receipt(false, true, true, true));
        // Clean up, whatever the receipt says.
        assert!(only_a_receipt(false, true, false, true));
        // Anything on the machine goes through the administrator.
        assert!(!only_a_receipt(true, true, true, true));
        assert!(!only_a_receipt(true, true, true, false));
        assert!(!only_a_receipt(false, false, false, true));
        assert!(!only_a_receipt(false, true, false, false));
    }

    #[derive(Default)]
    struct Fake {
        receipt: Cell<Option<bool>>,
        calls: RefCell<Vec<Operation>>,
        fail: Cell<bool>,
        full: Cell<bool>,
    }
    impl Journal for Fake {
        fn save(&self, pending: bool) -> bool {
            if self.full.get() {
                return false;
            }
            self.receipt.set(Some(pending));
            true
        }
        fn forget(&self) -> bool {
            self.receipt.set(None);
            true
        }
    }
    impl Admin for Fake {
        fn apply(&self, op: Operation, _: &str) -> Outcome {
            assert!(self.receipt.get().is_some());
            self.calls.borrow_mut().push(op);
            if self.fail.get() {
                Outcome::Incomplete
            } else {
                Outcome::Success
            }
        }
    }
    #[test]
    fn no_uac_on_public_or_without_a_durable_secret() {
        let f = Fake::default();
        assert_eq!(change(&f, &f, "id", Operation::Enable, false).0, State::Off);
        f.full.set(true);
        assert_eq!(change(&f, &f, "id", Operation::Enable, true).0, State::Off);
        assert!(f.calls.borrow().is_empty());
    }
    #[test]
    fn interrupted_setup_and_failed_remove_can_be_retried_even_on_public() {
        for fails in [true, false] {
            let f = Fake::default();
            f.fail.set(fails);
            let state = change(&f, &f, "id", Operation::Enable, true).0;
            assert_eq!(state, if fails { State::Recover } else { State::On });
            assert_eq!(f.receipt.get(), Some(fails));
            f.fail.set(true);
            assert_eq!(change(&f, &f, "id", Operation::Remove, false).0, State::Recover);
            assert!(f.receipt.get().is_some());
            f.fail.set(false);
            assert_eq!(change(&f, &f, "id", Operation::Remove, false).0, State::Off);
            assert_eq!(f.receipt.get(), None);
        }
    }
}

//! Windows implementation, used only on the Phone drop worker. No changes to
//! routes, VPN, firewall, station priority or the system idle timeout.
use super::super::{adapter_ipv4s, random_token, Control, Session};
use super::*;
use crate::services::secret;
use ::windows::core::{Error, Interface, GUID, HSTRING};
use ::windows::Networking::Connectivity::{
    ConnectionProfile, NetworkConnectivityLevel, NetworkInformation, NetworkStatusChangedEventHandler,
};
use ::windows::Networking::NetworkOperators::{
    INetworkOperatorTetheringManager2, NetworkOperatorTetheringManager as Manager,
    NetworkOperatorTetheringSessionAccessPointConfiguration as SessionConfig, TetheringCapability as Capability,
    TetheringOperationStatus as Status, TetheringOperationalState as State, TetheringWiFiAuthenticationKind, TetheringWiFiBand as Band,
};
use ::windows::Win32::Foundation::{E_ACCESSDENIED, E_FAIL, E_NOINTERFACE, HANDLE};
use ::windows::Win32::NetworkManagement::IpHelper::{GetIfEntry2, MIB_IF_ROW2};
use ::windows::Win32::NetworkManagement::WiFi::{
    wlan_intf_opcode_channel_number, WlanCloseHandle, WlanFreeMemory, WlanOpenHandle, WlanQueryInterface,
};
use ::windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

struct NetworkWatch(::windows::Foundation::EventRegistrationToken);
impl Drop for NetworkWatch {
    fn drop(&mut self) {
        let _ = NetworkInformation::RemoveNetworkStatusChanged(self.0);
    }
}

const RIGHTS: &str = "Windows denied hotspot access (wiFiControl).";
const NO_PROFILE: &str = "No physical internet link. VPNs aren’t shared.";
const NO_ADDRESS: &str = "Can’t identify the hotspot address.";
const SAVE: &str = "Can’t save hotspot recovery data.";
const INTERFERENCE: &str = "5 GHz conflicts with home Wi-Fi. Try Ethernet.";
const STUCK: &str = "Windows' hotspot service is stuck. Restart the PC and try again.";
const UNREADABLE: &str = "Can’t read the hotspot settings. Open Mobile hotspot in Settings once.";
/// How long Windows gets to finish a start or a stop, and then to make the
/// hotspot's address usable.
const SETUP: Duration = Duration::from_secs(8);

/// Turn a failed Windows call into a sentence, and log which stage it was.
fn at(stage: &'static str) -> impl Fn(Error) -> &'static str {
    move |e| {
        let code = e.code();
        crate::pwarn!("phone drop: hotspot {stage} failed ({code:?})");
        match code {
            E_ACCESSDENIED => RIGHTS,
            E_NOINTERFACE => "This Windows version lacks hotspot control.",
            // Reading the saved configuration can fail while all else works.
            E_FAIL if stage == "read configuration" => UNREADABLE,
            E_FAIL => STUCK,
            _ => "Windows couldn’t set up Mobile hotspot.",
        }
    }
}

fn operational(manager: &Manager) -> Result<bool> {
    settled(SETUP, std::thread::sleep, || match manager.TetheringOperationalState().map_err(at("state"))? {
        State::On => Ok(Some(true)),
        State::Off => Ok(Some(false)),
        _ => Ok(None),
    })
}

fn initialized(f: impl FnOnce() -> Result<()>) -> Result<()> {
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.map_err(at("start-up"))?;
    let result = f();
    unsafe { RoUninitialize() };
    result
}

pub(in crate::services::phonedrop) fn recovery_path() -> PathBuf {
    crate::paths::cache_dir().join("phone-hotspot.dpapi")
}

struct Radio {
    manager: Manager,
    uplink: GUID,
    before: Vec<GUID>,
    provision: Option<(Receiver<()>, Instant)>,
}

struct Nic {
    id: GUID,
    ip: Ipv4Addr,
    hardware: bool,
    wifi: bool,
    gateway: bool,
    metric: u32,
    /// Past duplicate address detection, so a socket can bind it.
    preferred: bool,
}

fn adapters() -> Vec<Nic> {
    adapter_ipv4s()
        .into_iter()
        .filter_map(|a| {
            if !matches!(a.if_type, 6 | 71) || a.ip.is_loopback() || a.ip.is_link_local() || a.ip.is_unspecified() {
                return None;
            }
            let mut row = MIB_IF_ROW2 { InterfaceLuid: a.luid, ..Default::default() };
            if unsafe { GetIfEntry2(&mut row) }.is_err() {
                return None;
            }
            Some(Nic {
                id: row.InterfaceGuid,
                ip: a.ip,
                hardware: row.InterfaceAndOperStatusFlags._bitfield & 3 == 1,
                wifi: a.if_type == 71,
                gateway: a.gateway,
                metric: a.metric,
                preferred: a.preferred,
            })
        })
        .collect()
}

fn rank(n: &Nic) -> Option<(bool, u32)> {
    // Require real hardware even for Ethernet-looking VPN tunnel adapters.
    (n.hardware && n.gateway).then_some((n.wifi, n.metric))
}

/// Look again until the hotspot's address can be used. A still tentative one
/// raises no network-status event, so look on a short beat as well.
fn await_address(before: &[GUID], until: Instant, mut read: impl FnMut() -> Vec<Nic>, mut pause: impl FnMut(Duration)) -> Vec<Nic> {
    let mut nics = read();
    while endpoint(&nics, before).is_err() {
        let Some(left) = until.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()) else { break };
        pause(left.min(Duration::from_millis(200)));
        nics = read();
    }
    nics
}

fn profile_id(p: &ConnectionProfile) -> Option<GUID> {
    p.NetworkAdapter().ok()?.NetworkAdapterId().ok()
}

fn physical_profile(nics: &[Nic]) -> Result<(GUID, ConnectionProfile)> {
    let profiles = NetworkInformation::GetConnectionProfiles().map_err(at("profile"))?;
    let mut candidates = Vec::new();
    for p in profiles {
        if p.GetNetworkConnectivityLevel().ok() != Some(NetworkConnectivityLevel::InternetAccess) {
            continue;
        }
        // An existing hotspot can belong to a different uplink (including a
        // VPN). Only read its state. We never start sharing that profile.
        if let Ok(manager) = Manager::CreateFromConnectionProfile(&p) {
            // A state that can't be read is left to the start itself.
            match operational(&manager) {
                Ok(true) => return Err(EXISTING),
                Err(BUSY) => return Err(BUSY),
                _ => {}
            }
        }
        let Some(id) = profile_id(&p) else { continue };
        if let Some(score) = nics.iter().filter(|n| n.id == id).filter_map(rank).min() {
            candidates.push((score, id, p));
        }
    }
    candidates.into_iter().min_by_key(|x| x.0).map(|(_, id, p)| (id, p)).ok_or(NO_PROFILE)
}

fn channel(id: GUID) -> Option<u32> {
    // Query the AP interface itself. The home network's channel can differ.
    let mut h = HANDLE::default();
    let mut size = 0;
    let mut data = std::ptr::null_mut();
    unsafe {
        if WlanOpenHandle(2, None, &mut size, &mut h) != 0 {
            return None;
        }
        let status = WlanQueryInterface(h, &id, wlan_intf_opcode_channel_number, None, &mut size, &mut data, None);
        let _ = WlanCloseHandle(h, None);
        if status != 0 || data.is_null() {
            return None;
        }
        let value = (size >= 4).then(|| data.cast::<u32>().read_unaligned());
        WlanFreeMemory(data);
        value
    }
}

fn band(channel: Option<u32>, configured: Band) -> &'static str {
    match channel {
        Some(1..=14) => "2.4 GHz fallback · slower",
        Some(32..=177) => "5 GHz",
        _ if configured == Band::TwoPointFourGigahertz => "2.4 GHz fallback · slower",
        _ => "5 GHz requested · band unverified",
    }
}

fn endpoint(nics: &[Nic], before: &[GUID]) -> Result<(GUID, Ipv4Addr)> {
    // No assumption about ICS's subnet. Never pick the home/VPN address,
    // an existing Wi-Fi Direct link or an ambiguous set of new addresses.
    let mut ap = nics.iter().filter(|a| a.preferred && a.wifi && !a.hardware && !a.gateway && a.ip.is_private() && !before.contains(&a.id));
    let n = ap.next().ok_or(NO_ADDRESS)?;
    if ap.next().is_some() {
        return Err(NO_ADDRESS);
    }
    Ok((n.id, n.ip))
}

impl Hotspot for Radio {
    fn on(&self) -> Result<bool> {
        operational(&self.manager)
    }
    fn current(&self) -> Result<Config> {
        let read = at("read configuration");
        let c = self.manager.GetCurrentAccessPointConfiguration().map_err(&read)?;
        Ok(Config {
            ssid: c.Ssid().map_err(&read)?.to_string(),
            key: c.Passphrase().map_err(&read)?.to_string(),
            band: c.Band().map_err(&read)?.0,
        })
    }
    fn session_supported(&self) -> Result<bool> {
        match self.manager.cast::<INetworkOperatorTetheringManager2>() {
            Ok(_) => Ok(true),
            Err(e) if e.code() == E_NOINTERFACE => Ok(false),
            Err(e) => Err(at("configure")(e)),
        }
    }
    fn supports_five(&self) -> Result<bool> {
        // Ask a new per-session configuration where there is one: the saved
        // one can be unreadable.
        let answer = if self.session_supported()? {
            SessionConfig::new().and_then(|c| c.IsBandSupportedAsync(Band::FiveGigahertz))
        } else {
            self.manager.GetCurrentAccessPointConfiguration().and_then(|c| c.IsBandSupportedAsync(Band::FiveGigahertz))
        };
        answer.and_then(|op| op.get()).map_err(at("band"))
    }
    fn remember(&mut self, r: &Record) -> Result<()> {
        let text = serde_json::to_string(r).map_err(|_| SAVE)?;
        secret::save(&recovery_path(), &text).map_err(|_| SAVE)
    }
    fn forget(&mut self) -> Result<()> {
        secret::delete(&recovery_path()).map_err(|_| RESTORE)
    }
    fn configure(&mut self, config: &Config) -> Result<()> {
        let c = self.manager.GetCurrentAccessPointConfiguration().map_err(at("configure"))?;
        c.SetSsid(&HSTRING::from(&config.ssid)).map_err(at("configure"))?;
        c.SetPassphrase(&HSTRING::from(&config.key)).map_err(at("configure"))?;
        c.SetBand(Band(config.band)).map_err(at("configure"))?;
        self.manager.ConfigureAccessPointAsync(&c).and_then(|op| op.get()).map_err(at("configure"))
    }
    fn start(&mut self, session: Option<&Config>) -> Result<()> {
        let op = if let Some(config) = session {
            let c = SessionConfig::new().map_err(at("start"))?;
            c.SetSsid(&HSTRING::from(&config.ssid)).map_err(at("start"))?;
            c.SetPassphrase(&HSTRING::from(&config.key)).map_err(at("start"))?;
            c.SetBand(Band::FiveGigahertz).map_err(at("start"))?;
            c.SetAuthenticationKind(TetheringWiFiAuthenticationKind::Wpa2).map_err(at("start"))?;
            // Leave performance priority at Default. Never request that the
            // station be displaced to accommodate tethering.
            self.manager.StartTetheringAsync2(&c)
        } else {
            self.manager.StartTetheringAsync()
        };
        let outcome = op.and_then(|op| op.get()).and_then(|r| r.Status()).map_err(at("start"))?;
        if let Some((_, until)) = self.provision.as_mut() {
            *until = Instant::now() + SETUP;
        }
        if outcome != Status::Success {
            crate::pwarn!("phone drop: hotspot start failed (status {})", outcome.0);
        }
        match outcome {
            Status::Success => Ok(()),
            Status::AlreadyOn => Err(EXISTING),
            Status::OperationInProgress => Err(BUSY),
            Status::WiFiDeviceOff => Err("Wi-Fi is off. Turn it on to use Fast mode."),
            Status::RadioRestriction => Err(NO_BAND),
            Status::BandInterference => Err(INTERFERENCE),
            Status::NetworkLimitedConnectivity => Err(LOST),
            _ => Err("Windows couldn’t start a 5 GHz hotspot."),
        }
    }
    fn stop(&mut self) -> Result<()> {
        let status = self.manager.StopTetheringAsync().and_then(|op| op.get()).and_then(|r| r.Status()).map_err(at("stop"))?;
        if status == Status::Success {
            Ok(())
        } else {
            Err(RESTORE)
        }
    }
    fn link(&self) -> Result<Link> {
        // ICS assigns the private address after StartTetheringAsync returns,
        // and it is tentative for some seconds more. Only setup waits.
        let until = self.provision.as_ref().map_or_else(Instant::now, |p| p.1);
        let nics = match &self.provision {
            Some((rx, _)) => await_address(&self.before, until, adapters, |step| {
                // A network change cuts the wait short.
                if rx.recv_timeout(step) == Err(mpsc::RecvTimeoutError::Disconnected) {
                    std::thread::sleep(step);
                }
            }),
            None => adapters(),
        };
        if !nics.iter().any(|a| a.id == self.uplink && rank(a).is_some()) {
            crate::pwarn!("phone drop: hotspot address failed (home link gone)");
            return Err(LOST);
        }
        let (id, address) = endpoint(&nics, &self.before).inspect_err(|_| crate::pwarn!("phone drop: hotspot address failed (none ready)"))?;
        // We asked for 5 GHz; the saved configuration may not be readable.
        let configured = self.manager.GetCurrentAccessPointConfiguration().and_then(|c| c.Band()).unwrap_or(Band::FiveGigahertz);
        Ok(Link { address, band: band(channel(id), configured), joined: self.manager.ClientCount().is_ok_and(|n| n > 0), until })
    }
}

// A Wi-Fi adapter can have dozens of saved profiles with the same GUID.
// Keep the precise uplink in the encrypted marker for next-launch recovery.
fn profile_key(id: GUID, profile: &ConnectionProfile) -> Result<String> {
    let name = profile.ProfileName().map_err(at("profile"))?;
    Ok(format!("{id:?}/{name}"))
}

fn restore() -> Result<()> {
    if !recovery_path().try_exists().map_err(|_| RESTORE)? {
        return Ok(());
    }
    let data = secret::load(&recovery_path()).ok_or(RESTORE)?;
    let record: Record = serde_json::from_str(&data).map_err(|_| RESTORE)?;
    for p in NetworkInformation::GetConnectionProfiles().map_err(at("profile"))? {
        let Some(id) = profile_id(&p) else { continue };
        if profile_key(id, &p).is_ok_and(|key| key == record.profile) {
            let manager = Manager::CreateFromConnectionProfile(&p).map_err(at("profile"))?;
            return undo(&mut Radio { manager, uplink: id, before: Vec::new(), provision: None }, &record);
        }
    }
    Err(RESTORE)
}

pub(in crate::services::phonedrop) fn recover() -> Result<()> {
    initialized(restore)
}

pub(in crate::services::phonedrop) fn run(session: &Session) -> Result<()> {
    initialized(|| {
        restore()?;
        let nics = adapters();
        let (id, p) = physical_profile(&nics)?;
        match Manager::GetTetheringCapabilityFromConnectionProfile(&p).map_err(at("profile"))? {
            Capability::Enabled => (),
            Capability::DisabledBySystemCapability | Capability::DisabledByRequiredAppNotInstalled => return Err(RIGHTS),
            Capability::DisabledByHardwareLimitation => return Err(NO_BAND),
            Capability::DisabledByGroupPolicy => return Err("Mobile hotspot is blocked by policy."),
            _ => return Err("Mobile hotspot isn’t available on this link."),
        }
        let manager = Manager::CreateFromConnectionProfile(&p).map_err(at("profile"))?;
        let tx = session.tx.clone();
        let (provision, events) = mpsc::sync_channel(1);
        let _watch = NetworkWatch(
            NetworkInformation::NetworkStatusChanged(&NetworkStatusChangedEventHandler::new(move |_| {
                let _ = provision.try_send(());
                let _ = tx.send(Control::Network);
                Ok(())
            }))
            .map_err(at("profile"))?,
        );
        let mut radio =
            Radio { manager, uplink: id, before: nics.iter().map(|a| a.id).collect(), provision: Some((events, Instant::now())) };
        let random = || random_token().ok_or("Can’t make a private Wi-Fi key.");
        let config = Config { ssid: format!("Notchera-{}", &random()?[..8]), key: random()?, band: Band::FiveGigahertz.0 };
        if session.closed() {
            return Ok(());
        }
        with_hotspot(&mut radio, profile_key(id, &p)?, config, |radio, record, link| {
            let wifi = format!("WIFI:T:WPA;S:{};P:{};;", record.ours.ssid, record.ours.key);
            session.serve(link.address, Some((wifi, link.band)), Some(link.until), || {
                let current = check(radio, record)?;
                if current.address != link.address {
                    return Err(CHANGED);
                }
                Ok((current.band, current.joined))
            })
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_virtual_internet_and_ambiguous_hotspot() {
        let mut n =
            Nic { id: GUID::from_u128(1), ip: Ipv4Addr::new(192, 168, 50, 1), hardware: false, wifi: false, gateway: true, metric: 1, preferred: true };
        assert!(rank(&n).is_none());
        n.hardware = true;
        assert!(rank(&n).is_some());
        n.hardware = false;
        n.wifi = true;
        n.gateway = false;
        let nics = std::slice::from_ref(&n);
        assert_eq!(endpoint(nics, &[]), Ok((n.id, n.ip)));
        assert!(endpoint(nics, &[n.id]).is_err());
        let other = Nic { id: GUID::from_u128(2), ..n };
        assert!(endpoint(&[n, other], &[]).is_err());
    }
    #[test]
    fn waits_for_a_tentative_address_to_become_preferred() {
        let nic = |preferred| Nic {
            id: GUID::from_u128(1),
            ip: Ipv4Addr::new(192, 168, 137, 1),
            hardware: false,
            wifi: true,
            gateway: false,
            metric: 1,
            preferred,
        };
        assert!(endpoint(&[nic(false)], &[]).is_err());
        let mut reads = 0;
        let nics = await_address(&[], Instant::now() + Duration::from_secs(8), || {
            reads += 1;
            vec![nic(reads > 3)]
        }, |_| ());
        assert_eq!((reads, endpoint(&nics, &[]).map(|e| e.1)), (4, Ok(Ipv4Addr::new(192, 168, 137, 1))));
        // Past the limit it gives up.
        let nics = await_address(&[], Instant::now(), || vec![nic(false)], |_| panic!());
        assert!(endpoint(&nics, &[]).is_err());
    }
    #[test]
    fn never_promise_the_requested_band() {
        assert!(band(None, Band::FiveGigahertz).contains("unverified"));
        assert!(band(Some(6), Band::FiveGigahertz).contains("slower"));
        assert_eq!(band(Some(44), Band::Auto), "5 GHz");
    }
}

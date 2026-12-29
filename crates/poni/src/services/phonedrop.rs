//! Phone drop on Windows: picks the PC's Wi-Fi or wired address, makes the
//! session secret and the inbox folder, and runs `poni_core::phonedrop`'s
//! web server while the Shelf's phone panel is open. Unlike the other
//! services it starts on demand and stops when the panel closes.

mod accept;
mod hotspot;
mod panel;
pub use panel::{Panel, Update};
use panel::{Control, Session};

use crate::events::{AppEvent, EventSink};
use poni_core::phonedrop::{token, Config, Server};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use windows::core::GUID;
use windows::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, HANDLE, NO_ERROR};
use windows::Win32::NetworkManagement::IpHelper::{
    ConvertInterfaceLuidToGuid, GetAdaptersAddresses, GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH,
    IP_ADAPTER_UNICAST_ADDRESS_LH,
};
use windows::Win32::NetworkManagement::Ndis::{IfOperStatusUp, NET_LUID_LH};
use windows::Win32::NetworkManagement::WiFi::{
    wlan_intf_opcode_channel_number, wlan_intf_opcode_current_connection, WlanCloseHandle, WlanFreeMemory, WlanOpenHandle, WlanQueryInterface,
    WLAN_CONNECTION_ATTRIBUTES,
};
use windows::Win32::Networking::WinSock::{IpDadStatePreferred, AF_INET, SOCKADDR_IN};
use windows::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_ALG_HANDLE, BCRYPT_USE_SYSTEM_PREFERRED_RNG};

/// Tried first so the address stays the same from one session to the next;
/// any free port when it's taken.
const PORT: u16 = 53530;
/// IfType values (ipifcons.h).
const IF_TYPE_ETHERNET: u32 = 6;
const IF_TYPE_WIFI: u32 = 71;

pub struct PhoneDrop {
    server: Server,
}

impl PhoneDrop {
    /// Start serving and return the link for the QR code. `Err` holds a
    /// sentence for the island, with the kind of the failure that caused it.
    pub fn start(sink: EventSink, offer: Vec<PathBuf>, ip: Ipv4Addr, generation: u64) -> std::io::Result<(PhoneDrop, String)> {
        use std::io::{Error, ErrorKind};
        let inbox = crate::paths::phone_inbox_dir();
        std::fs::create_dir_all(&inbox).map_err(|e| Error::other(format!("Couldn't make the folder {} ({e}).", inbox.display())))?;
        let secret = random_token().ok_or_else(|| Error::other("Windows couldn't make a secret link."))?;
        let sink = Mutex::new(sink);
        let send: Arc<dyn Fn(poni_core::phonedrop::Event) + Send + Sync> = Arc::new(move |mut e| {
            // Read here, on the server's thread, not the window's.
            if let poni_core::phonedrop::Event::Done(sum) = &mut e {
                (sum.band, sum.link_mbit) = link(ip, sum.to_phone);
            }
            if let Ok(s) = sink.lock() {
                s.send(AppEvent::Phone(generation, e));
            }
        });
        let cfg = Config::new(SocketAddr::new(IpAddr::V4(ip), PORT), secret, pc_name(), inbox.clone());
        let signal = Arc::new(accept::Signal::new().map_err(|e| Error::other(format!("Can’t create a socket event ({e}).")))?);
        let first = send.clone();
        let server = match Server::start_with_signal(cfg.clone(), move |e| first(e), Some(signal.clone())) {
            Ok(s) => s,
            // No other port helps while the address itself isn't usable.
            Err(e) if e.kind() == ErrorKind::AddrNotAvailable => return Err(e),
            Err(e) => {
                crate::pinfo!("phone drop: port {PORT} unavailable ({e}), using another");
                let mut cfg = cfg;
                cfg.bind.set_port(0);
                let again = send.clone();
                Server::start_with_signal(cfg, move |e| again(e), Some(signal)).map_err(|e| Error::new(e.kind(), format!("Couldn't open a network port ({e}).")))?
            }
        };
        server.set_offer(offer);
        // Never log the link: it carries the secret.
        crate::pinfo!("phone drop: listening on {}, saving to {}", server.addr(), inbox.display());
        let url = server.url();
        Ok((PhoneDrop { server }, url))
    }

    pub fn answer(&self, id: u64, accept: bool) {
        self.server.answer(id, accept);
    }

    pub fn set_offer(&self, paths: Vec<PathBuf>) {
        self.server.set_offer(paths);
    }

    /// Seconds since a phone last asked for anything.
    pub fn idle_secs(&self) -> f64 {
        self.server.idle_secs()
    }

    /// A question is waiting or files are coming in.
    pub fn busy(&self) -> bool {
        self.server.busy()
    }

    pub fn stop(self) {
        self.server.stop();
        crate::pinfo!("phone drop: stopped");
    }
}

/// 16 bytes from the system RNG as an upper-case base32 secret.
fn random_token() -> Option<String> {
    let mut b = [0u8; 16];
    let status = unsafe { BCryptGenRandom(BCRYPT_ALG_HANDLE::default(), &mut b, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    status.is_ok().then(|| token::base32(&b))
}

/// What the page calls this PC: its device name (Settings > System > About).
pub(crate) fn pc_name() -> String {
    use windows::core::PWSTR;
    use windows::Win32::System::SystemInformation::{ComputerNameDnsHostname, GetComputerNameExW};
    let mut len: u32 = 0;
    unsafe {
        let _ = GetComputerNameExW(ComputerNameDnsHostname, PWSTR::null(), &mut len);
    }
    if len > 0 {
        let mut buf = vec![0u16; len as usize];
        if unsafe { GetComputerNameExW(ComputerNameDnsHostname, PWSTR(buf.as_mut_ptr()), &mut len) }.is_ok() {
            let name = String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())]);
            if !name.trim().is_empty() {
                return name;
            }
        }
    }
    std::env::var("COMPUTERNAME").ok().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "your PC".into())
}

/// The address a phone on the same Wi-Fi can reach: an IPv4 address of an
/// adapter that is up and has a gateway, Wi-Fi first, then Ethernet,
/// private ranges before anything else (VPN and Tailscale addresses sort
/// last). Falls back to the address Windows would use for the internet.
fn lan_ipv4() -> Option<Ipv4Addr> {
    let mut best: Option<(i32, Ipv4Addr)> = None;
    for adapter in adapter_ipv4s() {
        let ip = adapter.ip;
        let score = rank(adapter.if_type, adapter.gateway, ip);
        if score > 0 && best.is_none_or(|(s, _)| score > s) {
            best = Some((score, ip));
        }
    }
    best.map(|(_, ip)| ip).or_else(route_ipv4)
}

fn rank(if_type: u32, gateway: bool, ip: Ipv4Addr) -> i32 {
    if ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() || ip.is_broadcast() {
        return 0;
    }
    let mut s = 1;
    if ip.is_private() {
        s += 8;
    }
    if gateway {
        s += 4;
    }
    s += match if_type {
        IF_TYPE_WIFI => 2,
        IF_TYPE_ETHERNET => 1,
        _ => 0,
    };
    // 100.64.0.0/10 (carrier-grade NAT, Tailscale) isn't reachable from a phone on the Wi-Fi.
    let o = ip.octets();
    if o[0] == 100 && (64..128).contains(&o[1]) {
        s -= 6;
    }
    s.max(1)
}

pub(super) struct AdapterV4 {
    pub if_type: u32,
    pub gateway: bool,
    pub ip: Ipv4Addr,
    pub luid: windows::Win32::NetworkManagement::Ndis::NET_LUID_LH,
    pub metric: u32,
    /// The adapter's link speeds, bits per second.
    pub rx_bps: u64,
    pub tx_bps: u64,
    /// Past duplicate address detection (a tentative one can't be bound yet).
    pub preferred: bool,
}
/// Every IPv4 address of every adapter that is up.
pub(super) fn adapter_ipv4s() -> Vec<AdapterV4> {
    let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size: u32 = 16 * 1024;
    for _ in 0..4 {
        // u64 storage keeps the structures 8-byte aligned.
        let mut buf = vec![0u64; (size as usize).div_ceil(8)];
        let head = buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH;
        let r = unsafe { GetAdaptersAddresses(AF_INET.0 as u32, flags, None, Some(head), &mut size) };
        if r == ERROR_BUFFER_OVERFLOW.0 {
            continue;
        }
        if r != NO_ERROR.0 {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut p = head as *const IP_ADAPTER_ADDRESSES_LH;
        while !p.is_null() {
            // SAFETY: the list lives in `buf`, which outlives this loop.
            let a = unsafe { &*p };
            if a.OperStatus == IfOperStatusUp {
                let gateway = !a.FirstGatewayAddress.is_null();
                let mut u = a.FirstUnicastAddress as *const IP_ADAPTER_UNICAST_ADDRESS_LH;
                while !u.is_null() {
                    let ua = unsafe { &*u };
                    let sa = ua.Address.lpSockaddr;
                    if !sa.is_null() && unsafe { (*sa).sa_family } == AF_INET {
                        let sin = unsafe { &*(sa as *const SOCKADDR_IN) };
                        let raw = unsafe { sin.sin_addr.S_un.S_addr };
                        out.push(AdapterV4 { if_type: a.IfType, gateway, ip: Ipv4Addr::from(u32::from_be(raw)), luid: a.Luid, metric: a.Ipv4Metric, rx_bps: a.ReceiveLinkSpeed, tx_bps: a.TransmitLinkSpeed, preferred: ua.DadState == IpDadStatePreferred });
                    }
                    u = ua.Next as *const _;
                }
            }
            p = a.Next as *const _;
        }
        return out;
    }
    Vec::new()
}

/// The band and the link rate (Mbit/s) of the adapter that holds `ip`, as
/// far as Windows says: a Wi-Fi connection's own rate and channel, else the
/// adapter's link speed. A hotspot's adapter has no connection to ask about.
fn link(ip: Ipv4Addr, to_phone: bool) -> (Option<&'static str>, Option<u32>) {
    let Some(a) = adapter_ipv4s().into_iter().find(|a| a.ip == ip) else { return (None, None) };
    let speed = if to_phone { a.tx_bps } else { a.rx_bps };
    // Unknown is reported as 0 or all ones.
    let adapter = (speed > 0 && speed < u64::MAX).then(|| (speed / 1_000_000) as u32);
    let wifi = (a.if_type == IF_TYPE_WIFI).then(|| wifi_link(&a.luid, to_phone)).flatten();
    match wifi {
        Some((band, rate)) => (band, rate.or(adapter)),
        None => (None, adapter),
    }
}

/// The connection's channel band and rate on the Wi-Fi interface `luid`.
fn wifi_link(luid: &NET_LUID_LH, to_phone: bool) -> Option<(Option<&'static str>, Option<u32>)> {
    let mut id = GUID::zeroed();
    let mut handle = HANDLE::default();
    let mut version = 0;
    // SAFETY: out-pointers to locals; what Wlan allocates is read within its
    // size and freed; the handle is closed.
    unsafe {
        if ConvertInterfaceLuidToGuid(luid, &mut id) != NO_ERROR || WlanOpenHandle(2, None, &mut version, &mut handle) != 0 {
            return None;
        }
        let read = |opcode, need: usize, take: &dyn Fn(*const core::ffi::c_void) -> u32| {
            let (mut size, mut data) = (0, std::ptr::null_mut());
            if WlanQueryInterface(handle, &id, opcode, None, &mut size, &mut data, None) != 0 || data.is_null() {
                return None;
            }
            let value = (size as usize >= need).then(|| take(data));
            WlanFreeMemory(data);
            value
        };
        let channel = read(wlan_intf_opcode_channel_number, 4, &|p| p.cast::<u32>().read_unaligned());
        let kbps = read(wlan_intf_opcode_current_connection, std::mem::size_of::<WLAN_CONNECTION_ATTRIBUTES>(), &|p| {
            let link = p.cast::<WLAN_CONNECTION_ATTRIBUTES>().read_unaligned().wlanAssociationAttributes;
            if to_phone {
                link.ulTxRate
            } else {
                link.ulRxRate
            }
        });
        let _ = WlanCloseHandle(handle, None);
        let band = match channel {
            Some(1..=14) => Some("2.4 GHz"),
            Some(32..=177) => Some("5 GHz"),
            _ => None,
        };
        Some((band, kbps.filter(|k| *k >= 1000).map(|k| k / 1000)))
    }
}

/// The local address of a route to the internet (no packet is sent).
pub(crate) fn route_ipv4() -> Option<Ipv4Addr> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    match s.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_unspecified() && !ip.is_loopback() => Some(ip),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_the_home_wifi() {
        let wifi = rank(IF_TYPE_WIFI, true, Ipv4Addr::new(192, 168, 1, 20));
        let wired = rank(IF_TYPE_ETHERNET, true, Ipv4Addr::new(10, 0, 0, 5));
        let tailscale = rank(53, false, Ipv4Addr::new(100, 101, 102, 103));
        let hyperv = rank(IF_TYPE_ETHERNET, false, Ipv4Addr::new(172, 24, 160, 1));
        assert!(wifi > wired && wired > hyperv && hyperv > tailscale);
        assert_eq!(rank(IF_TYPE_WIFI, true, Ipv4Addr::new(169, 254, 3, 4)), 0);
        assert_eq!(rank(IF_TYPE_WIFI, true, Ipv4Addr::LOCALHOST), 0);
    }
}

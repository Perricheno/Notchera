//! The iPhone link on Windows: the sealed files, new keys, and where the
//! receiver (`poni_core::phonelink::server`) may listen: the private address
//! of a Wi-Fi or wired network that Windows has marked Private, and nowhere
//! else. It never asks a router to open anything and adds no firewall rule;
//! Windows puts up its own question the first time.

use super::secret;
use poni_core::phonedrop::token;
use poni_core::phonelink::{Readings, Saved};
use serde::{de::DeserializeOwned, Serialize};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use windows::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, NO_ERROR};
use windows::Win32::NetworkManagement::IpHelper::{GetAdaptersAddresses, GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::NetworkListManager::{INetworkListManager, NetworkListManager, NLM_NETWORK_CATEGORY_PRIVATE};
use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};
use windows::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_ALG_HANDLE, BCRYPT_USE_SYSTEM_PREFERRED_RNG};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

/// The phone's shortcut holds the address, so the port never changes.
pub const PORT: u16 = 53531;
/// IfType values (ipifcons.h): VPNs and tunnels are neither.
const IF_TYPE_ETHERNET: u32 = 6;
const IF_TYPE_WIFI: u32 = 71;

fn saved_path() -> PathBuf {
    crate::paths::cache_dir().join("iphone.bin")
}

fn readings_path() -> PathBuf {
    crate::paths::cache_dir().join("iphone-health.bin")
}

fn load<T: DeserializeOwned + Default>(path: PathBuf) -> T {
    secret::load(&path).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn save<T: Serialize>(path: PathBuf, value: &T) {
    let done = std::fs::create_dir_all(crate::paths::cache_dir()).and_then(|()| secret::save(&path, &serde_json::to_string(value)?));
    if let Err(e) = done {
        crate::pwarn!("iphone: could not save {} ({e})", path.display());
    }
}

pub fn load_saved() -> Saved {
    load(saved_path())
}

pub fn save_saved(s: &Saved) {
    save(saved_path(), s);
}

pub fn load_readings() -> Readings {
    load(readings_path())
}

/// With nothing left to keep, the file goes.
pub fn save_readings(r: &Readings) {
    if r.days.is_empty() {
        delete_readings();
        return;
    }
    save(readings_path(), r);
}

pub fn delete_readings() {
    if let Err(e) = secret::delete(&readings_path()) {
        crate::pwarn!("iphone: could not delete the readings ({e})");
    }
}

/// A new phone's key: 32 bytes from the system RNG.
pub fn new_token() -> Option<String> {
    let mut b = [0u8; 32];
    let status = unsafe { BCryptGenRandom(BCRYPT_ALG_HANDLE::default(), &mut b, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    status.is_ok().then(|| token::base32(&b))
}

/// The address to listen on. Err is a sentence for Settings.
pub fn private_address() -> Result<Ipv4Addr, &'static str> {
    let private = private_adapters().ok_or("Windows couldn't say what kind of network this is.")?;
    let found = adapters();
    let usable = |a: &&Adapter| a.ip.is_private() && a.gateway && matches!(a.if_type, IF_TYPE_WIFI | IF_TYPE_ETHERNET);
    let mine = found.iter().filter(usable).filter(|a| private.iter().any(|g| g.eq_ignore_ascii_case(&a.guid))).min_by_key(|a| a.if_type != IF_TYPE_WIFI);
    match mine {
        Some(a) => Ok(a.ip),
        None if found.iter().any(|a| usable(&a)) => Err("Windows has this network marked Public. For your home network, set it to Private: Windows Settings \u{203a} Network & internet."),
        None => Err("This PC isn't on a Wi-Fi or wired home network."),
    }
}

/// The adapters on networks marked Private, as "{GUID}".
fn private_adapters() -> Option<Vec<String>> {
    // COM is set up on the calling (window) thread.
    unsafe {
        let manager: INetworkListManager = CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL).ok()?;
        let connections = manager.GetNetworkConnections().ok()?;
        let mut out = Vec::new();
        for _ in 0..64 {
            let mut one = [None];
            let mut got = 0;
            if connections.Next(&mut one, Some(&mut got)).is_err() || got == 0 {
                break;
            }
            let Some(c) = one[0].take() else { break };
            let category = c.GetNetwork().and_then(|n| n.GetCategory());
            if let (Ok(NLM_NETWORK_CATEGORY_PRIVATE), Ok(id)) = (category, c.GetAdapterId()) {
                out.push(format!("{{{id:?}}}"));
            }
        }
        Some(out)
    }
}

struct Adapter {
    guid: String,
    if_type: u32,
    gateway: bool,
    ip: Ipv4Addr,
}

/// Every IPv4 address of every adapter that is up.
fn adapters() -> Vec<Adapter> {
    let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size: u32 = 16 * 1024;
    let mut out = Vec::new();
    for _ in 0..4 {
        // u64 storage keeps the structures 8-byte aligned.
        let mut buf = vec![0u64; (size as usize).div_ceil(8)];
        let head = buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH;
        let r = unsafe { GetAdaptersAddresses(AF_INET.0 as u32, flags, None, Some(head), &mut size) };
        if r == ERROR_BUFFER_OVERFLOW.0 {
            continue;
        }
        if r != NO_ERROR.0 {
            break;
        }
        let mut p = head as *const IP_ADAPTER_ADDRESSES_LH;
        // SAFETY: the list and its strings live in `buf`, which outlives this loop.
        while let Some(a) = unsafe { p.as_ref() } {
            if a.OperStatus == IfOperStatusUp {
                let guid = unsafe { a.AdapterName.to_string() }.unwrap_or_default();
                let mut u = a.FirstUnicastAddress;
                while let Some(ua) = unsafe { u.as_ref() } {
                    let sa = ua.Address.lpSockaddr;
                    if !sa.is_null() && unsafe { (*sa).sa_family } == AF_INET {
                        let raw = unsafe { (*(sa as *const SOCKADDR_IN)).sin_addr.S_un.S_addr };
                        out.push(Adapter { guid: guid.clone(), if_type: a.IfType, gateway: !a.FirstGatewayAddress.is_null(), ip: Ipv4Addr::from(u32::from_be(raw)) });
                    }
                    u = ua.Next;
                }
            }
            p = a.Next;
        }
        break;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_long_and_new_each_time() {
        let (a, b) = (new_token().unwrap(), new_token().unwrap());
        assert!(a.len() >= 51 && a.bytes().all(|c| c.is_ascii_alphanumeric()), "{}", a.len());
        assert_ne!(a, b);
    }
}

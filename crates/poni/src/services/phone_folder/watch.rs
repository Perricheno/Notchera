//! Windows profile and directory notifications. Arm before enumerating,
//! rearm before rescanning, and keep the baseline across lock/saver pauses.
use super::*;
use poni_core::phone_folder::{select_lan, Adapter, Endpoint};
use std::collections::HashSet;
use std::fs;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::sync::{Arc, Mutex};
use windows::core::{HSTRING, PCWSTR};
use windows::Networking::Connectivity::{NetworkInformation, NetworkStatusChangedEventHandler};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{
    FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_NOTIFY_CHANGE_FILE_NAME,
};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForMultipleObjects, INFINITE};
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};

pub fn address() -> String {
    lan().ok().flatten().map(Endpoint::address).unwrap_or_default()
}

/// Match NLM trust to the same interface as each unicast address.
/// A VPN can have an Ethernet type, private IP and even a default route,
/// so require the NDIS hardware flag too. Never fall back to a route probe.
pub(super) fn lan() -> windows::core::Result<Option<Endpoint>> {
    use windows::Win32::NetworkManagement::IpHelper::{GetIfEntry2, MIB_IF_ROW2};
    use windows::Win32::Networking::NetworkListManager::{INetworkListManager, NetworkListManager, NLM_NETWORK_CATEGORY_PRIVATE};
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
    let manager: INetworkListManager = unsafe { CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL) }?;
    let connections = unsafe { manager.GetNetworkConnections() }?;
    let mut profiles = Vec::new();
    loop {
        let mut next = [None];
        let mut count = 0;
        unsafe { connections.Next(&mut next, Some(&mut count)) }?;
        let Some(connection) = next[0].take() else { break };
        let Ok(guid) = (unsafe { connection.GetAdapterId() }) else { continue };
        let private = unsafe { connection.GetNetwork().and_then(|n| n.GetCategory()) }.ok() == Some(NLM_NETWORK_CATEGORY_PRIVATE);
        profiles.push((guid, private));
    }
    let mut candidates = Vec::new();
    for a in super::super::phonedrop::adapter_ipv4s() {
        if !matches!(a.if_type, 6 | 71) {
            continue;
        } // Ethernet / Wi-Fi
        let mut row = MIB_IF_ROW2 {
            InterfaceLuid: a.luid,
            ..Default::default()
        };
        if unsafe { GetIfEntry2(&mut row) }.is_err() {
            continue;
        }
        let mut matches = profiles.iter().filter(|(guid, _)| *guid == row.InterfaceGuid);
        let private = matches.next().is_some_and(|(_, p)| *p) && matches.all(|(_, p)| *p);
        candidates.push(Adapter {
            endpoint: Endpoint {
                index: row.InterfaceIndex,
                ip: a.ip,
            },
            physical: row.InterfaceAndOperStatusFlags._bitfield & 0x03 == 0x01, // hardware, not a filter
            gateway: a.gateway,
            metric: a.metric,
            private,
        });
    }
    Ok(select_lan(&candidates))
}
pub type Snapshot = Arc<Mutex<Option<HashSet<PathBuf>>>>;
struct Stop(HANDLE);
// A kernel event may be signalled on the UI thread and waited on by the worker.
unsafe impl Send for Stop {}
unsafe impl Sync for Stop {}
impl Drop for Stop {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
pub struct Watch(Arc<Stop>);
impl Drop for Watch {
    fn drop(&mut self) {
        unsafe {
            let _ = SetEvent(self.0 .0);
        }
    }
}

impl Watch {
    pub fn start(folder: String, g: u64, previous: Snapshot, sink: EventSink) -> Option<Self> {
        let stop = Arc::new(Stop(unsafe { CreateEventW(None, true, false, None).ok()? }));
        let worker = stop.clone();
        std::thread::Builder::new()
            .name("phone_folder-notifications".into())
            .spawn(move || {
                let init = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
                let target = sink.clone();
                let network = NetworkInformation::NetworkStatusChanged(&NetworkStatusChangedEventHandler::new(move |_| {
                    send(&target, Event::Network(g, address()));
                    Ok(())
                }));
                send(&sink, Event::Network(g, address()));
                let notify = |new: Vec<String>| {
                    if !new.is_empty() {
                        send(&sink, Event::Arrived(g, new));
                    }
                };
                if network.is_err() || listen(Path::new(&folder), &worker, &previous, notify).is_err() {
                    send(&sink, Event::Failed(g))
                }
                if let Ok(token) = network {
                    let _ = NetworkInformation::RemoveNetworkStatusChanged(token);
                }
                if init.is_ok() {
                    unsafe { RoUninitialize() }
                }
            })
            .ok()?;
        Some(Self(stop))
    }
}
fn listen(folder: &Path, stop: &Stop, previous: &Snapshot, notify: impl Fn(Vec<String>)) -> Result<(), ()> {
    let name = HSTRING::from(folder.as_os_str());
    let h = unsafe { FindFirstChangeNotificationW(PCWSTR(name.as_ptr()), false, FILE_NOTIFY_CHANGE_FILE_NAME) }.map_err(|_| ())?;
    struct Change(HANDLE);
    impl Drop for Change {
        fn drop(&mut self) {
            unsafe {
                let _ = FindCloseChangeNotification(self.0);
            }
        }
    }
    let _change = Change(h);
    loop {
        notify(arrivals(folder, previous).map_err(|_| ())?);
        let result = unsafe { WaitForMultipleObjects(&[stop.0, h], false, INFINITE) };
        if result == WAIT_OBJECT_0 {
            return Ok(());
        }
        if result.0 != WAIT_OBJECT_0.0 + 1 {
            return Err(());
        }
        unsafe { FindNextChangeNotification(h) }.map_err(|_| ())?;
    }
}

fn regular(meta: &fs::Metadata) -> bool {
    meta.is_file() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
}
fn arrivals(folder: &Path, previous: &Snapshot) -> std::io::Result<Vec<String>> {
    let mut last = previous.lock().map_err(|_| std::io::Error::other("snapshot"))?;
    let current: HashSet<_> = fs::read_dir(folder)?
        .flatten()
        .filter(|entry| entry.metadata().is_ok_and(|m| regular(&m)))
        .map(|entry| entry.path())
        .collect();
    let new = last
        .as_ref()
        .map(|old| {
            current
                .difference(old)
                .take(poni_core::shelf::MAX_SHELF_ITEMS)
                .filter_map(|p| p.to_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    *last = Some(current);
    Ok(new)
}

/// Never follow a link or overwrite a name supplied by the phone.
pub fn copy(source: &Path, folder: &Path) -> &'static str {
    let Some(name) = source.file_name() else { return "Pick a file." };
    if folder
        .ancestors()
        .any(|p| !fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0))
    {
        return "The shared folder is unavailable.";
    }
    let Ok(mut input) = fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(source)
    else {
        return "Pick a readable file.";
    };
    if !input.metadata().is_ok_and(|m| regular(&m)) {
        return "Pick a regular file.";
    }
    let mut output = match fs::File::create_new(folder.join(name)) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return "A file with this name already exists.",
        Err(_) => return "Could not create a copy.",
    };
    if std::io::copy(&mut input, &mut output).is_err() {
        return "Copy interrupted. Check the partial file.";
    }
    "Copied to the iPhone folder."
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_notifies_and_stop_wakes_the_waiter() -> std::io::Result<()> {
        use std::time::Duration;
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target")
            .join(format!("phone_folder-notify-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let watch = Watch(Arc::new(Stop(unsafe { CreateEventW(None, true, false, None).unwrap() })));
        let worker = watch.0.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let folder = dir.clone();
        let thread = std::thread::spawn(move || {
            listen(&folder, &worker, &Snapshot::default(), |paths| {
                let _ = tx.send(paths);
            })
        });
        let receive = || rx.recv_timeout(Duration::from_secs(5)).expect("change notification");
        assert!(receive().is_empty());
        let file = dir.join("from phone.txt");
        fs::write(&file, "hello")?;
        assert_eq!(receive(), [file.to_string_lossy()]);
        drop(watch);
        assert_eq!(thread.join().unwrap(), Ok(()));
        fs::remove_file(file)?;
        fs::remove_dir(dir)
    }

    #[test]
    fn initial_scan_is_quiet_and_copy_never_overwrites() -> std::io::Result<()> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target")
            .join(format!("phone_folder-shelf-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let shared = dir.join("shared");
        fs::create_dir(&shared)?;
        let source = dir.join("notes.txt");
        fs::write(&source, "original")?;
        let snapshot = Snapshot::default();
        fs::write(shared.join("existing.txt"), "already there")?;
        assert!(arrivals(&shared, &snapshot)?.is_empty());
        assert_eq!(copy(&source, &shared), "Copied to the iPhone folder.");
        let dest = shared.join("notes.txt");
        assert_eq!(arrivals(&shared, &snapshot)?, [dest.to_string_lossy()]);
        fs::write(&source, "replacement")?;
        assert_eq!(copy(&source, &shared), "A file with this name already exists.");
        assert_eq!(fs::read_to_string(&dest)?, "original");
        assert!(arrivals(&shared, &snapshot)?.is_empty());
        fs::remove_file(dest)?;
        fs::remove_file(source)?;
        fs::remove_file(shared.join("existing.txt"))?;
        fs::remove_dir(shared)?;
        fs::remove_dir(dir)
    }
}

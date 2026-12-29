//! Quick settings for the Control page: radios, sound, brightness, theme,
//! keep-awake and a few one-tap actions.
//!
//! One thread, `poni-quick`, lives only while the page is on screen
//! ([`opened`] / [`closed`]). It publishes a [`Snapshot`] the page reads
//! without waiting, takes [`Cmd`]s, and calls `events::wake_ui` when something
//! changed. Radios and volume report changes themselves; brightness, theme and
//! the network's name have no cheap notification here, so they are re-read
//! every [`TICK`] while the page is open. After a command the real state is
//! read back, never assumed.
//!
//! Keep awake is a power request, not the thread's execution state, so it holds
//! after the worker ends and Windows drops it if the app dies.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use windows::core::{implement, w, Interface, BSTR, HSTRING, PCWSTR, PWSTR, VARIANT};
use windows::Devices::Radios::{Radio, RadioAccessStatus, RadioKind, RadioState};
use windows::Foundation::{EventRegistrationToken, TypedEventHandler};
use windows::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl};
use windows::Win32::Media::Audio::{eCapture, eCommunications, eConsole, eRender, EDataFlow, ERole, IMMDeviceEnumerator, MMDeviceEnumerator, AUDIO_VOLUME_NOTIFICATION_DATA};
use windows::Win32::NetworkManagement::WiFi::{
    wlan_interface_state_connected, wlan_intf_opcode_current_connection, WlanCloseHandle, WlanEnumInterfaces, WlanFreeMemory, WlanOpenHandle, WlanQueryInterface, WLAN_CONNECTION_ATTRIBUTES,
    WLAN_INTERFACE_INFO, WLAN_INTERFACE_INFO_LIST,
};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoSetProxyBlanket, CoTaskMemFree, CoUninitialize, CLSCTX_ALL, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE};
use windows::Win32::System::Power::{PowerClearRequest, PowerCreateRequest, PowerRequestDisplayRequired, PowerRequestSystemRequired, PowerSetRequest, SetSuspendState};
use windows::Win32::System::Registry::{RegCloseKey, RegGetValueW, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_DWORD, RRF_RT_REG_DWORD};
use windows::Win32::System::Threading::{POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT, REASON_CONTEXT_0};
use windows::Win32::System::Wmi::{IWbemClassObject, IWbemLocator, IWbemServices, WbemLocator, WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_GENERIC_FLAG_TYPE};
use windows::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_D, VK_LWIN, VK_V};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, SW_SHOWNORMAL, WM_SETTINGCHANGE};

/// Re-read interval while the page is open, for what has no notification.
const TICK: Duration = Duration::from_millis(2500);
/// The network name is asked for less often: on Windows 11 the question is
/// tied to location access.
const NAME_EVERY: u32 = 4;
/// Pause after a brightness write, so a drag doesn't flood the panel driver.
const BRIGHTNESS_GAP: Duration = Duration::from_millis(90);

/// A value Windows may not have told us yet, or that this PC doesn't have.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Value<T> {
    #[default]
    Unknown,
    Absent,
    Is(T),
}

impl<T: Copy> Value<T> {
    pub fn get(self) -> Option<T> {
        match self {
            Value::Is(v) => Some(v),
            _ => None,
        }
    }
}

/// Which tile an error belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Wifi,
    Bluetooth,
    Volume,
    Mic,
    Brightness,
    Theme,
    Awake,
    Action,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Failure {
    pub control: Control,
    pub text: &'static str,
    /// Goes up with every failure, so the page can time each one.
    pub seq: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub wifi: Value<bool>,
    pub bluetooth: Value<bool>,
    /// The connected Wi-Fi network, when Windows will say.
    pub network: Option<String>,
    /// Speaker level 0..=1 and muted.
    pub volume: Value<(f32, bool)>,
    pub mic_muted: Value<bool>,
    /// Built-in display, 0..=100.
    pub brightness: Value<u8>,
    pub dark: Value<bool>,
    pub failure: Option<Failure>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cmd {
    Wifi(bool),
    Bluetooth(bool),
    Volume(f32),
    Mute(bool),
    MicMute(bool),
    Brightness(u8),
    Dark(bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Screenshot,
    Lock,
    Sleep,
    TaskManager,
    ShowDesktop,
    Settings,
    Project,
    ClipboardHistory,
    Restart,
    ShutDown,
    WifiSettings,
    BluetoothSettings,
    AirplaneMode,
    Battery,
    NightLight,
    DoNotDisturb,
}

/// The `ms-settings:` / shell address an action opens, if it opens one. Fixed
/// strings only: `shell::open` refuses these schemes, so they are opened here.
pub fn uri(a: Action) -> Option<&'static str> {
    Some(match a {
        Action::Screenshot => "ms-screenclip:",
        Action::Settings => "ms-settings:",
        Action::WifiSettings => "ms-settings:network-wifi",
        Action::BluetoothSettings => "ms-settings:bluetooth",
        Action::AirplaneMode => "ms-settings:network-airplanemode",
        Action::Battery => "ms-settings:batterysaver",
        Action::NightLight => "ms-settings:nightlight",
        Action::DoNotDisturb => "ms-settings:quiethours",
        _ => return None,
    })
}

enum Msg {
    Do(Cmd),
    /// Something reported a change.
    Changed,
    Stop,
}

static SNAPSHOT: Mutex<Option<Snapshot>> = Mutex::new(None);
static WORKER: Mutex<Option<Sender<Msg>>> = Mutex::new(None);
static AWAKE: Mutex<Option<isize>> = Mutex::new(None);
/// Only the newest worker publishes.
static GENERATION: AtomicU64 = AtomicU64::new(0);
static FAILURES: AtomicU64 = AtomicU64::new(0);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The last published state (all unknown before the first read).
pub fn snapshot() -> Snapshot {
    lock(&SNAPSHOT).clone().unwrap_or_default()
}

/// Invented readings for the self-test: no worker runs there, so they stay.
pub fn set_demo(s: Snapshot) {
    *lock(&SNAPSHOT) = Some(s);
}

/// The page is showing: start the worker (no-op if it runs).
pub fn opened() {
    let mut worker = lock(&WORKER);
    if worker.is_some() {
        return;
    }
    let (tx, rx) = mpsc::channel();
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    let own = tx.clone();
    match std::thread::Builder::new().name("poni-quick".into()).spawn(move || run(generation, rx, own)) {
        Ok(_) => *worker = Some(tx),
        Err(e) => crate::pwarn!("quick: no worker thread ({e})"),
    }
}

/// The page went away: the worker finishes what it was told and ends.
pub fn closed() {
    if let Some(tx) = lock(&WORKER).take() {
        let _ = tx.send(Msg::Stop);
    }
}

/// App exit: end the worker and let the PC sleep again.
pub fn shutdown() {
    closed();
    let _ = set_awake(false);
}

pub fn send(cmd: Cmd) {
    if let Some(tx) = lock(&WORKER).as_ref() {
        let _ = tx.send(Msg::Do(cmd));
    }
}

/// Of several queued writes to one control, only the last matters (a drag).
fn coalesce(cmds: Vec<Cmd>) -> VecDeque<Cmd> {
    let mut out: VecDeque<Cmd> = VecDeque::new();
    for c in cmds {
        out.retain(|o| std::mem::discriminant(o) != std::mem::discriminant(&c));
        out.push_back(c);
    }
    out
}

/// A slider position as a brightness percentage.
pub fn percent(f: f32) -> u8 {
    if f.is_finite() {
        (f.clamp(0.0, 1.0) * 100.0).round() as u8
    } else {
        0
    }
}

fn publish(generation: u64, f: impl FnOnce(&mut Snapshot)) {
    if GENERATION.load(Ordering::SeqCst) != generation {
        return;
    }
    let changed = {
        let mut guard = lock(&SNAPSHOT);
        let snap = guard.get_or_insert_with(Snapshot::default);
        let before = snap.clone();
        f(snap);
        *snap != before
    };
    if changed {
        crate::events::wake_ui();
    }
}

fn fail(generation: u64, control: Control, text: &'static str) {
    let seq = FAILURES.fetch_add(1, Ordering::SeqCst) + 1;
    publish(generation, |s| s.failure = Some(Failure { control, text, seq }));
}

// ---------------------------------------------------------------- the worker

fn run(generation: u64, rx: Receiver<Msg>, tx: Sender<Msg>) {
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    // A failure from an earlier visit is old news.
    publish(generation, |s| s.failure = None);
    {
        // Everything holding COM objects drops before CoUninitialize.
        let mut radios = Radios::new(&tx);
        let mut sound = Sound::new(&tx);
        let mut screen = Screen::default();
        let mut name = NetworkName::default();
        let mut tick = 0u32;
        read_all(generation, &radios, &sound, &mut screen, &mut name, true);
        let mut next = Instant::now() + TICK;
        loop {
            let first = match rx.recv_timeout(next.saturating_duration_since(Instant::now())) {
                Ok(m) => Some(m),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            };
            let mut cmds = Vec::new();
            let mut stop = false;
            for m in first.into_iter().chain(std::iter::from_fn(|| rx.try_recv().ok())) {
                match m {
                    Msg::Do(c) => cmds.push(c),
                    Msg::Changed => {}
                    Msg::Stop => stop = true,
                }
            }
            for cmd in coalesce(cmds) {
                apply(generation, cmd, &radios, &sound, &mut screen);
                if !stop && matches!(cmd, Cmd::Brightness(_)) {
                    std::thread::sleep(BRIGHTNESS_GAP);
                }
            }
            if stop {
                break;
            }
            let due = Instant::now() >= next;
            if due {
                tick = tick.wrapping_add(1);
                next = Instant::now() + TICK;
                radios.find(&tx);
                sound.rebind(&tx);
            }
            read_all(generation, &radios, &sound, &mut screen, &mut name, due && tick % NAME_EVERY == 0);
        }
    }
    if com.is_ok() {
        unsafe { CoUninitialize() };
    }
}

fn read_all(generation: u64, radios: &Radios, sound: &Sound, screen: &mut Screen, name: &mut NetworkName, ask_name: bool) {
    let (wifi, bluetooth) = (radios.read(RadioKind::WiFi), radios.read(RadioKind::Bluetooth));
    let network = name.read(wifi == Value::Is(true), ask_name);
    publish(generation, |s| {
        s.wifi = wifi;
        s.bluetooth = bluetooth;
        s.network = network;
    });
    let (volume, mic, dark) = (sound.volume(), sound.mic_muted(), read_dark());
    publish(generation, |s| {
        s.volume = volume;
        s.mic_muted = mic;
        s.dark = dark;
    });
    let brightness = screen.read();
    publish(generation, |s| s.brightness = brightness);
}

fn apply(generation: u64, cmd: Cmd, radios: &Radios, sound: &Sound, screen: &mut Screen) {
    let (control, result) = match cmd {
        Cmd::Wifi(on) => (Control::Wifi, radios.set(RadioKind::WiFi, on)),
        Cmd::Bluetooth(on) => (Control::Bluetooth, radios.set(RadioKind::Bluetooth, on)),
        Cmd::Volume(v) => (Control::Volume, sound.set_volume(v)),
        Cmd::Mute(on) => (Control::Volume, sound.set_mute(on)),
        Cmd::MicMute(on) => (Control::Mic, sound.set_mic_mute(on)),
        Cmd::Brightness(p) => (Control::Brightness, screen.set(p)),
        Cmd::Dark(on) => (Control::Theme, write_dark(on)),
    };
    if let Err(text) = result {
        crate::pwarn!("quick: {cmd:?} failed ({text})");
        fail(generation, control, text);
    }
}

// ---------------------------------------------------------------- radios

struct Radios {
    list: Vec<(Radio, Option<EventRegistrationToken>)>,
    /// Windows answered the question (an empty answer is "no radios").
    known: bool,
}

impl Radios {
    fn new(tx: &Sender<Msg>) -> Self {
        let mut r = Radios { list: Vec::new(), known: false };
        r.find(tx);
        r
    }

    /// List the radios and watch them, until one is found (adapters come and
    /// go with airplane mode and USB sticks).
    fn find(&mut self, tx: &Sender<Msg>) {
        if !self.list.is_empty() {
            return;
        }
        let Ok(found) = Radio::GetRadiosAsync().and_then(|op| op.get()) else { return };
        self.known = true;
        for radio in found {
            let tx = Mutex::new(tx.clone());
            let token = radio
                .StateChanged(&TypedEventHandler::new(move |_, _| {
                    let _ = lock(&tx).send(Msg::Changed);
                    Ok(())
                }))
                .ok();
            self.list.push((radio, token));
        }
    }

    fn of(&self, kind: RadioKind) -> impl Iterator<Item = &Radio> {
        self.list.iter().map(|(r, _)| r).filter(move |r| r.Kind().is_ok_and(|k| k == kind))
    }

    fn read(&self, kind: RadioKind) -> Value<bool> {
        if !self.known {
            return Value::Unknown;
        }
        let states: Vec<_> = self.of(kind).map(|r| r.State()).collect();
        if states.is_empty() {
            Value::Absent
        } else if states.iter().all(|s| s.is_err()) {
            Value::Unknown
        } else {
            Value::Is(states.iter().any(|s| matches!(s, Ok(s) if *s == RadioState::On)))
        }
    }

    /// Writes.
    fn set(&self, kind: RadioKind, on: bool) -> Result<(), &'static str> {
        let access = Radio::RequestAccessAsync().and_then(|op| op.get()).map_err(|_| "Couldn't ask")?;
        if access != RadioAccessStatus::Allowed {
            return Err("Not allowed");
        }
        let state = if on { RadioState::On } else { RadioState::Off };
        let mut any = false;
        for radio in self.of(kind) {
            any = true;
            let status = radio.SetStateAsync(state).and_then(|op| op.get()).map_err(|_| "Didn't switch")?;
            if status != RadioAccessStatus::Allowed {
                return Err("Not allowed");
            }
        }
        any.then_some(()).ok_or("No adapter")
    }
}

impl Drop for Radios {
    fn drop(&mut self) {
        for (radio, token) in &self.list {
            if let Some(t) = token {
                let _ = radio.RemoveStateChanged(*t);
            }
        }
    }
}

// ---------------------------------------------------------------- network name

#[derive(Default)]
struct NetworkName {
    name: Option<String>,
    was_on: bool,
    /// Windows refused: don't ask again while the page is open.
    denied: bool,
}

impl NetworkName {
    fn read(&mut self, on: bool, ask: bool) -> Option<String> {
        if !on {
            self.name = None;
        } else if (ask || !self.was_on) && !self.denied {
            match ssid() {
                Ok(n) => self.name = n,
                Err(denied) => {
                    self.denied = denied;
                    self.name = None;
                }
            }
        }
        self.was_on = on;
        self.name.clone()
    }
}

/// The connected network's name; `Err(true)` when Windows won't tell us.
fn ssid() -> Result<Option<String>, bool> {
    unsafe {
        let (mut version, mut handle) = (0u32, HANDLE::default());
        if WlanOpenHandle(2, None, &mut version, &mut handle) != 0 {
            return Err(false);
        }
        let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        let mut out = Ok(None);
        if WlanEnumInterfaces(handle, None, &mut list) == 0 && !list.is_null() {
            let count = (*list).dwNumberOfItems as usize;
            let first = std::ptr::addr_of!((*list).InterfaceInfo) as *const WLAN_INTERFACE_INFO;
            for i in 0..count {
                let info = &*first.add(i);
                if info.isState != wlan_interface_state_connected {
                    continue;
                }
                let (mut size, mut data) = (0u32, std::ptr::null_mut::<core::ffi::c_void>());
                let r = WlanQueryInterface(handle, &info.InterfaceGuid, wlan_intf_opcode_current_connection, None, &mut size, &mut data, None);
                if r == 0 && !data.is_null() && size as usize >= std::mem::size_of::<WLAN_CONNECTION_ATTRIBUTES>() {
                    let ssid = (*(data as *const WLAN_CONNECTION_ATTRIBUTES)).wlanAssociationAttributes.dot11Ssid;
                    let len = (ssid.uSSIDLength as usize).min(ssid.ucSSID.len());
                    let name = String::from_utf8_lossy(&ssid.ucSSID[..len]).into_owned();
                    out = Ok((!name.is_empty()).then_some(name));
                } else if r == ERROR_ACCESS_DENIED.0 {
                    out = Err(true);
                }
                if !data.is_null() {
                    WlanFreeMemory(data);
                }
                break;
            }
            WlanFreeMemory(list as *const core::ffi::c_void);
        }
        WlanCloseHandle(handle, None);
        out
    }
}

// ---------------------------------------------------------------- sound

#[implement(IAudioEndpointVolumeCallback)]
struct OnVolume(Mutex<Sender<Msg>>);

impl IAudioEndpointVolumeCallback_Impl for OnVolume_Impl {
    fn OnNotify(&self, _data: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> windows::core::Result<()> {
        // Only wake the worker: it reads the value itself.
        let _ = lock(&self.0).send(Msg::Changed);
        Ok(())
    }
}

/// One default endpoint, watched while bound.
struct Endpoint {
    id: String,
    volume: IAudioEndpointVolume,
    callback: IAudioEndpointVolumeCallback,
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        let _ = unsafe { self.volume.UnregisterControlChangeNotify(&self.callback) };
    }
}

struct Sound {
    devices: Option<IMMDeviceEnumerator>,
    speaker: Option<Endpoint>,
    /// The recording default, and the one calls use.
    mic: Option<Endpoint>,
    call_mic: Option<Endpoint>,
}

impl Sound {
    fn new(tx: &Sender<Msg>) -> Self {
        let devices = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok();
        let mut s = Sound { devices, speaker: None, mic: None, call_mic: None };
        s.rebind(tx);
        s
    }

    /// Follow the default devices.
    fn rebind(&mut self, tx: &Sender<Msg>) {
        let Some(devices) = self.devices.clone() else { return };
        follow(&devices, eRender, eConsole, &mut self.speaker, tx);
        follow(&devices, eCapture, eConsole, &mut self.mic, tx);
        follow(&devices, eCapture, eCommunications, &mut self.call_mic, tx);
    }

    fn volume(&self) -> Value<(f32, bool)> {
        if self.devices.is_none() {
            return Value::Unknown;
        }
        let Some(e) = &self.speaker else { return Value::Absent };
        match unsafe { (e.volume.GetMasterVolumeLevelScalar(), e.volume.GetMute()) } {
            (Ok(level), Ok(muted)) => Value::Is((level.clamp(0.0, 1.0), muted.as_bool())),
            _ => Value::Unknown,
        }
    }

    /// Muted only when every default microphone is.
    fn mic_muted(&self) -> Value<bool> {
        if self.devices.is_none() {
            return Value::Unknown;
        }
        let read: Vec<_> = self.mics().map(|e| unsafe { e.volume.GetMute() }).collect();
        if read.is_empty() {
            Value::Absent
        } else if read.iter().any(|r| r.is_err()) {
            Value::Unknown
        } else {
            Value::Is(read.iter().all(|r| matches!(r, Ok(m) if m.as_bool())))
        }
    }

    fn mics(&self) -> impl Iterator<Item = &Endpoint> {
        self.mic.iter().chain(self.call_mic.iter())
    }

    /// Writes.
    fn set_volume(&self, level: f32) -> Result<(), &'static str> {
        let e = self.speaker.as_ref().ok_or("No speaker")?;
        if !level.is_finite() {
            return Err("Bad level");
        }
        let level = level.clamp(0.0, 1.0);
        unsafe { e.volume.SetMasterVolumeLevelScalar(level, std::ptr::null()) }.map_err(|_| "Didn't change")?;
        // Dragging up from silence unmutes, as Windows' own flyout does.
        if level > 0.0 && unsafe { e.volume.GetMute() }.is_ok_and(|m| m.as_bool()) {
            self.set_mute(false)?;
        }
        Ok(())
    }

    fn set_mute(&self, on: bool) -> Result<(), &'static str> {
        let e = self.speaker.as_ref().ok_or("No speaker")?;
        unsafe { e.volume.SetMute(on, std::ptr::null()) }.map_err(|_| "Didn't change")
    }

    fn set_mic_mute(&self, on: bool) -> Result<(), &'static str> {
        if self.mic.is_none() && self.call_mic.is_none() {
            return Err("No microphone");
        }
        for e in self.mics() {
            unsafe { e.volume.SetMute(on, std::ptr::null()) }.map_err(|_| "Didn't change")?;
        }
        Ok(())
    }
}

fn follow(devices: &IMMDeviceEnumerator, flow: EDataFlow, role: ERole, slot: &mut Option<Endpoint>, tx: &Sender<Msg>) {
    let Ok(device) = (unsafe { devices.GetDefaultAudioEndpoint(flow, role) }) else {
        *slot = None;
        return;
    };
    let id = unsafe {
        match device.GetId() {
            Ok(p) => {
                let s = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0 as *const core::ffi::c_void));
                s
            }
            Err(_) => String::new(),
        }
    };
    if slot.as_ref().is_some_and(|e| e.id == id && unsafe { e.volume.GetMute() }.is_ok()) {
        return;
    }
    *slot = unsafe { device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) }.ok().and_then(|volume| {
        let callback: IAudioEndpointVolumeCallback = OnVolume(Mutex::new(tx.clone())).into();
        unsafe { volume.RegisterControlChangeNotify(&callback) }.ok()?;
        Some(Endpoint { id, volume, callback })
    });
}

// ---------------------------------------------------------------- brightness (WMI)

/// The built-in display's backlight, through `root\WMI`. External monitors and
/// desktops have no instance, which reads as [`Value::Absent`].
#[derive(Default)]
struct Screen {
    services: Option<IWbemServices>,
    /// The `__PATH` of the methods instance, found with the first write.
    methods: Option<BSTR>,
    absent: bool,
}

impl Screen {
    fn services(&mut self) -> Option<IWbemServices> {
        if self.services.is_none() {
            self.services = connect().map_err(|e| crate::pwarn!("quick: WMI unavailable ({e})")).ok();
        }
        self.services.clone()
    }

    fn read(&mut self) -> Value<u8> {
        if self.absent {
            return Value::Absent;
        }
        let Some(services) = self.services() else { return Value::Unknown };
        match first(&services, "SELECT CurrentBrightness FROM WmiMonitorBrightness WHERE Active=TRUE") {
            Ok(Some(o)) => property(&o, w!("CurrentBrightness")).and_then(|v| i32::try_from(&v).ok()).map_or(Value::Unknown, |p| Value::Is(p.clamp(0, 100) as u8)),
            // No instance, or the class isn't supported: nothing to set here.
            Ok(None) | Err(_) => {
                self.absent = true;
                Value::Absent
            }
        }
    }

    /// Writes.
    fn set(&mut self, percent: u8) -> Result<(), &'static str> {
        let services = self.services().ok_or("No WMI")?;
        if self.methods.is_none() {
            let o = first(&services, "SELECT * FROM WmiMonitorBrightnessMethods WHERE Active=TRUE").ok().flatten().ok_or("No display")?;
            self.methods = property(&o, w!("__PATH")).and_then(|v| BSTR::try_from(&v).ok());
        }
        let path = self.methods.clone().ok_or("No display")?;
        set_brightness(&services, &path, percent.min(100)).map_err(|e| {
            self.methods = None;
            crate::pwarn!("quick: WmiSetBrightness failed ({e})");
            "Didn't change"
        })
    }
}

fn connect() -> windows::core::Result<IWbemServices> {
    unsafe {
        let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
        let none = BSTR::new();
        let services = locator.ConnectServer(&BSTR::from("ROOT\\WMI"), &none, &none, &none, 0, &none, None)?;
        // RPC_C_AUTHN_WINNT (10), no authorization service.
        CoSetProxyBlanket(&services.cast::<windows::core::IUnknown>()?, 10, 0, PCWSTR::null(), RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE)?;
        CoSetProxyBlanket(&services, 10, 0, PCWSTR::null(), RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE)?;
        Ok(services)
    }
}

fn first(services: &IWbemServices, query: &str) -> windows::core::Result<Option<IWbemClassObject>> {
    unsafe {
        let rows = services.ExecQuery(&BSTR::from("WQL"), &BSTR::from(query), WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None)?;
        let mut row = [None];
        let mut got = 0u32;
        rows.Next(3000, &mut row, &mut got).ok()?;
        Ok(row[0].take())
    }
}

fn property(o: &IWbemClassObject, name: PCWSTR) -> Option<VARIANT> {
    let mut v = VARIANT::default();
    unsafe { o.Get(name, 0, &mut v, None, None) }.ok()?;
    Some(v)
}

fn set_brightness(services: &IWbemServices, path: &BSTR, percent: u8) -> windows::core::Result<()> {
    unsafe {
        let flags = WBEM_GENERIC_FLAG_TYPE(0);
        let missing = || windows::core::Error::from(windows::Win32::Foundation::E_FAIL);
        let mut class = None;
        services.GetObject(&BSTR::from("WmiMonitorBrightnessMethods"), flags, None, Some(&mut class), None)?;
        let class = class.ok_or_else(missing)?;
        let (mut input, mut output) = (None, None);
        class.GetMethod(w!("WmiSetBrightness"), 0, &mut input, &mut output)?;
        let args = input.ok_or_else(missing)?.SpawnInstance(0)?;
        // uint32 travels as VT_I4, uint8 as VT_UI1; 0 keeps the property's own type.
        args.Put(w!("Timeout"), 0, &VARIANT::from(0i32), 0)?;
        args.Put(w!("Brightness"), 0, &VARIANT::from(percent), 0)?;
        services.ExecMethod(path, &BSTR::from("WmiSetBrightness"), flags, None, &args, None, None)
    }
}

// ---------------------------------------------------------------- theme

const PERSONALIZE: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");

fn read_dark() -> Value<bool> {
    let mut value = 0u32;
    let mut size = 4u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, PERSONALIZE, w!("AppsUseLightTheme"), RRF_RT_REG_DWORD, None, Some(&mut value as *mut u32 as *mut core::ffi::c_void), Some(&mut size)) };
    if r.is_ok() {
        Value::Is(value == 0)
    } else {
        Value::Unknown
    }
}

/// Writes: both theme values, then tells every window.
fn write_dark(dark: bool) -> Result<(), &'static str> {
    unsafe {
        let mut key = HKEY::default();
        RegOpenKeyExW(HKEY_CURRENT_USER, PERSONALIZE, 0, KEY_SET_VALUE, &mut key).ok().map_err(|_| "Didn't change")?;
        let data = light_value(dark).to_le_bytes();
        let a = RegSetValueExW(key, w!("AppsUseLightTheme"), 0, REG_DWORD, Some(&data)).ok();
        let b = RegSetValueExW(key, w!("SystemUsesLightTheme"), 0, REG_DWORD, Some(&data)).ok();
        let _ = RegCloseKey(key);
        a.and(b).map_err(|_| "Didn't change")?;
        let what = w!("ImmersiveColorSet");
        SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(what.as_ptr() as isize), SMTO_ABORTIFHUNG, 200, None);
    }
    Ok(())
}

/// The DWORD both theme values take.
fn light_value(dark: bool) -> u32 {
    u32::from(!dark)
}

// ---------------------------------------------------------------- keep awake

pub fn awake() -> bool {
    lock(&AWAKE).is_some()
}

/// Keep the screen and the PC on, or stop. Quick calls, fine on any thread.
pub fn set_awake(on: bool) -> Result<(), &'static str> {
    let mut held = lock(&AWAKE);
    match (on, *held) {
        (true, None) => unsafe {
            let mut reason: Vec<u16> = "Keep awake is on in Control\0".encode_utf16().collect();
            let context = REASON_CONTEXT { Version: 0, Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING, Reason: REASON_CONTEXT_0 { SimpleReasonString: PWSTR(reason.as_mut_ptr()) } };
            let handle = PowerCreateRequest(&context).map_err(|_| "Windows refused")?;
            if PowerSetRequest(handle, PowerRequestSystemRequired).is_err() || PowerSetRequest(handle, PowerRequestDisplayRequired).is_err() {
                let _ = CloseHandle(handle);
                return Err("Windows refused");
            }
            *held = Some(handle.0 as isize);
        },
        (false, Some(raw)) => unsafe {
            let handle = HANDLE(raw as *mut core::ffi::c_void);
            let _ = PowerClearRequest(handle, PowerRequestSystemRequired);
            let _ = PowerClearRequest(handle, PowerRequestDisplayRequired);
            let _ = CloseHandle(handle);
            *held = None;
        },
        _ => {}
    }
    Ok(())
}

/// A keep-awake failure, shown on its tile like the others.
pub fn toggle_awake() {
    if let Err(text) = set_awake(!awake()) {
        fail(GENERATION.load(Ordering::SeqCst), Control::Awake, text);
    }
}

// ---------------------------------------------------------------- actions

#[link(name = "user32")]
extern "system" {
    fn LockWorkStation() -> i32;
}

fn system32(file: &str) -> String {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    format!("{root}\\System32\\{file}")
}

/// Run a one-tap action on a thread of its own (the shell may block or pump).
pub fn act(action: Action) {
    let spawned = std::thread::Builder::new().name("poni-quick-act".into()).spawn(move || {
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if let Err(text) = perform(action) {
            crate::pwarn!("quick: {action:?} failed ({text})");
            fail(GENERATION.load(Ordering::SeqCst), Control::Action, text);
        }
        if com.is_ok() {
            unsafe { CoUninitialize() };
        }
    });
    if let Err(e) = spawned {
        crate::pwarn!("quick: no thread for {action:?} ({e})");
    }
}

/// Writes: every action here changes something on screen or the PC.
fn perform(action: Action) -> Result<(), &'static str> {
    if let Some(uri) = uri(action) {
        return shell(uri);
    }
    match action {
        Action::Lock => (unsafe { LockWorkStation() } != 0).then_some(()).ok_or("Couldn't lock"),
        Action::Sleep => unsafe { SetSuspendState(false, false, false) }.as_bool().then_some(()).ok_or("Couldn't sleep"),
        Action::TaskManager => shell(&system32("Taskmgr.exe")),
        Action::Project => shell(&system32("DisplaySwitch.exe")),
        Action::ShowDesktop => win_key(VK_D),
        Action::ClipboardHistory => win_key(VK_V),
        Action::Restart => power_off("/r"),
        Action::ShutDown => power_off("/s"),
        _ => Ok(()),
    }
}

/// `shutdown.exe` with a zero delay and no `/f`: apps with unsaved work can
/// still hold it back.
fn power_off(how: &str) -> Result<(), &'static str> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let status = std::process::Command::new(system32("shutdown.exe")).args([how, "/t", "0"]).creation_flags(CREATE_NO_WINDOW).status();
    status.ok().filter(|s| s.success()).map(|_| ()).ok_or("Windows refused")
}

fn shell(target: &str) -> Result<(), &'static str> {
    let t = HSTRING::from(target);
    let r = unsafe { ShellExecuteW(HWND::default(), w!("open"), &t, None, None, SW_SHOWNORMAL) };
    ((r.0 as isize) > 32).then_some(()).ok_or("Couldn't open")
}

/// Press Win + `key`.
fn win_key(key: VIRTUAL_KEY) -> Result<(), &'static str> {
    let press = |vk: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 } } };
    let keys = [press(VK_LWIN, KEYBD_EVENT_FLAGS(0)), press(key, KEYBD_EVENT_FLAGS(0)), press(key, KEYEVENTF_KEYUP), press(VK_LWIN, KEYEVENTF_KEYUP)];
    let sent = unsafe { SendInput(&keys, std::mem::size_of::<INPUT>() as i32) };
    (sent as usize == keys.len()).then_some(()).ok_or("Couldn't press the keys")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drag_collapses_to_its_last_value() {
        let q = coalesce(vec![Cmd::Brightness(10), Cmd::Volume(0.2), Cmd::Brightness(20), Cmd::Wifi(false), Cmd::Brightness(30), Cmd::Volume(0.5)]);
        assert_eq!(q, [Cmd::Wifi(false), Cmd::Brightness(30), Cmd::Volume(0.5)]);
    }

    #[test]
    fn percent_clamps_and_rounds() {
        assert_eq!(percent(-1.0), 0);
        assert_eq!(percent(0.506), 51);
        assert_eq!(percent(7.0), 100);
        assert_eq!(percent(f32::NAN), 0);
    }

    #[test]
    fn dark_is_light_zero() {
        assert_eq!(light_value(true), 0);
        assert_eq!(light_value(false), 1);
    }

    #[test]
    fn only_fixed_addresses_open() {
        assert_eq!(uri(Action::AirplaneMode), Some("ms-settings:network-airplanemode"));
        assert_eq!(uri(Action::NightLight), Some("ms-settings:nightlight"));
        assert_eq!(uri(Action::DoNotDisturb), Some("ms-settings:quiethours"));
        for a in [Action::Lock, Action::Sleep, Action::Restart, Action::ShutDown] {
            assert_eq!(uri(a), None);
        }
    }

    /// Reads this PC, changes nothing:
    /// `cargo test -p poni quick_live -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn quick_live_read() {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok().unwrap();
        let (tx, _rx) = mpsc::channel();
        let radios = Radios::new(&tx);
        let sound = Sound::new(&tx);
        let mut screen = Screen::default();
        let wifi = radios.read(RadioKind::WiFi);
        println!("wifi {wifi:?}, bluetooth {:?}", radios.read(RadioKind::Bluetooth));
        println!("network name known: {}", NetworkName::default().read(wifi == Value::Is(true), true).is_some());
        println!("volume {:?}, mic muted {:?}", sound.volume(), sound.mic_muted());
        println!("brightness {:?}, dark {:?}", screen.read(), read_dark());
    }
}

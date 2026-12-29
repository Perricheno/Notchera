//! Dictation's microphone: WASAPI shared mode in the device's own format,
//! turned into 16 kHz mono (`poni_core::meeting::Downmix`) and handed on in
//! blocks. Open only while a [`Capture`] lives, which is only while
//! dictating; nothing is written anywhere. Also the microphones' names, for
//! the page's choice.

use poni_core::meeting::{Downmix, SampleFormat};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::JoinHandle;
use std::time::Duration;
use windows::core::{GUID, HSTRING, PCWSTR};
use windows::Win32::Devices::Properties::DEVPKEY_Device_FriendlyName;
use windows::Win32::Foundation::E_ACCESSDENIED;
use windows::Win32::Media::Audio::{
    eCapture, eConsole, IAudioCaptureClient, IAudioClient, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
    DEVICE_STATE_ACTIVE, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ};
use windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;

/// How often the device is emptied.
const POLL: Duration = Duration::from_millis(20);
const BUFFER_HNS: i64 = 5_000_000;
const OPEN_TIMEOUT: Duration = Duration::from_secs(5);

pub const BLOCKED: &str = "The microphone is blocked in Windows' privacy settings.";
pub const NONE: &str = "No microphone was found.";
pub const FAILED: &str = "The microphone couldn't be opened.";
pub const LOST: &str = "The microphone went away.";

/// An open microphone; dropping it closes the device before returning.
pub struct Capture {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Capture {
    /// Open `id` (empty or gone: the default microphone). `heard` gets each
    /// block; `Err` once, if the device goes away.
    pub fn open(id: &str, heard: impl FnMut(Result<Vec<i16>, &'static str>) + Send + 'static) -> Result<Capture, &'static str> {
        let stop = Arc::new(AtomicBool::new(false));
        let (ready_tx, ready_rx) = mpsc::channel();
        let (worker, id) = (stop.clone(), id.to_string());
        let thread = std::thread::Builder::new().name("notchera-voice-mic".into()).spawn(move || run(&id, &worker, heard, &ready_tx)).map_err(|_| FAILED)?;
        match ready_rx.recv_timeout(OPEN_TIMEOUT) {
            Ok(Ok(())) => Ok(Capture { stop, thread: Some(thread) }),
            Ok(Err(e)) => Err(e),
            Err(_) => {
                stop.store(true, Ordering::SeqCst);
                Err(FAILED)
            }
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct Device {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    downmix: Downmix,
    block: usize,
}

fn run(id: &str, stop: &AtomicBool, mut heard: impl FnMut(Result<Vec<i16>, &'static str>), ready: &mpsc::Sender<Result<(), &'static str>>) {
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    match open_device(id) {
        Err(e) => {
            let _ = ready.send(Err(e));
        }
        Ok(mut d) => {
            let _ = ready.send(Ok(()));
            while !stop.load(Ordering::SeqCst) {
                let mut pcm = Vec::new();
                if read(&mut d, &mut pcm).is_err() {
                    heard(Err(LOST));
                    break;
                }
                if !pcm.is_empty() {
                    heard(Ok(pcm));
                }
                std::thread::sleep(POLL);
            }
            unsafe {
                let _ = d.client.Stop();
            }
        }
    }
    if com.is_ok() {
        unsafe { CoUninitialize() };
    }
}

fn read(d: &mut Device, pcm: &mut Vec<i16>) -> windows::core::Result<()> {
    loop {
        if unsafe { d.capture.GetNextPacketSize() }? == 0 {
            return Ok(());
        }
        let (mut data, mut n, mut flags) = (std::ptr::null_mut::<u8>(), 0u32, 0u32);
        unsafe { d.capture.GetBuffer(&mut data, &mut n, &mut flags, None, None) }?;
        if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
            d.downmix.silence(n as usize, pcm);
        } else {
            // SAFETY: the buffer holds `n` frames of `block` bytes until released.
            let bytes = unsafe { std::slice::from_raw_parts(data, n as usize * d.block) };
            d.downmix.push(bytes, pcm);
        }
        unsafe { d.capture.ReleaseBuffer(n) }?;
    }
}

fn enumerator() -> windows::core::Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

/// Windows' "Microphone access" switches: off, shared-mode capture may hand
/// out silence instead of failing, so ask first.
fn privacy_denies() -> bool {
    use windows::core::w;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let keys = [
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\microphone"),
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\microphone\\NonPackaged"),
    ];
    keys.into_iter().any(|key| {
        let mut buf = [0u16; 16];
        let mut size = (buf.len() * 2) as u32;
        let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, key, w!("Value"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut size)) };
        r.is_ok() && String::from_utf16_lossy(&buf).trim_end_matches('\0').eq_ignore_ascii_case("Deny")
    })
}

fn open_device(id: &str) -> Result<Device, &'static str> {
    if privacy_denies() {
        return Err(BLOCKED);
    }
    let failed = |e: windows::core::Error| {
        crate::pwarn!("dictation: microphone (0x{:08X})", e.code().0 as u32);
        if e.code() == E_ACCESSDENIED {
            BLOCKED
        } else {
            FAILED
        }
    };
    unsafe {
        let devices = enumerator().map_err(failed)?;
        let chosen: Option<IMMDevice> = (!id.is_empty()).then(|| devices.GetDevice(PCWSTR(HSTRING::from(id).as_ptr())).ok()).flatten();
        let device = match chosen {
            Some(d) => d,
            None => devices.GetDefaultAudioEndpoint(eCapture, eConsole).map_err(|_| NONE)?,
        };
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None).map_err(failed)?;
        let mix = client.GetMixFormat().map_err(failed)?;
        let wf = std::ptr::read_unaligned(mix);
        let format = sample_format(mix);
        let init = client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, BUFFER_HNS, 0, mix, None);
        CoTaskMemFree(Some(mix.cast_const().cast()));
        init.map_err(failed)?;
        let (rate, channels, block) = (wf.nSamplesPerSec, wf.nChannels, wf.nBlockAlign as usize);
        let format = format.filter(|f| block == f.bytes() * channels as usize).ok_or(FAILED)?;
        let capture: IAudioCaptureClient = client.GetService().map_err(failed)?;
        client.Start().map_err(failed)?;
        Ok(Device { client, capture, downmix: Downmix::new(rate, channels, format), block })
    }
}

/// The mix format's samples, if this app reads them.
unsafe fn sample_format(f: *const WAVEFORMATEX) -> Option<SampleFormat> {
    let wf = std::ptr::read_unaligned(f);
    let tag = if wf.wFormatTag == 0xFFFE && wf.cbSize >= 22 {
        // WAVE_FORMAT_EXTENSIBLE: the old tag in the sub-format's first field.
        let sub: GUID = std::ptr::read_unaligned(f.cast::<WAVEFORMATEXTENSIBLE>()).SubFormat;
        sub.data1 as u16
    } else {
        wf.wFormatTag
    };
    match (tag, wf.wBitsPerSample) {
        (3, 32) => Some(SampleFormat::F32),
        (1, 16) => Some(SampleFormat::I16),
        (1, 24) => Some(SampleFormat::I24),
        (1, 32) => Some(SampleFormat::I32),
        _ => None,
    }
}

/// The microphones now plugged in: (Windows' id, name). Opens none of them.
/// For a worker thread (it joins COM for the call).
pub fn list() -> Vec<(String, String)> {
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let found = (|| -> windows::core::Result<Vec<(String, String)>> {
        unsafe {
            let all = enumerator()?.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)?;
            let key = PROPERTYKEY { fmtid: DEVPKEY_Device_FriendlyName.fmtid, pid: DEVPKEY_Device_FriendlyName.pid };
            let mut out = Vec::new();
            for i in 0..all.GetCount()? {
                let d = all.Item(i)?;
                let p = d.GetId()?;
                let id = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0.cast_const().cast()));
                let name = d.OpenPropertyStore(STGM_READ)?.GetValue(&key)?.to_string();
                out.push((id, name));
            }
            Ok(out)
        }
    })()
    .unwrap_or_default();
    if com.is_ok() {
        unsafe { CoUninitialize() };
    }
    found
}

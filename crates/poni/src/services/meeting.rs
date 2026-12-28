//! The Meeting recorder's recording: the default microphone and the default
//! playback device's own sound (WASAPI loopback: whatever the PC plays, so the
//! voices of a call in Meet, Zoom or Teams, with no bot joining it), each in
//! shared mode in its own format, mixed onto one 16 kHz mono track
//! (`poni_core::meeting::Mixer`) and written as one WAV file in
//! `Documents\Notchera\Meetings`. One source missing is fine (no microphone,
//! or nothing to play through); both missing is an error. When Windows'
//! default device changes mid-meeting (a headset plugged in), the recording
//! moves to the new one. Nothing leaves this PC.
//!
//! Its thread, `notchera-meeting`, exists only while recording, waking every
//! 40 ms (a 500 ms device buffer leaves room for a late wake-up).

use crate::events::{AppEvent, EventSink};
use poni_core::meeting::{peak, Downmix, Levels, Mixer, SampleFormat, WavWriter, RATE};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::core::{w, GUID, HRESULT};
use windows::Win32::Foundation::E_ACCESSDENIED;
use windows::Win32::Media::Audio::{
    eCapture, eConsole, eRender, EDataFlow, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT,
    AUDCLNT_E_DEVICE_INVALIDATED, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED};

/// How long `start` waits for the devices to open.
const OPEN_TIMEOUT: Duration = Duration::from_secs(5);
/// How often the recording checks whether Windows' default devices changed.
const DEVICE_CHECK: Duration = Duration::from_secs(2);
/// How often the recording empties its sources.
const POLL: Duration = Duration::from_millis(40);
/// How often the file's header catches up with what's in it.
const SYNC: Duration = Duration::from_secs(10);
/// The level meters: the loudest sample of the last ~100 ms, eased down.
const METER_FALL: f32 = 0.82;
const BUFFER_HNS: i64 = 5_000_000;
/// `HRESULT_FROM_WIN32(ERROR_NOT_FOUND)`: no default device.
const E_NOTFOUND: HRESULT = HRESULT(0x8007_0490_u32 as i32);
/// The mix format's tags and sub-formats (Multimedia / KernelStreaming,
/// which the `windows` crate puts behind features this app doesn't need).
const WAVE_FORMAT_PCM: u16 = 1;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;

/// Why nothing could be recorded, as the page says it.
pub const MIC_BLOCKED: &str = "The microphone is blocked in Windows' privacy settings.";
pub const NO_SOUND: &str = "No microphone and nothing playing: there is no sound to record.";
pub const FAILED: &str = "The recording couldn't be written.";
pub const TOO_LONG: &str = "Stopped at 8 hours, the longest recording.";

#[derive(Clone, Debug, PartialEq, Eq)]
enum MicError {
    Denied,
    NoDevice,
    Failed(String),
}

impl std::fmt::Display for MicError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MicError::Denied => f.write_str("microphone access is off for desktop apps"),
            MicError::NoDevice => f.write_str("no device"),
            MicError::Failed(s) => f.write_str(s),
        }
    }
}

struct Shared {
    stop: AtomicBool,
    levels: Arc<Levels>,
}

/// A recording in progress.
pub struct Recording {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<Result<(PathBuf, f64), &'static str>>>,
}

/// Which of the two sources opened.
pub struct Opened {
    pub mic: bool,
    pub pc: bool,
    pub levels: Arc<Levels>,
}

impl Recording {
    /// Record into `file` (its folder is made).
    pub fn start(file: &Path, sink: &EventSink) -> Result<(Recording, Opened), &'static str> {
        let levels = Arc::new(Levels::default());
        let shared = Arc::new(Shared { stop: AtomicBool::new(false), levels: levels.clone() });
        let (ready_tx, ready_rx) = mpsc::channel();
        let (worker, path, sink) = (shared.clone(), file.to_path_buf(), sink.clone());
        let thread = std::thread::Builder::new()
            .name("notchera-meeting".into())
            .spawn(move || capture(&path, &worker, &sink, ready_tx))
            .map_err(|_| FAILED)?;
        match ready_rx.recv_timeout(OPEN_TIMEOUT) {
            Ok(Ok((mic, pc))) => Ok((Recording { shared, thread: Some(thread) }, Opened { mic, pc, levels })),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                shared.stop.store(true, Ordering::SeqCst);
                Err(FAILED)
            }
        }
    }

    /// Stop: the file and its length in seconds.
    pub fn stop(mut self) -> Result<(PathBuf, f64), &'static str> {
        self.shared.stop.store(true, Ordering::SeqCst);
        match self.thread.take().map(JoinHandle::join) {
            Some(Ok(r)) => r,
            _ => Err(FAILED),
        }
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// One source: its device while it works, and when to look again when not.
struct Source {
    flow: EDataFlow,
    what: &'static str,
    dev: Option<Device>,
    /// The default device it opened (Windows' id), to notice a new default.
    id: Option<String>,
    pcm: Vec<i16>,
    level: f32,
}

impl Source {
    fn mic() -> Source {
        Source::new(eCapture, "meeting: microphone")
    }

    fn pc() -> Source {
        Source::new(eRender, "meeting: the PC's sound")
    }

    fn new(flow: EDataFlow, what: &'static str) -> Source {
        Source { flow, what, dev: None, id: None, pcm: Vec::with_capacity(RATE as usize / 4), level: 0.0 }
    }

    /// Not open, or Windows' default device changed (a headset plugged in, or
    /// the one it had went away): open the default again.
    fn moved(&self) -> bool {
        self.dev.is_none() || default_id(self.flow) != self.id
    }

    fn open(&mut self) -> Result<(), MicError> {
        if self.flow == eCapture && privacy_denies() {
            return Err(MicError::Denied);
        }
        let d = open_endpoint(self.flow, self.what)?;
        unsafe { d.client.Start() }.map_err(|e| mic_error("the device didn't start", &e))?;
        self.id = default_id(self.flow);
        self.dev = Some(d);
        Ok(())
    }

    fn close(&mut self) {
        if let Some(d) = self.dev.take() {
            unsafe {
                let _ = d.client.Stop();
            }
        }
    }

    /// Everything the device has, as 16 kHz mono; on a failure the device
    /// is let go (looked for again at the next device check).
    fn read(&mut self) {
        self.pcm.clear();
        let Some(d) = self.dev.as_mut() else { return };
        let r = (|| -> windows::core::Result<()> {
            loop {
                let frames = unsafe { d.capture.GetNextPacketSize() }?;
                if frames == 0 {
                    return Ok(());
                }
                let (mut data, mut n, mut flags) = (std::ptr::null_mut::<u8>(), 0u32, 0u32);
                unsafe { d.capture.GetBuffer(&mut data, &mut n, &mut flags, None, None) }?;
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                    d.downmix.silence(n as usize, &mut self.pcm);
                } else {
                    let bytes = unsafe { std::slice::from_raw_parts(data, n as usize * d.block) };
                    d.downmix.push(bytes, &mut self.pcm);
                }
                unsafe { d.capture.ReleaseBuffer(n) }?;
            }
        })();
        if let Err(e) = r {
            crate::pwarn!("meeting: {} went away (0x{:08X})", self.what, e.code().0 as u32);
            self.close();
        }
        self.level = (self.level * METER_FALL).max(peak(&self.pcm));
    }
}

/// Windows' default device of `flow` now, as its id.
fn default_id(flow: EDataFlow) -> Option<String> {
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let p = devices.GetDefaultAudioEndpoint(flow, eConsole).ok()?.GetId().ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

/// Why neither source opened, going by the microphone's reason: a blocked
/// microphone is the one the person can fix.
fn issue(mic: &Result<(), MicError>) -> &'static str {
    match mic {
        Err(MicError::Denied) => MIC_BLOCKED,
        Err(MicError::NoDevice) => NO_SOUND,
        _ => FAILED,
    }
}

/// The `notchera-meeting` thread: open both sources, say which did, then
/// record until told to stop.
fn capture(path: &Path, shared: &Shared, sink: &EventSink, ready: mpsc::Sender<Result<(bool, bool), &'static str>>) -> Result<(PathBuf, f64), &'static str> {
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let out = (|| {
        let mut mic = Source::mic();
        let mut pc = Source::pc();
        let (m, p) = (mic.open(), pc.open());
        let fail = |e: &'static str| {
            let _ = ready.send(Err(e));
            e
        };
        if let (Err(em), Err(ep)) = (&m, &p) {
            crate::pwarn!("meeting: nothing to record (microphone: {em}; the PC's sound: {ep})");
            return Err(fail(issue(&m)));
        }
        if let Err(e) = &m {
            crate::pwarn!("meeting: recording without the microphone ({e})");
        }
        let dir = path.parent().unwrap_or(Path::new("."));
        let wav = std::fs::create_dir_all(dir).and_then(|()| WavWriter::create(path));
        let mut wav = match wav {
            Ok(w) => w,
            Err(e) => {
                crate::pwarn!("meeting: no file for the recording ({e})");
                return Err(fail(FAILED));
            }
        };
        let _ = ready.send(Ok((m.is_ok(), p.is_ok())));
        let mut mixer = Mixer::default();
        let mut track: Vec<i16> = Vec::with_capacity(RATE as usize / 4);
        let t0 = Instant::now();
        let (mut checked, mut synced) = (Instant::now(), Instant::now());
        loop {
            let last = shared.stop.load(Ordering::SeqCst);
            mic.read();
            pc.read();
            mixer.push_mic(&mic.pcm);
            mixer.push_pc(&pc.pcm);
            shared.levels.set(mic.level, pc.level);
            track.clear();
            if last {
                mixer.drain(&mut track);
            } else {
                mixer.take((t0.elapsed().as_secs_f64() * RATE as f64) as u64, &mut track);
            }
            let mut wrote = wav.write(&track);
            if synced.elapsed() >= SYNC {
                synced = Instant::now();
                wrote = wrote.and_then(|()| wav.sync());
            }
            if let Err(e) = wrote {
                crate::pwarn!("meeting: can't write the recording ({e})");
                sink.send(AppEvent::MeetingEnded(FAILED));
                break;
            }
            if last {
                break;
            }
            if wav.full() {
                sink.send(AppEvent::MeetingEnded(TOO_LONG));
                break;
            }
            // A new default device (a headset plugged in), or one that went away: open the default again.
            if checked.elapsed() >= DEVICE_CHECK {
                checked = Instant::now();
                for s in [&mut mic, &mut pc] {
                    if s.moved() {
                        s.close();
                        if s.open().is_ok() {
                            crate::pinfo!("{} moved to the default device", s.what);
                        }
                    }
                }
            }
            std::thread::sleep(POLL);
        }
        mic.close();
        pc.close();
        shared.levels.set(0.0, 0.0);
        let (file, secs) = wav.finish().map_err(|_| FAILED)?;
        crate::pinfo!("meeting: recorded {secs:.0} s");
        Ok((file, secs))
    })();
    if com.is_ok() {
        unsafe { CoUninitialize() };
    }
    out
}
// ---------------------------------------------------------------- the device

/// Windows' privacy switches: "Microphone access" off, or "Let desktop apps
/// access your microphone" off. Shared-mode capture then either fails with
/// E_ACCESSDENIED or delivers silence, depending on the Windows version, so
/// ask first.
fn privacy_denies() -> bool {
    let base = w!("Software\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\microphone");
    let nonpackaged = w!("Software\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\microphone\\NonPackaged");
    [base, nonpackaged].into_iter().any(|key| consent(key).is_some_and(|v| v.eq_ignore_ascii_case("Deny")))
}

fn consent(key: windows::core::PCWSTR) -> Option<String> {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let mut buf = [0u16; 16];
    let mut size = (buf.len() * 2) as u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, key, w!("Value"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut core::ffi::c_void), Some(&mut size)) };
    if r.is_err() {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

fn mic_error(what: &str, e: &windows::core::Error) -> MicError {
    match e.code() {
        E_ACCESSDENIED => MicError::Denied,
        E_NOTFOUND | AUDCLNT_E_DEVICE_INVALIDATED => MicError::NoDevice,
        c => MicError::Failed(format!("{what} (0x{:08X})", c.0 as u32)),
    }
}

/// The open device, ready to start.
struct Device {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    downmix: Downmix,
    block: usize,
}

/// The default device of `flow`, opened in shared mode in its own format:
/// a recording device (`eCapture`), or the playback device's own sound
/// (`eRender`, WASAPI loopback: what the PC plays, a call's voices
/// included). `what` names it in the log.
fn open_endpoint(flow: EDataFlow, what: &str) -> Result<Device, MicError> {
    let loopback = flow != eCapture;
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|e| mic_error("no Core Audio", &e))?;
        let device = devices.GetDefaultAudioEndpoint(flow, eConsole).map_err(|e| mic_error(if loopback { "no playback device" } else { "no recording device" }, &e))?;
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None).map_err(|e| mic_error("can't open the microphone", &e))?;
        let mix = client.GetMixFormat().map_err(|e| mic_error("no recording format", &e))?;
        let format = sample_format(mix);
        let wf = std::ptr::read_unaligned(mix);
        let flags = if loopback { AUDCLNT_STREAMFLAGS_LOOPBACK } else { 0 };
        let init = client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, BUFFER_HNS, 0, mix, None);
        CoTaskMemFree(Some(mix as *const core::ffi::c_void));
        init.map_err(|e| mic_error("can't start the microphone", &e))?;
        let format = format.ok_or_else(|| MicError::Failed(format!("recording format {} with {} bits isn't one this app reads", { wf.wFormatTag }, { wf.wBitsPerSample })))?;
        let capture: IAudioCaptureClient = client.GetService().map_err(|e| mic_error("can't read the microphone", &e))?;
        let (rate, channels, block) = (wf.nSamplesPerSec, wf.nChannels, wf.nBlockAlign as usize);
        if block != format.bytes() * channels as usize {
            return Err(MicError::Failed(format!("recording frames of {block} bytes for {channels} channels")));
        }
        crate::pinfo!("{what} at {rate} Hz, {channels} channel(s), {format:?}");
        Ok(Device { client, capture, downmix: Downmix::new(rate, channels, format), block })
    }
}

/// The mix format's samples, if this app reads them.
unsafe fn sample_format(f: *const WAVEFORMATEX) -> Option<SampleFormat> {
    let wf = std::ptr::read_unaligned(f);
    let tag = if wf.wFormatTag == WAVE_FORMAT_EXTENSIBLE && wf.cbSize >= 22 {
        let ext = std::ptr::read_unaligned(f as *const WAVEFORMATEXTENSIBLE);
        // KSDATAFORMAT_SUBTYPE_PCM / _IEEE_FLOAT: the old tag in the GUID's first field.
        let sub: GUID = ext.SubFormat;
        sub.data1 as u16
    } else {
        wf.wFormatTag
    };
    match (tag, wf.wBitsPerSample) {
        (WAVE_FORMAT_IEEE_FLOAT, 32) => Some(SampleFormat::F32),
        (WAVE_FORMAT_PCM, 16) => Some(SampleFormat::I16),
        (WAVE_FORMAT_PCM, 24) => Some(SampleFormat::I24),
        (WAVE_FORMAT_PCM, 32) => Some(SampleFormat::I32),
        _ => None,
    }
}

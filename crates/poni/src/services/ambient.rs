//! The ambient sounds' output: `poni_core::ambient`'s mixer into WASAPI, on
//! the default device. Not a media session, so the media keys stay with the
//! radio or whatever player is on.
//!
//! The thread exists only while a sound is on. It fills a long buffer about
//! ten times a second, which keeps its cost to a few million cycles.

use crate::events::{AppEvent, EventSink};
use poni_core::ambient::{Mixer, COUNT};
use poni_core::player::PlayerEvent;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use windows::core::Result;
use windows::Win32::Media::Audio::{
    eConsole, eRender, IAudioClient, IAudioRenderClient, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, WAVEFORMATEX,
};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED};

const RATE: u32 = 48_000;
/// The device buffer (100 ns units): long, so the thread can sleep.
const BUFFER: i64 = 3_000_000;
/// How often it is topped up.
const FILL_EVERY: Duration = Duration::from_millis(100);
/// Windows doesn't move an open stream to a newly chosen default device:
/// looked at this often, while sounds play.
const DEVICE_EVERY: Duration = Duration::from_secs(2);
/// After the device was lost or none is there, try again this often.
const RETRY_EVERY: Duration = Duration::from_secs(1);

#[derive(Clone, Copy)]
enum Msg {
    Mix([f32; COUNT], f32),
    Sleep(Option<f64>),
    Quit,
}

type Slot = Arc<Mutex<Option<Sender<Msg>>>>;

fn lock(s: &Slot) -> std::sync::MutexGuard<'_, Option<Sender<Msg>>> {
    s.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct AmbientService {
    sink: EventSink,
    slot: Slot,
    thread: std::cell::Cell<Option<std::thread::JoinHandle<()>>>,
}

impl AmbientService {
    pub fn new(sink: EventSink) -> Self {
        Self { sink, slot: Slot::default(), thread: Default::default() }
    }

    /// Each sound's level (0 = off) and the master volume.
    pub fn mix(&self, levels: [f32; COUNT], master: f32) {
        self.send(Msg::Mix(levels, master), levels.iter().any(|l| *l > 0.0));
    }

    /// Seconds to the sleep timer's end.
    pub fn sleep(&self, left: Option<f64>) {
        self.send(Msg::Sleep(left), false);
    }

    fn send(&self, msg: Msg, starts: bool) {
        let mut slot = lock(&self.slot);
        if let Some(tx) = slot.as_ref() {
            let _ = tx.send(msg);
            return;
        }
        if !starts {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let _ = tx.send(msg);
        let (sink, shared) = (self.sink.clone(), self.slot.clone());
        match std::thread::Builder::new().name("poni-ambient".into()).spawn(move || run(sink, rx, shared)) {
            Ok(t) => {
                self.thread.set(Some(t));
                *slot = Some(tx);
            }
            Err(e) => pwarn!("ambient: no thread ({e})"),
        }
    }
}

impl Drop for AmbientService {
    fn drop(&mut self) {
        let told = lock(&self.slot).as_ref().is_some_and(|tx| tx.send(Msg::Quit).is_ok());
        if let Some(t) = self.thread.take().filter(|_| told) {
            let _ = t.join();
        }
    }
}

struct Stream {
    client: IAudioClient,
    render: IAudioRenderClient,
    frames: u32,
    device: String,
}

fn default_device(all: &IMMDeviceEnumerator) -> Result<(IMMDevice, String)> {
    unsafe {
        let d = all.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let id = d.GetId()?;
        let text = id.to_string().unwrap_or_default();
        CoTaskMemFree(Some(id.0 as *const _));
        Ok((d, text))
    }
}

impl Stream {
    fn open(all: &IMMDeviceEnumerator) -> Result<Self> {
        let (device, id) = default_device(all)?;
        let format = WAVEFORMATEX {
            wFormatTag: 3, // IEEE float
            nChannels: 2,
            nSamplesPerSec: RATE,
            nAvgBytesPerSec: RATE * 8,
            nBlockAlign: 8,
            wBitsPerSample: 32,
            cbSize: 0,
        };
        unsafe {
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, BUFFER, 0, &format, None)?;
            let frames = client.GetBufferSize()?;
            let render: IAudioRenderClient = client.GetService()?;
            Ok(Stream { client, render, frames, device: id })
        }
    }

    /// Top the buffer up.
    fn fill(&self, mixer: &mut Mixer) -> Result<()> {
        unsafe {
            let free = self.frames.saturating_sub(self.client.GetCurrentPadding()?);
            if free == 0 {
                return Ok(());
            }
            let p = self.render.GetBuffer(free)?;
            // SAFETY: the buffer holds `free` frames of two f32 each.
            mixer.render(std::slice::from_raw_parts_mut(p.cast::<f32>(), free as usize * 2));
            self.render.ReleaseBuffer(free, 0)
        }
    }
}

fn run(sink: EventSink, rx: Receiver<Msg>, slot: Slot) {
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    play(&sink, &rx, &slot);
    if com.is_ok() {
        unsafe { CoUninitialize() };
    }
}

fn play(sink: &EventSink, rx: &Receiver<Msg>, slot: &Slot) {
    let all: IMMDeviceEnumerator = match unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) } {
        Ok(a) => a,
        Err(e) => {
            pwarn!("ambient: no audio ({e})");
            *lock(slot) = None;
            return;
        }
    };
    let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.subsec_nanos());
    let mut mixer = Mixer::new(RATE, seed);
    let mut stream: Option<Stream> = None;
    let mut looked = Instant::now();
    let mut told = false;
    let apply = |mixer: &mut Mixer, m: Msg| match m {
        Msg::Mix(l, master) => mixer.set(&l, master),
        Msg::Sleep(left) => mixer.sleep(left),
        Msg::Quit => {}
    };
    // The first message is already waiting.
    if let Ok(m) = rx.recv() {
        apply(&mut mixer, m);
    }
    loop {
        if stream.is_none() {
            match Stream::open(&all).and_then(|s| {
                s.fill(&mut mixer)?;
                unsafe { s.client.Start()? };
                Ok(s)
            }) {
                Ok(s) => {
                    stream = Some(s);
                    told = false;
                }
                Err(e) => {
                    if !told {
                        pwarn!("ambient: the output device isn't there ({e})");
                        told = true;
                    }
                }
            }
        }
        match rx.recv_timeout(if stream.is_some() { FILL_EVERY } else { RETRY_EVERY }) {
            Ok(Msg::Quit) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(m) => apply(&mut mixer, m),
            Err(RecvTimeoutError::Timeout) => {}
        }
        if let Some(s) = &stream {
            if let Err(e) = s.fill(&mut mixer) {
                // Unplugged, or the PC slept: open it again.
                pwarn!("ambient: lost the output device ({e})");
                stream = None;
            }
        }
        if looked.elapsed() >= DEVICE_EVERY {
            looked = Instant::now();
            if stream.as_ref().is_some_and(|s| default_device(&all).is_ok_and(|(_, id)| id != s.device)) {
                stream = None;
            }
        }
        if mixer.silent() {
            // Let the buffer's tail out, then stop, unless more has come.
            std::thread::sleep(Duration::from_micros(BUFFER as u64 / 10));
            let slept = mixer.slept();
            let mut held = lock(slot);
            match rx.try_recv() {
                Ok(Msg::Quit) => break,
                Ok(m) if !slept => {
                    drop(held);
                    apply(&mut mixer, m);
                    continue;
                }
                _ => {
                    *held = None;
                    drop(held);
                    if slept {
                        sink.send(AppEvent::Player(PlayerEvent::Slept));
                    }
                    break;
                }
            }
        }
    }
    if let Some(s) = stream {
        let _ = unsafe { s.client.Stop() };
    }
}

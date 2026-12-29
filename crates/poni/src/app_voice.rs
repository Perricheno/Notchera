//! Dictation in the app: its hotkey (and Esc while it listens), starting and
//! stopping `services::voice`, what that reports, the card's and the Voice
//! page's buttons, other language packs, and the history (off unless asked,
//! and sealed like the app's other private data).

use super::*;
use crate::commands::VoiceCmd;
use crate::services::addons::file_path;
use crate::services::voice::{self, Dictation, Event, Model, Setup, Source};
use crate::services::voice_insert::Inserted;
use crate::voice_ui::{PackGet, Phase};
use poni_core::addons::{AddonFile, DICTATION};
use poni_core::voice::{next_pack, Chord, History, Mode as PressMode, CARD_S, LID_FILE, VAD_FILE};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, HOT_KEY_MODIFIERS, MOD_CONTROL, MOD_SHIFT, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT};

/// Ids on the helper window (1 to 4 are taken).
const HOTKEY_VOICE: i32 = 5;
const HOTKEY_ESC: i32 = 6;
const HOTKEY_ESC_HELD: i32 = 7;
const VK_ESC: u32 = 0x1B;
/// Shift, Ctrl, Alt, the Windows keys and their left and right twins.
const MODIFIERS: [u16; 11] = [0x10, 0x11, 0x12, 0x5B, 0x5C, 0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5];

/// What dictation's threads send the UI.
#[derive(Debug)]
pub enum VoiceReport {
    Dictation(Event),
    /// A language pack's download: its id, and where it stands.
    Pack(&'static str, PackGet),
    Mics(Vec<(String, String)>),
    /// The WAV picked, or nothing.
    File(Option<PathBuf>),
}

#[derive(Default)]
pub(super) struct VoiceApp {
    dictation: Option<Dictation>,
    /// The shortcut registered now.
    hotkey: Option<Chord>,
    /// What it was registered for: "the app picks" or the person's own.
    wanted: Option<Option<Chord>>,
    /// The Voice page was on screen at the last tick.
    page_seen: bool,
    esc: bool,
    inserted: Option<Inserted>,
    /// The pack being downloaded, and the word to drop it.
    fetching: Option<(&'static str, Arc<AtomicBool>)>,
    history_loaded: bool,
    mics_asked: bool,
    picking: bool,
}

fn model(pin: AddonFile) -> Model {
    Model { path: file_path(&DICTATION, pin.name), pin }
}

/// The file is here at its size (its hash is checked when the helper starts).
fn here(pin: &AddonFile) -> bool {
    std::fs::metadata(file_path(&DICTATION, pin.name)).is_ok_and(|m| m.len() == pin.size)
}

impl App {
    /// Match the hotkey, the helper and the page to how things stand: at
    /// start, and when the add-on or a setting changes.
    pub(super) fn voice_sync(&mut self) {
        let on = self.st.voice_on();
        if !self.st.settings.addon_on(DICTATION.id) {
            self.voice.dictation = None;
            if let Some((_, drop_it)) = self.voice.fetching.take() {
                drop_it.store(true, Ordering::SeqCst);
            }
            self.st.voice.pack = PackGet::None;
            self.voice_idle();
        }
        self.voice_register();
        if on && !self.in_selftest {
            self.st.voice.no_helper = voice::helper_path().is_none();
            let pack = self.st.settings.voice.pack();
            self.st.voice.pack_ready = [pack.file, VAD_FILE, LID_FILE].iter().all(here);
            if !self.st.voice.pack_ready && !matches!(self.st.voice.pack, PackGet::Failed(_)) {
                self.voice_fetch();
            }
            if self.st.settings.voice.history && !self.voice.history_loaded {
                self.voice.history_loaded = true;
                self.st.voice.history = crate::services::secret::load(&paths::voice_history_path()).map_or_else(History::default, |s| History::from_json(&s));
            }
        }
        self.request_frame();
    }

    /// Register the shortcut: the person's own and no other, or, while they
    /// haven't pressed one, the first of [`Chord::AUTO`] that is free. None
    /// while a new one is being pressed.
    fn voice_register(&mut self) {
        let on = self.st.voice_on() && !self.in_selftest && !self.st.voice.capturing;
        let want = on.then(|| self.st.settings.voice.chosen());
        if want == self.voice.wanted {
            return;
        }
        self.voice.wanted = want;
        if self.voice.hotkey.take().is_some() {
            unsafe {
                let _ = UnregisterHotKey(self.helper, HOTKEY_VOICE);
            }
        }
        if self.in_selftest {
            return;
        }
        self.st.voice.key = None;
        self.st.voice.key_taken = false;
        let Some(chosen) = want else { return };
        let candidates = match &chosen {
            Some(c) => std::slice::from_ref(c),
            None => &Chord::AUTO[..],
        };
        for &key in candidates {
            let mut mods = MOD_NOREPEAT;
            for (held, m) in [(key.ctrl, MOD_CONTROL), (key.alt, MOD_ALT), (key.shift, MOD_SHIFT)] {
                if held {
                    mods |= m;
                }
            }
            match unsafe { RegisterHotKey(self.helper, HOTKEY_VOICE, mods, u32::from(key.key)) } {
                Ok(()) => {
                    pinfo!("dictation: the shortcut is {}", key.label());
                    self.voice.hotkey = Some(key);
                    self.st.voice.key = Some(key);
                    return;
                }
                Err(e) => pwarn!("dictation: {} is taken ({e})", key.label()),
            }
        }
        self.st.voice.key_taken = true;
        // The page says it itself.
        if !(self.expanded && self.st.page == PageKind::Voice) {
            let title = chosen.map_or_else(|| "No shortcut is free".to_string(), |c| format!("{} is taken", c.label()));
            self.voice_notice(title, "Press another on the Voice page.");
        }
    }

    /// The Voice page's "Press a shortcut": the island takes the keyboard,
    /// and our own shortcut is let go so it can be pressed again.
    fn voice_capture(&mut self) {
        if self.st.voice.capturing || self.st.voice.busy() || self.in_selftest {
            return self.voice_capture_end();
        }
        self.st.voice.capturing = true;
        self.st.voice.capture_note = None;
        self.voice_register();
        self.focus_text();
    }

    fn voice_capture_end(&mut self) {
        if !std::mem::take(&mut self.st.voice.capturing) {
            return;
        }
        self.st.voice.capture_note = None;
        self.blur_text();
        self.voice_register();
        self.request_frame();
    }

    /// A key pressed while the page waits for a shortcut.
    pub(super) fn voice_key(&mut self, vk: u16) {
        if MODIFIERS.contains(&vk) {
            return;
        }
        let down = |k: u16| unsafe { GetKeyState(i32::from(k)) } < 0;
        let chord = Chord { ctrl: down(VK_CONTROL.0), alt: down(VK_MENU.0), shift: down(VK_SHIFT.0), win: down(VK_LWIN.0) || down(VK_RWIN.0), key: vk };
        let bare = !(chord.ctrl || chord.alt || chord.shift || chord.win);
        match vk {
            0x1B if bare => self.voice_capture_end(),
            // Backspace and Delete: leave it to the app.
            0x08 | 0x2E if bare => self.voice_choose(None),
            _ => match chord.refusal() {
                Some(why) => self.st.voice.capture_note = Some(why),
                None => self.voice_choose(Some(chord)),
            },
        }
        self.request_frame();
    }

    fn voice_choose(&mut self, shortcut: Option<Chord>) {
        self.st.settings.voice.choose(shortcut);
        self.save_settings();
        // Even the same one is tried again: the app that had it may be gone.
        self.voice.wanted = None;
        self.voice_capture_end();
        self.voice_register();
        self.voice_sync();
    }

    fn voice_notice(&mut self, title: String, subtitle: &str) {
        let now = clock::mono();
        self.st.notice = Some(Notice {
            icon: Icon::Dictation,
            color: self.st.accent,
            title,
            title_dim: String::new(),
            subtitle: subtitle.into(),
            until: now + CARD_S,
            action: Some(NoticeAction::OpenPage(PageKind::Voice)),
            inline: None,
            reveal: None,
        });
    }

    /// Esc is Poni's only while there is a dictation to cancel.
    fn voice_esc(&mut self) {
        let want = self.st.voice.busy() && !self.in_selftest;
        if want == self.voice.esc {
            return;
        }
        self.voice.esc = want;
        unsafe {
            if want {
                // Also with the hotkey's own keys still held.
                for (id, mods) in [(HOTKEY_ESC, HOT_KEY_MODIFIERS(0)), (HOTKEY_ESC_HELD, MOD_CONTROL | MOD_ALT)] {
                    if let Err(e) = RegisterHotKey(self.helper, id, mods | MOD_NOREPEAT, VK_ESC) {
                        pinfo!("dictation: Esc is taken ({e})");
                    }
                }
            } else {
                let _ = UnregisterHotKey(self.helper, HOTKEY_ESC);
                let _ = UnregisterHotKey(self.helper, HOTKEY_ESC_HELD);
            }
        }
    }

    /// WM_HOTKEY: true when it was dictation's.
    pub(super) fn voice_hotkey(&mut self, id: usize) -> bool {
        if id == HOTKEY_VOICE as usize {
            if self.st.voice.phase == Phase::Listening {
                self.voice_stop();
            } else {
                self.voice_begin(self.voice.hotkey);
            }
        } else if id == HOTKEY_ESC as usize || id == HOTKEY_ESC_HELD as usize {
            self.voice_cancel();
        } else {
            return false;
        }
        self.request_frame();
        true
    }

    fn voice_setup(&self) -> Setup {
        let v = &self.st.settings.voice;
        Setup { asr: model(v.pack().file), vad: model(VAD_FILE), lid: model(LID_FILE), lang: v.language().to_string() }
    }

    fn voice_worker(&mut self) -> &Dictation {
        let sink = self.sink.clone();
        self.voice.dictation.get_or_insert_with(|| Dictation::new(Arc::new(move |e| sink.send(AppEvent::Voice(VoiceReport::Dictation(e))))))
    }

    /// A new card: what the last one showed goes.
    fn voice_reset(&mut self, phase: Phase) {
        let v = &mut self.st.voice;
        v.phase = phase;
        v.levels = Default::default();
        v.text.clear();
        v.note.clear();
        v.since = clock::mono();
        v.length = None;
        v.progress = None;
        v.typed = false;
        v.from_file = false;
        v.on_clipboard = false;
        v.copied_at = None;
        self.voice.inserted = None;
    }

    fn voice_begin(&mut self, key: Option<Chord>) {
        if !self.st.voice_on() || self.st.voice.busy() || self.locked || self.in_selftest {
            return;
        }
        self.voice_sync();
        if self.st.voice.no_helper {
            return self.voice_failed(voice::MISSING);
        }
        if !self.st.voice.pack_ready {
            return self.voice_failed("This language pack is still downloading.");
        }
        self.voice_reset(Phase::Listening);
        let v = self.st.settings.voice.clone();
        let source = Source::Mic { id: v.mic, mode: v.mode, key: key.filter(|_| v.mode != PressMode::Tap), insert: v.insert, owner: self.hwnd.0 as isize };
        let setup = self.voice_setup();
        self.voice_worker().start(setup, source);
        self.voice_show();
    }

    /// The island closes into the card, over a full-screen app too.
    fn voice_show(&mut self) {
        if self.expanded {
            self.collapse();
        }
        self.cancel_hover();
        self.apply_fullscreen(clock::mono());
        self.voice_esc();
        self.request_frame();
    }

    fn voice_failed(&mut self, why: &str) {
        self.voice_reset(Phase::Failed);
        self.st.voice.note = why.to_string();
        self.st.voice.card_until = clock::mono() + CARD_S;
        self.voice_show();
    }

    fn voice_stop(&mut self) {
        if let Some(d) = &self.voice.dictation {
            d.stop();
        }
    }

    fn voice_cancel(&mut self) {
        if let Some(d) = &self.voice.dictation {
            d.cancel();
        }
        self.voice_idle();
    }

    /// Take the card away.
    fn voice_idle(&mut self) {
        if self.st.voice.phase == Phase::Idle {
            return;
        }
        self.voice_reset(Phase::Idle);
        self.voice_esc();
        self.apply_fullscreen(clock::mono());
        self.request_frame();
    }

    /// The PC locked or its display went off: nothing listens unseen.
    pub(super) fn voice_rest(&mut self) {
        if (self.locked || self.display_off) && self.st.voice.busy() {
            self.voice_cancel();
        }
    }

    pub(super) fn voice_command(&mut self, cmd: VoiceCmd) {
        match cmd {
            VoiceCmd::Toggle if self.st.voice.phase == Phase::Listening => self.voice_stop(),
            VoiceCmd::Toggle => self.voice_begin(None),
            VoiceCmd::Stop => self.voice_stop(),
            VoiceCmd::Cancel => self.voice_cancel(),
            VoiceCmd::Dismiss => self.voice_idle(),
            VoiceCmd::Undo => {
                if let Some(done) = self.voice.inserted.take() {
                    self.voice_worker().undo(done);
                }
            }
            VoiceCmd::Copy => {
                let text = self.st.voice.text.clone();
                self.voice_copy(&text);
            }
            VoiceCmd::CopyEntry(i) => {
                if let Some(text) = self.st.voice.history.0.get(i).map(|e| e.text.clone()) {
                    self.voice_copy(&text);
                }
            }
            VoiceCmd::Page(p) => self.st.voice.history_at = p,
            VoiceCmd::ClearHistory => self.voice_forget(),
            VoiceCmd::NextPack => {
                let v = &mut self.st.settings.voice;
                v.pack = next_pack(&v.pack).id.to_string();
                v.lang = poni_core::voice::AUTO.to_string();
                if let Some((_, drop_it)) = self.voice.fetching.take() {
                    drop_it.store(true, Ordering::SeqCst);
                }
                self.st.voice.pack = PackGet::None;
                self.voice_changed();
            }
            VoiceCmd::NextLang => {
                self.st.settings.voice.lang = self.st.settings.voice.next_language();
                self.voice_changed();
            }
            VoiceCmd::NextMic => {
                let mics = &self.st.voice.mics;
                let at = mics.iter().position(|(id, _)| *id == self.st.settings.voice.mic);
                let next = match at {
                    None => mics.first(),
                    Some(i) => mics.get(i + 1),
                };
                self.st.settings.voice.mic = next.map(|(id, _)| id.clone()).unwrap_or_default();
                self.voice_changed();
            }
            VoiceCmd::CaptureKey => self.voice_capture(),
            VoiceCmd::AutoKey => self.voice_choose(None),
            VoiceCmd::NextMode => {
                let all = PressMode::ALL;
                let at = all.iter().position(|m| *m == self.st.settings.voice.mode).unwrap_or(0);
                self.st.settings.voice.mode = all[(at + 1) % all.len()];
                self.voice_changed();
            }
            VoiceCmd::ToggleInsert => {
                self.st.settings.voice.insert = !self.st.settings.voice.insert;
                self.voice_changed();
            }
            VoiceCmd::ToggleHistory => {
                self.st.settings.voice.history = !self.st.settings.voice.history;
                if !self.st.settings.voice.history {
                    self.voice_forget();
                    self.voice.history_loaded = false;
                }
                self.voice_changed();
            }
            VoiceCmd::File => self.voice_pick_file(),
        }
        self.request_frame();
    }

    fn voice_changed(&mut self) {
        self.save_settings();
        self.voice_sync();
    }

    fn voice_copy(&mut self, text: &str) {
        if !text.is_empty() {
            services::clipboard::set_text(self.hwnd, text);
            let now = clock::mono();
            self.st.voice.copied_at = Some(now);
            if self.st.voice.phase != Phase::Idle {
                self.st.voice.card_until = now + CARD_S;
            }
        }
    }

    fn voice_forget(&mut self) {
        self.st.voice.history = History::default();
        self.st.voice.history_at = 0;
        if let Err(e) = crate::services::secret::delete(&paths::voice_history_path()) {
            pwarn!("dictation: cannot erase the history ({e})");
        }
    }

    fn voice_remember(&mut self, text: &str) {
        if !self.st.settings.voice.history {
            return;
        }
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        self.st.voice.history.add(text, at);
        self.st.voice.history_at = 0;
        if let Err(e) = crate::services::secret::save(&paths::voice_history_path(), &self.st.voice.history.to_json()) {
            pwarn!("dictation: cannot save the history ({e})");
        }
    }

    pub(super) fn on_voice(&mut self, report: VoiceReport) {
        match report {
            VoiceReport::Dictation(e) => self.on_dictation(e),
            VoiceReport::Pack(id, state) => {
                if self.voice.fetching.as_ref().is_some_and(|(f, _)| *f == id) {
                    let ended = !matches!(state, PackGet::Getting(_));
                    self.st.voice.pack = state;
                    if ended {
                        self.voice.fetching = None;
                        self.voice_sync();
                    }
                }
            }
            VoiceReport::Mics(mics) => self.st.voice.mics = mics,
            VoiceReport::File(path) => {
                self.voice.picking = false;
                let Some(path) = path else { return };
                if !self.st.voice_on() || self.st.voice.busy() || !self.st.voice.pack_ready || self.st.voice.no_helper {
                    return;
                }
                self.voice_reset(Phase::Finishing);
                self.st.voice.from_file = true;
                let setup = self.voice_setup();
                self.voice_worker().start(setup, Source::File(path));
                self.voice_show();
            }
        }
        self.request_frame();
    }

    fn on_dictation(&mut self, e: Event) {
        let now = clock::mono();
        // A report still on its way after the card went.
        let live = self.st.voice.busy();
        match e {
            Event::Listening => {}
            Event::Level(l) if live => self.st.voice.level(l),
            Event::Partial { text, progress } if live => {
                self.st.voice.text = text;
                self.st.voice.progress = progress;
            }
            Event::Finishing if live => {
                if self.st.voice.phase == Phase::Listening {
                    self.st.voice.length = Some((now - self.st.voice.since).max(0.0));
                    self.st.voice.phase = Phase::Finishing;
                    self.st.voice.levels = Default::default();
                }
            }
            Event::Done { text, typed, note, from_file } if live => {
                self.st.voice.phase = Phase::Done;
                self.st.voice.text = text.clone();
                self.st.voice.note = note.unwrap_or_default().to_string();
                self.st.voice.typed = typed.is_some();
                self.st.voice.from_file = from_file;
                self.st.voice.progress = None;
                self.st.voice.card_until = now + CARD_S;
                self.voice.inserted = typed;
                // "Type it for me" off: it waits on the clipboard.
                if typed.is_none() && note.is_none() && !from_file && !self.st.settings.voice.insert {
                    self.voice_copy(&text);
                    self.st.voice.on_clipboard = self.st.voice.copied_at.is_some();
                }
                self.voice_remember(&text);
                self.voice_esc();
            }
            Event::Failed(why) if live => {
                self.st.voice.phase = Phase::Failed;
                self.st.voice.note = why;
                self.st.voice.card_until = now + CARD_S;
                self.voice_esc();
            }
            // Only a cancel says so, and the card went when it was asked: a
            // late one mustn't take the next dictation's card.
            Event::Idle => {}
            Event::Undone(true) => self.voice_idle(),
            Event::Undone(false) if self.st.voice.phase == Phase::Done => {
                self.st.voice.typed = false;
                self.st.voice.note = "Couldn't undo: you've moved on.".to_string();
                self.st.voice.card_until = now + CARD_S;
            }
            _ => {}
        }
    }

    /// From `tick`: the card's time, and the microphones' names while the
    /// Voice page is open.
    pub(super) fn voice_tick(&mut self, now: f64) {
        if matches!(self.st.voice.phase, Phase::Done | Phase::Failed) && now >= self.st.voice.card_until {
            if self.hovering && !self.expanded {
                // Not from under the pointer.
                self.st.voice.card_until = now + 2.0;
            } else {
                self.voice_idle();
            }
        }
        let shown = self.expanded && self.st.page == PageKind::Voice && !self.in_selftest;
        // Clicked away, closed or gone to another page: nothing waits for keys.
        if self.st.voice.capturing && !self.in_selftest && !(shown && self.text_focus) {
            self.voice_capture_end();
        }
        // A taken shortcut is tried again when the page is opened.
        if shown && !self.voice.page_seen && self.st.voice.key_taken {
            self.voice.wanted = None;
            self.voice_register();
        }
        self.voice.page_seen = shown;
        if shown && !self.voice.mics_asked {
            let sink = self.sink.clone();
            let _ = std::thread::Builder::new()
                .name("notchera-voice-mics".into())
                .spawn(move || sink.send(AppEvent::Voice(VoiceReport::Mics(crate::services::voice_mic::list()))));
        }
        self.voice.mics_asked = shown;
    }

    /// Download the chosen pack (and the shared files, if missing) on the
    /// add-ons' thread, checked against the pins.
    fn voice_fetch(&mut self) {
        let pack = self.st.settings.voice.pack();
        if self.voice.fetching.as_ref().is_some_and(|(id, _)| *id == pack.id) {
            return;
        }
        let want: Vec<AddonFile> = [pack.file, VAD_FILE, LID_FILE].into_iter().filter(|f| !here(f)).collect();
        let Some(services) = self.services.as_ref() else { return };
        let (id, sink, drop_it) = (pack.id, self.sink.clone(), Arc::new(AtomicBool::new(false)));
        let dropped = drop_it.clone();
        let started = services.run_job(Box::new(move |client| {
            let report = |s| sink.send(AppEvent::Voice(VoiceReport::Pack(id, s)));
            let total: u64 = want.iter().map(|f| f.size).sum();
            let mut done = 0;
            for file in &want {
                if dropped.load(Ordering::SeqCst) {
                    return;
                }
                let Ok(client) = client else { return report(PackGet::Failed("No connection. Pick the pack again later.".into())) };
                report(PackGet::Getting(done as f32 / total.max(1) as f32));
                let mut last = std::time::Instant::now();
                let (progress, base) = (sink.clone(), done);
                let got = client.get_bytes(file.url.unwrap_or_default(), Duration::from_secs(20 * 60), file.size + 64 * 1024, move |n| {
                    if last.elapsed() >= Duration::from_millis(150) {
                        last = std::time::Instant::now();
                        progress.send(AppEvent::Voice(VoiceReport::Pack(id, PackGet::Getting((base + n) as f32 / total.max(1) as f32))));
                    }
                });
                let bytes = match got {
                    Ok((200, b)) if file.matches(&b) => b,
                    Ok((200, _)) => return report(PackGet::Failed("The download wasn't the expected file, so it was thrown away.".into())),
                    Ok((status, _)) => return report(PackGet::Failed(format!("The download failed (HTTP {status})."))),
                    Err(e) => {
                        pwarn!("dictation: pack {id}: {e}");
                        return report(PackGet::Failed("No connection. Pick the pack again later.".into()));
                    }
                };
                // Switched off meanwhile: nothing is left behind.
                if dropped.load(Ordering::SeqCst) {
                    return;
                }
                let path = file_path(&DICTATION, file.name);
                let part = path.with_extension("part");
                let saved = path
                    .parent()
                    .map_or(Ok(()), std::fs::create_dir_all)
                    .and_then(|()| std::fs::write(&part, &bytes))
                    .and_then(|()| std::fs::rename(&part, &path));
                if let Err(e) = saved {
                    let _ = std::fs::remove_file(&part);
                    pwarn!("dictation: pack {id}: {e}");
                    return report(PackGet::Failed("The pack couldn't be saved on this PC.".into()));
                }
                done += file.size;
            }
            report(PackGet::None);
        }));
        if started {
            self.voice.fetching = Some((id, drop_it));
            self.st.voice.pack = PackGet::Getting(0.0);
        }
    }

    /// Windows' own file picker, on a thread of its own (it runs a message
    /// loop, which the island's thread mustn't do inside a click).
    fn voice_pick_file(&mut self) {
        if self.voice.picking || self.st.voice.busy() || self.in_selftest {
            return;
        }
        let sink = self.sink.clone();
        let spawned = std::thread::Builder::new()
            .name("notchera-voice-file".into())
            .spawn(move || sink.send(AppEvent::Voice(VoiceReport::File(pick_wav()))));
        self.voice.picking = spawned.is_ok();
        self.collapse();
    }
}

fn pick_wav() -> Option<PathBuf> {
    use windows::core::w;
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH};
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let picked = (|| -> windows::core::Result<PathBuf> {
            let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            dialog.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("WAV audio"), pszSpec: w!("*.wav") }])?;
            dialog.SetTitle(w!("Transcribe a file"))?;
            dialog.Show(None)?;
            let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path = name.to_string().map(PathBuf::from).unwrap_or_default();
            CoTaskMemFree(Some(name.0.cast_const().cast()));
            Ok(path)
        })()
        .ok();
        if com.is_ok() {
            CoUninitialize();
        }
        picked.filter(|p| !p.as_os_str().is_empty())
    }
}

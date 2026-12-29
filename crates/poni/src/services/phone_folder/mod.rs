//! The UI never owns a password unless the user clicked Show. A single
//! request at a time, and only one sleeping notification worker while on.
mod admin;
mod launch;
pub use launch::{helper, HELPER};
mod watch;

use crate::commands::Command;
use crate::events::{AppEvent, EventSink, SendHwnd};
use crate::icons::Icon;
use crate::state::AppState;
use admin::Receipt;
use poni_core::geom::palette;
use poni_core::phone_folder::{allowed, change, only_a_receipt, Folder, Operation, State, PRIVATE, RECOVER};
use std::path::{Path, PathBuf};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
use windows::Win32::UI::Shell::FOLDERID_Profile;

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Load,
    Refresh,
    Pick,
    Default,
    Enable,
    Remove,
    Show,
    Copy,
    Send(String),
}

#[derive(Default)]
pub struct Model {
    pub choosing: bool,
    pub folder: Folder,
    pub user: String,
    pub address: String,
    pub message: &'static str,
    pub busy: bool,
    pub recovery: bool,
    pub visible: bool,
    pub revealed: Option<Password>,
}
pub struct Password(pub String);
impl Drop for Password {
    fn drop(&mut self) {
        poni_core::mail::wipe(std::mem::take(&mut self.0));
    }
}
impl Model {
    pub fn configured(&self) -> bool {
        self.recovery || !self.user.is_empty()
    }
    pub fn online(&self) -> bool {
        !self.busy && !self.recovery && !self.user.is_empty() && !self.address.is_empty()
    }
    pub fn leave(&mut self) {
        self.visible = false;
        self.revealed = None;
    }
    pub fn scene(light: bool) -> Self {
        Self {
            visible: true,
            folder: Folder {
                path: r"C:\Users\Sam\Notchera".into(),
                ..Default::default()
            },
            address: if light { String::new() } else { "smb://192.168.1.20/Notchera".into() },
            user: if light { String::new() } else { "Nch_QT7K43TVAXJ2".into() },
            message: if light { PRIVATE } else { "" },
            ..Default::default()
        }
    }
}

#[derive(Default)]
pub struct Service {
    watch: Option<watch::Watch>,
    away: bool,
    refresh: bool,
    generation: u64,
    snapshot: watch::Snapshot,
}

pub enum Event {
    Result(Action, Result<Model, &'static str>),
    Arrived(u64, Vec<String>),
    Network(u64, String),
    Failed(u64),
}
fn send(sink: &EventSink, event: Event) {
    sink.send(AppEvent::PhoneFolder(event))
}

impl Service {
    pub fn restore(&mut self, st: &mut AppState, sink: &EventSink) {
        self.away = st.power.saver;
        if admin::installed() || admin::path().is_some_and(|path| path.exists()) {
            self.run(st, sink, Action::Load);
        }
    }
    pub fn rest(&mut self, st: &mut AppState, sink: &EventSink, away: bool) {
        if self.away == away {
            return;
        }
        self.away = away;
        if away {
            self.stop();
            st.phone_folder.choosing = false;
            st.phone_folder.revealed = None;
        } else if st.phone_folder.configured() || st.phone_folder.visible {
            self.run(st, sink, Action::Refresh)
        }
    }
    fn stop(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.watch = None;
    }
    fn listen(&mut self, st: &mut AppState, sink: &EventSink) {
        if self.watch.is_some() || self.away || !st.phone_folder.configured() || st.phone_folder.recovery {
            return;
        }
        self.watch = watch::Watch::start(st.phone_folder.folder.path.clone(), self.generation, self.snapshot.clone(), sink.clone());
        if self.watch.is_none() {
            st.phone_folder.message = "Shelf notifications are unavailable."
        }
    }
    pub fn run(&mut self, st: &mut AppState, sink: &EventSink, action: Action) {
        let m = &mut st.phone_folder;
        if m.busy {
            if action == Action::Refresh {
                self.refresh = true
            }
            return;
        }
        if matches!(action, Action::Enable | Action::Pick | Action::Default) && m.configured() {
            return;
        }
        if matches!(action, Action::Show | Action::Copy | Action::Send(_)) && !m.online() {
            return;
        }
        if action == Action::Remove && !m.configured() {
            return;
        }
        if action == Action::Show && m.revealed.take().is_some() {
            return;
        }
        if action == Action::Remove {
            self.stop()
        }
        m.busy = true;
        m.message = "";
        m.revealed = None;
        let folder = m.folder.clone();
        let target = sink.clone();
        if std::thread::Builder::new()
            .name("phone_folder-action".into())
            .spawn(move || {
                let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
                let result = perform(&action, folder, target.hwnd());
                send(&target, Event::Result(action, result));
                if com.is_ok() {
                    unsafe { CoUninitialize() }
                }
            })
            .is_err()
        {
            m.busy = false;
            m.message = "Could not start the iPhone folder worker.";
            self.listen(st, sink);
        }
    }

    pub fn event(&mut self, st: &mut AppState, sink: &EventSink, event: Event) {
        let m = &mut st.phone_folder;
        match event {
            Event::Result(action, result) => {
                m.busy = false;
                match result {
                    Ok(mut next) => {
                        next.visible = m.visible;
                        if self.away || !next.visible {
                            next.revealed = None
                        }
                        if m.user != next.user {
                            self.stop();
                            self.snapshot = Default::default()
                        }
                        *m = next;
                    }
                    Err(reason) => m.message = reason,
                }
                if matches!(action, Action::Send(_)) {
                    let msg = m.message;
                    st.notify(Icon::Phone, palette::BLUE, "iPhone folder", msg, 4.0, None);
                }
                self.listen(st, sink);
                if std::mem::take(&mut self.refresh) {
                    self.run(st, sink, Action::Refresh)
                }
            }
            Event::Arrived(g, paths) if g == self.generation => {
                st.store.shelf.add_paths(&paths, st.unix);
                for path in paths {
                    st.cmd(Command::LoadThumb(path));
                }
                st.save();
            }
            Event::Network(g, address) if g == self.generation => {
                m.address = address;
                m.revealed = None;
                m.message = "";
                if m.busy {
                    self.refresh = true
                }
            }
            Event::Failed(g) if g == self.generation => {
                m.message = "Shelf notifications stopped. Check the shared folder.";
                self.stop();
            }
            _ => {}
        }
    }
}

const INVALID: &str = "Choose a local subfolder of Documents, Desktop, Downloads, Music, Pictures or Videos.";
const UNREADABLE: &str = "Cannot open this account’s protected setup record.";
fn perform(action: &Action, mut folder: Folder, hwnd: SendHwnd) -> Result<Model, &'static str> {
    let path = admin::path().ok_or(UNREADABLE)?;
    let profile = crate::paths::known_folder(&FOLDERID_Profile).ok_or(INVALID)?;
    let default = profile.join("Notchera");
    if folder.path.is_empty() || *action == Action::Default {
        folder.path = default.to_string_lossy().into_owned()
    }
    let lan = watch::lan().ok().flatten();
    let mut m = Model {
        address: lan.map(|l| l.address()).unwrap_or_default(),
        folder,
        ..Default::default()
    };
    if *action == Action::Pick {
        if let Some(selected) = pick(hwnd) {
            if !allowed(&profile.to_string_lossy(), &selected) {
                return Err(INVALID);
            }
            m.folder.path = selected;
        }
    }
    let mut exists = path.try_exists().map_err(|_| UNREADABLE)?;
    let journal = admin::journal();
    // Nothing on the machine: an unfinished setup, or one being cleaned up,
    // is only a receipt here.
    let pending = exists && Receipt::load().is_none_or(|r| r.pending);
    let look = matches!(action, Action::Load | Action::Refresh | Action::Remove);
    if look && only_a_receipt(journal, exists, pending, *action == Action::Remove) {
        crate::services::secret::delete(&path).map_err(|_| "Could not forget the unfinished setup.")?;
        exists = false;
        if *action != Action::Refresh {
            return Ok(m);
        }
    }
    let machine = admin::recovery();
    if !exists && machine.is_none() && *action != Action::Enable {
        return match action {
            Action::Refresh | Action::Default | Action::Pick => Ok(m),
            _ => Err(UNREADABLE),
        };
    }
    let mut receipt = if *action == Action::Enable {
        if exists || machine.is_some() {
            return Err("A setup already exists. Refresh first.");
        }
        if m.address.is_empty() {
            return Err(PRIVATE);
        }
        if !allowed(&profile.to_string_lossy(), &m.folder.path) {
            return Err(INVALID);
        }
        if Path::new(&m.folder.path) == default && !default.exists() {
            std::fs::create_dir(&default).map_err(|_| "Could not create the Notchera folder.")?;
        }
        Receipt::new(m.folder.clone()).ok_or("Windows could not generate a password.")?
    } else {
        let local = Receipt::load();
        match (local, machine) {
            (Some(local), Some(machine)) if local.id == machine.id && local.folder.path == machine.folder.path && admin::ready(&local.id) => local,
            (_, Some(machine)) => machine,
            (Some(mut local), None) => {
                local.pending = true;
                local
            }
            _ => return Err(UNREADABLE),
        }
    };
    m.folder = receipt.folder.clone();
    m.recovery = receipt.pending;
    if !allowed(&profile.to_string_lossy(), &m.folder.path) {
        m.recovery = true;
        m.folder.path.clear();
    }
    if matches!(action, Action::Enable | Action::Remove) {
        let op = if *action == Action::Enable {
            Operation::Enable
        } else {
            Operation::Remove
        };
        let (state, message) = change(&admin::Windows(hwnd, lan), &receipt, &receipt.id, op, lan.is_some());
        m.message = message;
        m.address = watch::address();
        if state == State::Off {
            m.recovery = false;
            return Ok(m);
        }
        m.recovery = state == State::Recover;
    }
    if m.recovery {
        if m.message.is_empty() {
            m.message = RECOVER
        }
        return Ok(m);
    }
    m.user = format!("Nch_{}", receipt.id.get(..12).ok_or(UNREADABLE)?);
    if !m.address.is_empty() {
        match action {
            Action::Show => m.revealed = Some(Password(std::mem::take(&mut receipt.password))),
            Action::Copy => {
                m.message = if super::clipboard::set_secret_text(hwnd.hwnd(), &receipt.password) {
                    "Password copied."
                } else {
                    "Clipboard unavailable."
                }
            }
            Action::Send(file) => m.message = watch::copy(Path::new(file), Path::new(&m.folder.path)),
            _ => {}
        }
    } else if matches!(action, Action::Send(_)) {
        m.message = PRIVATE
    }
    Ok(m)
}

/// Windows' own folder picker, on a thread with COM.
pub(super) fn pick(owner: SendHwnd) -> Option<String> {
    use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog, FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, SIGDN_FILESYSPATH};
    unsafe {
        let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        dlg.SetOptions(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST).ok()?;
        dlg.Show(owner.hwnd()).ok()?;
        let name = dlg.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok();
        CoTaskMemFree(Some(name.0.cast()));
        path
    }
}

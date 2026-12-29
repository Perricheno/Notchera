//! Windows' notices about folders, for the services that follow files other
//! programs write: `agent_activity` and `code_today`.

use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, BOOL, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadDirectoryChangesW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_FILE_NAME,
    FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
/// A Windows handle, closed when dropped.
pub struct Handle(pub HANDLE);
// Kernel objects: any thread may signal and wait for them.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// `p` in the form Windows takes at any length (`\\?\C:\...`): Claude Code
/// names a project's folder after its whole path, so its logs easily pass
/// the 260 characters where plain paths end, and are silently missing there.
pub fn long(p: &Path) -> PathBuf {
    // Absolute, and with backslashes only: Windows changes nothing in this form.
    let p = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let s = p.as_os_str().to_string_lossy();
    if s.starts_with(r"\\?\") || s.starts_with(r"\\.\") {
        return p;
    }
    let mut out = OsString::from(if s.starts_with(r"\\") { r"\\?\UNC\" } else { r"\\?\" });
    if s.starts_with(r"\\") {
        out.push(OsString::from_wide(&p.as_os_str().encode_wide().skip(2).collect::<Vec<_>>()));
    } else {
        out.push(&p);
    }
    out.into()
}

/// Windows' notices about one folder.
pub struct Folder {
    pub path: PathBuf,
    deep: bool,
    dir: Handle,
    /// Set once something changed.
    pub event: Handle,
    // Both are written by Windows while a request is out: they stay put.
    io: Box<OVERLAPPED>,
    names: Box<[u32]>,
}

impl Folder {
    /// `deep`: the folders in it too. `room`: bytes for the names of what
    /// changed; Windows keeps as much itself.
    pub fn open(path: &Path, deep: bool, room: usize) -> Option<Self> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let dir = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                FILE_LIST_DIRECTORY.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                None,
            )
        };
        let dir = Handle(dir.ok()?);
        let event = Handle(unsafe { CreateEventW(None, true, false, None).ok()? });
        let io = Box::new(OVERLAPPED { hEvent: event.0, ..Default::default() });
        let mut f = Self { path: path.to_path_buf(), deep, dir, event, io, names: vec![0u32; room / 4].into_boxed_slice() };
        f.arm().then_some(f)
    }

    /// Ask for the next notice. What changes meanwhile isn't lost.
    pub fn arm(&mut self) -> bool {
        let what = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE;
        unsafe { ReadDirectoryChangesW(self.dir.0, self.names.as_mut_ptr().cast(), self.names.len() as u32 * 4, BOOL::from(self.deep), what, None, Some(&mut *self.io), None) }.is_ok()
    }

    /// The files that changed, `Err(false)` when there were too many to name
    /// and `Err(true)` when the folder is gone.
    pub fn changed(&mut self) -> Result<Vec<PathBuf>, bool> {
        let got = self.take();
        if got != Err(true) && !self.arm() {
            return Err(true);
        }
        got
    }

    /// [`changed`](Self::changed), without asking for the next notice yet.
    pub fn take(&mut self) -> Result<Vec<PathBuf>, bool> {
        Ok(self.read()?.into_iter().map(|c| c.1).collect())
    }

    /// Something changed since the last look.
    pub fn told(&self) -> bool {
        unsafe { WaitForSingleObject(self.event.0, 0) == WAIT_OBJECT_0 }
    }

    /// [`changed`](Self::changed), each with what happened to it
    /// (`FILE_ACTION_ADDED` and so on), in order.
    pub fn changes(&mut self) -> Result<Vec<(u32, PathBuf)>, bool> {
        let got = self.read();
        if got != Err(true) && !self.arm() {
            return Err(true);
        }
        got
    }

    fn read(&mut self) -> Result<Vec<(u32, PathBuf)>, bool> {
        let mut bytes = 0;
        let got = unsafe { GetOverlappedResult(self.dir.0, &*self.io, &mut bytes, false) };
        let mut out = Vec::new();
        if got.is_ok() {
            // FILE_NOTIFY_INFORMATION: next entry's offset, action, the
            // name's length in bytes, the name.
            // (The last name can end halfway through a word.)
            let words = &self.names[..(bytes as usize).div_ceil(4).min(self.names.len())];
            let mut at = 0;
            while let Some(&[next, action, len]) = words.get(at..at + 3) {
                let name = words[at + 3..].iter().flat_map(|w| [*w as u16, (*w >> 16) as u16]).take(len as usize / 2).collect::<Vec<_>>();
                out.push((action, self.path.join(OsString::from_wide(&name))));
                if next == 0 {
                    break;
                }
                at += next as usize / 4;
            }
        }
        if got.is_err() {
            return Err(true);
        }
        if out.is_empty() {
            return Err(false);
        }
        Ok(out)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        // Windows must be done with the buffer before it is freed.
        unsafe {
            if CancelIoEx(self.dir.0, Some(&*self.io)).is_ok() {
                let mut n = 0;
                let _ = GetOverlappedResult(self.dir.0, &*self.io, &mut n, true);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_path_becomes_a_long_one() {
        assert_eq!(long(Path::new(r"C:\Users\x/.claude")), Path::new(r"\\?\C:\Users\x\.claude"));
        assert_eq!(long(Path::new(r"\\server\share\a")), Path::new(r"\\?\UNC\server\share\a"));
        assert_eq!(long(Path::new(r"\\?\C:\a")), Path::new(r"\\?\C:\a"));
    }

    #[test]
    fn a_changed_files_name_arrives_whole_whatever_its_length() {
        let dir = long(&std::env::temp_dir().join(format!("notchera-names-{}", std::process::id())));
        std::fs::create_dir_all(&dir).unwrap();
        let mut f = Folder::open(&dir, true, 4096).unwrap();
        for name in ["a.jsonl", "ab.jsonl", "abc.jsonl", "abcd.jsonl"] {
            std::fs::write(dir.join(name), "x").unwrap();
            assert_eq!(unsafe { WaitForSingleObject(f.event.0, 5000) }, WAIT_OBJECT_0);
            // Every notice of this file, the late ones too.
            while unsafe { WaitForSingleObject(f.event.0, 200) } == WAIT_OBJECT_0 {
                let got = f.changed().unwrap();
                assert!(got.iter().all(|p| *p == dir.join(name)), "{name}: {got:?}");
            }
        }
        drop(f);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

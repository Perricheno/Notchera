//! The only elevation boundary. A fixed, embedded Windows PowerShell program
//! with a two-verb protocol. No script on a writable path, no owner-supplied
//! arguments, and no credentials in a process command line or output.
use super::*;
use poni_core::phone_folder::{Admin, Journal, Operation, Outcome, PRIVATE};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
use windows::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_ALG_HANDLE, BCRYPT_USE_SYSTEM_PREFERRED_RNG};
use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Receipt {
    pub id: String,
    pub folder: Folder,
    pub password: String,
    pub pending: bool,
}
impl Drop for Receipt {
    fn drop(&mut self) {
        poni_core::mail::wipe(std::mem::take(&mut self.password));
    }
}

pub(super) fn path() -> Option<PathBuf> {
    crate::paths::known_folder(&windows::Win32::UI::Shell::FOLDERID_LocalAppData).map(|p| p.join("Notchera").join("phone-folder.bin"))
}

// The machine journal survives a lost DPAPI key or cleared app cache.
// Only its original owner may request cleanup. Never trust its path for
// privileged work here: the helper rechecks ownership and pins the path.
fn field(key: PCWSTR) -> Option<String> {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    let mut buf = [0u16; 260];
    let mut bytes = std::mem::size_of_val(&buf) as u32;
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SOFTWARE\Notchera.PhoneFolder"),
            key,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
        .ok()
        .ok()?;
    }
    String::from_utf16(&buf[..buf.iter().position(|&c| c == 0)?]).ok()
}

pub(super) fn installed() -> bool {
    field(w!("Id")).is_some()
}

/// Whether the machine journal is there at all. One that can't be told is.
pub(super) fn journal() -> bool {
    use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
    use windows::Win32::System::Registry::{RegCloseKey, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_WOW64_64KEY};
    let mut key = HKEY::default();
    let opened = unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, w!(r"SOFTWARE\Notchera.PhoneFolder"), 0, KEY_QUERY_VALUE | KEY_WOW64_64KEY, &mut key) };
    if opened.is_ok() {
        unsafe {
            let _ = RegCloseKey(key);
        }
    }
    opened != ERROR_FILE_NOT_FOUND
}

/// What the helper's exit code means (admin.ps1 gives each stage its own).
/// `journal`: whether the machine journal is there afterwards; without it
/// nothing was created, whatever went wrong.
pub(super) fn outcome(op: Operation, code: u32, journal: bool) -> Outcome {
    let why = match code {
        0 => return Outcome::Success,
        10 => PRIVATE,
        11 => "Requires Windows SMB2/3 with SMB1 off and guest mapping disabled.",
        12 => "Other shares or firewall settings prevent private sharing.",
        13 => "Choose a local NTFS folder without links or protected paths.",
        14 => "A share, account or setup already exists. Nothing replaced.",
        15 => "Windows refused setup. All changes rolled back.",
        16 => "Approve with this Windows account. Check the protected settings.",
        20 => "Failed loading Windows modules. Nothing was changed.",
        21 => "Another setup is still running. Nothing was changed.",
        22 => "Failed preparing the helper. Nothing was changed.",
        _ if op == Operation::Enable && !journal => "Setup could not start. Nothing was changed.",
        _ => return Outcome::Incomplete,
    };
    Outcome::Refused(why)
}

pub(super) fn recovery() -> Option<Receipt> {
    if field(w!("Owner"))? != super::super::frames::account_sid_string()? {
        return None;
    }
    Some(Receipt {
        id: field(w!("Id"))?,
        folder: Folder {
            path: field(w!("Path")).unwrap_or_default(),
            ..Default::default()
        },
        password: String::new(),
        pending: true,
    })
}

pub(super) fn ready(id: &str) -> bool {
    field(w!("Ready")).as_deref() == Some(id)
}

pub(super) fn random() -> Option<String> {
    let mut bytes = [0u8; 16];
    unsafe { BCryptGenRandom(BCRYPT_ALG_HANDLE::default(), &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }
        .ok()
        .ok()?;
    Some(poni_core::phonedrop::token::base32(&bytes))
}

impl Receipt {
    pub fn new(folder: Folder) -> Option<Self> {
        Some(Self {
            id: random()?,
            folder,
            password: format!("Aa7!{}", random()?),
            pending: true,
        })
    }
    pub fn load() -> Option<Self> {
        let json = crate::services::secret::load(&path()?)?;
        let result = serde_json::from_str(&json).ok();
        poni_core::mail::wipe(json);
        result
    }
}
impl Journal for Receipt {
    fn save(&self, pending: bool) -> bool {
        let Some(path) = path() else { return false };
        let Ok(json) = serde_json::to_string(&Receipt {
            pending,
            id: self.id.clone(),
            folder: self.folder.clone(),
            password: self.password.clone(),
        }) else {
            return false;
        };
        let saved = crate::services::secret::save(&path, &json).is_ok();
        poni_core::mail::wipe(json);
        saved
    }
    fn forget(&self) -> bool {
        path().is_some_and(|p| crate::services::secret::delete(&p).is_ok())
    }
}

pub(super) struct Windows(pub SendHwnd, pub Option<poni_core::phone_folder::Endpoint>);

impl Admin for Windows {
    fn apply(&self, op: Operation, id: &str) -> Outcome {
        let Some(args) = launch::arguments(op, id, self.1) else {
            return Outcome::Incomplete;
        };
        if let Err(reason) = launch::loader_policy() {
            return Outcome::Refused(reason);
        }
        let Some(sys) = launch::system_dir() else {
            return Outcome::Refused("Windows PowerShell is unavailable.");
        };
        let Some((image, _pins)) = launch::pin_image() else {
            return Outcome::Refused("Cannot verify the Notchera program location.");
        };
        let dir = HSTRING::from(sys.as_os_str());
        let exe = HSTRING::from(image.as_os_str());
        let args = HSTRING::from(args);
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
            hwnd: self.0.hwnd(),
            lpVerb: w!("runas"),
            lpFile: PCWSTR(exe.as_ptr()),
            lpParameters: PCWSTR(args.as_ptr()),
            lpDirectory: PCWSTR(dir.as_ptr()),
            nShow: SW_HIDE.0,
            ..Default::default()
        };
        // Worker STA. Buffers stay live through ShellExecuteExW.
        unsafe {
            if ShellExecuteExW(&mut info).is_err() {
                return Outcome::Refused("Administrator approval was cancelled or unavailable.");
            }
            if info.hProcess.is_invalid() {
                return Outcome::Incomplete;
            }
            let mut code = 1;
            if WaitForSingleObject(info.hProcess, INFINITE) == WAIT_OBJECT_0 {
                let _ = GetExitCodeProcess(info.hProcess, &mut code);
            }
            let _ = CloseHandle(info.hProcess);
            outcome(op, code, journal())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_that_changed_nothing_needs_no_clean_up() {
        for code in [1, 9, 10, 11, 12, 13, 14, 15, 16, 20, 21, 22, 0xC000_0005] {
            assert!(matches!(outcome(Operation::Enable, code, false), Outcome::Refused(_)), "{code}");
        }
        // With a journal there, an unexplained end may have left something.
        assert!(matches!(outcome(Operation::Enable, 1, true), Outcome::Incomplete));
        assert!(matches!(outcome(Operation::Remove, 1, false), Outcome::Incomplete));
        assert!(matches!(outcome(Operation::Enable, 0, true), Outcome::Success));
    }
}
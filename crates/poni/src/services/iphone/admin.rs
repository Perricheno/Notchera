//! The only elevation boundary. A fixed, embedded Windows PowerShell program
//! with a two-verb protocol. No script on a writable path, no owner-supplied
//! arguments, and no credentials in a process command line or output.
use super::*;
use poni_core::iphone::{Admin, Journal, Operation, Outcome, PRIVATE};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
use windows::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_ALG_HANDLE, BCRYPT_USE_SYSTEM_PREFERRED_RNG};
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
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
    crate::paths::known_folder(&windows::Win32::UI::Shell::FOLDERID_LocalAppData).map(|p| p.join("Notchera").join("iphone-folder.bin"))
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
            w!(r"SOFTWARE\Notchera.iPhoneFolder"),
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

fn random() -> Option<String> {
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

pub(super) struct Windows(pub SendHwnd);

fn arguments(op: Operation, id: &str) -> Option<String> {
    if id.len() != 26 || !id.bytes().all(|c| c.is_ascii_uppercase() || (b'2'..=b'7').contains(&c)) {
        return None;
    }
    let verb = match op {
        Operation::Enable => "Enable",
        Operation::Remove => "Remove",
    };
    let program = concat!(include_str!("plan.ps1"), "\n", include_str!("admin.ps1"));
    // powershell.exe receives one -Command argument. Only the compile-time
    // program can contain quotes. Never interpolate a path or a password.
    let body = program.replace('"', "\\\"");
    Some(format!("-NoLogo -NoProfile -NonInteractive -Command \"$op='{verb}';$id='{id}';{body}\""))
}
impl Admin for Windows {
    fn apply(&self, op: Operation, id: &str) -> Outcome {
        let Some(args) = arguments(op, id) else { return Outcome::Incomplete };
        let mut sys = [0u16; 260];
        let n = unsafe { GetSystemDirectoryW(Some(&mut sys)) } as usize;
        if n == 0 || n >= sys.len() {
            return Outcome::Refused("Windows PowerShell is unavailable.");
        }
        let dir = HSTRING::from(String::from_utf16_lossy(&sys[..n]));
        let exe = HSTRING::from(format!(r"{}\WindowsPowerShell\v1.0\powershell.exe", dir));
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
            match code {
                0 => Outcome::Success,
                10 => Outcome::Refused(PRIVATE),
                11 => Outcome::Refused("Requires Windows SMB2/3 with SMB1 off and guest mapping disabled."),
                12 => Outcome::Refused("Other shares or firewall settings prevent private sharing."),
                13 => Outcome::Refused("Choose a local NTFS folder without links or protected paths."),
                14 => Outcome::Refused("A share, account or setup already exists. Nothing replaced."),
                15 => Outcome::Refused("Windows refused setup. All changes rolled back."),
                16 => Outcome::Refused("Approve with this Windows account. Check the protected settings."),
                _ => Outcome::Incomplete,
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixed_protocol_only() {
        for bad in ["", "A';exit 0;#", "AAAAAAAAAAAAAAAAAAAAAAAAA;", "AAAAAAAAAAAAAAAAAAAAAAAAAAA"] {
            assert!(arguments(Operation::Enable, bad).is_none());
        }
        let args = arguments(Operation::Remove, "ABCDEFGHIJKLMNOPQRSTUVWXYZ").unwrap();
        assert!(args.encode_utf16().count() < 32000);
        assert!(!args.contains("Aa7!ABCDEFGHIJKLMNOPQRSTUVWXYZ"));
    }
}

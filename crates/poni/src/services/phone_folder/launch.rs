//! Single-purpose native child. ShellExecuteEx has no environment argument:
//! starting the CLR directly with "runas" would let user environment settings
//! affect initialization before even the first line of our script.
use super::admin;
use poni_core::phone_folder::{Endpoint, Operation};
use std::fs::{File, OpenOptions};
use std::os::windows::{
    fs::{MetadataExt, OpenOptionsExt},
    io::AsRawHandle,
    process::CommandExt,
};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{LocalFree, HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{
    CreateDirectoryW, GetFinalPathNameByHandleW, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    VOLUME_NAME_NT,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32};
use windows::Win32::System::ProcessStatus::K32GetMappedFileNameW;
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::System::Threading::{GetCurrentProcess, CREATE_NO_WINDOW};

pub const HELPER: &str = "--phone-folder";
const PROGRAM: &str = concat!(include_str!("plan.ps1"), "\n", include_str!("admin.ps1"));

fn valid_id(id: &str) -> bool {
    id.len() == 26 && id.bytes().all(|c| c.is_ascii_uppercase() || (b'2'..=b'7').contains(&c))
}
pub(super) fn arguments(op: Operation, id: &str, lan: Option<Endpoint>) -> Option<String> {
    if !valid_id(id) {
        return None;
    }
    match op {
        Operation::Remove => Some(format!("{HELPER} Remove {id}")),
        Operation::Enable => {
            let lan = lan?;
            Some(format!("{HELPER} Enable {id} {} {}", lan.index, lan.ip))
        }
    }
}
fn script(args: &[String]) -> Option<String> {
    let (op, id, index, ip) = match args {
        [op, id] if op == "Remove" => ("Remove", id, 0, std::net::Ipv4Addr::UNSPECIFIED),
        [op, id, index, ip] if op == "Enable" => {
            let index = index.parse::<u32>().ok()?;
            let ip = ip.parse::<std::net::Ipv4Addr>().ok()?;
            if index == 0 || !ip.is_private() {
                return None;
            }
            ("Enable", id, index, ip)
        }
        _ => return None,
    };
    if !valid_id(id) {
        return None;
    }
    Some(format!("$op='{op}';$id='{id}';$lanIndex=[uint32]{index};$lanIP='{ip}';\n{PROGRAM}"))
}

pub(super) fn system_dir() -> Option<PathBuf> {
    let mut buf = [0u16; 260];
    let len = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
    if len == 0 || len >= buf.len() {
        return None;
    }
    Some(PathBuf::from(String::from_utf16(&buf[..len]).ok()?))
}

// Check in the unelevated parent. Windows before 10 1607 ignores the PE
// flag. Machine-wide developer overrides can re-enable .local redirection
// or prefer an external manifest even with an embedded RT_MANIFEST.
pub(super) fn loader_policy() -> Result<(), &'static str> {
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_SUBKEY_WOW6464KEY};

    fn override_off(key: PCWSTR, name: PCWSTR) -> bool {
        let mut value = 0u32;
        let mut size = std::mem::size_of_val(&value) as u32;
        let result = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key,
                name,
                RRF_RT_REG_DWORD | RRF_SUBKEY_WOW6464KEY,
                None,
                Some((&mut value as *mut u32).cast()),
                Some(&mut size),
            )
        };
        result == ERROR_FILE_NOT_FOUND || (result == ERROR_SUCCESS && value == 0)
    }

    check_loader(cfg!(target_env = "msvc"), crate::window::windows_build(), override_off)
}

fn check_loader(msvc: bool, build: Option<u32>, override_off: impl Fn(PCWSTR, PCWSTR) -> bool) -> Result<(), &'static str> {
    if !msvc || !matches!(build, Some(14393..)) {
        return Err("Requires an MSVC build and Windows 10 version 1607 or later.");
    }
    if !override_off(
        w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Image File Execution Options"),
        w!("DevOverrideEnable"),
    ) || !override_off(
        w!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\SideBySide"),
        w!("PreferExternalManifest"),
    ) {
        return Err("Cannot verify that Windows DLL and manifest overrides are off.");
    }
    Ok(())
}

// The installer is per-user. This cannot protect against another program
// replacing notchera.exe before the owner starts it.
// Hold the running image and every ancestor against rename through UAC,
// refuse links, and verify the kernel name against the mapped image.
pub(super) fn pin_image() -> Option<(PathBuf, Vec<File>)> {
    let image = std::env::current_exe().ok()?;
    let bytes = image.to_str()?.as_bytes();
    if bytes.get(1..3) != Some(b":\\") {
        return None;
    }
    let pins = pin_paths(&image, image.ancestors().skip(1).filter(|p| p.parent().is_some()))?;
    Some((image, pins))
}

fn pin_paths<'a>(image: &Path, parents: impl Iterator<Item = &'a Path>) -> Option<Vec<File>> {
    let mut pins = Vec::new();
    for p in parents.collect::<Vec<_>>().into_iter().rev().chain([image]) {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0 | FILE_FLAG_BACKUP_SEMANTICS.0)
            .share_mode(if p == image { 1 } else { 3 })
            .open(p)
            .ok()?;
        if file.metadata().ok()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return None;
        }
        pins.push(file);
    }
    let handle = HANDLE(pins.last()?.as_raw_handle());
    let mut opened = [0u16; 1024];
    let mut mapped = [0u16; 1024];
    unsafe {
        let module = GetModuleHandleW(None).ok()?;
        let n = K32GetMappedFileNameW(GetCurrentProcess(), module.0, &mut mapped) as usize;
        let len = GetFinalPathNameByHandleW(handle, &mut opened, VOLUME_NAME_NT) as usize;
        if n == 0 || n >= mapped.len() || len != n || mapped[..n] != opened[..n] {
            return None;
        }
    }
    Some(pins)
}

// Do not use temp_dir(), an inherited ACL, or create-then-secure. The
// protected DACL and Administrators owner are applied by CreateDirectoryW
// itself. The parent is system-owned. An existing name is always an error.
const ACL: windows::core::PCWSTR = w!("O:BAG:BAD:P(A;OICI;FA;;;BA)(A;OICI;FA;;;SY)");
struct Scratch(PathBuf);
impl Scratch {
    fn create(system: &Path) -> Option<Self> {
        let path = system.join(format!("Notchera-PhoneFolder-{}", admin::random()?));
        let wide = HSTRING::from(path.as_os_str());
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(ACL, SDDL_REVISION_1, &mut descriptor, None).ok()?;
            let attrs = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: descriptor.0,
                ..Default::default()
            };
            let result = CreateDirectoryW(&wide, Some(&attrs));
            let _ = LocalFree(HLOCAL(descriptor.0));
            result.ok()?;
        }
        Some(Self(path))
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        // Only our freshly created, protected directory can reach here.
        // Also runs on spawn failure. A scanner can still be closing a
        // compiler output when the child exits. Retry briefly, never poll.
        for delay in [0, 50, 150] {
            if delay > 0 {
                std::thread::sleep(std::time::Duration::from_millis(delay));
            }
            match std::fs::remove_dir_all(&self.0) {
                Ok(()) => break,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
                Err(_) => {}
            }
        }
    }
}

fn powershell(system: &Path, scratch: &Path, receipt: &Path, body: &str) -> Option<Command> {
    let win = system.parent()?;
    let drive = win.components().next()?.as_os_str();
    let ps = system.join(r"WindowsPowerShell\v1.0");
    let mut cmd = Command::new(ps.join("powershell.exe"));
    // Allowlist from OS paths only. No inherited COR_*, COMPlus_*, DOTNET_*,
    // PS*, PATH, compiler switches, user profile or module analysis cache.
    cmd.env_clear()
        .current_dir(system)
        .env("SystemRoot", win)
        .env("windir", win)
        .env("SystemDrive", drive)
        .env("ComSpec", system.join("cmd.exe"))
        .env("PATH", system)
        .env("PSModulePath", ps.join("Modules"))
        .env("PSModuleAnalysisCachePath", scratch.join("ModuleAnalysisCache"))
        .env("NOTCHERA_RECEIPT", receipt);
    for key in ["TEMP", "TMP", "APPDATA", "LOCALAPPDATA", "USERPROFILE"] {
        cmd.env(key, scratch);
    }
    cmd.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", body])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0);
    Some(cmd)
}

pub fn helper(args: &[String]) -> i32 {
    // First action after argv dispatch, before any shell, crypto or process
    // calls. build.rs covers static imports. There are no delay imports.
    if unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) }.is_err() {
        return 1;
    }
    fn run(args: &[String]) -> Option<i32> {
        let body = script(args)?;
        let system = system_dir()?;
        let scratch = Scratch::create(&system)?;
        let mut child = powershell(&system, &scratch.0, &admin::path()?, &body)?.spawn().ok()?;
        // Wait for PowerShell and its synchronous compiler before cleanup.
        child.wait().ok()?.code()
    }
    run(args).unwrap_or(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    const ID: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";

    #[test]
    fn refuse_unsupported_loader_or_either_redirection_override_before_uac() {
        let off = |_: PCWSTR, _: PCWSTR| true;
        assert!(check_loader(true, Some(14393), off).is_ok());
        assert!(check_loader(false, Some(22621), off).is_err());
        assert!(check_loader(true, None, off).is_err());
        assert!(check_loader(true, Some(14392), off).is_err());
        for enabled in ["DevOverrideEnable", "PreferExternalManifest"] {
            assert!(check_loader(true, Some(22621), |_, name| unsafe { name.to_string().unwrap() != enabled }).is_err());
        }
    }

    #[test]
    fn pins_test_image_and_its_build_directory() {
        // Keep the unit test inside the build output. Production also
        // requires every ancestor up to the drive root to be accessible.
        let path = std::env::current_exe().unwrap();
        let handles = pin_paths(&path, path.parent().into_iter()).expect("pin test image");
        assert_eq!(handles.len(), 2);
    }
    #[test]
    fn fixed_protocol_only() {
        let lan = Endpoint {
            index: 8,
            ip: [192, 168, 1, 20].into(),
        };
        for bad in ["", "A';exit 0;#", "AAAAAAAAAAAAAAAAAAAAAAAAA;", "AAAAAAAAAAAAAAAAAAAAAAAAAAA"] {
            assert!(arguments(Operation::Enable, bad, Some(lan)).is_none());
        }
        for op in [Operation::Enable, Operation::Remove] {
            let args = arguments(op, ID, Some(lan)).unwrap();
            let args: Vec<_> = args.split_whitespace().skip(1).map(str::to_owned).collect();
            let program = script(&args).unwrap();
            assert!(program.encode_utf16().count() < 30000);
            assert!(!program.contains("Aa7!ABCDEFGHIJKLMNOPQRSTUVWXYZ"));
        }
        for s in [
            "Remove extra",
            "Enable",
            "Enable 0 192.168.0.1",
            "Enable 1; 10.0.0.1",
            "Enable 2 127.0.0.1",
            "Enable 2 10.0.0.1;exit",
        ] {
            let mut args: Vec<_> = s.split_whitespace().map(str::to_owned).collect();
            args.insert(1, ID.into());
            assert!(script(&args).is_none());
        }
    }

    #[test]
    fn compiler_and_module_cache_are_private() {
        let system = Path::new(r"C:\Windows\System32");
        let scratch = system.join("private");
        let cmd = powershell(system, &scratch, Path::new("data"), "").unwrap();
        let vars: std::collections::HashMap<_, _> = cmd.get_envs().collect();
        for key in ["TEMP", "TMP", "APPDATA", "LOCALAPPDATA", "USERPROFILE"] {
            assert_eq!(vars[std::ffi::OsStr::new(key)], Some(scratch.as_os_str()));
        }
        assert_eq!(cmd.get_current_dir(), Some(system));
        assert_eq!(cmd.get_program(), system.join(r"WindowsPowerShell\v1.0\powershell.exe"));
    }
}

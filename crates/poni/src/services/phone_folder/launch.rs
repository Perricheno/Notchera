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
const PROGRAM: &str = concat!(include_str!("plan.ps1"), "\n", include_str!("common.ps1"), "\n", include_str!("admin.ps1"));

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
const SCRATCH: &str = "Notchera-PhoneFolder-";

/// The protected folder, held so that another run's sweep leaves it alone.
struct Scratch(PathBuf, Option<File>);

fn hold(path: &Path, access: u32, share: u32) -> std::io::Result<File> {
    OpenOptions::new()
        .access_mode(access)
        .share_mode(share)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0 | FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)
}

/// Exactly a name `Scratch::create` makes.
fn scratch_name(name: &str) -> bool {
    name.strip_prefix(SCRATCH).is_some_and(valid_id)
}

/// Whether the folder's owner is the Administrators group, as `ACL` makes it.
fn owned_by_administrators(path: &Path) -> bool {
    use windows::Win32::Security::Authorization::{GetNamedSecurityInfoW, SE_FILE_OBJECT};
    use windows::Win32::Security::{IsWellKnownSid, WinBuiltinAdministratorsSid, OWNER_SECURITY_INFORMATION, PSID};
    let wide = HSTRING::from(path.as_os_str());
    let (mut owner, mut descriptor) = (PSID::default(), PSECURITY_DESCRIPTOR::default());
    unsafe {
        let got = GetNamedSecurityInfoW(&wide, SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION, Some(&mut owner), None, None, None, &mut descriptor);
        if got.is_err() {
            return false;
        }
        let is = IsWellKnownSid(owner, WinBuiltinAdministratorsSid).as_bool();
        let _ = LocalFree(HLOCAL(descriptor.0));
        is
    }
}

/// Remove scratch folders earlier runs left in `root`: our exact names, real
/// folders (not links) that `ours` accepts and that nobody holds.
fn sweep(root: &Path, ours: impl Fn(&Path) -> bool) {
    let Ok(entries) = std::fs::read_dir(root) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if !entry.file_name().to_str().is_some_and(scratch_name) {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
        if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 || !ours(&path) {
            continue;
        }
        // DELETE, sharing everything: refused while a run holds it.
        if hold(&path, 0x0001_0000, 7).is_ok() {
            remove(&path);
        }
    }
}

/// A scanner or the compiler may still be closing a file: wait a little, and
/// take the read-only mark off whatever has it. Links are removed, not followed.
fn remove(path: &Path) {
    fn writable(dir: &Path) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
                continue;
            }
            if meta.is_dir() {
                writable(&entry.path());
            }
            let mut permissions = meta.permissions();
            if permissions.readonly() {
                #[allow(clippy::permissions_set_readonly_false)]
                permissions.set_readonly(false);
                let _ = std::fs::set_permissions(entry.path(), permissions);
            }
        }
    }
    for delay in [0, 50, 150, 500, 1000, 2000] {
        if delay > 0 {
            std::thread::sleep(std::time::Duration::from_millis(delay));
            writable(path);
        }
        match std::fs::remove_dir_all(path) {
            Ok(()) => return,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            Err(_) => {}
        }
    }
}

impl Scratch {
    fn create(system: &Path) -> Option<Self> {
        let path = system.join(format!("{SCRATCH}{}", admin::random()?));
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
        // Listing access: sharing is only checked for real access.
        let held = hold(&path, 0x0001, 3).ok();
        Some(Self(path, held))
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        // Only our freshly created, protected directory can reach here.
        // Also runs on spawn failure.
        self.1 = None;
        remove(&self.0);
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
        sweep(&system, owned_by_administrators);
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
    fn only_our_old_scratch_folders_are_swept() {
        assert!(scratch_name(&format!("{SCRATCH}{ID}")));
        for bad in ["Notchera-PhoneFolder-", "Notchera-PhoneFolder-abc", "Notchera-PhoneFolder-ABCDEFGHIJKLMNOPQRSTUVWXY1", "drivers"] {
            assert!(!scratch_name(bad), "{bad}");
        }
        let root = std::env::temp_dir().join(format!("notchera-sweep-{}", std::process::id()));
        let old = root.join(format!("{SCRATCH}{ID}"));
        let held = root.join(format!("{SCRATCH}{}", "B".repeat(26)));
        let other = root.join("Notchera-PhoneFolder-mine");
        for dir in [&old, &held, &other] {
            std::fs::create_dir_all(dir.join("deeper")).unwrap();
        }
        let file = old.join("deeper").join("kept open once");
        std::fs::write(&file, b"x").unwrap();
        let mut permissions = std::fs::metadata(&file).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&file, permissions).unwrap();
        // A folder of this user's is not one Administrators made. (Run
        // elevated, as on GitHub's machines, what we make is theirs.)
        if !owned_by_administrators(&old) {
            sweep(&root, owned_by_administrators);
            assert!(old.exists());
        }
        let running = hold(&held, 0x0001, 3).unwrap();
        sweep(&root, |_| true);
        assert!(!old.exists(), "swept");
        assert!(held.join("deeper").exists(), "a running one stays whole");
        assert!(other.exists(), "not our name");
        drop(running);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// The real questions, on this PC, without elevation and with a program
    /// that can change nothing: a script that doesn't work here shows.
    #[test]
    fn the_checks_run_here_unelevated() {
        const CHECK: &str = concat!(include_str!("plan.ps1"), "\n", include_str!("common.ps1"), "\n", include_str!("check.ps1"));
        for verb in ["New-", "Set-", "Remove-", "Enable-", "Disable-", "Rename-", "Clear-", "Copy-", "Move-"] {
            for noun in ["Local", "Smb", "Net", "Item", "Content"] {
                assert!(!CHECK.contains(&format!("{verb}{noun}")), "{verb}{noun}");
            }
        }
        for call in ["CreateSubKey", "DeleteSubKey", "DeleteValue", "SetValue", "SetAccessControl", "LsaAdd", "LsaRemove", "::Delete", "::Write", "CreateDirectory"] {
            assert!(!CHECK.contains(call), "{call}");
        }
        // The elevated program is the same questions plus the changes.
        assert!(PROGRAM.contains(include_str!("common.ps1")));

        use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let lan = super::super::watch::lan().ok().flatten();
        if com.is_ok() {
            unsafe { CoUninitialize() }
        }        let (index, ip) = lan.map_or((0, std::net::Ipv4Addr::UNSPECIFIED), |l| (l.index, l.ip));
        let script = format!("$op='Check';$id='{ID}';$lanIndex=[uint32]{index};$lanIP='{ip}';\n{CHECK}");
        assert!(script.encode_utf16().count() < 30000);
        let system = system_dir().unwrap();
        // Inside the build output, which is inside the profile on a dev PC.
        let work = std::env::current_exe().unwrap().parent().unwrap().join(format!("phone-check-{}", std::process::id()));
        std::fs::create_dir_all(&work).unwrap();
        let out = powershell(&system, &work, Path::new("no receipt"), &script)
            .unwrap()
            .env("NOTCHERA_FOLDER", &work)
            .stdout(Stdio::piped())
            .output()
            .expect("Windows PowerShell");
        let _ = std::fs::remove_dir_all(&work);
        let said = String::from_utf8_lossy(&out.stdout);
        println!("{said}");
        for stage in ["modules", "types", "network", "server", "collision", "isolation", "folder"] {
            let line = said.lines().find(|l| l.split(' ').nth(1) == Some(stage)).unwrap_or_else(|| panic!("no answer for {stage}:\n{said}"));
            assert!(line.starts_with("ok ") || line.starts_with("refused "), "{line}");
        }
        for stage in ["modules", "types"] {
            assert!(said.lines().any(|l| l == format!("ok {stage}")), "{said}");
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

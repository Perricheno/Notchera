//! Where Notchera keeps its files.
//!
//! - Settings + data: `%APPDATA%\Notchera\` (roams with the user profile)
//! - Cache + log:     `%LOCALAPPDATA%\Notchera\`
//!
//! `PONI_HOME` overrides both (used by `--selftest` to stay isolated).

use std::path::PathBuf;

fn home_override() -> Option<PathBuf> {
    std::env::var_os("PONI_HOME").map(PathBuf::from)
}

fn env_dir(var: &str) -> PathBuf {
    std::env::var_os(var)
        .map(PathBuf::from)
        .or_else(|| std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn data_dir() -> PathBuf {
    home_override().unwrap_or_else(|| env_dir("APPDATA").join("Notchera"))
}

/// Where the app kept its settings and data under its old name.
pub fn old_data_dir() -> PathBuf {
    env_dir("APPDATA").join("Poni")
}

/// Left in the new data folder until everything has come over from the old one.
const BRINGING: &str = "bringing-over";

/// Whether the old data still has to come over: until then nothing may be
/// written in its place.
pub fn bringing_over(new: &std::path::Path) -> bool {
    new.join(BRINGING).exists()
}

/// Copy the settings, tasks and screen time from `old` into `new`, when `new`
/// doesn't exist yet or an earlier try didn't finish. A file `new` already has
/// is left alone. Returns how many were copied (None: nothing to do). `old` is
/// only read.
pub fn copy_old_data(old: &std::path::Path, new: &std::path::Path) -> std::io::Result<Option<usize>> {
    if !old.is_dir() || (new.exists() && !bringing_over(new)) {
        return Ok(None);
    }
    std::fs::create_dir_all(new)?;
    std::fs::write(new.join(BRINGING), b"")?;
    let mut copied = 0;
    let mut failed = Ok(());
    for name in ["settings.json", "data.json", "screentime.json"] {
        if !old.join(name).is_file() || new.join(name).exists() {
            continue;
        }
        // Whole or not at all.
        let part = new.join(format!("{name}.copying"));
        match std::fs::copy(old.join(name), &part).and_then(|_| std::fs::rename(&part, new.join(name))) {
            Ok(()) => copied += 1,
            Err(e) => {
                let _ = std::fs::remove_file(&part);
                failed = failed.and(Err(e));
            }
        }
    }
    failed?;
    std::fs::remove_file(new.join(BRINGING))?;
    Ok(Some(copied))
}
pub fn cache_dir() -> PathBuf {
    home_override().map(|h| h.join("cache")).unwrap_or_else(|| env_dir("LOCALAPPDATA").join("Notchera"))
}

pub fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}

pub fn store_path() -> PathBuf {
    data_dir().join("data.json")
}

pub fn log_path() -> PathBuf {
    cache_dir().join("notchera.log")
}

pub fn lyrics_cache_dir() -> PathBuf {
    cache_dir().join("lyrics")
}

/// The mail account and its app password, sealed with DPAPI. Disconnect or
/// uninstalling removes it.
/// The dictation history, sealed with DPAPI, kept only when asked for.
#[cfg_attr(test, allow(dead_code))]
pub fn voice_history_path() -> PathBuf {
    cache_dir().join("voice-history.bin")
}

/// The Profile page's guest Wi-Fi password, sealed (`services::secret`).
pub fn profile_wifi_path() -> PathBuf {
    cache_dir().join("profile-wifi.bin")
}

#[cfg_attr(test, allow(dead_code))]
pub fn mail_account_path() -> PathBuf {
    cache_dir().join("mail-account.bin")
}

/// The user's Apple Music token, sealed with DPAPI (never roams; uninstalling
/// removes it with the cache).
pub fn apple_music_token_path() -> PathBuf {
    cache_dir().join("apple-music-token.bin")
}

/// The Apple Music web player's (public) developer token, cached until it expires.
pub fn apple_music_web_token_path() -> PathBuf {
    cache_dir().join("apple-music-web.json")
}

/// Where files sent from a phone land: `Downloads\Notchera` (wherever the
/// user moved Downloads to). Under `PONI_HOME` for the self-test.
pub fn phone_inbox_dir() -> PathBuf {
    if let Some(h) = home_override() {
        return h.join("phone-drop");
    }
    downloads_dir().unwrap_or_else(|| env_dir("USERPROFILE").join("Downloads")).join("Notchera")
}
/// Where the Downloader saves videos and sound: the user's Downloads folder
/// (wherever they moved it), as a browser would. Under `PONI_HOME` for the
/// self-test.
pub fn media_downloads_dir() -> PathBuf {
    if let Some(h) = home_override() {
        return h.join("downloads");
    }
    downloads_dir().unwrap_or_else(|| env_dir("USERPROFILE").join("Downloads"))
}

fn downloads_dir() -> Option<PathBuf> {
    known_folder(&windows::Win32::UI::Shell::FOLDERID_Downloads)
}

pub(crate) fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, HANDLE::default()).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.filter(|s| !s.is_empty()).map(PathBuf::from)
    }
}

/// Where meeting recordings are saved: `Documents\Notchera\Meetings`
/// (wherever the user moved Documents to). Under `PONI_HOME` for the self-test.
pub fn meetings_dir() -> PathBuf {
    if let Some(h) = home_override() {
        return h.join("meetings");
    }
    let docs = known_folder(&windows::Win32::UI::Shell::FOLDERID_Documents).unwrap_or_else(|| env_dir("USERPROFILE").join("Documents"));
    docs.join("Notchera").join("Meetings")
}

/// Add-on files, one folder per add-on (`services::addons`). Local, never
/// roaming: a PC that hasn't them downloads them again. Switching an add-on
/// off or uninstalling removes them.
pub fn addons_dir() -> PathBuf {
    cache_dir().join("addons")
}

/// What Claude Code and Codex used on this computer, by day
/// (`services::usage_log`): counts only, kept after the tools delete their logs.
pub fn usage_days_path() -> PathBuf {
    data_dir().join("usage-days.json")
}

/// Today's commits, pushes and pulls (`services::code_today`): numbers and
/// commit hashes of one day, so a restart doesn't lose them.
pub fn code_today_path() -> PathBuf {
    cache_dir().join("code-today.json")
}

/// A key typed into the AI tab for one service (`usage-<name>.bin`), sealed with DPAPI: never roams, and removing the
/// key or uninstalling deletes it.
pub fn usage_key_path(name: &str) -> PathBuf {
    cache_dir().join(format!("usage-{name}.bin"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_data_is_copied_once_and_left_in_place() {
        let root = std::env::temp_dir().join(format!("notchera-move-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (old, new) = (root.join("Poni"), root.join("Notchera"));
        assert_eq!(copy_old_data(&old, &new).unwrap(), None, "no old folder");
        assert!(!new.exists());
        std::fs::create_dir_all(&old).unwrap();
        for name in ["settings.json", "data.json", "screentime.json", "other.bin"] {
            std::fs::write(old.join(name), name).unwrap();
        }
        assert_eq!(copy_old_data(&old, &new).unwrap(), Some(3));
        assert_eq!(std::fs::read_to_string(new.join("data.json")).unwrap(), "data.json");
        assert!(!new.join("other.bin").exists());
        assert!(old.join("settings.json").is_file() && old.join("other.bin").is_file());
        std::fs::write(new.join("data.json"), "mine now").unwrap();
        assert_eq!(copy_old_data(&old, &new).unwrap(), None, "only the first time");
        assert_eq!(std::fs::read_to_string(new.join("data.json")).unwrap(), "mine now");

        // A file that can't be read: the rest comes over, and the next start
        // tries again even though the new folder is there by then.
        std::fs::remove_dir_all(&new).unwrap();
        {
            use std::os::windows::fs::OpenOptionsExt;
            let _held = std::fs::OpenOptions::new().read(true).share_mode(0).open(old.join("data.json")).unwrap();
            assert!(copy_old_data(&old, &new).is_err());
        }
        assert!(new.join("settings.json").is_file() && new.join("screentime.json").is_file());
        std::fs::write(new.join("settings.json"), "changed since").unwrap();
        assert_eq!(copy_old_data(&old, &new).unwrap(), Some(1), "only what is missing");
        assert_eq!(std::fs::read_to_string(new.join("data.json")).unwrap(), "data.json");
        assert_eq!(std::fs::read_to_string(new.join("settings.json")).unwrap(), "changed since");
        assert_eq!(copy_old_data(&old, &new).unwrap(), None, "done");
        let _ = std::fs::remove_dir_all(&root);
    }
}

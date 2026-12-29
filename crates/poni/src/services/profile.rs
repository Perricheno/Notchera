//! The Profile page's photo: picking a file, keeping a small square copy of
//! it in the app's data folder, and reading that copy back. Also the Windows
//! account's name and picture, only when asked for. Nothing here goes online
//! and nothing about the person is logged.
//!
//! Each job runs once on a thread of its own and ends.

use crate::events::{AppEvent, EventSink};
use crate::gfx::Image;
use poni_core::profile::{clean, NAME_MAX};
use std::path::{Path, PathBuf};

/// The kept copy's side in pixels.
const SIDE: u32 = 512;
/// A picture file bigger than this is refused unread.
const MAX_FILE: u64 = 30 * 1024 * 1024;
/// What a dropped or picked file may be called.
const KINDS: [&str; 7] = ["png", "jpg", "jpeg", "bmp", "gif", "webp", "heic"];

/// What a job found.
pub enum Report {
    /// The kept photo (`None`: there is none), or why a new one wasn't taken.
    Photo(Result<Option<Image>, &'static str>),
    /// The file picker closed with nothing.
    Cancelled,
    /// The card's picture was written where the person said, or wasn't.
    Saved(bool),
    /// The Windows account's name and picture, as far as Windows told them.
    Windows { name: Option<String>, photo: Result<Option<Image>, &'static str> },
}

fn photo_file() -> PathBuf {
    crate::paths::data_dir().join("profile-photo.png")
}

/// Is this a picture by its name (a drop on the page)?
pub fn is_picture(path: &str) -> bool {
    Path::new(path).extension().and_then(|e| e.to_str()).is_some_and(|e| KINDS.iter().any(|k| e.eq_ignore_ascii_case(k)))
}

/// The file's bytes, if it is a plain file (links aren't followed) of a
/// sensible size.
fn read_picture(path: &Path) -> Result<Vec<u8>, &'static str> {
    let meta = std::fs::symlink_metadata(path).map_err(|_| "That file can't be opened")?;
    if !meta.is_file() {
        return Err("Choose a picture file, not a link or a folder");
    }
    if meta.len() > MAX_FILE {
        return Err("That picture is over 30 MB");
    }
    std::fs::read(path).map_err(|_| "That file can't be opened")
}

/// Crops `bytes` to a square, keeps the copy and returns it.
fn keep(bytes: &[u8]) -> Result<Image, &'static str> {
    let square = super::imaging::decode_square(bytes, SIDE).map_err(|_| "That picture can't be read")?;
    let file = photo_file();
    let part = file.with_extension("part");
    let saved = file
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .map_err(|_| ())
        .and_then(|()| super::imaging::save_png(&part, square.width, square.height, &square.pixels).map_err(|_| ()))
        .and_then(|()| std::fs::rename(&part, &file).map_err(|_| ()));
    if saved.is_err() {
        let _ = std::fs::remove_file(&part);
        return Err("The photo couldn't be saved");
    }
    Ok(crate::gfx::ImageData::new(square.width, square.height, square.pixels))
}

fn spawn(sink: EventSink, work: impl FnOnce() -> Report + Send + 'static) {
    let tx = sink.clone();
    let started = std::thread::Builder::new().name("notchera-profile".into()).spawn(move || tx.send(AppEvent::Profile(work())));
    if started.is_err() {
        sink.send(AppEvent::Profile(Report::Photo(Err("That didn't work; try again"))));
    }
}

/// Reads the kept photo back.
pub fn load(sink: EventSink) {
    spawn(sink, || {
        let kept = read_picture(&photo_file()).ok().and_then(|b| super::imaging::decode_bytes(&b, SIDE).ok());
        Report::Photo(Ok(kept))
    });
}

/// Takes a picture the person chose or dropped.
pub fn take(path: PathBuf, sink: EventSink) {
    spawn(sink, move || Report::Photo(read_picture(&path).and_then(|b| keep(&b)).map(Some)));
}

/// Deletes the kept copy (never the file it came from).
pub fn remove() {
    let _ = std::fs::remove_file(photo_file());
}

/// Windows' own file picker, then [`take`].
pub fn pick(sink: EventSink) {
    spawn(sink, || match pick_file() {
        Some(path) => Report::Photo(read_picture(&path).and_then(|b| keep(&b)).map(Some)),
        None => Report::Cancelled,
    });
}

fn pick_file() -> Option<PathBuf> {
    use windows::core::w;
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog, FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST, SIGDN_FILESYSPATH};
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let picked = (|| -> windows::core::Result<PathBuf> {
            let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            dialog.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("Pictures"), pszSpec: w!("*.png;*.jpg;*.jpeg;*.bmp;*.gif;*.webp;*.heic") }])?;
            dialog.SetOptions(dialog.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST)?;
            dialog.SetTitle(w!("Choose your photo"))?;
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

/// Windows' own Save as, then the card's picture is written there.
pub fn save_picture(png: Vec<u8>, sink: EventSink) {
    spawn(sink, move || match ask_where() {
        Some(path) => Report::Saved(std::fs::write(path, &png).is_ok()),
        None => Report::Cancelled,
    });
}

fn ask_where() -> Option<PathBuf> {
    use windows::core::w;
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{FileSaveDialog, IFileSaveDialog, FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT, SIGDN_FILESYSPATH};
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let picked = (|| -> windows::core::Result<PathBuf> {
            let dialog: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?;
            dialog.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("PNG picture"), pszSpec: w!("*.png") }])?;
            dialog.SetDefaultExtension(w!("png"))?;
            dialog.SetFileName(w!("My card.png"))?;
            dialog.SetOptions(dialog.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_OVERWRITEPROMPT)?;
            dialog.SetTitle(w!("Save your card"))?;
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

/// The Windows account's name and picture.
pub fn windows_account(sink: EventSink) {
    spawn(sink, || {
        let _com = super::http::MtaGuard::new();
        let user = windows::System::User::FindAllAsync().and_then(|op| op.get()).and_then(|all| all.GetAt(0)).ok();
        let property = |key: windows::core::Result<windows::core::HSTRING>| -> Option<String> {
            use windows::core::Interface;
            let value = user.as_ref()?.GetPropertyAsync(&key.ok()?).ok()?.get().ok()?;
            let text = value.cast::<windows::Foundation::IPropertyValue>().ok()?.GetString().ok()?.to_string();
            let text = clean(text.trim(), NAME_MAX);
            (!text.is_empty()).then_some(text)
        };
        use windows::System::KnownUserProperties as Known;
        let name = property(Known::DisplayName())
            .or_else(|| {
                let both = [property(Known::FirstName()), property(Known::LastName())].into_iter().flatten().collect::<Vec<_>>().join(" ");
                (!both.is_empty()).then_some(both)
            })
            .or_else(|| std::env::var("USERNAME").ok().map(|n| clean(&n, NAME_MAX)));
        let photo = user.as_ref().and_then(account_picture).map(|bytes| keep(&bytes).map(Some)).unwrap_or(Ok(None));
        Report::Windows { name, photo }
    });
}

fn account_picture(user: &windows::System::User) -> Option<Vec<u8>> {
    use windows::Storage::Streams::DataReader;
    let picture = user.GetPictureAsync(windows::System::UserPictureSize::Size424x424).ok()?.get().ok()?;
    let stream = picture.OpenReadAsync().ok()?.get().ok()?;
    let size = u32::try_from(stream.Size().ok()?).ok().filter(|&n| n > 0 && u64::from(n) <= MAX_FILE)?;
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0).ok()?).ok()?;
    let got = reader.LoadAsync(size).ok()?.get().ok()?;
    let mut bytes = vec![0u8; got as usize];
    reader.ReadBytes(&mut bytes).ok()?;
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dropped_file_is_a_picture_by_its_ending() {
        assert!(is_picture(r"C:\x\me.JPG") && is_picture("a.png"));
        assert!(!is_picture("a.lnk") && !is_picture("notes.txt") && !is_picture("png"));
    }

    #[test]
    fn a_picture_is_cropped_to_a_square_and_a_broken_one_refused() {
        let dir = std::env::temp_dir().join(format!("notchera-profile-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wide = dir.join("wide.png");
        super::super::imaging::save_png(&wide, 40, 20, &[200u8; 40 * 20 * 4]).unwrap();
        let square = super::super::imaging::decode_square(&read_picture(&wide).unwrap(), SIDE).unwrap();
        assert_eq!((square.width, square.height, square.pixels.len()), (20, 20, 20 * 20 * 4));
        assert!(super::super::imaging::decode_square(b"not a picture", SIDE).is_err());
        assert!(read_picture(&dir).is_err(), "a folder");
        assert!(read_picture(&dir.join("missing.png")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The account on this computer, by hand. Says only what was found.
    #[test]
    #[ignore = "reads the Windows account"]
    fn windows_tells_the_account() {
        let _com = super::super::http::MtaGuard::new();
        let user = windows::System::User::FindAllAsync().and_then(|op| op.get()).and_then(|all| all.GetAt(0));
        println!("user found: {}", user.is_ok());
        if let Ok(user) = user {
            println!("picture found: {}", account_picture(&user).is_some());
        }
    }
}

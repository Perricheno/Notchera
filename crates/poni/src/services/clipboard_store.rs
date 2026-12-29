//! Clipboard history on disk, under `%LOCALAPPDATA%\Notchera\clipboard`.
//!
//! `key.bin` is a random AES-256 key sealed with DPAPI (`services::secret`).
//! Each entry is up to three files in `items`, every one sealed with that key
//! by Windows' AES-GCM: `<id>.d` the content, `<id>.t` a picture's thumbnail
//! and `<id>.m` what the list shows. The `.m` is written last, so an entry cut
//! short by a crash was never there; a damaged file is skipped.

use super::secret;
use poni_core::cliphistory::{Meta, Payload};
use std::collections::HashSet;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use windows::core::PCWSTR;
use windows::Win32::Security::Cryptography::{
    BCryptCloseAlgorithmProvider, BCryptDecrypt, BCryptDestroyKey, BCryptEncrypt, BCryptGenRandom, BCryptGenerateSymmetricKey,
    BCryptOpenAlgorithmProvider, BCryptSetProperty, BCRYPT_AES_ALGORITHM, BCRYPT_ALG_HANDLE, BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO,
    BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION, BCRYPT_CHAINING_MODE, BCRYPT_CHAIN_MODE_GCM, BCRYPT_FLAGS, BCRYPT_KEY_HANDLE,
    BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS, BCRYPT_USE_SYSTEM_PREFERRED_RNG,
};

const MAGIC: &[u8; 4] = b"NCL1";
const NONCE: usize = 12;
const TAG: usize = 16;

fn random(buf: &mut [u8]) -> io::Result<()> {
    unsafe { BCryptGenRandom(BCRYPT_ALG_HANDLE::default(), buf, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }.ok().map_err(io::Error::other)
}

/// AES-256-GCM through CNG.
pub struct Cipher {
    alg: BCRYPT_ALG_HANDLE,
    key: BCRYPT_KEY_HANDLE,
}

impl Cipher {
    pub fn new(key: &[u8; 32]) -> io::Result<Self> {
        let mut alg = BCRYPT_ALG_HANDLE::default();
        let fail = |e: windows::core::Error| io::Error::other(e);
        unsafe {
            BCryptOpenAlgorithmProvider(&mut alg, BCRYPT_AES_ALGORITHM, PCWSTR::null(), BCRYPT_OPEN_ALGORITHM_PROVIDER_FLAGS(0))
                .ok()
                .map_err(fail)?;
            // Dropping `c` closes what was opened, whatever fails next.
            let mut c = Cipher { alg, key: BCRYPT_KEY_HANDLE::default() };
            // The property's value is the mode's name, NUL included, as UTF-16 bytes.
            let mode: Vec<u8> = BCRYPT_CHAIN_MODE_GCM.as_wide().iter().chain([&0]).flat_map(|c| c.to_le_bytes()).collect();
            BCryptSetProperty(alg.into(), BCRYPT_CHAINING_MODE, &mode, 0).ok().map_err(fail)?;
            BCryptGenerateSymmetricKey(alg, &mut c.key, None, key, 0).ok().map_err(fail)?;
            Ok(c)
        }
    }

    fn info(nonce: &[u8], tag: &[u8]) -> BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
        BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO {
            cbSize: std::mem::size_of::<BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO>() as u32,
            dwInfoVersion: BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION,
            pbNonce: nonce.as_ptr() as *mut u8,
            cbNonce: nonce.len() as u32,
            pbTag: tag.as_ptr() as *mut u8,
            cbTag: tag.len() as u32,
            ..Default::default()
        }
    }

    /// `magic | nonce | ciphertext | tag`.
    pub fn seal(&self, data: &[u8]) -> io::Result<Vec<u8>> {
        let mut nonce = [0u8; NONCE];
        random(&mut nonce)?;
        let mut out = vec![0u8; MAGIC.len() + NONCE + data.len() + TAG];
        out[..4].copy_from_slice(MAGIC);
        out[4..4 + NONCE].copy_from_slice(&nonce);
        let (body, tag) = out[4 + NONCE..].split_at_mut(data.len());
        // CNG writes the tag through the pointer in `info`.
        let mut info = Self::info(&nonce, &[]);
        info.pbTag = tag.as_mut_ptr();
        info.cbTag = TAG as u32;
        let mut written = 0u32;
        unsafe {
            BCryptEncrypt(
                self.key,
                Some(data),
                Some((&info as *const BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO).cast()),
                None,
                Some(body),
                &mut written,
                BCRYPT_FLAGS(0),
            )
        }
        .ok()
        .map_err(io::Error::other)?;
        Ok(out)
    }

    /// `None` when it isn't ours or was changed.
    pub fn open(&self, sealed: &[u8]) -> Option<Vec<u8>> {
        let body = sealed.strip_prefix(MAGIC.as_slice())?;
        if body.len() < NONCE + TAG {
            return None;
        }
        let (nonce, rest) = body.split_at(NONCE);
        let (data, tag) = rest.split_at(rest.len() - TAG);
        let info = Self::info(nonce, tag);
        let mut out = vec![0u8; data.len()];
        let mut written = 0u32;
        unsafe {
            BCryptDecrypt(
                self.key,
                Some(data),
                Some((&info as *const BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO).cast()),
                None,
                Some(&mut out),
                &mut written,
                BCRYPT_FLAGS(0),
            )
        }
        .ok()
        .ok()?;
        out.truncate(written as usize);
        Some(out)
    }
}

impl Drop for Cipher {
    fn drop(&mut self) {
        unsafe {
            if !self.key.is_invalid() {
                let _ = BCryptDestroyKey(self.key);
            }
            let _ = BCryptCloseAlgorithmProvider(self.alg, 0);
        }
    }
}

pub struct Store {
    items: PathBuf,
    cipher: Cipher,
}

/// Write through a temporary file, so `path` is whole or as it was.
pub fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension(format!("{}.tmp", path.extension().and_then(|e| e.to_str()).unwrap_or("")));
    let done = (|| {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)
    })();
    if done.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    done
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<[u8; 32]> {
    let mut out = [0u8; 32];
    if s.len() != 64 || !s.is_ascii() {
        return None;
    }
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

impl Store {
    /// The history in `dir`, its key made on first use. An error when a key is
    /// there that this Windows user can't unseal: nothing is read or written.
    pub fn open(dir: &Path) -> io::Result<Store> {
        let items = dir.join("items");
        fs::create_dir_all(&items)?;
        let key_file = dir.join("key.bin");
        let key = if key_file.exists() {
            secret::load(&key_file).and_then(|s| unhex(&s)).ok_or_else(|| io::Error::other("the history's key can't be unsealed"))?
        } else {
            let mut key = [0u8; 32];
            random(&mut key)?;
            secret::save(&key_file, &hex(&key))?;
            key
        };
        Ok(Store { items, cipher: Cipher::new(&key)? })
    }

    fn path(&self, id: u64, ext: &str) -> PathBuf {
        self.items.join(format!("{id}.{ext}"))
    }

    /// Every entry that reads back, and the names of those that didn't. Files
    /// left over from a write that never finished are deleted.
    pub fn load(&self) -> (Vec<Meta>, Vec<String>) {
        let mut names = Vec::new();
        if let Ok(dir) = fs::read_dir(&self.items) {
            names.extend(dir.filter_map(|e| e.ok()?.file_name().into_string().ok()));
        }
        let committed: HashSet<&str> = names.iter().filter_map(|n| n.strip_suffix(".m")).collect();
        let mut out = Vec::with_capacity(committed.len());
        let mut skipped = Vec::new();
        for name in &names {
            let Some((stem, ext)) = name.split_once('.') else { continue };
            if ext.ends_with("tmp") || (matches!(ext, "d" | "t") && !committed.contains(stem)) {
                let _ = fs::remove_file(self.items.join(name));
                continue;
            }
            if ext != "m" {
                continue;
            }
            let meta = fs::read(self.items.join(name))
                .ok()
                .and_then(|b| self.cipher.open(&b))
                .and_then(|b| serde_json::from_slice::<Meta>(&b).ok())
                .filter(|m| m.id.to_string() == stem && self.path(m.id, "d").is_file());
            match meta {
                Some(m) => out.push(m),
                None => skipped.push(stem.to_string()),
            }
        }
        (out, skipped)
    }

    /// Write a new entry and set `meta.bytes` to what it takes on disk.
    pub fn add(&self, meta: &mut Meta, payload: &Payload, thumb: Option<&[u8]>) -> io::Result<()> {
        let written = (|| {
            let data = self.cipher.seal(&payload.encode())?;
            write_atomic(&self.path(meta.id, "d"), &data)?;
            meta.bytes = data.len() as u64;
            if let Some(png) = thumb {
                let t = self.cipher.seal(png)?;
                write_atomic(&self.path(meta.id, "t"), &t)?;
                meta.bytes += t.len() as u64;
            }
            self.write_meta(meta)
        })();
        if written.is_err() {
            let _ = self.remove(meta.id);
        }
        written
    }

    /// After a pin or a reuse.
    pub fn write_meta(&self, meta: &Meta) -> io::Result<()> {
        let json = serde_json::to_vec(meta).map_err(io::Error::other)?;
        write_atomic(&self.path(meta.id, "m"), &self.cipher.seal(&json)?)
    }

    pub fn payload(&self, id: u64) -> Option<Payload> {
        Payload::decode(&self.cipher.open(&fs::read(self.path(id, "d")).ok()?)?)
    }

    pub fn thumb(&self, id: u64) -> Option<Vec<u8>> {
        self.cipher.open(&fs::read(self.path(id, "t")).ok()?)
    }

    /// The `.m` first: what remains is swept at the next start.
    pub fn remove(&self, id: u64) -> io::Result<()> {
        self.remove_damaged(&id.to_string())
    }

    /// The files of an entry by name, as `load` reports one it couldn't read.
    /// Every file is tried; the first failure is returned.
    pub fn remove_damaged(&self, stem: &str) -> io::Result<()> {
        let mut failed = Ok(());
        for ext in ["m", "d", "t"] {
            match fs::remove_file(self.items.join(format!("{stem}.{ext}"))) {
                Err(e) if e.kind() != io::ErrorKind::NotFound && failed.is_ok() => failed = Err(e),
                _ => {}
            }
        }
        failed
    }
}

/// Every entry and the key: what Clear all does when the key can't be read.
pub fn wipe(dir: &Path) {
    let _ = fs::remove_dir_all(dir.join("items"));
    let _ = fs::remove_file(dir.join("key.bin"));
}

#[cfg(test)]
pub(crate) fn test_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("notchera-clip-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(test)]
mod tests {
    use super::*;
    use poni_core::cliphistory::Part;

    fn payload(text: &str) -> Payload {
        Payload { parts: vec![(Part::Text, text.as_bytes().to_vec())] }
    }

    #[test]
    fn sealing_round_trips_and_notices_changes() {
        let c = Cipher::new(&[7; 32]).unwrap();
        for data in [&b""[..], b"a secret", &[0xAB; 100_000]] {
            let sealed = c.seal(data).unwrap();
            assert_eq!(c.open(&sealed).as_deref(), Some(data));
            assert!(data.len() < 4 || !sealed.windows(data.len()).any(|w| w == data));
            let mut changed = sealed.clone();
            *changed.last_mut().unwrap() ^= 1;
            assert_eq!(c.open(&changed), None);
            assert_eq!(c.open(&sealed[..sealed.len() - 1]), None);
        }
        // A new nonce every time; another key opens nothing.
        let a = c.seal(b"x").unwrap();
        assert_ne!(a, c.seal(b"x").unwrap());
        assert_eq!(Cipher::new(&[8; 32]).unwrap().open(&a), None);
        assert_eq!(c.open(b"NCL1"), None);
    }

    #[test]
    fn entries_come_back_and_damaged_ones_are_skipped() {
        let dir = test_dir("store");
        let store = Store::open(&dir).unwrap();
        for id in 1..=4u64 {
            let mut m = Meta { id, preview: format!("very secret {id}"), ..Meta::default() };
            store.add(&mut m, &payload(&format!("very secret {id}")), (id == 1).then_some(&b"thumb"[..])).unwrap();
            assert!(m.bytes > 0);
        }
        // Nothing readable on disk.
        for f in fs::read_dir(dir.join("items")).unwrap() {
            let bytes = fs::read(f.unwrap().path()).unwrap();
            assert!(!bytes.windows(6).any(|w| w == b"secret"));
        }
        fs::write(dir.join("items/2.m"), b"garbage").unwrap();
        fs::write(dir.join("items/3.d"), b"NCL1 cut short").unwrap();
        fs::remove_file(dir.join("items/4.d")).unwrap();
        fs::write(dir.join("items/9.d"), b"never committed").unwrap();
        fs::write(dir.join("items/9.m.tmp"), b"half").unwrap();
        let again = Store::open(&dir).unwrap();
        let (mut metas, skipped) = again.load();
        metas.sort_by_key(|m| m.id);
        assert_eq!(metas.iter().map(|m| m.id).collect::<Vec<_>>(), [1, 3]);
        assert_eq!(skipped.len(), 2);
        assert_eq!(again.payload(1), Some(payload("very secret 1")));
        assert_eq!(again.thumb(1).as_deref(), Some(&b"thumb"[..]));
        assert_eq!(again.payload(3), None);
        assert!(!dir.join("items/9.d").exists() && !dir.join("items/9.m.tmp").exists());
        again.remove(1).unwrap();
        assert_eq!(again.load().0.len(), 1);
        // What didn't read back can be deleted by the name it was reported by.
        for stem in again.load().1 {
            again.remove_damaged(&stem).unwrap();
        }
        assert!(again.load().1.is_empty() && !dir.join("items/2.m").exists() && !dir.join("items/2.d").exists());
        // A key that can't be unsealed: nothing opens, nothing is lost.
        fs::write(dir.join("key.bin"), b"not sealed by us").unwrap();
        assert!(Store::open(&dir).is_err());
        assert!(dir.join("items/3.m").exists());
        wipe(&dir);
        assert!(Store::open(&dir).unwrap().load().0.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }
}

//! Asks the PC's own Git about a repository, and never changes it: no lock
//! is taken, no index refreshed, nothing fetched, and no program that the
//! repository's settings name is run (hooks, filters, viewers, a file
//! monitor). Nothing it says goes into Notchera's log.

use super::downloader::{resume, Job};
use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::channel;
use std::time::Duration;
use windows::core::{w, PCWSTR};
use windows::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW, CREATE_SUSPENDED, IDLE_PRIORITY_CLASS};

/// More than this is no answer worth having.
const MOST: u64 = 16 << 20;

/// Settings of Git's own that would run something or go somewhere.
const QUIET: [&str; 6] =
    ["core.fsmonitor=false", "core.hooksPath=NUL", "protocol.allow=never", "log.showSignature=false", "log.showRoot=true", "core.untrackedCache=false"];

#[derive(Clone, Debug)]
pub struct Git {
    exe: PathBuf,
}

/// How a question is asked.
#[derive(Clone, Copy)]
pub enum Pace {
    /// Someone waits for the picture.
    Soon,
    /// Only when the PC has nothing better to do.
    Idle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failed {
    /// Git said no.
    Refused,
    /// It took too long, or didn't start.
    Lost,
}

impl Git {
    /// The Git of this PC: on the PATH, where its installer says, or in the
    /// usual places.
    pub fn find() -> Option<Self> {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let on_path = std::env::split_paths(&path).filter(|d| d.is_absolute()).map(|d| d.join("git.exe"));
        let roots = installed().into_iter().chain(["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"].iter().filter_map(|v| Some(PathBuf::from(std::env::var_os(v)?).join("Git"))));
        let user = std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join(r"Programs\Git"));
        let exe = on_path.chain(roots.chain(user).map(|r| r.join(r"cmd\git.exe"))).find(|p| p.is_file())?;
        Some(Self { exe: straight(&exe).unwrap_or(exe) })
    }

    #[cfg(test)]
    pub fn exe(&self) -> &Path {
        &self.exe
    }

    /// Ask in the folder `dir`; what Git wrote.
    pub fn ask<S: AsRef<OsStr>>(&self, dir: &Path, args: impl IntoIterator<Item = S>, pace: Pace) -> Result<Vec<u8>, Failed> {
        let mut cost = Duration::ZERO;
        self.ask_at(dir, args, pace, &mut cost)
    }

    /// [`ask`](Self::ask), and add the processor time it took to `cost`.
    pub fn ask_at<S: AsRef<OsStr>>(&self, dir: &Path, args: impl IntoIterator<Item = S>, pace: Pace, cost: &mut Duration) -> Result<Vec<u8>, Failed> {
        let mut cmd = Command::new(&self.exe);
        // What a terminal or a hook that started Notchera had set for its
        // own repository is not for this one.
        for (name, _) in std::env::vars_os().filter(|(n, _)| n.to_string_lossy().to_ascii_uppercase().starts_with("GIT_")) {
            cmd.env_remove(name);
        }
        for q in QUIET {
            cmd.arg("-c").arg(q);
        }
        let (priority, limit) = match pace {
            Pace::Soon => (BELOW_NORMAL_PRIORITY_CLASS, Duration::from_secs(8)),
            Pace::Idle => (IDLE_PRIORITY_CLASS, Duration::from_secs(60)),
        };
        cmd.arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ASKPASS", "")
            .env("SSH_ASKPASS", "")
            .env("GCM_INTERACTIVE", "never")
            .env("GIT_PAGER", "")
            // Not Notchera's own folder: nobody's folder is held.
            .current_dir(std::env::var_os("SystemRoot").unwrap_or_else(|| OsString::from(r"C:\")))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags((CREATE_NO_WINDOW | CREATE_SUSPENDED | priority).0);
        let job = Job::new().map_err(|_| Failed::Lost)?;
        let mut child = job.spawn(&mut cmd).map_err(|_| Failed::Lost)?;
        let Some(out) = child.stdout.take() else { return Err(Failed::Lost) };
        let (tx, rx) = channel();
        let read = std::thread::Builder::new().name("git-answer".into()).spawn(move || {
            let mut all = Vec::new();
            let whole = out.take(MOST + 1).read_to_end(&mut all).is_ok() && all.len() as u64 <= MOST;
            let _ = tx.send(whole.then_some(all));
        });
        let answer = match (read, resume(child.id())) {
            (Ok(_), Ok(())) => rx.recv_timeout(limit).ok().flatten(),
            _ => None,
        };
        if answer.is_none() {
            // Too slow or too much: Git and all it started end here.
            job.end();
        }
        let ended = child.wait();
        *cost += job.used();
        match (answer, ended) {
            (Some(a), Ok(s)) if s.success() => Ok(a),
            (Some(_), Ok(_)) => Err(Failed::Refused),
            _ => Err(Failed::Lost),
        }
    }
}

/// `cmd\git.exe` only starts the real one: skipping it saves a process.
fn straight(exe: &Path) -> Option<PathBuf> {
    let dir = exe.parent()?;
    let named = |n: &str| dir.file_name().is_some_and(|d| d.eq_ignore_ascii_case(n));
    let root = (named("cmd") || named("bin")).then(|| dir.parent())??;
    ["ucrt64", "mingw64", "clangarm64", "mingw32"].iter().map(|m| root.join(m).join(r"bin\git.exe")).find(|p| p.is_file())
}

/// Where Git for Windows says it is.
fn installed() -> Vec<PathBuf> {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    const KEY: PCWSTR = w!(r"SOFTWARE\GitForWindows");
    let mut out = Vec::new();
    for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        let mut buf = [0u16; 1024];
        let mut bytes = std::mem::size_of_val(&buf) as u32;
        let r = unsafe { RegGetValueW(root, KEY, w!("InstallPath"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut bytes)) };
        if r.is_ok() {
            let n = buf.iter().position(|c| *c == 0).unwrap_or(0);
            out.push(PathBuf::from(String::from_utf16_lossy(&buf[..n])));
        }
    }
    out.retain(|p| p.is_absolute());
    out
}

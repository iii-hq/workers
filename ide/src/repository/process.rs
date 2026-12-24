//! The git a worker started, so that the next one can end it: a worker that
//! is killed leaves it running, and it would go on writing.

use std::path::Path;

use serde::{Deserialize, Serialize};

/// Its number is given to others later, but not with the same start.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Process {
    pub pid: i32,
    started: u64,
    /// See [`boot`]. A note without one is not of ours.
    #[serde(default)]
    boot: Option<String>,
}

impl Process {
    /// It leads a group of its own. `None` when it has ended, or where the
    /// system does not say when it started.
    pub fn of(pid: Option<u32>) -> Option<Self> {
        let pid = i32::try_from(pid?).ok()?;
        let started = started_at(pid)?;
        let boot = Some(boot()?);
        Some(Self { pid, started, boot })
    }

    /// Whether it runs, or something it started that works in `folder`: that
    /// keeps the group's number from being given to others.
    #[cfg(unix)]
    fn runs(&self, folder: &Path) -> bool {
        // Nothing outlives a restart of the computer.
        if self.boot.is_none() || self.boot != boot() {
            return false;
        }
        if let Some(started) = started_at(self.pid) {
            return started == self.started;
        }
        let in_it = crate::worktree::processes::all_in(folder);
        // SAFETY: takes a number, and only reads.
        in_it
            .iter()
            .any(|pid| unsafe { libc::getpgid(*pid) } == self.pid)
    }

    /// Ends it with all it started, and waits for that.
    #[cfg(unix)]
    pub fn end(&self, folder: &Path) -> std::io::Result<()> {
        for _ in 0..50 {
            if !self.runs(folder) {
                return Ok(());
            }
            // SAFETY: a signal to the group that was just found to be ours.
            unsafe { libc::killpg(self.pid, libc::SIGKILL) };
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let message = "the git of an earlier worker does not end";
        Err(std::io::Error::new(std::io::ErrorKind::TimedOut, message))
    }

    #[cfg(not(unix))]
    pub fn end(&self, _: &Path) -> std::io::Result<()> {
        Ok(())
    }
}

/// Linux counts the start of a process from the start of the system, so that
/// another one can have the same number and the same start after a restart.
#[cfg(target_os = "linux")]
fn boot() -> Option<String> {
    let id = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
    Some(id.trim().to_string())
}

/// The start is a date here, and no other has that.
#[cfg(target_os = "macos")]
fn boot() -> Option<String> {
    Some("dated".into())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn boot() -> Option<String> {
    None
}

/// Only means something next to another one of the same system. `None` as well
/// for one that has ended and is not collected yet.
#[cfg(target_os = "linux")]
fn started_at(pid: i32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The name before it can hold anything, brackets too.
    let (_, fields) = stat.rsplit_once(')')?;
    let mut fields = fields.split_whitespace();
    if matches!(fields.next()?, "Z" | "X") {
        return None;
    }
    // The 22nd of all, and this was the third.
    fields.nth(18)?.parse().ok()
}

#[cfg(target_os = "macos")]
fn started_at(pid: i32) -> Option<u64> {
    // SAFETY: numbers and arrays of numbers, for which zero is a valid value.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = i32::try_from(size_of_val(&info)).ok()?;
    // SAFETY: `info` is a valid place for `size` bytes; it is only read when
    // the call says that it filled all of it.
    let filled = unsafe {
        let info = (&raw mut info).cast();
        libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, info, size)
    };
    let ended = info.pbi_status == libc::SZOMB;
    (filled == size && !ended).then(|| info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn started_at(_: i32) -> Option<u64> {
    None
}

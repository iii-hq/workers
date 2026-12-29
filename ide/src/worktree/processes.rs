//! Which program works in a folder, asked of the system.

use std::path::{Path, PathBuf};

pub enum Runs {
    Nobody,
    /// A process of the same user, as `name (pid)`.
    In(String),
    /// This system does not tell.
    Unknown,
}

/// Whether a process of the same user has its working folder in `folder`,
/// which is given without links. One that cannot be read does not count.
pub fn runs_in(folder: &Path) -> Runs {
    let Some(all) = processes() else {
        return Runs::Unknown;
    };
    let in_it = |pid: &i32| folder_of(*pid).is_some_and(|dir| dir.starts_with(folder));
    match all.into_iter().find(in_it) {
        Some(pid) => Runs::In(format!("{} ({pid})", name_of(pid))),
        None => Runs::Nobody,
    }
}

/// All of them, by their numbers.
pub fn all_in(folder: &Path) -> Vec<i32> {
    let mut all = processes().unwrap_or_default();
    all.retain(|pid| folder_of(*pid).is_some_and(|dir| dir.starts_with(folder)));
    all
}

/// `None` when the system does not say which there are.
#[cfg(target_os = "linux")]
fn processes() -> Option<Vec<i32>> {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: takes nothing, touches nothing and cannot fail.
    let me = unsafe { libc::geteuid() };
    let entries = std::fs::read_dir("/proc").ok()?.flatten();
    let mine = entries.filter_map(|entry| {
        let pid = entry.file_name().to_str()?.parse::<i32>().ok()?;
        (entry.metadata().ok()?.uid() == me).then_some(pid)
    });
    let mine: Vec<i32> = mine.collect();
    // At least this very process is there where `/proc` is what it should be.
    (!mine.is_empty()).then_some(mine)
}

#[cfg(target_os = "linux")]
fn folder_of(pid: i32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
}

#[cfg(target_os = "linux")]
fn name_of(pid: i32) -> String {
    let name = std::fs::read_to_string(format!("/proc/{pid}/comm"));
    name.unwrap_or_default().trim().to_string()
}

/// What `lsof -d cwd` asks as well; it takes no special rights.
#[cfg(target_os = "macos")]
fn processes() -> Option<Vec<i32>> {
    /// From `sys/proc_info.h`, which `libc` does not have.
    const PROC_UID_ONLY: u32 = 4;
    const PID: usize = size_of::<i32>();
    // SAFETY: takes nothing, touches nothing and cannot fail.
    let me = unsafe { libc::geteuid() };
    let mut pids: Vec<i32> = Vec::new();
    // Again with more room while it comes back full: it may have been cut.
    for room in [1 << 12, 1 << 15, 1 << 18] {
        pids.resize(room, 0);
        let size = i32::try_from(room * PID).ok()?;
        // SAFETY: `pids` has room for `size` bytes, and any bytes are a number.
        let filled =
            unsafe { libc::proc_listpids(PROC_UID_ONLY, me, pids.as_mut_ptr().cast(), size) };
        if filled <= 0 {
            return None;
        }
        if filled < size {
            pids.truncate(filled as usize / PID);
            return Some(pids);
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn folder_of(pid: i32) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    // SAFETY: numbers and arrays of numbers, for which zero is a valid value.
    let mut info: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
    let size = i32::try_from(size_of_val(&info)).ok()?;
    // SAFETY: `info` is a valid place for `size` bytes; it is only read when
    // the call says that it filled all of it.
    let filled = unsafe {
        let info = (&raw mut info).cast();
        libc::proc_pidinfo(pid, libc::PROC_PIDVNODEPATHINFO, 0, info, size)
    };
    if filled != size {
        return None;
    }
    // One array of 1024 characters that `libc` cuts into 32 rows.
    let path = info.pvi_cdir.vip_path.iter().flatten().map(|c| *c as u8);
    let path: Vec<u8> = path.take_while(|c| *c != 0).collect();
    (!path.is_empty()).then(|| std::ffi::OsString::from_vec(path).into())
}

#[cfg(target_os = "macos")]
fn name_of(pid: i32) -> String {
    let mut name = [0_u8; 64];
    // SAFETY: `name` has room for the size that is given.
    let length =
        unsafe { libc::proc_name(pid, name.as_mut_ptr().cast(), name.len() as u32) }.max(0);
    let name = &name[..name.len().min(length as usize)];
    String::from_utf8_lossy(name).into_owned()
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn processes() -> Option<Vec<i32>> {
    None
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn folder_of(_: i32) -> Option<PathBuf> {
    None
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn name_of(_: i32) -> String {
    String::new()
}

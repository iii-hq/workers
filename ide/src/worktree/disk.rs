//! How much disk space a worktree takes, and how much has to stay free.

use std::path::Path;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::clone_dir::{blocking, kept_in, probe, same_volume};
use super::fast_checkout::CheckoutCache;
use super::git::{At, LOOK_LIMIT, look};
use super::mark::common_dir;
use crate::config::ShellConfig;
use crate::fs::error::FsError;

/// What most disks give a file at least.
const BLOCK: u64 = 4096;
const MB: u64 = 1 << 20;
const GB: u64 = 1 << 30;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
pub struct DiskUse {
    /// What the worktree's files take on the disk now. When they are shared, only
    /// those that differ from the kept checkout.
    pub bytes: u64,
    /// Whether they share their space with another copy until they change.
    pub shared: bool,
}

/// What a new worktree in `beside` will take, as far as anybody can tell. It
/// is made from the checkout `cwd` is in.
pub async fn need(
    cwd: At<'_>,
    repo: At<'_>,
    beside: &Path,
    cache: Option<&CheckoutCache>,
) -> Option<u64> {
    if let Some(cache) = cache
        && shares(repo, beside, cache).await
    {
        return Some(0);
    }
    checkout_bytes(cwd).await
}

/// Whether the files will come from a checkout that is kept already. The
/// first worktree of a repository is an ordinary one on every disk.
async fn shares(repo: At<'_>, beside: &Path, cache: &CheckoutCache) -> bool {
    let common = common_dir(repo).await.ok();
    let Some(common) = common.and_then(|dir| dir.canonicalize().ok()) else {
        return false;
    };
    let (kept, dir) = (cache.bucket(&common), cache.dir.clone());
    let beside = beside.to_path_buf();
    let ask = move || {
        Ok(!kept_in(&kept).is_empty() && same_volume(&dir, &beside) && probe(&dir).is_some())
    };
    blocking("asking the disk", ask).await.unwrap_or(false)
}

/// The files of the checkout `at` is in, from the sizes in git's index: asking
/// git for its objects would fetch them one by one in a partial clone. `None`
/// without an index, as in a bare repository.
pub async fn checkout_bytes(at: At<'_>) -> Option<u64> {
    let args = ["ls-files", "--debug", "--", ":/"];
    let out = look(at, &args, LOOK_LIMIT).await.ok()?;
    let sizes = out.all().ok()?.lines().filter_map(|line| {
        let size = line.strip_prefix("  size: ")?.split('\t').next()?;
        size.parse::<u64>().ok()
    });
    let sizes: Vec<u64> = sizes.map(on_disk).collect();
    (!sizes.is_empty()).then(|| sizes.iter().sum())
}

/// What a file of that length takes.
pub fn on_disk(length: u64) -> u64 {
    length.div_ceil(BLOCK) * BLOCK
}

/// S227 when `need` more bytes in `beside` would leave less free than
/// `worktrees.keep_free_mb`. A disk that does not say what is free is no
/// reason to refuse, nor is a size nobody can tell, but the person is told: the
/// answer is a note for them.
pub fn check(
    beside: &Path,
    need: Option<u64>,
    cfg: &ShellConfig,
) -> Result<Option<String>, FsError> {
    let keep = cfg.worktrees.keep_free_mb.saturating_mul(MB);
    room(free_bytes(beside), need, keep)
}

/// Whether less is free in `at` already than `worktrees.keep_free_mb`. Not when
/// the disk does not say.
pub fn is_short(at: &Path, cfg: &ShellConfig) -> bool {
    let keep = cfg.worktrees.keep_free_mb.saturating_mul(MB);
    free_bytes(at).is_some_and(|free| free < keep)
}

fn room(free: Option<u64>, need: Option<u64>, keep: u64) -> Result<Option<String>, FsError> {
    let Some(free) = free else {
        let unasked = "The disk does not say how much space is free, so \
                       worktrees.keep_free_mb was not looked at.";
        return Ok((keep > 0).then(|| unasked.into()));
    };
    match no_room(free, need, keep) {
        Some(why) => Err(FsError::new("S227", why)),
        None if need.is_none() && keep > 0 => {
            let unknown = "Nobody could tell how much space the new worktree takes, so it was \
                           not counted for worktrees.keep_free_mb.";
            Ok(Some(unknown.into()))
        }
        None => Ok(None),
    }
}

fn no_room(free: u64, need: Option<u64>, keep: u64) -> Option<String> {
    if keep == 0 || free.saturating_sub(need.unwrap_or(0)) >= keep {
        return None;
    }
    let needs = match need {
        None => "nobody can tell how much it needs".to_string(),
        Some(0) => "it would share its files with a kept checkout".to_string(),
        Some(bytes) => format!("it needs about {}", size(bytes)),
    };
    Some(format!(
        "There is no room for another worktree: {needs}, {} are free, and {} have to stay free \
         (worktrees.keep_free_mb). Change Keep free (MB) under Worktrees in the IDE settings.",
        size(free),
        size(keep)
    ))
}

fn size(bytes: u64) -> String {
    if bytes >= GB {
        format!("{:.1} GB", bytes as f64 / GB as f64)
    } else {
        format!("{} MB", bytes.div_ceil(MB))
    }
}

/// Bytes free for this user on the filesystem holding `path`.
#[cfg(unix)]
#[allow(clippy::unnecessary_cast)] // `statvfs` field widths differ between platforms.
pub fn free_bytes(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: `path` is NUL-terminated and `stat` is a valid place for the
    // call to write; it is only read after the call reports success.
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(path.as_ptr(), &mut stat) } != 0 {
        return None;
    }
    Some((stat.f_bavail as u64).saturating_mul(stat.f_frsize as u64))
}

#[cfg(windows)]
pub fn free_bytes(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::null_mut;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    // A network share needs the separator that joining nothing puts at the end.
    let path = path.join("");
    let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0;
    // SAFETY: `path` ends in a zero, `free` is a valid place for the call to
    // write, and the two numbers nobody asks for may be null.
    let ok = unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &mut free, null_mut(), null_mut()) };
    (ok != 0).then_some(free)
}

#[cfg(not(any(unix, windows)))]
pub fn free_bytes(_path: &Path) -> Option<u64> {
    None
}

#[cfg(test)]
#[path = "disk_tests.rs"]
mod tests;

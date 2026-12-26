//! `shell::worktree::usage`: what removing a worktree would free.

use std::collections::HashMap;
use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::create::allowed;
use super::git::At;
use super::list::{Repository, real};
use super::remove::marked_at;
use crate::config::ShellConfig;
use crate::fs::error::FsError;
use crate::functions::workspace::{WorkspaceValidateRequest, handle_validate};

pub const USAGE_FN_ID: &str = "shell::worktree::usage";

const LIMIT: Duration = Duration::from_secs(30);

#[derive(Debug, Deserialize, JsonSchema)]
pub struct UsageRequest {
    /// The worktree's own folder, one `shell::worktree::create` made.
    pub path: String,
}

#[derive(Debug, Default, Serialize, JsonSchema, PartialEq, Eq)]
pub struct UsageResponse {
    /// The disk space that would be free again.
    pub frees_bytes: u64,
    /// The space of files that also have a name outside the worktree, as with
    /// pnpm's store: they stay there, so this is not freed.
    pub linked_bytes: u64,
    /// This disk lets files share their space and does not say which do:
    /// `frees_bytes` is the most it can be.
    pub at_most: bool,
    /// `false` when not all could be looked at: it took too long, or a folder
    /// could not be read.
    pub complete: bool,
}

/// Looks at every file of the worktree.
pub async fn usage(req: UsageRequest, cfg: Arc<ShellConfig>) -> Result<UsageResponse, FsError> {
    let folder = real(Path::new(&req.path));
    let request = WorkspaceValidateRequest { path: req.path };
    let from = PathBuf::from(handle_validate(request, cfg.clone()).await?.path);
    let repository = Repository::of(At {
        dir: &from,
        cfg: &cfg,
    })
    .await?;
    marked_at(&repository, &folder)?;
    allowed(&folder, &cfg)?;
    tokio::task::spawn_blocking(move || measure(&folder, LIMIT))
        .await
        .map_err(|e| FsError::new("S216", format!("measuring the worktree failed: {e}")))
}

pub(crate) fn measure(root: &Path, limit: Duration) -> UsageResponse {
    let began = Instant::now();
    let mut usage = UsageResponse {
        at_most: shares_space(root),
        complete: true,
        ..UsageResponse::default()
    };
    let Ok(top) = root.symlink_metadata().map(|meta| OnDisk::of(&meta)) else {
        usage.complete = false;
        return usage;
    };
    usage.frees_bytes = top.bytes;
    // Files with several names: how many were not met yet, and the space.
    let mut linked: HashMap<u64, (u64, u64)> = HashMap::new();
    let mut folders = vec![root.to_path_buf()];
    'walk: while let Some(folder) = folders.pop() {
        let Ok(entries) = folder.read_dir() else {
            usage.complete = false;
            continue;
        };
        for entry in entries {
            if began.elapsed() >= limit {
                usage.complete = false;
                break 'walk;
            }
            // Of a link itself, not of what it points to.
            let entry = entry.and_then(|entry| Ok((entry.path(), entry.metadata()?)));
            let Ok((path, meta)) = entry else {
                usage.complete = false;
                continue;
            };
            let on_disk = OnDisk::of(&meta);
            if on_disk.disk != top.disk {
                continue;
            }
            if meta.is_dir() {
                folders.push(path);
            } else if on_disk.names > 1 {
                let whole = (on_disk.names, on_disk.bytes);
                let (names, _) = linked.entry(on_disk.id).or_insert(whole);
                *names = names.saturating_sub(1);
                continue;
            }
            usage.frees_bytes += on_disk.bytes;
        }
    }
    for (names, bytes) in linked.into_values() {
        if names == 0 {
            usage.frees_bytes += bytes;
        } else {
            usage.linked_bytes += bytes;
        }
    }
    usage
}

pub(crate) struct OnDisk {
    pub disk: u64,
    pub id: u64,
    names: u64,
    /// The blocks it takes, not its length.
    bytes: u64,
}

impl OnDisk {
    #[cfg(unix)]
    pub fn of(meta: &Metadata) -> Self {
        use std::os::unix::fs::MetadataExt;
        Self {
            disk: meta.dev(),
            id: meta.ino(),
            names: meta.nlink(),
            // Always in units of 512, whatever the disk uses.
            bytes: meta.blocks() * 512,
        }
    }

    #[cfg(not(unix))]
    pub fn of(meta: &Metadata) -> Self {
        Self {
            disk: 0,
            id: 0,
            names: 1,
            bytes: meta.len(),
        }
    }
}

/// Whether files on this disk can share their blocks. Asked by the disk's
/// kind: trying it out would write into somebody's folder.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn shares_space(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `path` is NUL-terminated and `stat` is a valid place for the
    // call to write; it is only read after the call reports success.
    let mut stat: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(path.as_ptr(), &mut stat) } != 0 {
        return false;
    }
    kind_shares_space(&stat)
}

#[cfg(target_os = "linux")]
#[allow(clippy::unnecessary_cast)] // The field's width differs between platforms.
fn kind_shares_space(stat: &libc::statfs) -> bool {
    const BTRFS: u32 = 0x9123_683e;
    // With reflinks, which it does not tell here.
    const XFS: u32 = 0x5846_5342;
    const BCACHEFS: u32 = 0xca45_1a4e;
    const ZFS: u32 = 0x2fc1_2fc1;
    matches!(stat.f_type as u32, BTRFS | XFS | BCACHEFS | ZFS)
}

#[cfg(target_os = "macos")]
fn kind_shares_space(stat: &libc::statfs) -> bool {
    let name = stat.f_fstypename.iter().map(|c| *c as u8);
    name.take_while(|c| *c != 0).eq(*b"apfs")
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn shares_space(_: &Path) -> bool {
    false
}

#[cfg(all(test, unix))]
#[path = "usage_tests.rs"]
mod tests;

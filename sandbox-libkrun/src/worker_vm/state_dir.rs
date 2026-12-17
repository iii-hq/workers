// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Rev 3.6d: the adapter's own folders, from its root (`~/.iii/sandbox`)
//! down to the state folder, are private under any umask. The folders above
//! the root are the host's: they may be group-writable.

use std::fs::{File, Permissions};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};

use nix::fcntl::{OFlag, open, openat};
use nix::sys::stat::Mode;

use crate::sandbox_daemon::SandboxError;

/// Makes `base` and the missing folders above it 0700. Then, through one
/// descriptor walk from `/`, proves each folder above `root` held by this
/// user or root and not writable by others without the sticky bit, and each
/// folder from `root` down to `base` a directory (not a link) of this user
/// with no group or other write. An owned one with group write only is set
/// to 0700; one that others can write is refused, as content they planted
/// (a `<vm_id>` link, a folder of theirs) would stay.
pub(super) fn ensure(root: &Path, base: &Path) -> Result<(), SandboxError> {
    // An I/O fault, as before this rule: S216, not a refusal.
    let io =
        |path: &Path, e: std::io::Error| SandboxError::FsIo(format!("{}: {e}", path.display()));
    private_dirs(base).map_err(|e| io(base, e))?;
    let host = root.parent().unwrap_or(Path::new("/"));
    let own = base
        .strip_prefix(host)
        .map_err(|_| refused(base, "is not under the adapter root".into()))?;
    let host = host.canonicalize().map_err(|e| io(host, e))?;
    let euid = unsafe { libc::geteuid() };
    let mut path = PathBuf::from("/");
    let mut dir = enter(None, &path, HOST)?;
    above(&dir, &path, euid)?;
    for c in host.components().skip(1) {
        path.push(c);
        dir = enter(Some((&dir, c.as_os_str())), &path, HOST)?;
        above(&dir, &path, euid)?;
    }
    let depth = own.components().count();
    for (i, c) in own.components().enumerate() {
        let Component::Normal(name) = c else {
            return Err(refused(base, "is not a plain path".into()));
        };
        path.push(name);
        dir = enter(Some((&dir, name)), &path, OWN)?;
        let m = dir.metadata().map_err(|e| refused(&path, e.to_string()))?;
        if m.uid() != euid {
            return Err(refused(
                &path,
                format!("is owned by another user; remove it, or make uid {euid} its owner"),
            ));
        }
        if m.mode() & 0o002 != 0 {
            return Err(refused(
                &path,
                "is writable by others; check its contents, then chmod o-w".into(),
            ));
        }
        if m.mode() & 0o020 != 0 {
            dir.set_permissions(Permissions::from_mode(0o700))
                .map_err(|e| refused(&path, format!("cannot be set to 0700: {e}")))?;
            let folder = if i + 1 == depth {
                "adapter state folder"
            } else {
                "adapter folder above the state folder"
            };
            tracing::warn!(folder, "set a group-writable folder to 0700");
        }
    }
    Ok(())
}

/// The adapter's own folder `path` and the missing folders above it, 0700
/// under any umask.
pub(super) fn private_dirs(path: &Path) -> std::io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
}

/// A folder above the adapter's own: held by this user or root, and not
/// writable by others unless sticky. Group write is allowed.
fn above(dir: &File, path: &Path, euid: u32) -> Result<(), SandboxError> {
    let m = dir.metadata().map_err(|e| refused(path, e.to_string()))?;
    match host_fault(m.uid(), m.mode(), euid) {
        Some(fault) => Err(refused(path, fault)),
        None => Ok(()),
    }
}

fn host_fault(uid: u32, mode: u32, euid: u32) -> Option<String> {
    if uid != euid && uid != 0 {
        return Some(format!(
            "(above the adapter state folder) is owned by another user; make uid {euid} or root \
             its owner"
        ));
    }
    if mode & 0o002 != 0 && mode & 0o1000 == 0 {
        return Some(
            "(above the adapter state folder) is writable by others without the sticky bit; \
             run chmod o-w on it"
                .into(),
        );
    }
    None
}

#[cfg(target_os = "linux")]
const HOST: OFlag = OFlag::O_PATH;
#[cfg(not(target_os = "linux"))]
const HOST: OFlag = OFlag::O_RDONLY;
/// Readable, so a lax mode can be set through it.
const OWN: OFlag = OFlag::O_RDONLY;

fn enter(
    parent: Option<(&File, &std::ffi::OsStr)>,
    path: &Path,
    access: OFlag,
) -> Result<File, SandboxError> {
    let flags = access | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
    match parent {
        None => open(path, flags, Mode::empty()),
        Some((dir, name)) => openat(dir, name, flags, Mode::empty()),
    }
    .map(File::from)
    .map_err(|e| {
        refused(
            path,
            format!("is not a directory, is a link, or cannot be opened: {e}"),
        )
    })
}

/// A 0700 temporary folder: an ancestor of a test's state folder, whatever
/// umask an in-process passthrough left (it clears the umask).
#[cfg(test)]
pub(crate) fn private_tempdir() -> tempfile::TempDir {
    tempfile::Builder::new()
        .permissions(Permissions::from_mode(0o700))
        .tempdir()
        .unwrap()
}

fn refused(path: &Path, why: String) -> SandboxError {
    SandboxError::StateFolderRefused(format!("{} {why}", path.display()))
}

#[cfg(test)]
mod tests;

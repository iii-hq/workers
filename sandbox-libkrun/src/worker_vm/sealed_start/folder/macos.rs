// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! macOS admission of a sealed grant (design 3.4): privacy (TCC) before any
//! open, the walk without `O_PATH`, a local APFS volume only (P9), and no
//! access control list that lets another user write the grant or, for a
//! writable folder or an exact file, a folder above it (P17).

use super::*;
use crate::sealed::platform;
use std::os::fd::AsFd;

/// `O_SEARCH`: a folder opened for search only (no read right needed, as
/// Linux `O_PATH`); a kernel without it answers `EINVAL`, and the folder is
/// opened for read instead.
fn search_flags(fallback: bool) -> OFlag {
    if fallback {
        OFlag::O_RDONLY | OFlag::O_DIRECTORY
    } else {
        OFlag::from_bits_retain(libc::O_SEARCH)
    }
}

/// `/`, opened for search.
pub(super) fn search_root() -> io::Result<File> {
    let open = |fallback| {
        nix::fcntl::open(
            "/",
            search_flags(fallback) | OFlag::O_CLOEXEC,
            Mode::empty(),
        )
    };
    match open(false) {
        Err(nix::errno::Errno::EINVAL) => open(true),
        fd => fd,
    }
    .map(File::from)
    .map_err(Into::into)
}

/// The folder `name` in `dir`, opened for search, never through a link.
/// A plain name goes through `platform::open_beneath` (no other kind of
/// part, no `devfs`); `..` (the walk up of `lineage`) is one `openat`.
pub(super) fn search(dir: &File, name: &std::ffi::OsStr) -> io::Result<File> {
    let open = |fallback| -> io::Result<File> {
        let flags = search_flags(fallback);
        if name == ".." {
            openat(dir, name, flags | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC, Mode::empty())
                .map(File::from)
                .map_err(Into::into)
        } else {
            platform::open_beneath(dir.as_fd(), Path::new(name), flags, Mode::empty(), false)
                .map(File::from)
        }
    };
    let found = match open(false) {
        Err(e) if e.raw_os_error() == Some(libc::EINVAL) => open(true),
        fd => fd,
    };
    // macOS answers a link opened `O_DIRECTORY | O_NOFOLLOW` with ENOTDIR;
    // Linux (RESOLVE_NO_SYMLINKS) with ELOOP, the `Symlink` refusal.
    match found {
        Err(e) if e.raw_os_error() == Some(libc::ENOTDIR) => {
            let link = nix::sys::stat::fstatat(dir, name, nix::fcntl::AtFlags::AT_SYMLINK_NOFOLLOW)
                .is_ok_and(|st| {
                    nix::sys::stat::SFlag::from_bits_truncate(st.st_mode)
                        & nix::sys::stat::SFlag::S_IFMT
                        == nix::sys::stat::SFlag::S_IFLNK
                });
            Err(if link {
                io::Error::from_raw_os_error(libc::ELOOP)
            } else {
                e
            })
        }
        found => found,
    }
}

/// The exact file `leaf` in `dir`, never through a link, never blocking.
pub(super) fn open_leaf(dir: &File, leaf: &std::ffi::OsStr, access: OFlag) -> io::Result<File> {
    platform::open_beneath(
        dir.as_fd(),
        Path::new(leaf),
        access | OFlag::O_NONBLOCK | OFlag::O_NOCTTY,
        Mode::empty(),
        false,
    )
    .map(File::from)
}

/// Privacy (TCC) of the host `path`, before anything opens it: a probe with
/// a deadline, never a wait for a prompt. `grant` names the grant.
pub(super) fn privacy(path: &str, grant: &str) -> Result<(), SandboxError> {
    match platform::privacy_refusal(Path::new(path)) {
        Ok(None) => Ok(()),
        Ok(Some(why)) => Err(SandboxError::PrivacyProtected(format!("{grant}: {why}"))),
        Err(e) => Err(boot_error(format!("{grant}: the privacy probe failed ({e})"))),
    }
}

/// P9 on macOS: a local APFS volume, else S305 with the type.
pub(super) fn filesystem(grant: &str, fd: &File) -> Result<(), SandboxError> {
    match platform::fs_refusal(fd.as_fd()) {
        Ok(None) => Ok(()),
        Ok(Some(kind)) => Err(SandboxError::UnsupportedFilesystem(format!(
            "{grant}: a sealed grant needs a local APFS volume (this one is {kind})"
        ))),
        Err(e) => Err(boot_error(format!(
            "{grant}: the file system cannot be read ({e})"
        ))),
    }
}

/// P17: an ACL of `dir` lets another user write it, or, with `above`, an
/// ACL of a folder above it does (walked up with `..` to `/`, mounts
/// crossed). Any failure to read a list counts as one (fail closed).
pub(super) fn shared(dir: &File, above: bool) -> bool {
    let lets = |f: &File| platform::others_may_write_acl(f.as_fd()).unwrap_or(true);
    if lets(dir) {
        return true;
    }
    if !above {
        return false;
    }
    let Ok(mut here) = dir.try_clone() else {
        return true;
    };
    let Ok(mut id) = identity(&here) else {
        return true;
    };
    // A path holds at most PATH_MAX / 2 parts.
    for _ in 0..libc::PATH_MAX / 2 {
        let Ok(up) = search(&here, "..".as_ref()) else {
            return true;
        };
        let Ok(next) = identity(&up) else {
            return true;
        };
        if next == id {
            return false;
        }
        if lets(&up) {
            return true;
        }
        (here, id) = (up, next);
    }
    true
}

/// One folder grant of a run on macOS, in the order that keeps each
/// refusal its own: privacy (S305) before any open; the walk (R10, S501);
/// the file system (S305); then the ACL rule (S501) on the folder, and for
/// a writable one on every folder above it.
pub(in crate::worker_vm::sealed_start) fn admit_folder_scope(
    m: &SealMount,
    policy: &FolderPolicy,
) -> Result<(File, ObjectIdentity), SandboxError> {
    let grant = format!("folder grant at guest path {}", m.guest_path);
    privacy(&m.host_path, &grant)?;
    let (pin, identity) = admit_folder(&m.host_path, policy).map_err(|r| r.error(&m.host_path))?;
    filesystem(&grant, &pin)?;
    if shared(&pin, !m.read_only) {
        return Err(Refusal::SharedAcl.error(&m.host_path));
    }
    Ok((pin, identity))
}

/// The ACL rule of an exact file: the file, its folder and every folder
/// above it. A file on another file system than local APFS is left to the
/// file-system refusal, which comes next with its own text.
pub(super) fn shared_file(dir: &File, file: &File) -> bool {
    if !matches!(platform::fs_refusal(file.as_fd()), Ok(None)) {
        return false;
    }
    platform::others_may_write_acl(file.as_fd()).unwrap_or(true) || shared(dir, true)
}

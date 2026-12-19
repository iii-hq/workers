// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Owner: agent A. The beneath-walk that admission (C1) and the folder proxy
//! (C2) share, the mount view and the path of a held descriptor.

use super::super::unsupported;
use nix::fcntl::OFlag;
use nix::sys::stat::Mode;
use std::io;
use std::os::fd::{BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};

/// One `openat(O_NOFOLLOW | O_CLOEXEC)` per plain part from `dir`; with
/// `same_fs`, `st_dev` equal to `dir`'s at each step.
pub(in crate::sealed::platform) fn open_beneath(
    _dir: BorrowedFd<'_>,
    _rel: &Path,
    _flags: OFlag,
    _mode: Mode,
    _same_fs: bool,
) -> io::Result<OwnedFd> {
    Err(unsupported("sealed beneath-walk"))
}

/// `fcntl(F_GETPATH)`.
pub(in crate::sealed::platform) fn fd_path(_fd: BorrowedFd<'_>) -> io::Result<PathBuf> {
    Err(unsupported("sealed descriptor path"))
}

/// `fstatfs` `f_fsid` (two `i32` as one `u64`).
pub(in crate::sealed::platform) fn mount_id(_fd: BorrowedFd<'_>) -> io::Result<u64> {
    Err(unsupported("sealed mount view identity"))
}

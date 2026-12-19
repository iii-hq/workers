// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Owner: agent C1. The file rules of a sealed grant on macOS (design
//! section 3.4): local APFS only, the ACL rule (P17), the privacy (TCC)
//! probe, and `.iii` by identity on a case-insensitive volume (P10).

use super::super::unsupported;
use crate::sealed::mounts::ObjectIdentity;
use std::io;
use std::os::fd::BorrowedFd;
use std::path::Path;

/// `fstatfs`: `f_fstypename == "apfs"` and `MNT_LOCAL`, else
/// `Some(f_fstypename)`.
pub(in crate::sealed::platform) fn fs_refusal(_fd: BorrowedFd<'_>) -> io::Result<Option<String>> {
    Err(unsupported("sealed file system check"))
}

/// `acl_get_fd_np(ACL_TYPE_EXTENDED)`: an allow entry for anyone but the
/// owner with a write-class permission.
pub(in crate::sealed::platform) fn others_may_write_acl(_fd: BorrowedFd<'_>) -> io::Result<bool> {
    Err(unsupported("sealed ACL check"))
}

/// A probe with a short deadline that never waits for a TCC prompt.
pub(in crate::sealed::platform) fn privacy_refusal(_path: &Path) -> io::Result<Option<String>> {
    Err(unsupported("sealed privacy (TCC) check"))
}

pub(in crate::sealed::platform) fn hidden_iii(
    _dir: BorrowedFd<'_>,
    _name: &[u8],
    _entry: ObjectIdentity,
) -> io::Result<bool> {
    Err(unsupported("sealed .iii identity rule"))
}

pub(in crate::sealed::platform) fn iii_alias(
    _dir: BorrowedFd<'_>,
    _name: &[u8],
) -> io::Result<bool> {
    Err(unsupported("sealed .iii fold rule"))
}

pub(in crate::sealed::platform) fn is_iii_object(
    _dir: BorrowedFd<'_>,
    _entry: ObjectIdentity,
) -> io::Result<bool> {
    Err(unsupported("sealed .iii probe"))
}

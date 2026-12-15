// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use super::PinId;
use std::{fs::File, io, os::fd::FromRawFd};

/// The kernel, not a caller-selected filesystem, creates this regular inode on
/// its internal shmem mount. No published directory exists on that mount. The
/// inode stays pinned for the owner's lifetime; its empty contents cannot change.
pub(super) fn allocate() -> io::Result<File> {
    // SAFETY: static C string and defined flags; success transfers a fresh fd.
    let fd = unsafe {
        libc::memfd_create(
            c"iii-note-namespace".as_ptr(),
            libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: adopt the one fresh descriptor before any fallible work.
    let file = unsafe { File::from_raw_fd(fd) };
    let seals = libc::F_SEAL_SEAL | libc::F_SEAL_WRITE | libc::F_SEAL_GROW | libc::F_SEAL_SHRINK;
    // SAFETY: F_ADD_SEALS takes precisely one integer argument.
    if unsafe { libc::fcntl(fd, libc::F_ADD_SEALS, seals) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(file)
}

pub(super) fn identity(pin: &File) -> io::Result<PinId> {
    // The owner retains these anonymous regular-file pins. No live directory
    // can be the same object; never translate them into mounted-directory evidence.
    if !pin.metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    PinId::from_pin(pin)
}

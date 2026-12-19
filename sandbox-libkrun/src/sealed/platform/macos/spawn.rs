// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Owner: agent B1. macOS has no `SOCK_CLOEXEC`, `pipe2` or
//! `MSG_CMSG_CLOEXEC`: each sealed descriptor is made, then marked
//! close-on-exec, under one process-wide lock that every spawn of the daemon
//! also takes (P40 WEAKER). `spawn_clean` is `posix_spawn` with
//! `POSIX_SPAWN_CLOEXEC_DEFAULT` and the cdhash check (P36, P37).

use super::super::{CleanChild, Spawn, unsupported};
use std::io;
use std::os::fd::{BorrowedFd, OwnedFd};
use std::os::unix::net::{UnixDatagram, UnixStream};

/// Held for the life of one [`super::super::FdLock`].
pub(in crate::sealed::platform) struct FdGuard;

/// Takes the process-wide lock (`FD_LOCK`).
pub(in crate::sealed::platform) fn fd_lock() -> FdGuard {
    FdGuard
}

pub(in crate::sealed::platform) fn stream_pair() -> io::Result<(UnixStream, UnixStream)> {
    Err(unsupported("sealed stream pair"))
}

pub(in crate::sealed::platform) fn datagram_pair() -> io::Result<(UnixDatagram, UnixDatagram)> {
    Err(unsupported("sealed datagram pair"))
}

pub(in crate::sealed::platform) fn pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    Err(unsupported("sealed pipe"))
}

pub(in crate::sealed::platform) fn recv_fds(
    _socket: BorrowedFd<'_>,
    _buf: &mut [u8],
) -> io::Result<(usize, Vec<OwnedFd>)> {
    Err(unsupported("sealed descriptor receive"))
}

pub(in crate::sealed::platform) fn spawn_clean(_spawn: Spawn<'_>) -> io::Result<CleanChild> {
    Err(unsupported("sealed clean spawn"))
}

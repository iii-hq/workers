// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! The launcher assigns private pairs to stdin (admin) and stdout
//! (delivery) in this dedicated exec. No fd numbers or paths in argv
//! or env. stderr is for errors only. There is no listener or install mode.

use std::fs::File;
use std::io;
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixStream;

use nix::fcntl::{FcntlArg, FdFlag, fcntl};

use super::transfer::check_pair;

fn denied() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "private manager inheritance required",
    )
}

fn check_creator(s: &UnixStream, parent: libc::pid_t) -> io::Result<()> {
    check_pair(s)?;
    let mut peer = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = size_of_val(&peer) as libc::socklen_t;
    // SAFETY: live descriptor, sufficient initialized output, no retained pointer.
    let result = unsafe {
        libc::getsockopt(
            s.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut peer).cast(),
            &mut len,
        )
    };
    // SO_PEERCRED on a socketpair records its creator, NOT the process now
    // holding the other end. Exclusive distribution by the manager is required.
    // SAFETY: Linux credential accessors have no pointer arguments.
    let uid = unsafe { libc::geteuid() };
    if result != 0
        || len as usize != size_of_val(&peer)
        || parent <= 1
        || uid == 0
        || uid != unsafe { libc::getuid() }
        || peer.uid != uid
        || peer.pid != parent
    {
        return Err(denied());
    }
    Ok(())
}

fn identity(s: &UnixStream) -> io::Result<(u64, u64)> {
    let m = File::from(s.as_fd().try_clone_to_owned()?).metadata()?;
    Ok((m.dev(), m.ino()))
}

pub(super) struct Inherited {
    pub(super) admin: UnixStream,
    pub(super) delivery: UnixStream,
}

impl Inherited {
    pub(super) fn take() -> io::Result<Self> {
        let input = io::stdin();
        let output = io::stdout();
        for fd in [input.as_fd(), output.as_fd()] {
            fcntl(fd, FcntlArg::F_SETFD(FdFlag::FD_CLOEXEC))?;
        }
        let admin = UnixStream::from(input.as_fd().try_clone_to_owned()?);
        let control = UnixStream::from(output.as_fd().try_clone_to_owned()?);
        // SAFETY: getppid has no arguments; both kernel credentials must match.
        let parent = unsafe { libc::getppid() };
        check_creator(&admin, parent)?;
        check_creator(&control, parent)?;
        if identity(&admin)? == identity(&control)? {
            return Err(denied());
        }
        Ok(Self {
            admin,
            delivery: control,
        })
    }
}

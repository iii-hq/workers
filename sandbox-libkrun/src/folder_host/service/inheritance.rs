// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! The manager assigns private pairs to stdin (issuer admin) and stdout
//! (activation delivery) in this dedicated exec. No fd numbers or paths in argv
//! or env. stderr is for errors only. There is no listener or install mode.

use std::fs::File;
use std::io::{self, Read};
use std::net::Shutdown;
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

/// After provisioning is complete, no further admin command is valid. EOF,
/// bytes, and read errors all interrupt control, including a partial handoff.
/// Join the monitor before leaving; it must not survive as a second owner.
pub(super) fn supervised(
    admin: UnixStream,
    control: UnixStream,
    session: impl FnOnce(UnixStream) -> io::Result<()>,
) -> io::Result<()> {
    struct Stop(UnixStream);
    impl Drop for Stop {
        fn drop(&mut self) {
            let _ = self.0.shutdown(Shutdown::Both);
        }
    }
    admin.set_read_timeout(None)?;
    let mut watch = admin.try_clone()?;
    let interrupt = control.try_clone()?;
    let completed = std::sync::atomic::AtomicBool::new(false);
    let finished = &completed;
    std::thread::scope(|scope| {
        let watcher = std::thread::Builder::new()
            .name("folder-admin".into())
            .spawn_scoped(scope, move || {
                let event = watch.read(&mut [0]);
                let clean = finished.load(std::sync::atomic::Ordering::Acquire);
                interrupt.shutdown(Shutdown::Both)?;
                match event? {
                    0 if clean => Ok(()),
                    0 => Err(io::Error::other("folder manager lifeline lost")),
                    _ => Err(io::ErrorKind::InvalidData.into()),
                }
            })?;
        // Also interrupt the scoped waiter if the session unwinds.
        let stop = Stop(admin);
        let result = session(control);
        completed.store(true, std::sync::atomic::Ordering::Release);
        drop(stop);
        watcher
            .join()
            .map_err(|_| io::Error::other("folder admin watcher panicked"))??;
        result
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manager_loss_interrupts_an_idle_control_without_peer_cooperation() {
        let (admin, manager) = UnixStream::pair().unwrap();
        let (control, _adapter) = UnixStream::pair().unwrap();
        drop(manager);
        let err = supervised(admin, control, |mut control| {
            control.set_read_timeout(Some(std::time::Duration::from_secs(1)))?;
            assert_eq!(control.read(&mut [0])?, 0);
            Ok(())
        })
        .unwrap_err();
        assert!(err.to_string().contains("manager lifeline lost"));
    }
}

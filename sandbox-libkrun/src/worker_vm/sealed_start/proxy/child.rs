// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! C2 (R8): the folder proxy child on macOS. A clean spawn of this build
//! (`platform::spawn_clean`: no environment, only fds 0-2, own group) and,
//! in place of the Linux pidfd, a kqueue with `EVFILT_PROC NOTE_EXIT` on
//! it: readable once the child exits, never read (the event stays).
//!
//! ```text
//! spawn_clean(__folder-proxy; control -> 0, tree -> 1, stderr -> 2)
//! Watch: kqueue (NOTE_EXIT of pid) + the pid while unreaped
//!   readable          = exited (Lease, drain)
//!   peek_exit         = waitid(P_PID, WNOWAIT): the exit status, no reap
//!   reaping()         = forget the pid first: no peek of a reused pid
//! ```
use crate::sealed::platform::{self, CleanChild, Spawn};
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};
use tokio::io::unix::AsyncFd;

/// Spawns `__folder-proxy`: `control` as fd 0, `tree` as fd 1, this
/// process's stderr as fd 2; its own process group.
pub(super) fn spawn(control: UnixStream, tree: UnixStream) -> io::Result<CleanChild> {
    // Fd 2 is below 3: a copy to keep.
    let stderr = std::io::stderr().as_fd().try_clone_to_owned()?;
    let keep = [(control.as_fd(), 0), (tree.as_fd(), 1), (stderr.as_fd(), 2)];
    platform::spawn_clean(Spawn {
        mode: std::ffi::OsStr::new(crate::folder_proxy::MODE),
        args: &[],
        keep: &keep,
        new_group: true,
        env: &[],
    })
}

/// The exit watch of one unreaped child: readable once it exits.
pub(in crate::worker_vm::sealed_start) struct Watch {
    kq: OwnedFd,
    /// The pid until its reap starts: `peek_exit` never names a reused pid.
    pid: Arc<Mutex<Option<libc::pid_t>>>,
}

impl Watch {
    /// The watch of `child`, an unreaped child of this process.
    pub(in crate::worker_vm::sealed_start) fn of(child: &CleanChild) -> io::Result<Self> {
        let pid = libc::pid_t::try_from(child.id()).map_err(|_| io::ErrorKind::InvalidInput)?;
        // SAFETY: kqueue takes no arguments; the descriptor is ours.
        let raw = unsafe { libc::kqueue() };
        if raw < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: a new descriptor that nothing else owns.
        let kq = unsafe { OwnedFd::from_raw_fd(raw) };
        // SAFETY: FD_CLOEXEC on our own descriptor.
        if unsafe { libc::fcntl(kq.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let change = libc::kevent {
            ident: pid as libc::uintptr_t,
            filter: libc::EVFILT_PROC,
            flags: libc::EV_ADD,
            fflags: libc::NOTE_EXIT,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        // SAFETY: a live kqueue, one change and no event output.
        let added = unsafe {
            libc::kevent(
                kq.as_raw_fd(),
                &change,
                1,
                std::ptr::null_mut(),
                0,
                std::ptr::null(),
            )
        };
        if added < 0 {
            let e = io::Error::last_os_error();
            // ESRCH: it exited before the watch. Then a user event makes
            // the kqueue readable at once.
            if e.raw_os_error() != Some(libc::ESRCH) {
                return Err(e);
            }
            fire(&kq)?;
        }
        let watch = Self {
            kq,
            pid: Arc::new(Mutex::new(Some(pid))),
        };
        // Armed, then checked: an exit before the watch (a zombie the
        // kernel still took a watch on) fires it too.
        if peek_exit(&watch).is_some() {
            fire(&watch.kq)?;
        }
        Ok(watch)
    }

    pub(super) fn try_clone(&self) -> io::Result<Self> {
        Ok(Self {
            kq: self.kq.try_clone()?,
            pid: self.pid.clone(),
        })
    }

    /// The kqueue, for an `AsyncFd`.
    pub(super) fn into_fd(self) -> OwnedFd {
        self.kq
    }

    /// Before the reap (or the handover to a reaper): no peek after it.
    pub(super) fn reaping(&self) {
        *self.pid.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

impl AsFd for Watch {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.kq.as_fd()
    }
}

/// Whether the kqueue `kq` has an event (the child exited).
fn readable(kq: BorrowedFd<'_>) -> bool {
    let mut p = libc::pollfd {
        fd: kq.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one live pollfd, no wait. An error reads as exited: fail closed.
    unsafe { libc::poll(&mut p, 1, 0) != 0 }
}

/// A user event on `kq`: readable at once.
fn fire(kq: &OwnedFd) -> io::Result<()> {
    let change = libc::kevent {
        ident: 0,
        filter: libc::EVFILT_USER,
        flags: libc::EV_ADD,
        fflags: libc::NOTE_TRIGGER,
        data: 0,
        udata: std::ptr::null_mut(),
    };
    // SAFETY: a live kqueue, one change and no event output.
    if unsafe {
        libc::kevent(
            kq.as_raw_fd(),
            &change,
            1,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
        )
    } < 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// How the child of `watch` ended (`si_code`, `si_status`), read without a
/// reap. `None` while it runs, or once its reap started.
pub(super) fn peek_exit(watch: &Watch) -> Option<(i32, i32)> {
    let pid = watch.pid.lock().unwrap_or_else(|e| e.into_inner());
    let pid = (*pid)?;
    // SAFETY: an all-zero siginfo_t is a valid output buffer.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    // SAFETY: our own unreaped child (the lock holds off its reap) and a
    // live output buffer. WNOWAIT leaves it for its owner to reap.
    let waited = unsafe {
        libc::waitid(
            libc::P_PID,
            pid as libc::id_t,
            &mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        )
    };
    (waited == 0 && info.si_pid != 0).then_some((info.si_code, info.si_status))
}

/// The lease's exit watch (the Linux `Health` over the pidfd).
pub(in crate::worker_vm::sealed_start) struct Exited(AsyncFd<OwnedFd>);

impl Exited {
    pub(in crate::worker_vm::sealed_start) fn watching(watch: &Watch) -> io::Result<Self> {
        let kq = watch.kq.try_clone()?;
        // SAFETY: the AsyncFd owns this duplicate until it drops.
        let fd = unsafe { AsyncFd::register_with_interest(kq, tokio::io::Interest::READABLE) }
            .map_err(|e| io::Error::other(e.to_string()))?;
        Ok(Self(fd))
    }

    /// The proxy has not exited.
    pub(super) fn live(&self) -> bool {
        !readable(self.0.get_ref().as_fd())
    }

    /// Ready once the proxy exited.
    pub(in crate::worker_vm::sealed_start) async fn lost(&self) {
        // An error of the reactor is a loss too: fail closed.
        let _ = self.0.readable().await;
    }
}

#[cfg(test)]
mod tests;

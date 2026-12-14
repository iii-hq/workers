use crate::{sealed::runtime::InstalledBackend, wire::SealBoundary};
use iii_supervisor::sealed_gate::HostGate;
use std::{
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    os::unix::net::UnixStream,
    process::Child,
    sync::{Arc, Mutex},
};
use tokio::sync::oneshot;

#[derive(Default)]
struct State {
    cancelled: bool,
    pid: Option<OwnedFd>,
}
#[derive(Clone, Default)]
pub(super) struct Stop(Arc<Mutex<State>>);
impl Stop {
    fn signal(pid: &OwnedFd) {
        unsafe {
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                pid.as_raw_fd(),
                libc::SIGKILL,
                std::ptr::null::<libc::siginfo_t>(),
                0,
            )
        };
    }
    pub fn attach(&self, child: &Child) -> io::Result<()> {
        // Unreaped child: pidfd_open cannot resolve to a reused process id.
        let raw = unsafe { libc::syscall(libc::SYS_pidfd_open, child.id(), 0) };
        if raw < 0 {
            return Err(io::Error::last_os_error());
        }
        self.attach_pid(unsafe { OwnedFd::from_raw_fd(raw as i32) })
    }
    // Once PID 1 exists, cancel it rather than killing the mount owner that
    // must reap it and remove the exact stage. pidfds cannot follow PID reuse.
    pub fn attach_pid(&self, pid: OwnedFd) -> io::Result<()> {
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if s.cancelled {
            Self::signal(&pid);
            return Err(io::Error::other("jail start cancelled"));
        }
        s.pid = Some(pid);
        Ok(())
    }
    pub fn cancel(&self) {
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        s.cancelled = true;
        if let Some(pid) = &s.pid {
            Self::signal(pid);
        }
    }
}
pub(super) struct Guard(pub Stop);
impl Drop for Guard {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

pub(super) struct Owner {
    pub guard: Guard,
    pub gate: Option<HostGate<UnixStream>>,
    pub done: oneshot::Receiver<io::Result<()>>,
}
#[async_trait::async_trait]
impl InstalledBackend for Owner {
    fn boundary(&self) -> SealBoundary {
        SealBoundary::Jail
    }
    async fn release(&mut self) -> io::Result<()> {
        let mut gate = self
            .gate
            .take()
            .ok_or_else(|| io::Error::other("jail gate already consumed"))?;
        let result = tokio::task::spawn_blocking(move || gate.release()).await?;
        if result.is_err() {
            self.guard.0.cancel();
        }
        result
    }
    async fn wait(&mut self) -> io::Result<()> {
        (&mut self.done).await.map_err(io::Error::other)?
    }
}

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
#[derive(Clone)]
pub(super) struct Stop(Arc<Mutex<State>>, tokio::sync::watch::Sender<Option<i32>>);
impl Default for Stop {
    fn default() -> Self {
        Self(Default::default(), tokio::sync::watch::channel(None).0)
    }
}
impl Stop {
    fn signal(&self, pid: &OwnedFd) -> io::Result<()> {
        let rc = unsafe {
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                pid.as_raw_fd(),
                libc::SIGKILL,
                std::ptr::null::<libc::siginfo_t>(),
                0,
            )
        };
        self.record_signal(if rc < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        })
    }
    fn record_signal(&self, result: io::Result<()>) -> io::Result<()> {
        if let Err(err) = result
            && err.raw_os_error() != Some(libc::ESRCH)
        {
            self.1
                .send_replace(Some(err.raw_os_error().unwrap_or(libc::EIO)));
            eprintln!("sealed jail: failed to cancel pinned process");
            return Err(err);
        }
        Ok(())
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
            self.signal(&pid)?;
            return Err(io::Error::other("jail start cancelled"));
        }
        s.pid = Some(pid);
        Ok(())
    }
    pub fn cancel(&self) -> io::Result<()> {
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        s.cancelled = true;
        if let Some(pid) = &s.pid {
            self.signal(pid)?;
        }
        Ok(())
    }
}
pub(super) struct Guard(pub Stop);
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.cancel(); // signal records and reports failures even during Drop.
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
            self.guard.0.cancel()?;
        }
        result
    }
    async fn wait(&mut self) -> io::Result<()> {
        let mut faults = self.guard.0.1.subscribe();
        tokio::select! {
            biased;
            fault = faults.wait_for(|f| f.is_some()) => Err(io::Error::from_raw_os_error(fault.map_err(io::Error::other)?.unwrap())),
            result = &mut self.done => result.map_err(io::Error::other)?,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn signal_failure_reaches_owner_without_a_process_exit() {
        let stop = Stop::default();
        assert!(
            stop.record_signal(Err(io::Error::from_raw_os_error(libc::ESRCH)))
                .is_ok()
        );
        assert!(stop.1.borrow().is_none());
        assert!(
            stop.record_signal(Err(io::Error::from_raw_os_error(libc::EPERM)))
                .is_err()
        );
        let (_sender, done) = oneshot::channel();
        let mut owner = Owner {
            guard: Guard(stop),
            gate: None,
            done,
        };
        assert_eq!(
            owner.wait().await.unwrap_err().raw_os_error(),
            Some(libc::EPERM)
        );
    }
}

use crate::{sealed::runtime::InstalledBackend, wire::SealBoundary};
use iii_supervisor::sealed_gate::HostGate;
use std::{
    fs::File,
    io::{self, Write},
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    os::unix::net::UnixStream,
    process::Child,
    sync::{Arc, Mutex},
};
use tokio::sync::oneshot;

#[derive(Default)]
struct State {
    cancelled: bool,
    /// A cancel reached the attached process (or its leaf): its end is ours.
    killed: bool,
    pid: Option<OwnedFd>,
    leaf: Option<File>,
}
#[derive(Clone)]
pub(super) struct Stop(Arc<Mutex<State>>, tokio::sync::watch::Sender<Option<i32>>);
impl Default for Stop {
    fn default() -> Self {
        Self(Default::default(), tokio::sync::watch::channel(None).0)
    }
}
impl Stop {
    pub(super) fn arm_leaf(&self, leaf: File) -> io::Result<()> {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if state.cancelled || state.leaf.is_some() || state.pid.is_some() {
            return Err(io::Error::other(
                "jail cancellation already armed or requested",
            ));
        }
        state.leaf = Some(leaf);
        Ok(())
    }
    /// `true` when the kill reached the process or its leaf, not only a
    /// process that was gone (ESRCH).
    fn signal(&self, pid: &OwnedFd, leaf: Option<&File>) -> io::Result<bool> {
        let rc = unsafe {
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                pid.as_raw_fd(),
                libc::SIGKILL,
                std::ptr::null::<libc::siginfo_t>(),
                0,
            )
        };
        let result = if rc < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        };
        let sent = result
            .as_ref()
            .err()
            .is_none_or(|e| e.raw_os_error() != Some(libc::ESRCH));
        self.record_signal(result, leaf)?;
        Ok(sent)
    }
    fn record_signal(&self, result: io::Result<()>, leaf: Option<&File>) -> io::Result<()> {
        if let Err(err) = result
            && err.raw_os_error() != Some(libc::ESRCH)
        {
            // PID 1 may no longer accept a signal. The already-open descriptor
            // cannot resolve to another run; never fall back to a numeric PID.
            let err = match leaf {
                Some(mut endpoint) => match endpoint.write_all(b"1") {
                    Ok(()) => return Ok(()),
                    Err(e) => e,
                },
                None => err,
            };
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
            s.killed |= self.signal(&pid, s.leaf.as_ref())?;
            return Err(io::Error::other("jail start cancelled"));
        }
        s.pid = Some(pid);
        Ok(())
    }
    pub fn cancel(&self) -> io::Result<()> {
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        s.cancelled = true;
        if let Some(pid) = &s.pid {
            let sent = self.signal(pid, s.leaf.as_ref())?;
            s.killed |= sent;
        }
        Ok(())
    }
    /// Whether this owner killed the run: an exit code after that (137 from
    /// PID 1) is not the workload's.
    pub(super) fn killed(&self) -> bool {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).killed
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
    #[test]
    fn rejected_pidfd_signal_uses_only_the_original_leaf_and_never_confirms_exit() {
        use std::os::unix::fs::FileExt;
        let dir = tempfile::tempdir().unwrap();
        let label = dir.path().join("synthetic-leaf");
        let original = File::create_new(&label).unwrap();
        let stop = Stop::default();
        stop.arm_leaf(original.try_clone().unwrap()).unwrap();
        std::fs::rename(&label, dir.path().join("old")).unwrap();
        let replacement = File::create_new(&label).unwrap();
        assert!(stop.arm_leaf(replacement.try_clone().unwrap()).is_err());
        let state = stop.0.lock().unwrap();
        for result in [Ok(()), Err(io::Error::from_raw_os_error(libc::ESRCH))] {
            stop.record_signal(result, state.leaf.as_ref()).unwrap();
            assert_eq!(original.metadata().unwrap().len(), 0);
        }
        stop.record_signal(
            Err(io::Error::from_raw_os_error(libc::EPERM)),
            state.leaf.as_ref(),
        )
        .unwrap();
        let mut one = [0];
        original.read_exact_at(&mut one, 0).unwrap();
        assert_eq!(one, *b"1");
        assert_eq!(replacement.metadata().unwrap().len(), 0);
        assert!(stop.1.borrow().is_none());
        let readonly = File::open(&label).unwrap();
        assert!(
            stop.record_signal(
                Err(io::Error::from_raw_os_error(libc::EPERM)),
                Some(&readonly)
            )
            .is_err()
        );
        assert!(stop.1.borrow().is_some());
    }

    /// Only a kill that reached the process counts as this owner's; a cancel
    /// after the process was reaped (ESRCH), or before any attach, does not.
    #[test]
    fn only_a_delivered_cancel_is_a_kill() {
        use std::os::unix::process::ExitStatusExt;
        let stop = Stop::default();
        stop.cancel().unwrap();
        assert!(!stop.killed(), "nothing attached");
        let stop = Stop::default();
        let mut done = std::process::Command::new("true").spawn().unwrap();
        stop.attach(&done).unwrap();
        assert!(done.wait().unwrap().success());
        stop.cancel().unwrap();
        assert!(!stop.killed(), "reaped before the cancel");
        let stop = Stop::default();
        let mut live = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        stop.attach(&live).unwrap();
        stop.cancel().unwrap();
        assert!(stop.killed());
        assert_eq!(live.wait().unwrap().signal(), Some(libc::SIGKILL));
    }

    #[tokio::test]
    async fn signal_failure_reaches_owner_without_a_process_exit() {
        let stop = Stop::default();
        assert!(
            stop.record_signal(Err(io::Error::from_raw_os_error(libc::ESRCH)), None)
                .is_ok()
        );
        assert!(stop.1.borrow().is_none());
        assert!(
            stop.record_signal(Err(io::Error::from_raw_os_error(libc::EPERM)), None)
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

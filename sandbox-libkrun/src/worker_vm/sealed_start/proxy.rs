// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! R7 rev 3 (R9): the manager's side of the folder proxy. One
//! `__folder-proxy` child per run serves every admitted folder (R10) over one
//! TreeFs stream. The manager keeps only the control end and the child.
//!
//! ```text
//! manager                         __folder-proxy (no env, no_new_privs, own group)
//!   ProxyStart frame ── fd 0 ──>  check each root's identity, confine
//!   ROOTS_BYTE + <=250 fds ...──>
//!                 <── fd 0 ────   READY
//!   TreeFs end <==== fd 1 ====>   serve
//!   REVOKE or EOF ─ fd 0 ──────>  finish ops in flight, close every handle
//!   drain: exit 0 within 5 s      else SIGKILL the group: "not drained"
//! ```

use super::folder::{AdmittedFolder, Health};
use super::*;
use crate::folder_proxy::{FDS_PER_MESSAGE, ProxyRoot, ProxyStart, READY, REVOKE, ROOTS_BYTE};
use crate::sealed::handoff::packet;
use crate::sealed::mounts::ObjectIdentity;
use crate::wire::SealMount;
use std::net::Shutdown;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::process::{Child, Stdio};
use tokio::io::unix::AsyncFd;

/// The bound of the ready byte, and of the drain after a revoke.
const PROXY_LIMIT: Duration = Duration::from_secs(5);

fn not_drained(why: impl std::fmt::Display) -> io::Error {
    io::Error::other(format!("folder proxy not drained: {why}"))
}

/// One `__folder-proxy` child that serves every folder of one run. It
/// holds the pinned roots; the manager holds only the control end.
pub(super) struct FolderProxy {
    control: UnixStream,
    /// `None` once reaped, or handed to a reaper after a kill.
    child: Option<Child>,
    /// Readable when the child exits; valid while `child` is unreaped.
    pidfd: OwnedFd,
    health: Option<Arc<Health>>,
}

impl WorkerVms {
    /// Pins each folder's host directory (in mount order), spawns
    /// `__folder-proxy`, sends `ProxyStart` and the roots, and waits for its
    /// ready byte. Returns the TreeFs stream end for `FRV3`. All or none.
    pub(super) async fn start_folder_proxy(
        &self,
        run: &SealRun,
        folders: &[&SealMount],
    ) -> Result<(FolderProxy, UnixStream), SandboxError> {
        if folders.is_empty() {
            return Err(boot_error("a folder proxy needs at least one folder"));
        }
        let (admitted, reserved) = self.admit_folders(folders)?;
        spawn_proxy(proxy_command(), run, admitted, reserved, PROXY_LIMIT).await
    }
}

/// This exact build in `__folder-proxy` mode, even if the file on disk was
/// replaced (K6). The unit tests start the fake proxy instead.
fn proxy_command() -> std::process::Command {
    #[cfg(not(test))]
    {
        let mut cmd = std::process::Command::new("/proc/self/exe");
        cmd.arg(crate::folder_proxy::MODE);
        cmd
    }
    #[cfg(test)]
    tests::fake("ready")
}

/// Spawns `cmd` as the folder proxy and hands it the run's roots. The child
/// is killed on every failure before its ready byte.
async fn spawn_proxy(
    cmd: std::process::Command,
    run: &SealRun,
    folders: Vec<AdmittedFolder>,
    reserved: Vec<ObjectIdentity>,
    ready_within: Duration,
) -> Result<(FolderProxy, UnixStream), SandboxError> {
    let start = ProxyStart {
        run: run.clone(),
        folders: folders
            .iter()
            .map(|f| ProxyRoot {
                read_only: f.read_only,
                device: f.identity.0,
                inode: f.identity.1,
            })
            .collect(),
        reserved,
    };
    let roots: Vec<File> = folders.into_iter().map(|f| f.pin).collect();
    tokio::task::spawn_blocking(move || FolderProxy::start(cmd, &start, &roots, ready_within))
        .await
        .map_err(boot_error)?
        .map_err(|e| SandboxError::BoundaryUnavailable(format!("folder proxy did not start: {e}")))
}

/// Waits for `fd` to accept a write until `end`.
fn writable(fd: RawFd, end: std::time::Instant) -> io::Result<()> {
    let left = end
        .checked_duration_since(std::time::Instant::now())
        .ok_or(io::ErrorKind::TimedOut)?;
    let mut event = libc::pollfd {
        fd,
        events: libc::POLLOUT,
        revents: 0,
    };
    let ms = libc::c_int::try_from(left.as_millis()).unwrap_or(libc::c_int::MAX);
    // SAFETY: one initialized descriptor for the call.
    match unsafe { libc::poll(&mut event, 1, ms) } {
        n if n < 0 => Err(io::Error::last_os_error()),
        0 => Err(io::ErrorKind::TimedOut.into()),
        _ => Ok(()),
    }
}

impl FolderProxy {
    /// Blocking: spawn, `ProxyStart`, the roots, then `READY` before `ready_within`.
    fn start(
        mut cmd: std::process::Command,
        start: &ProxyStart,
        roots: &[File],
        ready_within: Duration,
    ) -> io::Result<(Self, UnixStream)> {
        let end = std::time::Instant::now() + ready_within;
        let (control, child_control) = UnixStream::pair()?;
        let (tree, child_tree) = UnixStream::pair()?;
        cmd.env_clear()
            .process_group(0)
            .stdin(Stdio::from(OwnedFd::from(child_control)))
            .stdout(Stdio::from(OwnedFd::from(child_tree)))
            .stderr(Stdio::inherit());
        // SAFETY: only async-signal-safe syscalls between fork and exec.
        unsafe {
            cmd.pre_exec(|| {
                if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
                    || libc::syscall(
                        libc::SYS_close_range,
                        3u32,
                        u32::MAX,
                        libc::CLOSE_RANGE_CLOEXEC,
                    ) < 0
                {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = cmd.spawn()?;
        // Close the parent's copies of the child ends: EOF must mean the child.
        drop(cmd);
        // SAFETY: no pointer arguments; the unreaped child keeps its pid.
        let raw = unsafe { libc::syscall(libc::SYS_pidfd_open, child.id(), 0) };
        if raw < 0 {
            let error = io::Error::last_os_error();
            // SAFETY: signal only the new private process group of the unreaped child.
            unsafe { libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL) };
            std::thread::spawn(move || child.wait());
            return Err(error);
        }
        // SAFETY: pidfd_open returned a fresh close-on-exec descriptor.
        let pidfd = unsafe { OwnedFd::from_raw_fd(raw as RawFd) };
        let mut proxy = Self {
            control,
            child: Some(child),
            pidfd,
            health: None,
        };
        match proxy.hand_over(start, roots, end) {
            Ok(()) => Ok((proxy, tree)),
            Err(e) => {
                proxy.kill();
                Err(e)
            }
        }
    }

    fn hand_over(
        &mut self,
        start: &ProxyStart,
        roots: &[File],
        end: std::time::Instant,
    ) -> io::Result<()> {
        use std::io::{Read, Write};
        let body = serde_json::to_vec(start)?;
        let len = u32::try_from(body.len()).map_err(|_| io::ErrorKind::InvalidInput)?;
        let remaining = || {
            end.checked_duration_since(std::time::Instant::now())
                .filter(|left| !left.is_zero())
                .ok_or(io::Error::from(io::ErrorKind::TimedOut))
        };
        self.control.set_write_timeout(Some(remaining()?))?;
        (&self.control).write_all(&len.to_le_bytes())?;
        (&self.control).write_all(&body)?;
        for batch in roots.chunks(FDS_PER_MESSAGE) {
            let fds: Vec<RawFd> = batch.iter().map(AsRawFd::as_raw_fd).collect();
            // `packet::send` does not block: wait for room while it is full.
            loop {
                match packet::send(&self.control, &[ROOTS_BYTE], &fds) {
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        writable(self.control.as_raw_fd(), end)?
                    }
                    sent => break sent?,
                }
            }
        }
        self.control.set_read_timeout(Some(remaining()?))?;
        let mut byte = [0];
        let ready = match (&self.control).read(&mut byte) {
            Ok(1) if byte[0] == READY => Ok(()),
            Ok(0) => Err(io::Error::other("closed before ready")),
            Ok(_) => Err(io::Error::other("unexpected control byte")),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                Err(io::Error::other("no ready byte in time"))
            }
            Err(e) => Err(e),
        };
        self.control.set_read_timeout(None)?;
        self.control.set_write_timeout(None)?;
        ready
    }

    /// Lost when the proxy exits or closes its control end.
    pub(super) fn watch(&mut self) -> Result<Arc<Health>, SandboxError> {
        if let Some(health) = &self.health {
            return Ok(health.clone());
        }
        let health = Arc::new(
            Health::watching(&[
                (self.control.as_fd(), libc::EPOLLIN | libc::EPOLLRDHUP),
                (self.pidfd.as_fd(), libc::EPOLLIN),
            ])
            .map_err(boot_error)?,
        );
        self.health = Some(health.clone());
        Ok(health)
    }

    /// Sends the revoke byte: no new operation starts.
    pub(super) fn revoke(&mut self) -> io::Result<()> {
        // SAFETY: one live byte for the call; no SIGPIPE on a gone proxy.
        let sent = unsafe {
            libc::send(
                self.control.as_raw_fd(),
                std::ptr::from_ref(&REVOKE).cast(),
                1,
                libc::MSG_NOSIGNAL | libc::MSG_DONTWAIT,
            )
        };
        if sent != 1 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// Waits (bounded) for exit 0 after `revoke`: every operation done,
    /// every handle closed. Anything else is not drained.
    pub(super) async fn drain(self) -> io::Result<()> {
        self.drain_within(PROXY_LIMIT).await
    }

    async fn drain_within(mut self, limit: Duration) -> io::Result<()> {
        // EOF also revokes: a drain without `revoke` still ends.
        let _ = self.control.shutdown(Shutdown::Write);
        let exited = async {
            let pidfd = self.pidfd.try_clone()?;
            // SAFETY: the AsyncFd owns this duplicate until it drops.
            unsafe { AsyncFd::register_with_interest(pidfd, tokio::io::Interest::READABLE) }
                .map_err(|e| io::Error::other(e.to_string()))?
                .readable()
                .await
                .map(|_| ())
        };
        let status = match tokio::time::timeout(limit, exited).await {
            Ok(Ok(())) => self
                .child
                .as_mut()
                .map(Child::try_wait)
                .transpose()?
                .flatten(),
            Ok(Err(e)) => return Err(not_drained(e)),
            Err(_) => None,
        };
        match status {
            Some(status) => {
                self.child = None;
                if status.success() {
                    Ok(())
                } else {
                    Err(not_drained(status))
                }
            }
            None => {
                self.kill();
                Err(not_drained(format!(
                    "no exit within {} ms; killed",
                    limit.as_millis()
                )))
            }
        }
    }

    /// Kills the proxy's process group and reaps it off this thread.
    fn kill(&mut self) {
        if let Some(mut child) = self.child.take() {
            // SAFETY: the group leader is our unreaped child: its pid is not reused.
            unsafe { libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL) };
            if !matches!(child.try_wait(), Ok(Some(_))) {
                std::thread::spawn(move || child.wait());
            }
        }
    }
}

impl Drop for FolderProxy {
    /// Not a drain: revoke at once, give the proxy its bound, then kill it.
    fn drop(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        let _ = self.control.shutdown(Shutdown::Both);
        std::thread::spawn(move || {
            let end = std::time::Instant::now() + PROXY_LIMIT;
            while std::time::Instant::now() < end {
                if !matches!(child.try_wait(), Ok(None)) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            // SAFETY: the group leader is our unreaped child: its pid is not reused.
            unsafe { libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL) };
            let _ = child.wait();
        });
    }
}

#[cfg(test)]
mod tests;

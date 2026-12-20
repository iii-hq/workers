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
//!   drain: exit 0 or 3 within 5 s else SIGKILL the group: "not drained"
//! ```
//!
//! Rev 3.5 exit codes. 0: the view closed the stream (since rev 3.6b, also a
//! reply write that fails with EPIPE or ECONNRESET), or a revoke drained.
//! 3: the proxy ended the stream itself (a bad frame, any other reply write
//! error, or the view's ABORT) and drained. Only 0 is the end proof: the
//! view holds the stream for the whole run (the VMM, or the jail's view
//! helper), so a run that ends by itself ends its proxy with 0, and that is
//! no provider loss. Exit 3, or any other end while the run lives, is one. A
//! drain accepts 0 and 3: in both, every operation is done and every handle
//! closed.
//!
//! macOS (R8): `platform::spawn_clean` in place of fork/exec (no
//! no_new_privs there; the proxy's Seatbelt profile confines it), and a
//! kqueue `NOTE_EXIT` watch in place of the pidfd (`proxy/child.rs`).

#[cfg(target_os = "macos")]
pub(super) mod child;

use super::folder::AdmittedFolder;
#[cfg(target_os = "linux")]
use super::folder::Health;
use super::*;
use crate::folder_proxy::{FDS_PER_MESSAGE, ProxyRoot, ProxyStart, READY, REVOKE, ROOTS_BYTE};
use crate::sealed::handoff::packet;
use crate::sealed::mounts::ObjectIdentity;
use crate::wire::SealMount;
use std::net::Shutdown;
#[cfg(target_os = "linux")]
use std::os::fd::{AsFd, FromRawFd, OwnedFd};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::net::UnixStream;
#[cfg(target_os = "linux")]
use std::os::unix::process::CommandExt;
use std::process::ExitStatus;
#[cfg(target_os = "linux")]
use std::process::{Child, Stdio};
use tokio::io::unix::AsyncFd;

/// The proxy child. macOS: a clean spawn's child (`proxy/child.rs`).
#[cfg(target_os = "linux")]
type ProxyChild = Child;
#[cfg(target_os = "macos")]
type ProxyChild = crate::sealed::platform::CleanChild;
/// Readable when the child exits. macOS: a kqueue and the unreaped pid.
#[cfg(target_os = "linux")]
type ExitFd = OwnedFd;
#[cfg(target_os = "macos")]
type ExitFd = child::Watch;
/// The lease's exit watch.
#[cfg(target_os = "linux")]
type Exited = Health;
#[cfg(target_os = "macos")]
type Exited = child::Exited;
/// How the proxy is spawned. macOS: always this build (`spawn_clean`).
#[cfg(target_os = "linux")]
type ProxyCommand = std::process::Command;
#[cfg(target_os = "macos")]
struct ProxyCommand;
#[cfg(target_os = "macos")]
use child::peek_exit;

/// The bound of the ready byte, and of the drain after a revoke.
const PROXY_LIMIT: Duration = Duration::from_secs(5);
/// Rev 3.5: the proxy ended the stream itself, then drained.
const ENDED_THE_STREAM: i32 = 3;

fn not_drained(why: impl std::fmt::Display) -> io::Error {
    io::Error::other(format!("folder proxy not drained: {why}"))
}

/// One `__folder-proxy` child that serves every folder of one run. It
/// holds the pinned roots; the manager holds only the control end.
pub(super) struct FolderProxy {
    control: UnixStream,
    /// `None` once reaped, or handed to a reaper after a kill.
    child: Option<ProxyChild>,
    /// Readable when the child exits; valid while `child` is unreaped.
    pidfd: ExitFd,
    lease: Option<Arc<Lease>>,
}

/// The run's folder lease: lost when the proxy exits without its end proof
/// (exit 0). Not ownership or authority. The proof lives with the lease: a
/// `Process` holds it weakly, so once the proxy's owner drops it (after
/// the drain), the run reads as lost. Read it only while the grants live.
pub(super) struct Lease {
    /// Readable once the proxy exited. Only the pidfd: the control end
    /// hangs up before the exit status can be read.
    exited: Exited,
    pidfd: ExitFd,
    /// The end proof, read once from the exit status.
    in_order: std::sync::OnceLock<bool>,
}
impl Lease {
    /// The proxy runs, or it ended with its proof.
    pub(super) fn live(&self) -> bool {
        self.exited.live() || self.ended_in_order()
    }
    /// The proxy exited without its proof. Never ready after an orderly end.
    pub(super) async fn lost(&self) {
        self.exited.lost().await;
        if self.ended_in_order() {
            std::future::pending::<()>().await;
        }
    }
    /// Reads the exit status, without a reap, once the proxy exited. A reaped
    /// or unknown status is no proof.
    fn ended_in_order(&self) -> bool {
        if let Some(proof) = self.in_order.get() {
            return *proof;
        }
        let Some((code, status)) = peek_exit(&self.pidfd) else {
            // Reaped since the first read: by the drain, after its settle.
            return self.in_order.get().copied().unwrap_or(false);
        };
        let proof = code == libc::CLD_EXITED && status == 0;
        *self.in_order.get_or_init(|| proof)
    }
}

/// How the child behind `pidfd` ended (`si_code`, `si_status`), read without
/// a reap. `None` while it runs, or once it is reaped.
#[cfg(target_os = "linux")]
fn peek_exit(pidfd: &OwnedFd) -> Option<(i32, i32)> {
    // SAFETY: an all-zero siginfo_t is a valid output buffer.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    // SAFETY: a live pidfd of our own child and a live output buffer.
    // WNOWAIT leaves the child for its owner to reap.
    let waited = unsafe {
        libc::waitid(
            libc::P_PIDFD,
            pidfd.as_raw_fd() as libc::id_t,
            &mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        )
    };
    // SAFETY: waitid filled `info` for a child state change (si_pid != 0);
    // si_status is valid for CLD_* codes.
    (waited == 0 && unsafe { info.si_pid() } != 0)
        .then(|| (info.si_code, unsafe { info.si_status() }))
}

/// The run's folders after R10 admission, pinned in mount order, and the
/// reserved identities the proxy hides. Taken before backend selection.
pub(super) struct AdmittedFolders {
    folders: Vec<AdmittedFolder>,
    reserved: Vec<ObjectIdentity>,
}

impl AdmittedFolders {
    /// Rev 3.4: no writable folder is, or holds, a directory of `exact`.
    pub(super) fn check_exact_overlap(
        &self,
        exact: &[Vec<ObjectIdentity>],
    ) -> Result<(), SandboxError> {
        use super::folder::ExactOverlap;
        self.folders.check_exact_overlap(exact)
    }

    /// B3: the pinned package of the source (its folder and `.iii/workers`)
    /// as pinned, not as listed at admission: no folder may be or be inside
    /// it, and the proxy hides it.
    pub(super) fn reserve_package(
        &mut self,
        package: &[ObjectIdentity],
    ) -> Result<(), SandboxError> {
        for folder in &self.folders {
            let chain = super::folder::lineage(&folder.pin).map_err(boot_error)?;
            if chain.iter().any(|id| package.contains(id)) {
                return Err(SandboxError::SourceRejected(format!(
                    "folder grant {} is or is inside the worker's package",
                    folder.guest_path
                )));
            }
        }
        for id in package {
            if !self.reserved.contains(id) {
                self.reserved.push(*id);
            }
        }
        Ok(())
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn reserved(&self) -> &[ObjectIdentity] {
        &self.reserved
    }

    /// Rev 3.6: the identity chain of each writable folder, for the ledger.
    pub(super) fn writable_roots(&self) -> Result<Vec<mount_claims::FolderRoot>, SandboxError> {
        self.folders
            .iter()
            .filter(|f| !f.read_only)
            .map(|f| mount_claims::writable_root(&f.pin))
            .collect()
    }
}

impl WorkerVms {
    /// Rev 3.3: first the run's descriptors (`files` exact files with the
    /// folders), then R10 for each folder's host directory, all or none.
    pub(super) fn admit_run_folders(
        &self,
        folders: &[&SealMount],
        files: usize,
    ) -> Result<AdmittedFolders, SandboxError> {
        reserve_descriptors(folders.len(), files)?;
        let (folders, reserved) = self.admit_folders(folders)?;
        Ok(AdmittedFolders { folders, reserved })
    }

    /// Spawns `__folder-proxy` with the admitted pins, sends `ProxyStart`
    /// and the roots, and waits for its ready byte. Returns the TreeFs
    /// stream end for `FRV3`. All or none.
    /// `spawned` gets the proxy's pid before the proxy gets any root.
    pub(super) async fn start_folder_proxy(
        &self,
        run: &SealRun,
        admitted: AdmittedFolders,
        spawned: impl FnOnce(u32) + Send + 'static,
    ) -> Result<(FolderProxy, UnixStream), SandboxError> {
        let AdmittedFolders { folders, reserved } = admitted;
        if folders.is_empty() {
            return Err(boot_error("a folder proxy needs at least one folder"));
        }
        spawn_proxy(
            proxy_command(),
            run,
            folders,
            reserved,
            PROXY_LIMIT,
            spawned,
        )
        .await
    }
}

/// Rev 3.3: the manager holds a pin of each folder until the proxy has it,
/// and a pin and an owner copy of each exact file. Before any folder pin:
/// raise the soft `RLIMIT_NOFILE` to the hard one, or refuse (the typed
/// host limit) when the hard one is below `folders + 2 * files + 256`.
fn reserve_descriptors(folders: usize, files: usize) -> Result<(), SandboxError> {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: getrlimit writes one rlimit we own.
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) } != 0 {
        return Err(boot_error(io::Error::last_os_error()));
    }
    let soft = raised(limit.rlim_cur, limit.rlim_max, folders, files)
        .map_err(SandboxError::BoundaryUnavailable)?;
    if soft != limit.rlim_cur {
        limit.rlim_cur = soft;
        // SAFETY: setrlimit reads one rlimit we own.
        if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) } != 0 {
            return Err(boot_error(io::Error::last_os_error()));
        }
    }
    Ok(())
}

/// The new soft limit (the hard one), or the refusal text.
fn raised(soft: u64, hard: u64, folders: usize, files: usize) -> Result<u64, String> {
    let need = (files as u64)
        .saturating_mul(2)
        .saturating_add(folders as u64)
        .saturating_add(256);
    if hard < need {
        return Err(format!(
            "sealed mounts need {need} open descriptors (1 per folder + 2 per file + 256); \
             the host's hard RLIMIT_NOFILE is {hard}"
        ));
    }
    Ok(soft.max(hard))
}

/// This exact build in `__folder-proxy` mode, even if the file on disk was
/// replaced (K6). The unit tests start a fake proxy that ends like it.
#[cfg(target_os = "macos")]
fn proxy_command() -> ProxyCommand {
    ProxyCommand
}

#[cfg(target_os = "linux")]
fn proxy_command() -> std::process::Command {
    #[cfg(not(test))]
    {
        let mut cmd = std::process::Command::new("/proc/self/exe");
        cmd.arg(crate::folder_proxy::MODE);
        cmd
    }
    #[cfg(test)]
    tests::fake("served")
}

/// Spawns `cmd` as the folder proxy and hands it the run's roots. The child
/// is killed on every failure before its ready byte.
async fn spawn_proxy(
    cmd: ProxyCommand,
    run: &SealRun,
    folders: Vec<AdmittedFolder>,
    reserved: Vec<ObjectIdentity>,
    ready_within: Duration,
    spawned: impl FnOnce(u32) + Send + 'static,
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
    tokio::task::spawn_blocking(move || {
        FolderProxy::start(cmd, &start, &roots, ready_within, spawned)
    })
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
    #[cfg(target_os = "macos")]
    fn start(
        _: ProxyCommand,
        start: &ProxyStart,
        roots: &[File],
        ready_within: Duration,
        spawned: impl FnOnce(u32),
    ) -> io::Result<(Self, UnixStream)> {
        let end = std::time::Instant::now() + ready_within;
        let (control, child_control) = crate::sealed::platform::stream_pair()?;
        let (tree, child_tree) = crate::sealed::platform::stream_pair()?;
        // A send to a gone proxy is EPIPE, never SIGPIPE (no MSG_NOSIGNAL).
        no_sigpipe(&control)?;
        let mut child = child::spawn(child_control, child_tree)?;
        // The parent's copies of the child ends are closed: EOF means the child.
        spawned(child.id());
        let pidfd = match child::Watch::of(&child) {
            Ok(watch) => watch,
            Err(error) => {
                // SAFETY: signal only the new private process group of the unreaped child.
                unsafe { libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL) };
                std::thread::spawn(move || child.wait());
                return Err(error);
            }
        };
        let mut proxy = Self {
            control,
            child: Some(child),
            pidfd,
            lease: None,
        };
        match proxy.hand_over(start, roots, end) {
            Ok(()) => Ok((proxy, tree)),
            Err(e) => {
                proxy.kill();
                Err(e)
            }
        }
    }

    /// Blocking: spawn, `ProxyStart`, the roots, then `READY` before `ready_within`.
    #[cfg(target_os = "linux")]
    fn start(
        mut cmd: std::process::Command,
        start: &ProxyStart,
        roots: &[File],
        ready_within: Duration,
        spawned: impl FnOnce(u32),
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
        spawned(child.id());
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
            lease: None,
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

    /// The run's lease: lost when the proxy exits without its end proof.
    pub(super) fn watch(&mut self) -> Result<Arc<Lease>, SandboxError> {
        if let Some(lease) = &self.lease {
            return Ok(lease.clone());
        }
        #[cfg(target_os = "linux")]
        let exited =
            Health::watching(&[(self.pidfd.as_fd(), libc::EPOLLIN)]).map_err(boot_error)?;
        #[cfg(target_os = "macos")]
        let exited = Exited::watching(&self.pidfd).map_err(boot_error)?;
        let lease = Arc::new(Lease {
            exited,
            pidfd: self.pidfd.try_clone().map_err(boot_error)?,
            in_order: Default::default(),
        });
        self.lease = Some(lease.clone());
        Ok(lease)
    }

    /// Reads the end proof before a reap: after it, waitid has no status.
    fn settle(&self) {
        if let Some(lease) = &self.lease {
            lease.ended_in_order();
        }
    }

    /// Sends the revoke byte: no new operation starts.
    pub(super) fn revoke(&mut self) -> io::Result<()> {
        // No SIGPIPE on a gone proxy: MSG_NOSIGNAL (Linux); macOS: the
        // control socket has SO_NOSIGPIPE.
        #[cfg(target_os = "linux")]
        let flags = libc::MSG_NOSIGNAL | libc::MSG_DONTWAIT;
        #[cfg(target_os = "macos")]
        let flags = libc::MSG_DONTWAIT;
        // SAFETY: one live byte for the call.
        let sent = unsafe {
            libc::send(
                self.control.as_raw_fd(),
                std::ptr::from_ref(&REVOKE).cast(),
                1,
                flags,
            )
        };
        if sent != 1 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// Waits (bounded) for exit 0 or 3 after `revoke`: every operation
    /// done, every handle closed. Anything else is not drained.
    pub(super) async fn drain(self) -> io::Result<()> {
        self.drain_within(PROXY_LIMIT).await
    }

    async fn drain_within(self, limit: Duration) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        let pidfd = self.pidfd.try_clone();
        #[cfg(target_os = "macos")]
        let pidfd = self.pidfd.try_clone().map(child::Watch::into_fd);
        let exited = async move {
            // SAFETY: the AsyncFd owns this duplicate until it drops.
            unsafe { AsyncFd::register_with_interest(pidfd?, tokio::io::Interest::READABLE) }
                .map_err(|e| io::Error::other(e.to_string()))?
                .readable()
                .await
                .map(|_| ())
        };
        self.drain_after(exited, limit).await
    }

    /// Waits up to `limit` for `exited`, then reads how the proxy ended.
    async fn drain_after(
        mut self,
        exited: impl Future<Output = io::Result<()>>,
        limit: Duration,
    ) -> io::Result<()> {
        // EOF also revokes: a drain without `revoke` still ends.
        let _ = self.control.shutdown(Shutdown::Write);
        if let Ok(Err(e)) = tokio::time::timeout(limit, exited).await {
            return Err(not_drained(e));
        }
        // Also past the bound: an exit just after it is an exit, not a kill.
        let exited = peek_exit(&self.pidfd).is_some();
        let status = if exited { self.reap()? } else { self.kill() };
        match status {
            Some(status) if drained(status) => Ok(()),
            Some(status) if exited => Err(not_drained(status)),
            _ => Err(not_drained(format!(
                "no exit within {} ms; killed",
                limit.as_millis()
            ))),
        }
    }

    /// The exit status of a proxy that exited. The end proof first: the
    /// reap takes the exit status.
    fn reap(&mut self) -> io::Result<Option<ExitStatus>> {
        self.settle();
        // macOS: no peek once a reap may run (a reused pid).
        #[cfg(target_os = "macos")]
        self.pidfd.reaping();
        let status = self
            .child
            .as_mut()
            .map(ProxyChild::try_wait)
            .transpose()?
            .flatten();
        if status.is_some() {
            self.child = None;
        }
        Ok(status)
    }

    /// Kills the proxy's process group and reaps it off this thread. The
    /// status when the reap is at once: an exit before the signal is still
    /// an exit.
    fn kill(&mut self) -> Option<ExitStatus> {
        self.settle();
        let mut child = self.child.take()?;
        #[cfg(target_os = "macos")]
        self.pidfd.reaping();
        // SAFETY: the group leader is our unreaped child: its pid is not reused.
        unsafe { libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL) };
        match child.try_wait() {
            Ok(Some(status)) => Some(status),
            _ => {
                std::thread::spawn(move || child.wait());
                None
            }
        }
    }
}

/// macOS: `SO_NOSIGPIPE` on `socket`.
#[cfg(target_os = "macos")]
fn no_sigpipe(socket: &UnixStream) -> io::Result<()> {
    let on: libc::c_int = 1;
    // SAFETY: a live socket and an int option of its size.
    if unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_NOSIGPIPE,
            (&raw const on).cast(),
            size_of::<libc::c_int>() as libc::socklen_t,
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Rev 3.5: exit 0 or 3 is drained; a signal or any other code is not.
fn drained(status: ExitStatus) -> bool {
    matches!(status.code(), Some(0 | ENDED_THE_STREAM))
}

impl Drop for FolderProxy {
    /// Not a drain: revoke at once, give the proxy its bound, then kill it.
    fn drop(&mut self) {
        self.settle();
        let Some(mut child) = self.child.take() else {
            return;
        };
        #[cfg(target_os = "macos")]
        self.pidfd.reaping();
        let _ = self.control.shutdown(Shutdown::Both);
        // macOS: after the proxy's EOF, SHUT_RDWR shuts nothing.
        #[cfg(target_os = "macos")]
        let _ = self.control.shutdown(Shutdown::Write);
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

#[cfg(all(test, target_os = "linux"))]
mod tests;

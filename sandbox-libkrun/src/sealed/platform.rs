// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! The OS calls of a sealed run, behind one facade (R8, sealed workers on
//! macOS). Protocol and policy stay in shared code; only these calls split
//! per OS: `platform/linux.rs` and `platform/macos.rs`.
//!
//! Frozen interface (`fx-handoff/r8-interfaces.md`): a change to a name, a
//! type or a signature here goes through the coordinator.
//!
//! Linux: the existing sealed code keeps its own calls; these bodies repeat
//! them with the same behavior, for shared code and tests. Do not move a
//! Linux call site onto this facade in R8 (a behavior change). macOS: every
//! body is real; an OS error fails the sealed start closed (S305/S501,
//! never unsealed).
// Linux keeps its own call sites (no behavior change), so there only the
// tests use this facade. On Apple Silicon (`sealed_hvf`) every item must
// have a caller: dead code there is an error.
#![cfg_attr(not(sealed_hvf), allow(dead_code))]

use crate::sealed::mounts::ObjectIdentity;
use nix::fcntl::OFlag;
use nix::sys::stat::Mode;
use std::ffi::OsStr;
use std::io;
use std::os::fd::{BorrowedFd, OwnedFd, RawFd};
use std::os::unix::net::{UnixDatagram, UnixStream};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as imp;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as imp;
#[cfg(test)]
mod tests;

// ---------------------------------------------------------------------------
// Identity (P47, P48: reclaim after a crash)
// ---------------------------------------------------------------------------

/// This machine and this boot, the facts a process record keeps so that a
/// later pid cannot repeat it. The record format on disk does not change
/// (`worker_vm/mount_claims/ended.rs` `Identity`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HostId {
    /// Linux: `/etc/machine-id`. macOS: `IOPlatformUUID`. `None` where there
    /// is none.
    pub(crate) machine: Option<String>,
    /// Linux: `/proc/sys/kernel/random/boot_id`. macOS: `kern.bootsessionuuid`.
    pub(crate) boot: String,
    /// Linux: the inode of `/proc/self/ns/pid`, after a check that `/proc`
    /// is this process's pid namespace (else an error). macOS: 0 (no pid
    /// namespaces).
    pub(crate) pidns: u64,
}

/// This host's [`HostId`].
pub(crate) fn host_id() -> io::Result<HostId> {
    imp::host_id()
}

/// What a process is now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProcState {
    /// Runs or sleeps (any state that is not one of the two below).
    Live,
    /// Ended, not reaped yet. Linux: `Z`; its other threads can still run
    /// (the caller checks `/proc/<pid>/task`). macOS: `SZOMB`.
    Zombie,
    /// Ending, holds nothing more. Linux: `X` or `x`. macOS: never.
    #[cfg_attr(sealed_hvf, allow(dead_code))]
    Dead,
}

/// One process, by facts a later pid cannot repeat (with [`HostId`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProcId {
    pub(crate) pid: u32,
    /// Linux: `/proc/<pid>/stat` field 22 (clock ticks after boot). macOS:
    /// `proc_pidinfo(PROC_PIDTBSDINFO)` start time in microseconds since the
    /// epoch. Compared only for equality, on the same host and boot.
    pub(crate) start: u64,
    pub(crate) state: ProcState,
}

/// `pid` now; `None` when no process has it.
pub(crate) fn proc_id(pid: u32) -> io::Result<Option<ProcId>> {
    imp::proc_id(pid)
}

/// P42 (macOS memory watchdog): the host memory that `pid` uses now, in
/// bytes; `None` when no process has it. macOS: `phys_footprint` from
/// `proc_pid_rusage(RUSAGE_INFO_V2)` (what Activity Monitor shows as memory;
/// compressed and swapped pages count). Linux: resident set size
/// (`/proc/<pid>/statm`); Linux caps memory with the cgroup, not with this.
pub(crate) fn memory_footprint(pid: u32) -> io::Result<Option<u64>> {
    imp::memory_footprint(pid)
}

// ---------------------------------------------------------------------------
// Descriptors (P36, P40)
// ---------------------------------------------------------------------------

/// A connected stream pair, both ends close-on-exec. Linux: atomic
/// (`SOCK_CLOEXEC`). macOS: `socketpair` then `fcntl(FD_CLOEXEC)` under
/// [`fd_lock`] (P40 WEAKER).
pub(crate) fn stream_pair() -> io::Result<(UnixStream, UnixStream)> {
    imp::stream_pair()
}

/// A datagram pair, both ends close-on-exec (as [`stream_pair`]).
pub(crate) fn datagram_pair() -> io::Result<(UnixDatagram, UnixDatagram)> {
    imp::datagram_pair()
}

/// A pipe `(read, write)`, both ends close-on-exec. Linux: `pipe2(O_CLOEXEC)`.
/// macOS: `pipe` then `fcntl(FD_CLOEXEC)` under [`fd_lock`].
pub(crate) fn pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    imp::pipe()
}

/// The most descriptors one [`recv_fds`] takes: the handoff's own limit
/// (64 mounts). A message with more is an error; its descriptors are closed.
pub(crate) const MAX_RECEIVED_FDS: usize = 64;

/// One message from `socket` into `buf`, with the descriptors it carries,
/// each close-on-exec. Linux: `recvmsg(MSG_CMSG_CLOEXEC)` (atomic). macOS:
/// `recvmsg` then `fcntl(FD_CLOEXEC)` under [`fd_lock`]. A truncated message,
/// truncated rights or other ancillary data is an error (every received
/// descriptor is closed then).
pub(crate) fn recv_fds(
    socket: BorrowedFd<'_>,
    buf: &mut [u8],
) -> io::Result<(usize, Vec<OwnedFd>)> {
    imp::recv_fds(socket, buf)
}

/// Held while sealed descriptors are made close-on-exec in two steps and
/// while the daemon spawns any process (P40). Linux: a no-op guard (every
/// step there is atomic). macOS: one process-wide lock, re-entrant per
/// thread (a nested hold on the same thread counts and does not wait;
/// other threads wait). [`stream_pair`], [`datagram_pair`], [`pipe`],
/// [`recv_fds`] and [`spawn_clean`] take it themselves.
/// Take it with [`fd_lock`] around any other spawn of the daemon on macOS
/// (`std::process::Command`, `tokio::process::Command`), so no child
/// inherits a sealed descriptor in the window between its creation and
/// its `FD_CLOEXEC` (agent B1 wraps every spawn site).
pub(crate) struct FdLock {
    _guard: imp::FdGuard,
}

/// Takes the process-wide descriptor lock ([`FdLock`]).
pub(crate) fn fd_lock() -> FdLock {
    FdLock {
        _guard: imp::fd_lock(),
    }
}

// ---------------------------------------------------------------------------
// Clean spawn (P36, P37)
// ---------------------------------------------------------------------------

/// A spawn of this build in one of its hidden modes, with only the listed
/// environment variables and descriptors.
pub(crate) struct Spawn<'a> {
    /// `argv[1]`: the hidden mode (`__sealed-boot`, `__folder-proxy`,
    /// `__sealed-vmm`).
    pub(crate) mode: &'a OsStr,
    /// `argv[2..]`.
    pub(crate) args: &'a [&'a OsStr],
    /// `(descriptor, number in the child)`: at most 64 pairs, every
    /// descriptor 3 or more, every child number different. Child numbers 0,
    /// 1 and 2 not listed are `/dev/null`; every other descriptor of this
    /// process stays out of the child. Linux: a child number can be the
    /// number of std's exec-error pipe in the child, so an exec failure then
    /// reads as a spawn that succeeded: callers confirm the child with their
    /// own handshake (a ready byte, the control stream).
    pub(crate) keep: &'a [(BorrowedFd<'a>, RawFd)],
    /// The child leads a new process group (`killpg` ends it all).
    pub(crate) new_group: bool,
    /// The child's whole environment (`NAME`, value); usually empty.
    pub(crate) env: &'a [(&'a OsStr, &'a OsStr)],
}

/// Spawns this exact build (never a path a user can swap in between):
/// Linux `/proc/self/exe` with `close_range(CLOEXEC)` before the exec.
/// macOS: `posix_spawn` with `POSIX_SPAWN_CLOEXEC_DEFAULT` and explicit
/// `dup2` actions, under [`fd_lock`], of the path of the running image; then
/// `csops(child, CS_OPS_CDHASH)` must equal this process's cdhash, else the
/// child is killed and reaped and this is an error (P37 WEAKER: a swap is
/// caught after the exec, before the child gets any grant). An error leaves
/// no child of this call running.
///
/// macOS: the child starts suspended. When this process dies before the
/// resume, the child's process group is orphaned with a stopped member, and
/// the kernel sends it `SIGHUP` then `SIGCONT` (default actions: it ends
/// before its first instruction). That holds for `new_group: true`, and for
/// `false` when this process's own group becomes orphaned with it.
pub(crate) fn spawn_clean(spawn: Spawn<'_>) -> io::Result<CleanChild> {
    imp::spawn_clean(spawn)
}

/// A child of [`spawn_clean`]. Its pid is not reused before [`Self::wait`]
/// or [`Self::try_wait`] reaps it, so [`Self::kill`] reaches only it. Drop
/// does not kill or reap. If something else reaps it (`ECHILD`), it is gone
/// for good: no later call signals its pid.
#[derive(Debug)]
pub(crate) struct CleanChild {
    pid: libc::pid_t,
    status: Option<ExitStatus>,
    lost: bool,
}

impl CleanChild {
    /// Adopts `pid`, a child of this process that nothing else reaps.
    /// Pid 0 is refused: `kill(0)` and `waitpid(0)` name a process group.
    pub(crate) fn from_pid(pid: u32) -> io::Result<Self> {
        let pid = libc::pid_t::try_from(pid)
            .ok()
            .filter(|&pid| pid > 0)
            .ok_or_else(|| io::Error::other("invalid child pid"))?;
        Ok(Self {
            pid,
            status: None,
            lost: false,
        })
    }

    pub(crate) fn id(&self) -> u32 {
        self.pid as u32
    }

    /// `SIGKILL` while it is not reaped; nothing after.
    pub(crate) fn kill(&self) -> io::Result<()> {
        if self.status.is_some() || self.lost {
            return Ok(());
        }
        // SAFETY: a scalar signal to our own unreaped child.
        if unsafe { libc::kill(self.pid, libc::SIGKILL) } != 0 {
            let e = io::Error::last_os_error();
            if e.raw_os_error() != Some(libc::ESRCH) {
                return Err(e);
            }
        }
        Ok(())
    }

    /// Reaps it when it has ended.
    pub(crate) fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.reap(libc::WNOHANG)
    }

    /// Blocks until it ends, then reaps it. Async callers use
    /// `spawn_blocking` (or a pidfd / kqueue `EVFILT_PROC` watch, then this).
    pub(crate) fn wait(&mut self) -> io::Result<ExitStatus> {
        loop {
            if let Some(status) = self.reap(0)? {
                return Ok(status);
            }
        }
    }

    fn reap(&mut self, flags: libc::c_int) -> io::Result<Option<ExitStatus>> {
        if let Some(status) = self.status {
            return Ok(Some(status));
        }
        if self.lost {
            return Err(io::Error::from_raw_os_error(libc::ECHILD));
        }
        let mut raw = 0;
        // SAFETY: our own child and a writable status word.
        match unsafe { libc::waitpid(self.pid, &mut raw, flags) } {
            0 => Ok(None),
            n if n == self.pid => {
                let status = ExitStatus::from_raw(raw);
                self.status = Some(status);
                Ok(Some(status))
            }
            _ => {
                let e = io::Error::last_os_error();
                match e.raw_os_error() {
                    Some(libc::EINTR) => Ok(None),
                    // Reaped elsewhere: its pid may be reused from now on.
                    Some(libc::ECHILD) => {
                        self.lost = true;
                        Err(e)
                    }
                    _ => Err(e),
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Files (P9-P17)
// ---------------------------------------------------------------------------

/// Opens `rel` beneath `dir`: plain names only (no `..`, root or empty
/// part; a lone `.` reopens `dir` itself), no symlink anywhere, no magic
/// link, `O_CLOEXEC` always, and with `same_fs` no other mount. Linux: one
/// `openat2` (`RESOLVE_BENEATH`, `RESOLVE_NO_SYMLINKS`,
/// `RESOLVE_NO_MAGICLINKS`, `RESOLVE_NO_XDEV` with `same_fs`), retried on
/// `EAGAIN`. macOS: one `openat(O_NOFOLLOW)` per part from `dir`, `st_dev`
/// equal at each step with `same_fs` (the macOS `mounts::open_relative`
/// checks only the end); each folder on the way is opened for search only
/// (`O_SEARCH`, as `O_PATH`), so a folder this user cannot search is
/// `EACCES`; no step enters `devfs` (`/dev/fd/N` would reopen a descriptor:
/// the magic link rule). `flags` must not hold `O_PATH` on macOS (there is
/// none); `mode` is for `O_CREAT`.
pub(crate) fn open_beneath(
    dir: BorrowedFd<'_>,
    rel: &Path,
    flags: OFlag,
    mode: Mode,
    same_fs: bool,
) -> io::Result<OwnedFd> {
    imp::open_beneath(dir, rel, flags, mode, same_fs)
}

/// The file system of `fd` when a sealed grant must not use it: `Some(its
/// type name)`. Linux: the `statfs` magic denylist
/// (`mounts::unstable_filesystem`). macOS: an allowlist, only a local APFS
/// volume (`f_fstypename == "apfs"` and `MNT_LOCAL`); every other type is
/// refused with its `f_fstypename` (`exfat`, `msdos`, `hfs`, `smbfs`, `nfs`,
/// `macfuse`, ...). The caller words the S305 refusal.
pub(crate) fn fs_refusal(fd: BorrowedFd<'_>) -> io::Result<Option<String>> {
    imp::fs_refusal(fd)
}

/// P17: whether an access control list on `fd` lets anyone but its owner
/// write, append, add a file or folder, delete, delete a child, or change
/// attributes, extended attributes, security or the owner. Deny entries
/// pass. Linux: `Ok(false)` (POSIX ACLs are not checked; a known gap).
/// macOS: `acl_get_fd_np(ACL_TYPE_EXTENDED)` allow entries.
pub(crate) fn others_may_write_acl(fd: BorrowedFd<'_>) -> io::Result<bool> {
    imp::others_may_write_acl(fd)
}

/// macOS privacy (TCC): `Some(the S305 text)` when macOS protects `path` from
/// this process, found without a prompt and without waiting for one (a probe
/// with a short deadline). Linux: `Ok(None)`. The text names the protected
/// folder class and the remedy: "the grant is in a folder that macOS
/// protects (TCC): give Full Disk Access to <app>, or move the folder".
pub(crate) fn privacy_refusal(path: &Path) -> io::Result<Option<String>> {
    imp::privacy_refusal(path)
}

/// The path of the object `fd` is open on now. Linux: `/proc/self/fd/<fd>`.
/// macOS: `fcntl(F_GETPATH)`. Only for a Seatbelt path rule taken before
/// `sandbox_init`; never an admission fact.
pub(crate) fn fd_path(fd: BorrowedFd<'_>) -> io::Result<PathBuf> {
    imp::fd_path(fd)
}

/// The mount view of `fd`, for overlap proofs (P15). Linux: `statx`
/// `stx_mnt_id`. macOS: `f_fsid` of `fstatfs` (a user cannot make a bind
/// view there).
pub(crate) fn mount_id(fd: BorrowedFd<'_>) -> io::Result<u64> {
    imp::mount_id(fd)
}

/// P10 on read (LOOKUP, READDIR): whether the entry `name` of `dir`, with
/// identity `entry`, is hidden as `.iii`. Linux: the ASCII rule (`.iii` in
/// any ASCII case, also with trailing `.` or ` `). macOS: the same rule, or
/// `entry` is the object that `fstatat(dir, ".iii", AT_SYMLINK_NOFOLLOW)`
/// finds (any spelling on case-insensitive APFS).
pub(crate) fn hidden_iii(
    dir: BorrowedFd<'_>,
    name: &[u8],
    entry: ObjectIdentity,
) -> io::Result<bool> {
    imp::hidden_iii(dir, name, entry)
}

/// P10 on CREATE, MKDIR, RENAME target: whether a new `name` in `dir` would
/// be `.iii`. Linux: the ASCII rule. macOS: the ASCII rule, which is the
/// whole Unicode rule (NFD and full case folding map only `.`, `I` and `i`
/// onto `.iii`; look-alikes such as `.ııı` stay allowed), on case-sensitive
/// and case-insensitive APFS alike; then the volume answers for itself: a
/// `name` that already resolves to the object `.iii` resolves to is `.iii`.
/// A fold APFS makes and Unicode does not is caught after the create by
/// [`is_iii_object`].
pub(crate) fn iii_alias(dir: BorrowedFd<'_>, name: &[u8]) -> io::Result<bool> {
    imp::iii_alias(dir, name)
}

/// P10 after a create: whether `.iii` in `dir` is now the new object
/// `entry` (a fold the name rule did not foresee). The caller removes it and
/// answers `EACCES`. Linux and macOS: `fstatat(dir, ".iii",
/// AT_SYMLINK_NOFOLLOW)` and compare (device, inode).
pub(crate) fn is_iii_object(dir: BorrowedFd<'_>, entry: ObjectIdentity) -> io::Result<bool> {
    imp::is_iii_object(dir, entry)
}

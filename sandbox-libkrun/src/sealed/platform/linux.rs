// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Linux bodies of the sealed platform facade. Each repeats the call the
//! existing sealed code makes (named per function), with the same behavior.

use super::{ProcId, ProcState, Spawn};
use crate::sealed::mounts::ObjectIdentity;
use nix::fcntl::OFlag;
use nix::sys::stat::Mode;
use std::ffi::CString;
use std::io;
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::{UnixDatagram, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};

/// As `mount_claims/ended.rs` `host()`.
pub(super) fn host_id() -> io::Result<super::HostId> {
    let machine = std::fs::read_to_string("/etc/machine-id")
        .ok()
        .map(|m| m.trim().to_owned())
        .filter(|m| !m.is_empty());
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
    let own = std::fs::read_link("/proc/self")?;
    if own.to_str().and_then(|p| p.parse().ok()) != Some(std::process::id()) {
        return Err(io::Error::other("/proc is not of this pid namespace"));
    }
    let pidns = std::fs::metadata("/proc/self/ns/pid")?.ino();
    Ok(super::HostId {
        machine,
        boot: boot.trim().to_owned(),
        pidns,
    })
}

fn missing(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::NotFound || e.raw_os_error() == Some(libc::ESRCH)
}

/// As `mount_claims/ended.rs` `stat()`.
pub(super) fn proc_id(pid: u32) -> io::Result<Option<ProcId>> {
    let bytes = match std::fs::read(format!("/proc/{pid}/stat")) {
        Err(e) if missing(&e) => return Ok(None),
        bytes => bytes?,
    };
    // `comm` can hold any byte, `)` too: the fields follow its last `)`.
    let rest = bytes
        .iter()
        .rposition(|&b| b == b')')
        .and_then(|at| std::str::from_utf8(&bytes[at + 1..]).ok())
        .ok_or_else(|| io::Error::other("unrecognized process stat"))?;
    let mut fields = rest.split_whitespace();
    let state = fields.next().and_then(|s| s.chars().next());
    // `starttime` is field 22; `state` was field 3.
    let start = fields.nth(18).and_then(|s| s.parse().ok());
    match (state, start) {
        (Some(state), Some(start)) => Ok(Some(ProcId {
            pid,
            start,
            state: match state {
                'Z' => ProcState::Zombie,
                'X' | 'x' => ProcState::Dead,
                _ => ProcState::Live,
            },
        })),
        _ => Err(io::Error::other("unrecognized process stat")),
    }
}

pub(super) fn memory_footprint(pid: u32) -> io::Result<Option<u64>> {
    let text = match std::fs::read_to_string(format!("/proc/{pid}/statm")) {
        Err(e) if missing(&e) => return Ok(None),
        text => text?,
    };
    let pages: u64 = text
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| io::Error::other("unrecognized process statm"))?;
    // SAFETY: a scalar query.
    let page = u64::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) })
        .map_err(|_| io::Error::other("no page size"))?;
    Ok(Some(pages.saturating_mul(page)))
}

/// std's `UnixStream::pair` is `SOCK_CLOEXEC` on Linux (as the handoff's
/// `private_pair`).
pub(super) fn stream_pair() -> io::Result<(UnixStream, UnixStream)> {
    UnixStream::pair()
}

pub(super) fn datagram_pair() -> io::Result<(UnixDatagram, UnixDatagram)> {
    UnixDatagram::pair()
}

pub(super) fn pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    let (read, write) = nix::unistd::pipe2(OFlag::O_CLOEXEC)?;
    Ok((read, write))
}

/// As `handoff/packet.rs` `receive` (`MSG_CMSG_CLOEXEC`).
pub(super) fn recv_fds(
    socket: BorrowedFd<'_>,
    buf: &mut [u8],
) -> io::Result<(usize, Vec<OwnedFd>)> {
    let (n, files) = crate::sealed::handoff::packet::receive(&socket, buf)?;
    if files.len() > super::MAX_RECEIVED_FDS {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "too many received descriptors",
        ));
    }
    Ok((n, files.into_iter().map(OwnedFd::from).collect()))
}

/// Every Linux step is atomic: nothing to hold.
pub(super) struct FdGuard;

pub(super) fn fd_lock() -> FdGuard {
    FdGuard
}

/// `/proc/self/exe`, an empty environment, stdio on `/dev/null` unless kept,
/// every descriptor from 3 on close-on-exec, then the kept ones placed.
/// Unlike the folder proxy's own spawn it sets no `no_new_privs` and keeps no
/// stderr: callers that need either keep their own `Command`.
pub(super) fn spawn_clean(spawn: Spawn<'_>) -> io::Result<super::CleanChild> {
    use std::process::{Command, Stdio};
    let keep: Vec<(RawFd, RawFd)> = spawn
        .keep
        .iter()
        .map(|(fd, to)| (fd.as_raw_fd(), *to))
        .collect();
    let mut targets: Vec<RawFd> = keep.iter().map(|&(_, to)| to).collect();
    targets.sort_unstable();
    targets.dedup();
    if keep.len() > 64
        || targets.len() != keep.len()
        || keep.iter().any(|&(from, to)| from < 3 || to < 0)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "at most 64 kept descriptors, each 3 or more, to different numbers",
        ));
    }
    let high = targets.last().map_or(3, |&to| (to + 1).max(3));
    let mut cmd = Command::new("/proc/self/exe");
    cmd.arg(spawn.mode)
        .args(spawn.args)
        .env_clear()
        .envs(spawn.env.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if spawn.new_group {
        cmd.process_group(0);
    }
    // SAFETY: only async-signal-safe syscalls between fork and exec, on a
    // vector made before the fork. Every step that can fail comes before the
    // first `dup2`: a target can take the number of std's exec-error pipe.
    unsafe {
        cmd.pre_exec(move || {
            // Lift every source above every target (close-on-exec copies),
            // so no `dup2` overwrites a source that a later pair needs.
            let mut lifted = [0 as RawFd; 64];
            for (slot, &(from, _)) in lifted.iter_mut().zip(&keep) {
                let fd = libc::fcntl(from, libc::F_DUPFD_CLOEXEC, high);
                if fd < 0 {
                    return Err(io::Error::last_os_error());
                }
                *slot = fd;
            }
            if libc::syscall(
                libc::SYS_close_range,
                3u32,
                u32::MAX,
                libc::CLOSE_RANGE_CLOEXEC,
            ) < 0
            {
                return Err(io::Error::last_os_error());
            }
            // `dup2` clears close-on-exec on each target.
            for (&fd, &(_, to)) in lifted.iter().zip(&keep) {
                while libc::dup2(fd, to) < 0 {
                    if io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
                        return Err(io::Error::last_os_error());
                    }
                }
            }
            Ok(())
        });
    }
    let child = cmd.spawn()?;
    super::CleanChild::from_pid(child.id())
}

/// As `folder_proxy/sys.rs` `open` (with `same_fs`); a lone `.` reopens `dir`.
pub(super) fn open_beneath(
    dir: BorrowedFd<'_>,
    rel: &Path,
    flags: OFlag,
    mode: Mode,
    same_fs: bool,
) -> io::Result<OwnedFd> {
    let plain = rel.components().all(|c| matches!(c, Component::Normal(_)));
    if rel.as_os_str().is_empty() || !(plain || rel == Path::new(".")) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a plain relative path",
        ));
    }
    let path = CString::new(rel.as_os_str().as_bytes())
        .map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))?;
    // `open_how` is non-exhaustive in libc: the kernel's three u64 fields.
    #[repr(C)]
    struct How {
        flags: u64,
        mode: u64,
        resolve: u64,
    }
    let mut resolve =
        libc::RESOLVE_BENEATH | libc::RESOLVE_NO_SYMLINKS | libc::RESOLVE_NO_MAGICLINKS;
    if same_fs {
        resolve |= libc::RESOLVE_NO_XDEV;
    }
    let how = How {
        flags: (flags | OFlag::O_CLOEXEC).bits() as u64,
        mode: u64::from(mode.bits()),
        resolve,
    };
    for _ in 0..8 {
        // SAFETY: valid C string and `open_how` of the stated size.
        let fd = unsafe {
            libc::syscall(
                libc::SYS_openat2,
                dir.as_raw_fd(),
                path.as_ptr(),
                &how as *const How,
                size_of::<How>(),
            )
        };
        if fd >= 0 {
            // SAFETY: a new descriptor that nothing else owns.
            return Ok(unsafe { OwnedFd::from_raw_fd(fd as RawFd) });
        }
        let e = io::Error::last_os_error();
        if !matches!(e.raw_os_error(), Some(libc::EAGAIN | libc::EINTR)) {
            return Err(e);
        }
    }
    Err(io::Error::from_raw_os_error(libc::EAGAIN))
}

/// As `worker_vm/sealed_start/folder.rs` `check_filesystem`.
pub(super) fn fs_refusal(fd: BorrowedFd<'_>) -> io::Result<Option<String>> {
    let kind = nix::sys::statfs::fstatfs(fd)?.filesystem_type();
    Ok(crate::sealed::mounts::unstable_filesystem(kind).map(str::to_owned))
}

pub(super) fn others_may_write_acl(_: BorrowedFd<'_>) -> io::Result<bool> {
    Ok(false)
}

pub(super) fn privacy_refusal(_: &Path) -> io::Result<Option<String>> {
    Ok(None)
}

pub(super) fn fd_path(fd: BorrowedFd<'_>) -> io::Result<PathBuf> {
    std::fs::read_link(format!("/proc/self/fd/{}", fd.as_raw_fd()))
}

/// As `mount_claims/index.rs` `identity`.
pub(super) fn mount_id(fd: BorrowedFd<'_>) -> io::Result<u64> {
    let mut st = std::mem::MaybeUninit::<libc::statx>::uninit();
    // SAFETY: borrowed live fd, empty C string and writable statx buffer.
    if unsafe {
        libc::statx(
            fd.as_raw_fd(),
            c"".as_ptr(),
            libc::AT_EMPTY_PATH,
            libc::STATX_MNT_ID,
            st.as_mut_ptr(),
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: statx succeeded.
    let st = unsafe { st.assume_init() };
    if st.stx_mask & libc::STATX_MNT_ID == 0 {
        return Err(io::Error::other("no mount id"));
    }
    Ok(st.stx_mnt_id)
}

/// As `folder_proxy/tree.rs` `is_reserved_name`.
pub(super) fn iii_name(name: &[u8]) -> bool {
    let end = name
        .iter()
        .rposition(|&b| b != b'.' && b != b' ')
        .map_or(0, |i| i + 1);
    crate::cli::source_watcher::is_compose_state(&name[..end])
}

pub(super) fn hidden_iii(_: BorrowedFd<'_>, name: &[u8], _: ObjectIdentity) -> io::Result<bool> {
    Ok(iii_name(name))
}

pub(super) fn iii_alias(_: BorrowedFd<'_>, name: &[u8]) -> io::Result<bool> {
    Ok(iii_name(name))
}

pub(super) fn is_iii_object(dir: BorrowedFd<'_>, entry: ObjectIdentity) -> io::Result<bool> {
    match nix::sys::stat::fstatat(dir, ".iii", nix::fcntl::AtFlags::AT_SYMLINK_NOFOLLOW) {
        Ok(st) => Ok((st.st_dev, st.st_ino) == entry),
        Err(nix::errno::Errno::ENOENT) => Ok(false),
        Err(e) => Err(e.into()),
    }
}

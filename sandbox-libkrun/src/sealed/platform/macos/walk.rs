// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Owner: agent A. The beneath-walk that admission (C1) and the folder proxy
//! (C2) share, the mount view and the path of a held descriptor.

use nix::fcntl::OFlag;
use nix::sys::stat::Mode;
use std::ffi::{CStr, CString, OsStr};
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

/// One `openat(O_NOFOLLOW | O_CLOEXEC)` per plain part from `dir`; with
/// `same_fs`, `st_dev` equal to `dir`'s at each step. A folder on the way is
/// opened for search only (`O_SEARCH`: no read right needed, as `O_PATH`),
/// so a folder this user cannot search is refused (`EACCES`). No step enters
/// `devfs` (`/dev/fd/N` would reopen a descriptor: the magic link rule). A
/// lone `.` reopens `dir` itself.
pub(in crate::sealed::platform) fn open_beneath(
    dir: BorrowedFd<'_>,
    rel: &Path,
    flags: OFlag,
    mode: Mode,
    same_fs: bool,
) -> io::Result<OwnedFd> {
    let parts = if rel == Path::new(".") {
        vec![c".".to_owned()]
    } else {
        plain_parts(rel)?
    };
    let (last, folders) = parts
        .split_last()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "empty path"))?;
    let start = stat(dir.as_raw_fd())?.st_dev;
    // A start in `devfs` is refused too (`/dev` then `fd/0`).
    if is_devfs(dir.as_raw_fd())? {
        return Err(io::Error::from_raw_os_error(libc::EXDEV));
    }
    // `a/f/` names a folder: `components()` drops the last `/`.
    let flags = if rel.as_os_str().as_bytes().ends_with(b"/") {
        flags | OFlag::O_DIRECTORY
    } else {
        flags
    };
    let mut held: Option<OwnedFd> = None;
    for name in folders {
        let at = held.as_ref().map_or(dir.as_raw_fd(), AsRawFd::as_raw_fd);
        let next = match open_at(at, name, libc::O_SEARCH | libc::O_NOFOLLOW, 0) {
            // A kernel without `O_SEARCH`: a folder opened for read.
            Err(e) if e.raw_os_error() == Some(libc::EINVAL) => open_at(
                at,
                name,
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW,
                0,
            )?,
            next => next.map_err(|e| link_is_loop(at, name, e))?,
        };
        step(&next, start, same_fs)?;
        held = Some(next);
    }
    let at = held.as_ref().map_or(dir.as_raw_fd(), AsRawFd::as_raw_fd);
    let fd = open_at(
        at,
        last,
        flags.bits() | libc::O_NOFOLLOW,
        libc::c_uint::from(mode.bits()),
    )
    .map_err(|e| link_is_loop(at, last, e))?;
    step(&fd, start, same_fs)?;
    Ok(fd)
}

/// Every part of `rel` as a C string: plain names only, at least one.
fn plain_parts(rel: &Path) -> io::Result<Vec<CString>> {
    let refused = || io::Error::new(io::ErrorKind::InvalidInput, "not a plain relative path");
    if rel.as_os_str().is_empty() {
        return Err(refused());
    }
    rel.components()
        .map(|c| match c {
            Component::Normal(name) => CString::new(name.as_bytes()).map_err(|_| refused()),
            _ => Err(refused()),
        })
        .collect()
}

/// Darwin refuses a link opened with `O_NOFOLLOW` and `O_DIRECTORY` (which
/// `O_SEARCH` implies) with `ENOTDIR`; Linux `RESOLVE_NO_SYMLINKS` says
/// `ELOOP`, and callers tell a link by it (`mounts::Refusal::Symlink`).
fn link_is_loop(at: RawFd, name: &CStr, e: io::Error) -> io::Error {
    if e.raw_os_error() != Some(libc::ENOTDIR) {
        return e;
    }
    let mut st = MaybeUninit::<libc::stat>::uninit();
    // SAFETY: a live directory descriptor, a NUL-terminated name and a
    // writable stat buffer; read only on success.
    let link = unsafe {
        libc::fstatat(
            at,
            name.as_ptr(),
            st.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        ) == 0
            && st.assume_init().st_mode & libc::S_IFMT == libc::S_IFLNK
    };
    if link {
        io::Error::from_raw_os_error(libc::ELOOP)
    } else {
        e
    }
}

fn open_at(at: RawFd, name: &CStr, flags: libc::c_int, mode: libc::c_uint) -> io::Result<OwnedFd> {
    loop {
        // SAFETY: a live directory descriptor and a NUL-terminated name.
        let fd = unsafe { libc::openat(at, name.as_ptr(), flags | libc::O_CLOEXEC, mode) };
        if fd >= 0 {
            // SAFETY: a new descriptor that nothing else owns.
            return Ok(unsafe { OwnedFd::from_raw_fd(fd) });
        }
        let e = io::Error::last_os_error();
        if e.kind() != io::ErrorKind::Interrupted {
            return Err(e);
        }
    }
}

fn stat(fd: RawFd) -> io::Result<libc::stat> {
    let mut st = MaybeUninit::<libc::stat>::uninit();
    // SAFETY: a live descriptor and a writable stat buffer.
    if unsafe { libc::fstat(fd, st.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: fstat succeeded.
    Ok(unsafe { st.assume_init() })
}

fn statfs(fd: RawFd) -> io::Result<libc::statfs> {
    let mut st = MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: a live descriptor and a writable statfs buffer.
    if unsafe { libc::fstatfs(fd, st.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: fstatfs succeeded.
    Ok(unsafe { st.assume_init() })
}

/// The device rule of one step: `EXDEV` off `start`'s device with `same_fs`;
/// on another device without it, never `devfs`.
fn step(fd: &OwnedFd, start: libc::dev_t, same_fs: bool) -> io::Result<()> {
    if stat(fd.as_raw_fd())?.st_dev == start {
        return Ok(());
    }
    if same_fs {
        return Err(io::Error::from_raw_os_error(libc::EXDEV));
    }
    if is_devfs(fd.as_raw_fd())? {
        return Err(io::Error::from_raw_os_error(libc::EXDEV));
    }
    Ok(())
}

fn is_devfs(fd: RawFd) -> io::Result<bool> {
    let fs = statfs(fd)?;
    // SAFETY: the kernel NUL-terminates `f_fstypename` inside its 16 bytes.
    let kind = unsafe { CStr::from_ptr(fs.f_fstypename.as_ptr()) };
    Ok(kind.to_bytes() == b"devfs")
}

/// `fcntl(F_GETPATH)`.
pub(in crate::sealed::platform) fn fd_path(fd: BorrowedFd<'_>) -> io::Result<PathBuf> {
    let mut buf = [0u8; libc::PATH_MAX as usize];
    // SAFETY: a live descriptor and a buffer of MAXPATHLEN bytes, as F_GETPATH needs.
    if unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETPATH, buf.as_mut_ptr()) } < 0 {
        return Err(io::Error::last_os_error());
    }
    let path = CStr::from_bytes_until_nul(&buf)
        .map_err(|_| io::Error::other("descriptor path without an end"))?;
    if path.is_empty() {
        return Err(io::Error::other("descriptor has no path"));
    }
    Ok(PathBuf::from(OsStr::from_bytes(path.to_bytes())))
}

/// `fstatfs` `f_fsid` (two `i32` as one `u64`).
pub(in crate::sealed::platform) fn mount_id(fd: BorrowedFd<'_>) -> io::Result<u64> {
    let fs = statfs(fd.as_raw_fd())?;
    // SAFETY: `fsid_t` is two `i32` (its field is private in libc).
    let [hi, lo]: [i32; 2] = unsafe { std::mem::transmute(fs.f_fsid) };
    Ok((u64::from(hi as u32) << 32) | u64::from(lo as u32))
}

// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! C: the proxy's host calls on macOS (R8). macOS has no `openat2` and no
//! `O_PATH`, so a walk is one `openat` per plain name from a held directory:
//!
//! ```text
//! open(dir, "a/b", flags)
//!   "a"  fstatat: same device as dir, else EXDEV (a mount)
//!        openat(O_SEARCH | O_NOFOLLOW_ANY) -> fd; fstat == what fstatat saw
//!   "b"  the same with `flags`; a probe (O_PATH) opens only a directory
//!        (search) or a regular file (O_EVTONLY), never a link, FIFO,
//!        socket or device (ELOOP), and only the object fstatat saw
//! ```
//!
//! `..`, `.` (but a whole path of `.`) and empty parts are `EXDEV`: they
//! leave the walk. `O_NOFOLLOW_ANY` refuses a symlink at any part (`ELOOP`).
//! The proxy never follows a link it did not make, and it makes none.
use super::super::tree::Errno;
use super::{Stat, errno};
use std::ffi::CString;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};

/// macOS has no `O_PATH`. This bit asks [`open`] for a probe: the object
/// itself (a directory opened for search, a regular file opened for events
/// only), never a link, FIFO, socket or device. It never reaches the kernel
/// (`FMARK`, an open flag of the kernel only).
pub(in crate::folder_proxy) const O_PATH: i32 = 0x0000_1000;

/// A probe of a regular file: no data access and no permission to read it
/// needed (`O_EVTONLY`, the descriptor kqueue watches use), no download of
/// a dataless file. `O_NONBLOCK`: a FIFO swapped in never blocks the open.
const FILE_PROBE: i32 = libc::O_EVTONLY | libc::O_NONBLOCK | libc::O_NOCTTY;
/// A host rename that raced the walk: try again, then `EAGAIN`.
const RETRIES: usize = 8;

/// `stat` of a plain name in `dir`, never following it.
fn stat_at(dir: BorrowedFd<'_>, name: &CString) -> Result<libc::stat, Errno> {
    let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: a live directory fd, a C string and a writable output read
    // only on success.
    if unsafe {
        libc::fstatat(
            dir.as_raw_fd(),
            name.as_ptr(),
            st.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    } != 0
    {
        return Err(errno());
    }
    // SAFETY: fstatat succeeded.
    Ok(unsafe { st.assume_init() })
}

fn fstat(fd: BorrowedFd<'_>) -> Result<libc::stat, Errno> {
    let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: a live fd and a writable output read only on success.
    if unsafe { libc::fstat(fd.as_raw_fd(), st.as_mut_ptr()) } != 0 {
        return Err(errno());
    }
    // SAFETY: fstat succeeded.
    Ok(unsafe { st.assume_init() })
}

/// One `openat`, `O_CLOEXEC` always, retried on `EINTR`.
fn raw(dir: BorrowedFd<'_>, name: &CString, flags: i32, mode: u32) -> Result<OwnedFd, Errno> {
    loop {
        // SAFETY: a live directory fd and a C string; the mode is read only
        // with O_CREAT.
        let fd = unsafe {
            libc::openat(
                dir.as_raw_fd(),
                name.as_ptr(),
                flags | libc::O_CLOEXEC,
                mode as libc::c_uint,
            )
        };
        if fd >= 0 {
            // SAFETY: a new descriptor that nothing else owns.
            return Ok(unsafe { OwnedFd::from_raw_fd(fd) });
        }
        match errno() {
            libc::EINTR => continue,
            e => return Err(e),
        }
    }
}

/// The identity as the rest of the adapter keeps it (`MetadataExt::dev`).
fn id(st: &libc::stat) -> (u64, u64) {
    (st.st_dev as u64, st.st_ino)
}

/// A plain name: not empty, `.` or `..`, no `/` or NUL.
fn plain(name: &[u8]) -> Result<CString, Errno> {
    if name.is_empty() || name == b"." || name == b".." || name.contains(&b'/') {
        return Err(libc::EXDEV);
    }
    CString::new(name).map_err(|_| libc::EINVAL)
}

/// The object `name` in `dir` as a probe (see `O_PATH`): `directory` asks
/// for a directory (else `ENOTDIR`). Opens only what `fstatat` saw there,
/// on the device `dev`.
fn probe(dir: BorrowedFd<'_>, name: &CString, directory: bool, dev: u64) -> Result<OwnedFd, Errno> {
    for _ in 0..RETRIES {
        let seen = stat_at(dir, name)?;
        if seen.st_dev as u64 != dev {
            return Err(libc::EXDEV);
        }
        let kind = seen.st_mode & libc::S_IFMT;
        let flags = match kind {
            libc::S_IFDIR => libc::O_SEARCH | libc::O_NOFOLLOW_ANY,
            libc::S_IFLNK => return Err(libc::ELOOP),
            _ if directory => return Err(libc::ENOTDIR),
            libc::S_IFREG => FILE_PROBE | libc::O_NOFOLLOW_ANY,
            // A FIFO, socket or device is never opened.
            _ => return Err(libc::ELOOP),
        };
        let fd = match raw(dir, name, flags, 0) {
            Ok(fd) => fd,
            // Swapped since the fstatat: look again.
            Err(libc::ENOENT | libc::ENOTDIR | libc::ELOOP | libc::EISDIR) => continue,
            Err(e) => return Err(e),
        };
        let got = fstat(fd.as_fd())?;
        if id(&got) == id(&seen) && got.st_mode & libc::S_IFMT == kind {
            return Ok(fd);
        }
    }
    Err(libc::EAGAIN)
}

/// `path` beneath `dir`, one plain name at a time. `flags` with [`O_PATH`]:
/// a probe (with `O_DIRECTORY`: a directory only). Without: one `openat`
/// of the last name with `flags` (`O_NOFOLLOW` becomes `O_NOFOLLOW_ANY`;
/// Darwin refuses the two together). A whole `path` of `.` opens `dir`
/// itself again. Every part is on `dir`'s device, else `EXDEV`.
pub(in crate::folder_proxy) fn open(
    dir: BorrowedFd<'_>,
    path: &[u8],
    flags: i32,
    mode: u32,
) -> Result<OwnedFd, Errno> {
    if path == b"." {
        if flags & O_PATH != 0 {
            return Err(libc::EINVAL);
        }
        return raw(dir, &CString::from(c"."), flags & !libc::O_NOFOLLOW, mode);
    }
    let dev = fstat(dir)?.st_dev as u64;
    let mut names = path.split(|&b| b == b'/').peekable();
    let mut held: Option<OwnedFd> = None;
    while let Some(name) = names.next() {
        let at = held.as_ref().map_or(dir, AsFd::as_fd);
        let name = plain(name)?;
        let next = if names.peek().is_some() {
            probe(at, &name, true, dev)?
        } else if flags & O_PATH != 0 {
            probe(at, &name, flags & libc::O_DIRECTORY != 0, dev)?
        } else {
            let flags = flags & !libc::O_NOFOLLOW | libc::O_NOFOLLOW_ANY;
            let fd = raw(at, &name, flags, mode)?;
            if fstat(fd.as_fd())?.st_dev as u64 != dev {
                return Err(libc::EXDEV);
            }
            fd
        };
        held = Some(next);
    }
    held.ok_or(libc::EXDEV)
}

/// `fstat(fd)`: never follows a link (the fd is the object).
pub(in crate::folder_proxy) fn stat(fd: BorrowedFd<'_>) -> Result<Stat, Errno> {
    let st = fstat(fd)?;
    Ok(Stat {
        id: id(&st),
        mode: u32::from(st.st_mode),
        nlink: u32::from(st.st_nlink),
        size: st.st_size as u64,
        blocks: st.st_blocks as u64,
        blksize: st.st_blksize as u32,
        atime: (st.st_atime, st.st_atime_nsec as u32),
        mtime: (st.st_mtime, st.st_mtime_nsec as u32),
        ctime: (st.st_ctime, st.st_ctime_nsec as u32),
        mount_root: false,
    })
}

/// An OPENDIR directory and the listing READDIR pages from. macOS has no
/// `getdents64` offset to resume at: a READDIR at cookie 0 (open, rewind)
/// takes a new listing; cookie `n` is the position after entry `n` of it.
/// A listing stays valid while the worker removes what it already listed
/// (`rm -r`).
pub(in crate::folder_proxy) struct DirFd {
    pub(in crate::folder_proxy) fd: OwnedFd,
    pub(in crate::folder_proxy) listing: Option<Vec<(u64, Vec<u8>)>>,
}

impl From<OwnedFd> for DirFd {
    fn from(fd: OwnedFd) -> Self {
        Self { fd, listing: None }
    }
}

impl AsFd for DirFd {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.fd.as_fd()
    }
}

/// Every entry of `dir` but `.` and `..`: `(d_ino, name)`.
pub(in crate::folder_proxy) fn list(dir: &OwnedFd) -> Result<Vec<(u64, Vec<u8>)>, Errno> {
    // Rewind first: the stream reads through a dup, which shares the offset.
    // SAFETY: lseek on a live directory descriptor.
    if unsafe { libc::lseek(dir.as_raw_fd(), 0, libc::SEEK_SET) } < 0 {
        return Err(errno());
    }
    let copy = dir.try_clone().map_err(|e| e.raw_os_error().unwrap_or(libc::EIO))?;
    // SAFETY: fdopendir takes the descriptor; on failure it is still ours.
    let stream = unsafe { libc::fdopendir(std::os::fd::IntoRawFd::into_raw_fd(copy)) };
    if stream.is_null() {
        let e = errno();
        return Err(e);
    }
    struct Stream(*mut libc::DIR);
    impl Drop for Stream {
        fn drop(&mut self) {
            // SAFETY: a stream of fdopendir, closed once.
            unsafe { libc::closedir(self.0) };
        }
    }
    let stream = Stream(stream);
    let mut entries = Vec::new();
    loop {
        // SAFETY: errno is this thread's; readdir sets it only on an error.
        unsafe { *libc::__error() = 0 };
        // SAFETY: a live stream; the entry is read before the next call.
        let ent = unsafe { libc::readdir(stream.0) };
        if ent.is_null() {
            return match errno() {
                0 => Ok(entries),
                e => Err(e),
            };
        }
        // SAFETY: readdir returned a live entry of `d_namlen` name bytes.
        let (ino, name) = unsafe {
            let d = &*ent;
            let name = std::slice::from_raw_parts(d.d_name.as_ptr().cast::<u8>(), d.d_namlen as usize);
            (d.d_ino, name.to_vec())
        };
        if name != b"." && name != b".." {
            entries.push((ino, name));
        }
    }
}

#[cfg(test)]
mod tests;

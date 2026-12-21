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
//!
//! Unlike `O_PATH`, a probe needs a permission of the host user: a
//! directory opens for search (x) or else for events (r); a regular file
//! for events (r) or else for execute (x). An object with neither is
//! `EACCES` (Linux probes it): LOOKUP, GETATTR and SETATTR of it fail and
//! a listing skips it. Fail closed.
use super::super::tree::Errno;
use super::{Stat, errno};
use std::ffi::CString;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};

/// macOS has no `O_PATH`. This bit asks [`open`] for a probe: the object
/// itself (a directory opened for search, a regular file opened for events
/// only), never a link, FIFO, socket or device. It never reaches the kernel
/// (`FMARK`, an open flag of the kernel only).
pub(in crate::folder_proxy) const O_PATH: i32 = 0x0000_1000;

/// A probe of a regular file: no data access (`O_EVTONLY`, the descriptor
/// kqueue watches use; it needs read permission), no download of a
/// dataless file (the `O_EXEC` fallback may start one). `O_NONBLOCK`: a FIFO swapped in never blocks the open.
const FILE_PROBE: i32 = libc::O_EVTONLY | libc::O_NONBLOCK | libc::O_NOCTTY;
/// The probe of a regular file without read permission: open for execute.
const FILE_PROBE_X: i32 = libc::O_EXEC | libc::O_NONBLOCK | libc::O_NOCTTY;
/// The probe of a directory without search permission: open for events.
const DIR_PROBE_R: i32 = libc::O_EVTONLY | libc::O_DIRECTORY | libc::O_NONBLOCK;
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
        let (flags, fallback) = match kind {
            libc::S_IFDIR => (libc::O_SEARCH, DIR_PROBE_R),
            libc::S_IFLNK => return Err(libc::ELOOP),
            _ if directory => return Err(libc::ENOTDIR),
            libc::S_IFREG => (FILE_PROBE, FILE_PROBE_X),
            // A FIFO, socket or device is never opened.
            _ => return Err(libc::ELOOP),
        };
        let opened = match raw(dir, name, flags | libc::O_NOFOLLOW_ANY, 0) {
            Err(libc::EACCES) => raw(dir, name, fallback | libc::O_NOFOLLOW_ANY, 0),
            other => other,
        };
        let fd = match opened {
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

#[allow(non_camel_case_types)]
type acl_t = *mut libc::c_void;
/// `<sys/acl.h>`.
const ACL_TYPE_EXTENDED: libc::c_int = 0x0000_0100;
const ACL_FIRST_ENTRY: libc::c_int = 0;

// libSystem (`acl(3)`); the `libc` crate has no bindings for them.
unsafe extern "C" {
    fn acl_init(count: libc::c_int) -> acl_t;
    fn acl_get_fd_np(fd: libc::c_int, kind: libc::c_int) -> acl_t;
    fn acl_set_fd_np(fd: libc::c_int, acl: acl_t, kind: libc::c_int) -> libc::c_int;
    fn acl_get_entry(
        acl: acl_t,
        entry_id: libc::c_int,
        entry: *mut *mut libc::c_void,
    ) -> libc::c_int;
    fn acl_free(object: *mut libc::c_void) -> libc::c_int;
}

/// Whether `fd` has an entry in its extended access control list. No name
/// lookup (the proxy has no IPC): only whether an entry is there.
fn has_acl(fd: BorrowedFd<'_>) -> Result<bool, Errno> {
    // SAFETY: a live descriptor; the result is checked before use.
    let acl = unsafe { acl_get_fd_np(fd.as_raw_fd(), ACL_TYPE_EXTENDED) };
    if acl.is_null() {
        return match errno() {
            libc::ENOENT | libc::ENOTSUP | libc::EOPNOTSUPP => Ok(false),
            e => Err(e),
        };
    }
    let mut entry = std::ptr::null_mut();
    // SAFETY: a live list and a writable entry pointer.
    let found = unsafe { acl_get_entry(acl, ACL_FIRST_ENTRY, &mut entry) } == 0;
    // SAFETY: the list `acl_get_fd_np` returned, freed once.
    unsafe { acl_free(acl) };
    Ok(found)
}

/// Review G6 L8: what the proxy makes takes no access control entry from
/// its folder. An inherited entry (`file_inherit`, `directory_inherit` on a
/// folder of the grant) could let another user write it; the mode is the
/// only rule. The list is cleared, then read again. Fail closed: `EACCES`.
pub(in crate::folder_proxy) fn no_inherited_acl(fd: BorrowedFd<'_>) -> Result<(), Errno> {
    if !has_acl(fd)? {
        return Ok(());
    }
    // SAFETY: a new empty list, freed below.
    let empty = unsafe { acl_init(0) };
    if empty.is_null() {
        return Err(errno());
    }
    // SAFETY: a live descriptor and a live list.
    let set = unsafe { acl_set_fd_np(fd.as_raw_fd(), empty, ACL_TYPE_EXTENDED) };
    let set = if set == 0 { Ok(()) } else { Err(errno()) };
    // SAFETY: the list `acl_init` returned, freed once.
    unsafe { acl_free(empty) };
    match set.and_then(|()| has_acl(fd)) {
        Ok(false) => Ok(()),
        _ => Err(libc::EACCES),
    }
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

/// An OPENDIR directory and the stream READDIR pages from. macOS has no
/// `getdents64` offset to resume at: cookie `n` is the position after the
/// `n`th entry (`.` and `..` not counted). A READDIR at the stream's own
/// position reads on (so `rm -r`, which removes what it listed, sees every
/// entry); any other cookie rewinds and skips `n` entries. One entry at a
/// time is held: the memory does not grow with the directory.
pub(in crate::folder_proxy) struct DirFd {
    pub(in crate::folder_proxy) fd: OwnedFd,
    stream: Option<Stream>,
    /// Entries taken from the stream (`advance`).
    pos: u64,
    /// The next entry, read and not yet taken.
    next: Option<(u64, Vec<u8>)>,
}

/// A `DIR` stream of a dup of the handle's fd.
struct Stream(std::ptr::NonNull<libc::DIR>);
// SAFETY: the stream is used under the handle's mutex, one thread at a time.
unsafe impl Send for Stream {}
impl Drop for Stream {
    fn drop(&mut self) {
        // SAFETY: a stream of fdopendir, closed once.
        unsafe { libc::closedir(self.0.as_ptr()) };
    }
}

impl From<OwnedFd> for DirFd {
    fn from(fd: OwnedFd) -> Self {
        Self {
            fd,
            stream: None,
            pos: 0,
            next: None,
        }
    }
}

impl DirFd {
    /// The stream at cookie `cookie` (see the type).
    pub(in crate::folder_proxy) fn seek(&mut self, cookie: u64) -> Result<(), Errno> {
        if self.stream.is_some() && cookie == self.pos {
            return Ok(());
        }
        match &self.stream {
            // SAFETY: a live stream.
            Some(s) => unsafe { libc::rewinddir(s.0.as_ptr()) },
            None => self.stream = Some(open_stream(&self.fd)?),
        }
        (self.pos, self.next) = (0, None);
        while self.pos < cookie && self.peek()?.is_some() {
            self.advance();
        }
        Ok(())
    }

    /// The next entry `(d_ino, name)`, not taken. `None`: the end.
    pub(in crate::folder_proxy) fn peek(&mut self) -> Result<Option<&(u64, Vec<u8>)>, Errno> {
        if self.next.is_none() {
            let stream = match &self.stream {
                Some(s) => s.0.as_ptr(),
                None => return Err(libc::EBADF),
            };
            self.next = read_entry(stream)?;
        }
        Ok(self.next.as_ref())
    }

    /// Takes the entry of `peek`: the position moves past it.
    pub(in crate::folder_proxy) fn advance(&mut self) {
        if self.next.take().is_some() {
            self.pos += 1;
        }
    }

    /// The position: the cookie of the entry `peek` shows is `pos + 1`.
    pub(in crate::folder_proxy) fn pos(&self) -> u64 {
        self.pos
    }
}

impl AsFd for DirFd {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.fd.as_fd()
    }
}

fn open_stream(dir: &OwnedFd) -> Result<Stream, Errno> {
    let copy = dir
        .try_clone()
        .map_err(|e| e.raw_os_error().unwrap_or(libc::EIO))?;
    let raw = std::os::fd::IntoRawFd::into_raw_fd(copy);
    // SAFETY: fdopendir takes the descriptor on success.
    let stream = unsafe { libc::fdopendir(raw) };
    match std::ptr::NonNull::new(stream) {
        Some(s) => Ok(Stream(s)),
        None => {
            let e = errno();
            // SAFETY: on failure the descriptor is still ours to close.
            unsafe { libc::close(raw) };
            Err(e)
        }
    }
}

/// The next entry of `stream` but `.` and `..`; `None` at the end.
fn read_entry(stream: *mut libc::DIR) -> Result<Option<(u64, Vec<u8>)>, Errno> {
    loop {
        // SAFETY: errno is this thread's; readdir sets it only on an error.
        unsafe { *libc::__error() = 0 };
        // SAFETY: a live stream; the entry is copied before the next call.
        let ent = unsafe { libc::readdir(stream) };
        if ent.is_null() {
            return match errno() {
                0 => Ok(None),
                e => Err(e),
            };
        }
        // SAFETY: readdir returned a live entry of `d_namlen` name bytes.
        let (ino, name) = unsafe {
            let d = &*ent;
            let name =
                std::slice::from_raw_parts(d.d_name.as_ptr().cast::<u8>(), d.d_namlen as usize);
            (d.d_ino, name.to_vec())
        };
        if name != b"." && name != b".." {
            return Ok(Some((ino, name)));
        }
    }
}

#[cfg(test)]
mod tests;

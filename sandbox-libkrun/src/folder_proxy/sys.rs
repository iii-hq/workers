//! C: the proxy's host calls. Every open is `openat2` beneath a held
//! directory that follows no link and crosses no mount.
use super::tree::Errno;
use std::ffi::CString;
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd};

/// Never leave the start directory, follow a link or cross a mount.
const RESOLVE: u64 = libc::RESOLVE_BENEATH
    | libc::RESOLVE_NO_SYMLINKS
    | libc::RESOLVE_NO_XDEV
    | libc::RESOLVE_NO_MAGICLINKS;
/// `openat2` asks for a retry when a rename raced the walk.
const RETRIES: usize = 8;

pub(super) fn errno() -> Errno {
    std::io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(libc::EIO)
}

/// `openat2(dir, path, flags | O_CLOEXEC, mode)` with `RESOLVE`. `path` is
/// relative; `.` names `dir` itself.
pub(super) fn open(
    dir: BorrowedFd<'_>,
    path: &[u8],
    flags: i32,
    mode: u32,
) -> Result<OwnedFd, Errno> {
    let path = CString::new(path).map_err(|_| libc::EINVAL)?;
    // `open_how` is non-exhaustive in libc: the kernel's three u64 fields.
    #[repr(C)]
    struct How {
        flags: u64,
        mode: u64,
        resolve: u64,
    }
    let how = How {
        flags: (flags | libc::O_CLOEXEC) as u64,
        mode: u64::from(mode),
        resolve: RESOLVE,
    };
    for _ in 0..RETRIES {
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
            return Ok(unsafe { OwnedFd::from_raw_fd(fd as i32) });
        }
        match errno() {
            libc::EAGAIN | libc::EINTR => continue,
            e => return Err(e),
        }
    }
    Err(libc::EAGAIN)
}

/// The identity and attributes of an object, never following a link.
#[derive(Clone, Copy)]
pub(super) struct Stat {
    pub(super) id: (u64, u64),
    pub(super) mode: u32,
    pub(super) nlink: u32,
    pub(super) size: u64,
    pub(super) blocks: u64,
    pub(super) blksize: u32,
    pub(super) atime: (i64, u32),
    pub(super) mtime: (i64, u32),
    pub(super) ctime: (i64, u32),
    /// The root of a mount (an inner mount of a folder).
    pub(super) mount_root: bool,
}
impl Stat {
    pub(super) fn kind(&self) -> u32 {
        self.mode & libc::S_IFMT
    }
    pub(super) fn is_dir(&self) -> bool {
        self.kind() == libc::S_IFDIR
    }
    pub(super) fn is_file(&self) -> bool {
        self.kind() == libc::S_IFREG
    }
}

/// `statx(fd, "", AT_EMPTY_PATH | AT_SYMLINK_NOFOLLOW)`.
pub(super) fn stat(fd: BorrowedFd<'_>) -> Result<Stat, Errno> {
    let mut x = std::mem::MaybeUninit::<libc::statx>::zeroed();
    // SAFETY: an empty C path, a writable output read only on success.
    let r = unsafe {
        libc::statx(
            fd.as_raw_fd(),
            c"".as_ptr(),
            libc::AT_EMPTY_PATH | libc::AT_SYMLINK_NOFOLLOW,
            libc::STATX_BASIC_STATS,
            x.as_mut_ptr(),
        )
    };
    if r != 0 {
        return Err(errno());
    }
    // SAFETY: statx succeeded.
    let x = unsafe { x.assume_init() };
    let time = |t: libc::statx_timestamp| (t.tv_sec, t.tv_nsec);
    Ok(Stat {
        id: (libc::makedev(x.stx_dev_major, x.stx_dev_minor), x.stx_ino),
        mode: u32::from(x.stx_mode),
        nlink: x.stx_nlink,
        size: x.stx_size,
        blocks: x.stx_blocks,
        blksize: x.stx_blksize,
        atime: time(x.stx_atime),
        mtime: time(x.stx_mtime),
        ctime: time(x.stx_ctime),
        mount_root: x.stx_attributes_mask & libc::STATX_ATTR_MOUNT_ROOT as u64 != 0
            && x.stx_attributes & libc::STATX_ATTR_MOUNT_ROOT as u64 != 0,
    })
}

/// A second descriptor of `fd`, close-on-exec.
pub(super) fn dup(fd: BorrowedFd<'_>) -> Result<OwnedFd, Errno> {
    fd.try_clone_to_owned()
        .map_err(|e| e.raw_os_error().unwrap_or(libc::EIO))
}

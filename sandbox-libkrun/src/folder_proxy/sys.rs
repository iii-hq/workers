//! C: the proxy's host calls. Every open is beneath a held directory,
//! follows no link and crosses no mount. Linux: one `openat2`. macOS (R8):
//! one `openat` per plain name, the device checked at each step
//! (`sys/macos.rs`).
use super::tree::Errno;
#[cfg(target_os = "linux")]
use std::ffi::CString;
use std::os::fd::BorrowedFd;
use std::os::fd::OwnedFd;
#[cfg(target_os = "linux")]
use std::os::fd::{AsRawFd, FromRawFd};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub(super) use macos::{O_PATH, no_inherited_acl, open, stat};

/// The object itself, not its data. Linux: `O_PATH`. macOS has none: see
/// `macos::O_PATH`.
#[cfg(target_os = "linux")]
pub(super) const O_PATH: i32 = libc::O_PATH;

/// Never leave the start directory, follow a link or cross a mount.
#[cfg(target_os = "linux")]
const RESOLVE: u64 = libc::RESOLVE_BENEATH
    | libc::RESOLVE_NO_SYMLINKS
    | libc::RESOLVE_NO_XDEV
    | libc::RESOLVE_NO_MAGICLINKS;
/// `openat2` asks for a retry when a rename raced the walk.
#[cfg(target_os = "linux")]
const RETRIES: usize = 8;

pub(super) fn errno() -> Errno {
    std::io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(libc::EIO)
}

/// `openat2(dir, path, flags | O_CLOEXEC, mode)` with `RESOLVE`. `path` is
/// relative; `.` names `dir` itself.
#[cfg(target_os = "linux")]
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

/// `mode_t` is `u32` on Linux and `u16` on macOS; a mode here is `u32`.
#[allow(clippy::unnecessary_cast)]
pub(super) mod mode {
    pub(in crate::folder_proxy) const S_IFMT: u32 = libc::S_IFMT as u32;
    pub(in crate::folder_proxy) const S_IFDIR: u32 = libc::S_IFDIR as u32;
    pub(in crate::folder_proxy) const S_IFREG: u32 = libc::S_IFREG as u32;
    pub(in crate::folder_proxy) const S_ISUID: u32 = libc::S_ISUID as u32;
    pub(in crate::folder_proxy) const S_ISGID: u32 = libc::S_ISGID as u32;
}

/// An OPENDIR directory. Linux: its fd (the `getdents64` offset is the
/// READDIR cookie). macOS: its fd and the stream READDIR pages from.
#[cfg(target_os = "linux")]
pub(super) type DirFd = OwnedFd;
/// The `DirFd` of an OPENDIR directory.
pub(super) fn dir_fd(fd: OwnedFd) -> DirFd {
    #[cfg(target_os = "linux")]
    return fd;
    #[cfg(target_os = "macos")]
    return DirFd::from(fd);
}
#[cfg(target_os = "macos")]
pub(super) use macos::DirFd;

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
    /// The root of a mount (an inner mount of a folder). macOS: always
    /// false; `open` refuses a mount at each step (`EXDEV`).
    pub(super) mount_root: bool,
}
impl Stat {
    pub(super) fn kind(&self) -> u32 {
        self.mode & mode::S_IFMT
    }
    pub(super) fn is_dir(&self) -> bool {
        self.kind() == mode::S_IFDIR
    }
    pub(super) fn is_file(&self) -> bool {
        self.kind() == mode::S_IFREG
    }
}

/// `statx(fd, "", AT_EMPTY_PATH | AT_SYMLINK_NOFOLLOW)`.
#[cfg(target_os = "linux")]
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

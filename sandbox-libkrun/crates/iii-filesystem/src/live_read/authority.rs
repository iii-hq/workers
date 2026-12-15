//! Host authority for one live, read-only directory grant. Current ancestry, exclusions,
//! and validity must be independently verifiable for each operation. A startup scan,
//! pathname, caller flag or fixture receipt cannot supply that authority. When policy
//! changes, invalidate the grant and drain old operations before the change takes effect.
//! Ordinary writes to eligible notes need not revoke it. No production issuer is wired yet.
//!
//! `open_child` enforces only lookup confinement; it cannot vouch for the grant itself.

use std::ffi::CStr;
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd};

pub(crate) trait NamespaceAuthority {
    /// Validate the pinned grant, current ancestry and complete reserved set.
    /// Eligibility cannot change outside issuer control through guard drop.
    fn enter(&self, root: &File) -> io::Result<impl AsRef<[File]> + '_>;
}

/// A machine-checked *part* of the contract: both inspection and byte opens
/// must stay on this mount, including when a bind has the same device number.
/// This says nothing about the root's ancestry or state policy; the operation
/// still needs a live authority permit. Never retry with weaker resolution.
pub(super) fn open_child(root: &File, name: &CStr, flags: libc::c_int) -> io::Result<File> {
    // SAFETY: all-zero is a valid open_how; unknown extension fields remain zero.
    let mut how: libc::open_how = unsafe { std::mem::zeroed() };
    how.flags = (flags | libc::O_CLOEXEC | libc::O_NOFOLLOW) as u64;
    how.resolve = libc::RESOLVE_BENEATH | libc::RESOLVE_NO_SYMLINKS | libc::RESOLVE_NO_XDEV;
    // SAFETY: the directory, NUL-terminated name and fully initialized how live
    // throughout this syscall. A nonnegative return is a newly owned fd.
    let fd = unsafe {
        libc::syscall(
            libc::SYS_openat2,
            root.as_raw_fd(),
            name.as_ptr(),
            &how,
            std::mem::size_of_val(&how),
        )
    };
    if fd < 0 {
        let e = io::Error::last_os_error();
        return Err(match e.raw_os_error() {
            Some(libc::EXDEV | libc::ELOOP) => super::hidden(),
            _ => e,
        });
    }
    // SAFETY: ownership of the new fd is transferred exactly once.
    Ok(unsafe { File::from_raw_fd(fd as _) })
}

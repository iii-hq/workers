//! Execute a pinned descriptor, not a path looked up twice. A matching,
//! already-installed root-owned launcher may carry a path-based LSM profile.
//! On a host that restricts user namespaces only that copy works: without it
//! the start stops here with the root-step refusal (S300 to the caller; the
//! private start hint is 18). Otherwise use the adapter's embedded bytes on a
//! sealed executable memfd.
use super::unsupported;
use crate::sealed::root_step;
use std::{
    fs::File,
    io::{self, Write},
    os::fd::{AsRawFd, FromRawFd},
};

pub(super) fn trusted() -> io::Result<File> {
    let bytes = iii_filesystem::init::JAIL_BYTES;
    if bytes.is_empty() {
        return Err(unsupported(
            "build does not embed a matching managed iii-jail",
        ));
    }
    if let Some(installed) = root_step::required(root_step::JAIL, bytes)? {
        return Ok(installed);
    }
    let raw = unsafe {
        libc::memfd_create(
            c"iii-jail".as_ptr(),
            libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
        )
    };
    if raw < 0 {
        return Err(unsupported(format!(
            "cannot pin embedded launcher: {}",
            io::Error::last_os_error()
        )));
    }
    let mut image = unsafe { File::from_raw_fd(raw) };
    image.write_all(bytes)?;
    let flags = libc::F_SEAL_WRITE | libc::F_SEAL_GROW | libc::F_SEAL_SHRINK | libc::F_SEAL_SEAL;
    if unsafe { libc::fcntl(raw, libc::F_ADD_SEALS, flags) } < 0 {
        return Err(io::Error::last_os_error());
    }
    // Drop the writable open file description before exec (ETXTBSY on Linux).
    File::open(format!("/proc/self/fd/{}", image.as_raw_fd()))
}

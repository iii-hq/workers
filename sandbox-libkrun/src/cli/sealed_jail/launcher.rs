//! Execute a pinned descriptor, not a path looked up twice. A matching,
//! already-installed root-owned launcher may carry a path-based LSM profile.
//! Otherwise use the adapter's embedded bytes on a sealed executable memfd.
use super::unsupported;
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
};

pub(super) fn trusted() -> io::Result<File> {
    let bytes = iii_filesystem::init::JAIL_BYTES;
    if bytes.is_empty() {
        return Err(unsupported(
            "build does not embed a matching managed iii-jail",
        ));
    }
    if let Ok(mut candidate) = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(crate::sandbox_daemon::jail::INSTALLED)
    {
        let m = candidate.metadata()?;
        if m.is_file()
            && m.uid() == 0
            && m.mode() & 0o6022 == 0
            && m.mode() & 0o111 != 0
            && m.len() == bytes.len() as u64
        {
            let mut actual = Vec::new();
            (&mut candidate)
                .take(bytes.len() as u64 + 1)
                .read_to_end(&mut actual)?;
            if actual == bytes {
                return Ok(candidate);
            }
        }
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

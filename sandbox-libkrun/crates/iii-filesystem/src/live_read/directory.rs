use std::ffi::CStr;
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd};
use std::ptr::NonNull;

pub(super) fn open(root: &File, name: &CStr, flags: libc::c_int) -> io::Result<File> {
    // SAFETY: both inputs live through openat; no caller supplies O_CREAT.
    let fd = unsafe {
        libc::openat(
            root.as_raw_fd(),
            name.as_ptr(),
            flags | libc::O_CLOEXEC | libc::O_NOFOLLOW,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: openat returned a new owned fd.
    Ok(unsafe { File::from_raw_fd(fd) })
}

struct Stream(NonNull<libc::DIR>);
impl Drop for Stream {
    fn drop(&mut self) {
        // SAFETY: this stream is owned and closed exactly once.
        unsafe { libc::closedir(self.0.as_ptr()) };
    }
}

pub(super) fn visit(
    root: &File,
    mut visit_name: impl FnMut(&CStr) -> io::Result<()>,
) -> io::Result<()> {
    // A dup would share the root's stream position across list operations.
    let iter = open(root, c".", libc::O_RDONLY | libc::O_DIRECTORY)?;
    // SAFETY: pass a valid directory fd; ownership transfers only on success.
    let ptr = unsafe { libc::fdopendir(iter.as_raw_fd()) };
    let stream = Stream(NonNull::new(ptr).ok_or_else(io::Error::last_os_error)?);
    let _ = iter.into_raw_fd();
    loop {
        // SAFETY: errno is thread-local, the stream is live and not shared.
        let entry = unsafe {
            *libc::__errno_location() = 0;
            libc::readdir(stream.0.as_ptr())
        };
        if entry.is_null() {
            let err = io::Error::last_os_error();
            return if err.raw_os_error() == Some(0) {
                Ok(())
            } else {
                Err(err)
            };
        }
        // SAFETY: readdir provides a NUL-terminated name valid until the
        // next call or closedir; the visitor cannot retain this borrow.
        let name = unsafe { CStr::from_ptr(std::ptr::addr_of!((*entry).d_name).cast()) };
        visit_name(name)?;
    }
}

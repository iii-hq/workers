//! Thin helpers over libc. Each failure names its step, so a refusal of the
//! kernel (or of AppArmor) shows where it happened.

use std::ffi::CString;
use std::fmt;
use std::io;
use std::mem::{size_of, zeroed};
use std::os::fd::RawFd;

/// A step that failed, and why.
#[derive(Debug)]
pub struct Fail {
    pub step: String,
    pub err: io::Error,
}

impl fmt::Display for Fail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.step, self.err)
    }
}

pub type Res<T> = Result<T, Fail>;

pub fn fail(step: impl Into<String>, err: io::Error) -> Fail {
    Fail {
        step: step.into(),
        err,
    }
}

/// `ret` as a result: a negative one is the last OS error.
pub fn check(ret: libc::c_int, step: impl Into<String>) -> Res<libc::c_int> {
    if ret < 0 {
        Err(fail(step, io::Error::last_os_error()))
    } else {
        Ok(ret)
    }
}

pub fn cstr(s: &str) -> Res<CString> {
    CString::new(s).map_err(|_| {
        fail(
            format!("{s:?}"),
            io::Error::new(io::ErrorKind::InvalidInput, "has a NUL byte"),
        )
    })
}

pub fn write_file(path: &str, content: &str) -> Res<()> {
    std::fs::write(path, content).map_err(|e| fail(format!("write {path}"), e))
}

pub fn mkdir_p(path: &str) -> Res<()> {
    std::fs::create_dir_all(path).map_err(|e| fail(format!("mkdir {path}"), e))
}

pub fn mount(
    src: &str,
    target: &str,
    fstype: Option<&str>,
    flags: libc::c_ulong,
    data: Option<&str>,
) -> Res<()> {
    let src_c = cstr(src)?;
    let target_c = cstr(target)?;
    let fstype_c = fstype.map(cstr).transpose()?;
    let data_c = data.map(cstr).transpose()?;
    // SAFETY: every pointer is a valid C string or null.
    let ret = unsafe {
        libc::mount(
            src_c.as_ptr(),
            target_c.as_ptr(),
            fstype_c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()),
            flags,
            data_c
                .as_ref()
                .map_or(std::ptr::null(), |c| c.as_ptr().cast()),
        )
    };
    check(
        ret,
        format!("mount {} on {target}", fstype.unwrap_or("(bind)")),
    )
    .map(|_| ())
}

/// One message with one descriptor (SCM_RIGHTS).
pub fn send_fd(sock: RawFd, tag: &[u8], fd: RawFd) -> io::Result<()> {
    let mut data = tag.to_vec();
    let mut iov = libc::iovec {
        iov_base: data.as_mut_ptr().cast(),
        iov_len: data.len(),
    };
    // SAFETY: CMSG_SPACE is a pure size computation.
    let space = unsafe { libc::CMSG_SPACE(size_of::<RawFd>() as u32) } as usize;
    let mut control = vec![0u8; space];
    // SAFETY: an all-zero msghdr is a valid empty header.
    let mut msg: libc::msghdr = unsafe { zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = control.as_mut_ptr().cast();
    msg.msg_controllen = space as _;
    // SAFETY: `control` has room for one cmsg with one fd.
    unsafe {
        let cmsg = libc::CMSG_FIRSTHDR(&msg);
        (*cmsg).cmsg_level = libc::SOL_SOCKET;
        (*cmsg).cmsg_type = libc::SCM_RIGHTS;
        (*cmsg).cmsg_len = libc::CMSG_LEN(size_of::<RawFd>() as u32) as _;
        std::ptr::write_unaligned(libc::CMSG_DATA(cmsg).cast::<RawFd>(), fd);
        if libc::sendmsg(sock, &msg, libc::MSG_NOSIGNAL) < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

pub fn send_msg(sock: RawFd, data: &[u8]) -> io::Result<()> {
    // SAFETY: valid buffer.
    let n = unsafe { libc::send(sock, data.as_ptr().cast(), data.len(), libc::MSG_NOSIGNAL) };
    if n < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// The exit code of a `waitpid` status: the code, or 128 + signal.
pub fn exit_code(status: libc::c_int) -> i32 {
    if libc::WIFEXITED(status) {
        libc::WEXITSTATUS(status)
    } else if libc::WIFSIGNALED(status) {
        128 + libc::WTERMSIG(status)
    } else {
        1
    }
}

pub fn wait_for(pid: libc::pid_t) -> i32 {
    let mut status = 0;
    loop {
        // SAFETY: `status` is a valid out pointer.
        let ret = unsafe { libc::waitpid(pid, &mut status, 0) };
        if ret == pid {
            return exit_code(status);
        }
        if ret < 0 && io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            return 1;
        }
    }
}

/// Set close-on-exec on `fd`, so no command of the jail gets it.
pub fn cloexec(fd: RawFd) -> Res<()> {
    // SAFETY: fcntl on an fd number; a bad one is EBADF.
    let flags = check(unsafe { libc::fcntl(fd, libc::F_GETFD) }, "fcntl(F_GETFD)")?;
    check(
        unsafe { libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) },
        "fcntl(F_SETFD)",
    )
    .map(|_| ())
}

/// Remove `path` and all under it, making each folder writable first: an
/// overlay's work folder is mode 000, and a jail can leave read-only folders.
pub fn remove_tree(path: &std::path::Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    if std::fs::remove_dir_all(path).is_ok() || !path.exists() {
        return Ok(());
    }
    fn open_up(dir: &std::path::Path) {
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                if entry.file_type().is_ok_and(|t| t.is_dir()) {
                    open_up(&entry.path());
                }
            }
        }
    }
    open_up(path);
    std::fs::remove_dir_all(path)
}

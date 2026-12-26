//! C: the proxy's start on fd 0: the `ProxyStart` frame, then the root fds
//! in messages of one `ROOTS_BYTE` and at most `FDS_PER_MESSAGE` fds each.
use super::{FDS_PER_MESSAGE, ProxyStart, ROOTS_BYTE};
use std::io::{self, Read};
use std::mem::zeroed;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;

/// Most bytes of the start frame: derived, not a product cap. A folder
/// needs one descriptor, and no process holds more than `nr_open` (at most
/// 2^20 by default): 2^20 roots of ~250 JSON bytes each.
const MAX_START: usize = 256 << 20;
/// `CMSG_SPACE` of the kernel's SCM_MAX_FD (253) descriptors.
const SPACE: usize = unsafe { libc::CMSG_SPACE((253 * size_of::<RawFd>()) as _) } as usize;

fn invalid(what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("folder proxy start: {what}"),
    )
}

/// `[u32 LE len][ProxyStart JSON]`, read with exact-size reads so no byte
/// of a following fd message is taken (its fds would be lost).
pub(super) fn read_start(control: &UnixStream) -> io::Result<ProxyStart> {
    let mut len = [0; 4];
    (&*control).read_exact(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    if !(1..=MAX_START).contains(&len) {
        return Err(invalid("frame length"));
    }
    let mut body = vec![0; len];
    (&*control).read_exact(&mut body)?;
    serde_json::from_slice(&body).map_err(|_| invalid("frame"))
}

/// One message: its data byte and its fds (close-on-exec). A truncated
/// control part (more fds than room) is a start failure.
fn receive_fds(control: &UnixStream) -> io::Result<(u8, Vec<OwnedFd>)> {
    let mut byte = [0u8];
    let mut space = vec![0usize; SPACE.div_ceil(size_of::<usize>())];
    let mut iov = libc::iovec {
        iov_base: byte.as_mut_ptr().cast(),
        iov_len: 1,
    };
    let mut fds = Vec::new();
    // SAFETY: a zeroed msghdr with live, exclusively borrowed buffers; only
    // the kernel writes the control messages walked below.
    let (n, flags) = unsafe {
        let mut msg: libc::msghdr = zeroed();
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = space.as_mut_ptr().cast();
        msg.msg_controllen = SPACE as _;
        // macOS has no MSG_CMSG_CLOEXEC: each fd is marked below. The proxy
        // spawns nothing, so no exec can inherit one in between.
        #[cfg(target_os = "linux")]
        let n = libc::recvmsg(control.as_raw_fd(), &mut msg, libc::MSG_CMSG_CLOEXEC);
        #[cfg(target_os = "macos")]
        let n = libc::recvmsg(control.as_raw_fd(), &mut msg, 0);
        if n < 0 {
            return Err(io::Error::last_os_error());
        }
        let mut c = libc::CMSG_FIRSTHDR(&msg);
        while !c.is_null() {
            if (*c).cmsg_level == libc::SOL_SOCKET && (*c).cmsg_type == libc::SCM_RIGHTS {
                let data = libc::CMSG_DATA(c).cast::<RawFd>();
                let count =
                    ((*c).cmsg_len as usize - libc::CMSG_LEN(0) as usize) / size_of::<RawFd>();
                for i in 0..count {
                    fds.push(OwnedFd::from_raw_fd(data.add(i).read_unaligned()));
                }
            }
            c = libc::CMSG_NXTHDR(&msg, c);
        }
        (n, msg.msg_flags)
    };
    #[cfg(target_os = "macos")]
    for fd in &fds {
        // SAFETY: F_SETFD on a descriptor this process owns.
        if unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    if flags & libc::MSG_CTRUNC != 0 {
        return Err(invalid("truncated descriptors"));
    }
    if n != 1 {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok((byte[0], fds))
}

/// The `count` root fds, in order: ceil(count / 250) messages, each with
/// exactly the expected number of fds.
pub(super) fn receive_roots(control: &UnixStream, count: usize) -> io::Result<Vec<OwnedFd>> {
    let mut roots = Vec::with_capacity(count);
    while roots.len() < count {
        let want = (count - roots.len()).min(FDS_PER_MESSAGE);
        let (byte, fds) = receive_fds(control)?;
        if byte != ROOTS_BYTE || fds.len() != want {
            return Err(invalid("root message"));
        }
        roots.extend(fds);
    }
    Ok(roots)
}

/// Each root is a directory with the identity the manager admitted.
pub(super) fn check_roots(
    start: &ProxyStart,
    roots: Vec<OwnedFd>,
) -> io::Result<Vec<(OwnedFd, bool)>> {
    if roots.len() != start.folders.len() || roots.is_empty() {
        return Err(invalid("root count"));
    }
    start
        .folders
        .iter()
        .zip(roots)
        .map(|(want, fd)| {
            let st = super::sys::stat(fd.as_fd()).map_err(io::Error::from_raw_os_error)?;
            if !st.is_dir() || st.id != (want.device, want.inode) {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "folder proxy start: a root is not the admitted directory",
                ));
            }
            Ok((fd, want.read_only))
        })
        .collect()
}

/// The soft descriptor limit raised to the hard one: the host is the
/// limit; past it an op fails with EMFILE. macOS refuses a soft limit over
/// `kern.maxfilesperproc` (EINVAL), so it is that when the hard one is
/// higher (often `RLIM_INFINITY`).
pub(super) fn raise_nofile() -> io::Result<()> {
    let mut lim = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: plain get and set of this process's own limit.
    unsafe {
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) != 0 {
            return Err(io::Error::last_os_error());
        }
        #[cfg(target_os = "linux")]
        {
            lim.rlim_cur = lim.rlim_max;
        }
        #[cfg(target_os = "macos")]
        {
            lim.rlim_cur = lim.rlim_max.min(max_files_per_process()?);
        }
        if libc::setrlimit(libc::RLIMIT_NOFILE, &lim) != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// macOS `kern.maxfilesperproc`: the highest soft `RLIMIT_NOFILE`.
#[cfg(target_os = "macos")]
fn max_files_per_process() -> io::Result<libc::rlim_t> {
    let mut max: libc::c_int = 0;
    let mut len = size_of::<libc::c_int>();
    // SAFETY: a C name and an int-sized output with its length.
    if unsafe {
        libc::sysctlbyname(
            c"kern.maxfilesperproc".as_ptr(),
            (&raw mut max).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    libc::rlim_t::try_from(max).map_err(|_| invalid("kern.maxfilesperproc"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::AsFd;

    /// One `ROOTS_BYTE` message with `fds`, as the manager sends it.
    fn send(socket: &UnixStream, fds: &[RawFd]) {
        let mut byte = [ROOTS_BYTE];
        let mut iov = libc::iovec {
            iov_base: byte.as_mut_ptr().cast(),
            iov_len: 1,
        };
        let len = size_of_val(fds);
        let mut space = vec![0usize; SPACE.div_ceil(size_of::<usize>())];
        // SAFETY: a zeroed msghdr is valid; every pointer outlives sendmsg.
        unsafe {
            let mut msg: libc::msghdr = std::mem::zeroed();
            msg.msg_iov = &mut iov;
            msg.msg_iovlen = 1;
            msg.msg_control = space.as_mut_ptr().cast();
            msg.msg_controllen = libc::CMSG_SPACE(len as _) as _;
            let c = libc::CMSG_FIRSTHDR(&msg);
            (*c).cmsg_level = libc::SOL_SOCKET;
            (*c).cmsg_type = libc::SCM_RIGHTS;
            (*c).cmsg_len = libc::CMSG_LEN(len as _) as _;
            std::ptr::copy_nonoverlapping(fds.as_ptr(), libc::CMSG_DATA(c).cast(), fds.len());
            assert_eq!(libc::sendmsg(socket.as_raw_fd(), &msg, 0), 1);
        }
    }

    #[test]
    fn roots_arrive_in_full_batches_and_close_on_exec() {
        let d = tempfile::tempdir().unwrap();
        let roots: Vec<std::fs::File> = (0..(FDS_PER_MESSAGE + 3))
            .map(|_| std::fs::File::open(d.path()).unwrap())
            .collect();
        let (ours, proxy) = UnixStream::pair().unwrap();
        let sender = std::thread::spawn(move || {
            for batch in roots.chunks(FDS_PER_MESSAGE) {
                let fds: Vec<RawFd> = batch.iter().map(AsRawFd::as_raw_fd).collect();
                send(&ours, &fds);
            }
            ours
        });
        let got = receive_roots(&proxy, FDS_PER_MESSAGE + 3).unwrap();
        drop(sender.join().unwrap());
        assert_eq!(got.len(), FDS_PER_MESSAGE + 3);
        for fd in &got {
            // SAFETY: F_GETFD on a descriptor we own.
            let flags = unsafe { libc::fcntl(fd.as_fd().as_raw_fd(), libc::F_GETFD) };
            assert_eq!(flags & libc::FD_CLOEXEC, libc::FD_CLOEXEC);
        }
    }

    #[test]
    fn the_soft_descriptor_limit_rises() {
        raise_nofile().unwrap();
        let mut lim = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: getrlimit writes one rlimit we own.
        assert_eq!(unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim) }, 0);
        assert!(lim.rlim_cur >= 1024, "{}", lim.rlim_cur);
    }
}

// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! The locked nix build does not expose sendmsg/recvmsg. In particular, a truncated
//! ancillary message is not an empty one: Linux may have installed a prefix of the fds.
//! macOS receives through `platform::recv_fds` (no `MSG_CMSG_CLOEXEC` there).

use super::*;
#[cfg(target_os = "linux")]
use std::mem::size_of;
use std::mem::{size_of_val, zeroed};
#[cfg(target_os = "linux")]
use std::os::fd::FromRawFd;
use std::ptr;

// Linux cmsghdr is aligned to usize. Round up the control buffer, but give the kernel
// only CMSG_SPACE bytes. It can fit an extra int in alignment padding; adopt it too.
#[cfg(target_os = "linux")]
const SPACE: usize = unsafe { libc::CMSG_SPACE((MAX_MOUNTS * size_of::<RawFd>()) as _) } as usize;
#[cfg(target_os = "linux")]
type Control = [usize; SPACE.div_ceil(size_of::<usize>())];

/// Data and rights must make up a single datagram, or a one-byte marker on a
/// stream. Fail a partial transfer; a caller must not retry uncertain delivery.
pub(crate) fn send(socket: &impl AsRawFd, data: &[u8], fds: &[RawFd]) -> io::Result<()> {
    // Linux SCM_MAX_FD; the higher-level manifest has a smaller protocol limit.
    if fds.len() > 253 {
        return Err(invalid("too many message descriptors"));
    }
    // SAFETY: the checked descriptor count fits in the kernel's c_uint.
    let space = unsafe { libc::CMSG_SPACE(size_of_val(fds) as _) } as usize;
    let mut control = vec![0usize; space.div_ceil(size_of::<usize>())];
    let mut iov = libc::iovec {
        iov_base: data.as_ptr().cast_mut().cast(),
        iov_len: data.len(),
    };
    // SAFETY: zero is an empty msghdr; buffers live for this synchronous call. sendmsg
    // reads the iovec, never writes it. The checked fd count fits the aligned buffer.
    let n = unsafe {
        let mut msg: libc::msghdr = zeroed();
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        if !fds.is_empty() {
            let bytes = size_of_val(fds) as u32;
            msg.msg_control = control.as_mut_ptr().cast();
            msg.msg_controllen = libc::CMSG_SPACE(bytes) as _;
            let hdr = libc::CMSG_FIRSTHDR(&msg);
            (*hdr).cmsg_level = libc::SOL_SOCKET;
            (*hdr).cmsg_type = libc::SCM_RIGHTS;
            (*hdr).cmsg_len = libc::CMSG_LEN(bytes) as _;
            ptr::copy_nonoverlapping(fds.as_ptr(), libc::CMSG_DATA(hdr).cast(), fds.len());
        }
        libc::sendmsg(
            socket.as_raw_fd(),
            &msg,
            libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL,
        )
    };
    if n < 0 {
        Err(io::Error::last_os_error())
    } else if n as usize != data.len() {
        Err(invalid("incomplete mount packet"))
    } else {
        Ok(())
    }
}

/// macOS: `recvmsg`, then close-on-exec under the descriptor lock
/// (`platform::recv_fds`, at most `platform::MAX_RECEIVED_FDS`).
#[cfg(sealed_hvf)]
pub(crate) fn receive(socket: &impl AsRawFd, data: &mut [u8]) -> io::Result<(usize, Vec<File>)> {
    // SAFETY: the caller's socket stays open for this call.
    let socket = unsafe { std::os::fd::BorrowedFd::borrow_raw(socket.as_raw_fd()) };
    let (n, fds) = crate::sealed::platform::recv_fds(socket, data)?;
    Ok((n, fds.into_iter().map(File::from).collect()))
}

#[cfg(target_os = "linux")]
pub(crate) fn receive(socket: &impl AsRawFd, data: &mut [u8]) -> io::Result<(usize, Vec<File>)> {
    let mut files = Vec::with_capacity(MAX_MOUNTS + 1);
    let mut control: Control = [0; _];
    let mut iov = libc::iovec {
        iov_base: data.as_mut_ptr().cast(),
        iov_len: data.len(),
    };
    // SAFETY: zero-initialize optional address fields; pass exclusively borrowed, live,
    // correctly sized and aligned storage. Only the kernel constructs the returned cmsgs.
    unsafe {
        let mut msg: libc::msghdr = zeroed();
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = control.as_mut_ptr().cast();
        msg.msg_controllen = SPACE;
        let n = libc::recvmsg(socket.as_raw_fd(), &mut msg, libc::MSG_CMSG_CLOEXEC);
        if n < 0 {
            return Err(io::Error::last_os_error());
        }
        let mut bad = msg.msg_flags & (libc::MSG_CTRUNC | libc::MSG_TRUNC) != 0;
        let mut hdr = libc::CMSG_FIRSTHDR(&msg);
        while !hdr.is_null() {
            if (*hdr).cmsg_level == libc::SOL_SOCKET && (*hdr).cmsg_type == libc::SCM_RIGHTS {
                // Linux's scm_detach_fds constructs SCM_RIGHTS with the actual number
                // installed, also on CTRUNC (the kernel releases undelivered references).
                let bytes = (*hdr).cmsg_len - libc::CMSG_LEN(0) as usize;
                let ptr = libc::CMSG_DATA(hdr).cast::<RawFd>();
                for i in 0..bytes / size_of::<RawFd>() {
                    files.push(File::from_raw_fd(ptr.add(i).read()));
                }
                bad |= !bytes.is_multiple_of(size_of::<RawFd>());
            } else {
                // The private pair enables no ancillary options. Still drain later rights.
                bad = true;
            }
            hdr = libc::CMSG_NXTHDR(&msg, hdr);
        }
        if bad {
            return Err(invalid("truncated packet or unexpected ancillary data"));
        }
        Ok((n as usize, files))
    }
}

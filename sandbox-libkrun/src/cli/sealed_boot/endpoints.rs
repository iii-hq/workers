// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::fd::{FromRawFd, OwnedFd, RawFd};

use crate::sealed::handoff::Endpoints;

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "invalid private boot endpoints",
    )
}

/// `--control-fd <n> --mounts-fd <n> [--vmm-image-fd <n>]`: the two boot
/// sockets and, on a host that needs the signed door, the daemon's `vmm`
/// image (`sealed::door::attach_vmm_image`).
pub(super) fn parse(mut args: impl Iterator<Item = OsString>) -> io::Result<Parsed> {
    fn number(arg: Option<OsString>) -> Option<RawFd> {
        let arg = arg?;
        let text = arg.to_str()?;
        if !text.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        text.parse().ok().filter(|n| *n > 2)
    }
    if args.next().as_deref() != Some(OsStr::new("--control-fd")) {
        return Err(invalid());
    }
    let control = number(args.next()).ok_or_else(invalid)?;
    if args.next().as_deref() != Some(OsStr::new("--mounts-fd")) {
        return Err(invalid());
    }
    let mounts = number(args.next()).ok_or_else(invalid)?;
    let image = match args.next() {
        None => None,
        // macOS has no signed door, so no image argument.
        #[cfg(target_os = "linux")]
        Some(flag) if flag == OsStr::new(crate::sealed::door::VMM_IMAGE_ARG) => {
            Some(number(args.next()).ok_or_else(invalid)?)
        }
        Some(_) => return Err(invalid()),
    };
    if args.next().is_some()
        || control == mounts
        || image.is_some_and(|fd| fd == control || fd == mounts)
    {
        return Err(invalid());
    }
    Ok(Parsed {
        control,
        mounts,
        image,
    })
}

/// The descriptor numbers of `__sealed-boot`'s argv.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Parsed {
    pub(super) control: RawFd,
    pub(super) mounts: RawFd,
    pub(super) image: Option<RawFd>,
}

// Check raw numbers with syscalls, *not* BorrowedFd::borrow_raw or from_raw_fd:
// those Rust types already require a valid open descriptor, even on error paths.
fn check_socket(raw: RawFd, kind: libc::c_int) -> io::Result<()> {
    // macOS has no `SO_DOMAIN`: the family of the socket's own address (an
    // unnamed local socket still reports `AF_UNIX`).
    #[cfg(target_os = "macos")]
    {
        // SAFETY: zeroed sockaddr_storage is a valid output buffer.
        let mut addr: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
        let mut len = size_of_val(&addr) as libc::socklen_t;
        // SAFETY: both output pointers are live and len is the buffer size.
        // Invalid or non-socket integers are rejected by the kernel.
        let rc = unsafe { libc::getsockname(raw, (&raw mut addr).cast(), &raw mut len) };
        if rc != 0 || libc::c_int::from(addr.ss_family) != libc::AF_UNIX {
            return Err(invalid());
        }
    }
    #[cfg(target_os = "linux")]
    let options = [(libc::SO_DOMAIN, libc::AF_UNIX), (libc::SO_TYPE, kind)];
    #[cfg(target_os = "macos")]
    let options = [(libc::SO_TYPE, kind)];
    for (option, expected) in options {
        let mut value: libc::c_int = 0;
        let mut len = size_of_val(&value) as libc::socklen_t;
        // SAFETY: both output pointers are live, len is their advertised value buffer
        // size. Invalid or non-socket integers are rejected by the kernel.
        let rc = unsafe {
            libc::getsockopt(
                raw,
                libc::SOL_SOCKET,
                option,
                (&raw mut value).cast(),
                &raw mut len,
            )
        };
        if rc != 0 || len as usize != size_of_val(&value) || value != expected {
            return Err(invalid());
        }
    }
    Ok(())
}

/// # Safety
/// Fresh single-threaded exec. The only unowned, inheritable sockets designated
/// by the spawner are its transferred ends; no fd may be closed/reused concurrently.
/// Never call from a reusable daemon or after constructing a runtime.
pub(super) unsafe fn take(control: RawFd, mounts: RawFd) -> io::Result<Endpoints> {
    if control <= 2 || mounts <= 2 || control == mounts {
        return Err(invalid());
    }
    check_socket(control, libc::SOCK_STREAM)?;
    check_socket(mounts, libc::SOCK_DGRAM)?;
    for raw in [control, mounts] {
        // SAFETY: integer-only query; also rules out already-adopted CLOEXEC fds.
        if unsafe { libc::fcntl(raw, libc::F_GETFD) } != 0 {
            return Err(invalid());
        }
    }
    // SAFETY: *both* distinct live, non-stdio sockets were checked with no intervening
    // fd allocations/closures. At this exec entry they have no Rust owner. The captured
    // lifeline is a FIFO, so a malicious numeric alias of it cannot pass these checks.
    let endpoints = unsafe {
        Endpoints::from_boot_fds(OwnedFd::from_raw_fd(control), OwnedFd::from_raw_fd(mounts))
    }?;
    // The protocol only uses unnamed, connected pairs. A listener or named
    // local service isn't a private exec handoff. On macOS an unbound,
    // unconnected datagram socket also passes (`datagram_peer_unnamed`): no
    // one can send to it, so its receive times out.
    if !endpoints.control.peer_addr()?.is_unnamed()
        || !endpoints.control.local_addr()?.is_unnamed()
        || !datagram_peer_unnamed(&endpoints.mounts)?
        || !endpoints.mounts.local_addr()?.is_unnamed()
    {
        return Err(invalid());
    }
    Ok(endpoints)
}

/// The spawner queues the grant datagrams and closes its end before the exec.
/// Linux still names that gone peer (unnamed); macOS answers `ENOTCONN`. An end
/// whose own address is unnamed (checked beside this) is bound to no path, so
/// only its former pair peer could have sent to it.
fn datagram_peer_unnamed(socket: &std::os::unix::net::UnixDatagram) -> io::Result<bool> {
    match socket.peer_addr() {
        Ok(peer) => Ok(peer.is_unnamed()),
        #[cfg(target_os = "macos")]
        Err(e) if e.raw_os_error() == Some(libc::ENOTCONN) => Ok(true),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::AsRawFd;
    use std::os::unix::net::{UnixDatagram, UnixStream};

    /// The grant datagrams are queued and the spawner's end is closed before
    /// the boot owner checks its end: it passes and keeps its queue, on every
    /// host. Linux still refuses an unbound, unconnected socket.
    #[test]
    fn a_mounts_end_whose_spawner_end_closed_passes_and_keeps_its_queue() {
        let (child, parent) = UnixDatagram::pair().unwrap();
        parent.send(b"MFD1").unwrap();
        drop(parent);
        assert!(datagram_peer_unnamed(&child).unwrap());
        let mut buf = [0u8; 4];
        assert_eq!(child.recv(&mut buf).unwrap(), 4);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_refuses_an_unconnected_datagram_end() {
        assert!(datagram_peer_unnamed(&UnixDatagram::unbound().unwrap()).is_err());
    }

    #[test]
    fn parser_accepts_only_the_exec_contract() {
        let parse_args = |s: &str| parse(s.split_ascii_whitespace().map(OsString::from));
        let parsed = |control, mounts, image| Parsed {
            control,
            mounts,
            image,
        };
        assert_eq!(
            parse_args("--control-fd 3 --mounts-fd 8").unwrap(),
            parsed(3, 8, None)
        );
        // macOS has no signed door: no image argument.
        let image = parse_args("--control-fd 3 --mounts-fd 8 --vmm-image-fd 9");
        if cfg!(target_os = "linux") {
            assert_eq!(image.unwrap(), parsed(3, 8, Some(9)));
        } else {
            assert!(image.is_err());
        }
        for bad in [
            "--control-fd 3 --mounts-fd 8 --vmm-image-fd",
            "--control-fd 3 --mounts-fd 8 --vmm-image-fd 2",
            "--control-fd 3 --mounts-fd 8 --vmm-image-fd 8",
            "--control-fd 3 --mounts-fd 8 --vmm-image-fd 3",
            "--control-fd 3 --mounts-fd 8 --vmm-image-fd 9 --vmm-image-fd 10",
            "--control-fd 3 --mounts-fd 8 --vmm-image-fd 9 x",
            "",
            "--control-fd 3",
            "--control-fd +3 --mounts-fd 4",
            "--control-fd 1 --mounts-fd 8",
            "--control-fd 3 --mounts-fd 3",
            "--control-fd 3 --control-fd 4",
            "--control-fd 3 --mounts-fd 9999999999",
            "--control-fd 3 --mounts-fd 8 --backend jail",
        ] {
            assert!(parse_args(bad).is_err());
        }
    }

    #[test]
    fn preflight_rejects_invalid_numbers_and_wrong_socket_kinds_before_ownership() {
        let (stream, _other) = UnixStream::pair().unwrap();
        let (datagram, _) = UnixDatagram::pair().unwrap();
        let file = tempfile::tempfile().unwrap();
        assert!(check_socket(i32::MAX, libc::SOCK_DGRAM).is_err());
        assert!(check_socket(file.as_raw_fd(), libc::SOCK_STREAM).is_err());
        assert!(check_socket(stream.as_raw_fd(), libc::SOCK_DGRAM).is_err());
        assert!(check_socket(datagram.as_raw_fd(), libc::SOCK_STREAM).is_err());
        check_socket(stream.as_raw_fd(), libc::SOCK_STREAM).unwrap();
        check_socket(datagram.as_raw_fd(), libc::SOCK_DGRAM).unwrap();
    }
}

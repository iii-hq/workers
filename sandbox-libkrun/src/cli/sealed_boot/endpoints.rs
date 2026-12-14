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

pub(super) fn parse(mut args: impl Iterator<Item = OsString>) -> io::Result<(RawFd, RawFd)> {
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
    if args.next().is_some() || control == mounts {
        return Err(invalid());
    }
    Ok((control, mounts))
}

// Check raw numbers with syscalls, *not* BorrowedFd::borrow_raw or from_raw_fd:
// those Rust types already require a valid open descriptor, even on error paths.
fn check_socket(raw: RawFd, kind: libc::c_int) -> io::Result<()> {
    for (option, expected) in [(libc::SO_DOMAIN, libc::AF_UNIX), (libc::SO_TYPE, kind)] {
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
    // The protocol only uses unnamed, connected pairs. A listener, unconnected
    // datagram socket or named local service isn't a private exec handoff.
    if !endpoints.control.peer_addr()?.is_unnamed()
        || !endpoints.control.local_addr()?.is_unnamed()
        || !endpoints.mounts.peer_addr()?.is_unnamed()
        || !endpoints.mounts.local_addr()?.is_unnamed()
    {
        return Err(invalid());
    }
    Ok(endpoints)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::AsRawFd;
    use std::os::unix::net::{UnixDatagram, UnixStream};

    #[test]
    fn parser_accepts_only_the_exec_contract() {
        let parse_args = |s: &str| parse(s.split_ascii_whitespace().map(OsString::from));
        assert_eq!(parse_args("--control-fd 3 --mounts-fd 8").unwrap(), (3, 8));
        for bad in [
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

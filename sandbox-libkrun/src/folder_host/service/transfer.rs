// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! The shape check of a private socket received or inherited from the manager.

use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "expected one private view socket",
    )
}

/// Socketpair shape is necessary, not sufficient: trust comes from inheritance
/// from the manager, not the socket type, peer UID, or a serialized field.
pub(crate) fn check_pair(s: &UnixStream) -> io::Result<()> {
    for (option, wanted) in [
        (libc::SO_DOMAIN, libc::AF_UNIX),
        (libc::SO_TYPE, libc::SOCK_STREAM),
    ] {
        let mut value: libc::c_int = 0;
        let mut size = size_of_val(&value) as libc::socklen_t;
        // SAFETY: s is live and value/size are properly sized writable outputs.
        let rc = unsafe {
            libc::getsockopt(
                s.as_raw_fd(),
                libc::SOL_SOCKET,
                option,
                (&raw mut value).cast(),
                &mut size,
            )
        };
        if rc != 0 {
            return Err(io::Error::last_os_error());
        }
        if size as usize != size_of_val(&value) || value != wanted {
            return Err(invalid());
        }
    }
    if !s.local_addr()?.is_unnamed() || !s.peer_addr()?.is_unnamed() {
        return Err(invalid());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::OwnedFd;
    use std::os::unix::net::{UnixDatagram, UnixListener};

    #[test]
    fn only_an_unnamed_stream_pair_passes() {
        let (a, _b) = UnixStream::pair().unwrap();
        assert!(check_pair(&a).is_ok());
        let (d, _e) = UnixDatagram::pair().unwrap();
        let datagram = UnixStream::from(OwnedFd::from(d));
        assert!(check_pair(&datagram).is_err());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s");
        let _listener = UnixListener::bind(&path).unwrap();
        let named = UnixStream::connect(&path).unwrap();
        assert!(check_pair(&named).is_err());
    }
}

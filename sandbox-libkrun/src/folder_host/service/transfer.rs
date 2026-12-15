// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Reuse the sealed handoff's ancillary parser, including atomic CLOEXEC and
//! ownership of every received fd on all rejection paths. On a stream use
//! exactly one byte: the preceding offer must have been read without overread.

use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::net::UnixStream;

use crate::sealed::handoff::packet;

const VIEW: u8 = b'V';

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

pub(super) fn send(s: &UnixStream, view: &UnixStream) -> io::Result<()> {
    check_pair(view)?;
    packet::send(s, &[VIEW], &[view.as_raw_fd()])
}

pub(super) fn receive(s: &UnixStream) -> io::Result<UnixStream> {
    let mut byte = [0];
    let (n, files) = packet::receive(s, &mut byte)?;
    let [file] = <[_; 1]>::try_from(files).map_err(|_| invalid())?;
    if n != 1 || byte != [VIEW] {
        return Err(invalid());
    }
    let view = UnixStream::from(OwnedFd::from(file));
    check_pair(&view)?;
    Ok(view)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn view_is_independent_of_control_and_does_not_survive_provider_shutdown() {
        let (host, client) = UnixStream::pair().unwrap();
        let (mut owner, view) = UnixStream::pair().unwrap();
        send(&host, &view).unwrap();
        drop(view);
        let mut reader = receive(&client).unwrap();
        owner.write_all(b"note").unwrap();
        let mut note = [0; 4];
        reader.read_exact(&mut note).unwrap();
        assert_eq!(&note, b"note");
        drop(owner);
        assert_eq!(reader.read(&mut note).unwrap(), 0);
    }

    #[test]
    fn rejects_missing_extra_and_non_socket_rights() {
        let (a, b) = UnixStream::pair().unwrap();
        let file = tempfile::tempfile().unwrap();
        for rights in [
            &[][..],
            &[a.as_raw_fd(), a.as_raw_fd()],
            &[file.as_raw_fd()],
        ] {
            packet::send(&a, &[VIEW], rights).unwrap();
            assert!(receive(&b).is_err());
        }
    }
}

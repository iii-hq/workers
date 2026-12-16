//! A preconnected request/reply channel must be idle when it is installed.
use std::{io, os::fd::RawFd};

/// The protocol is request/reply. Before the first request neither bytes nor
/// EOF are valid; a queued stale reply must not satisfy the first probe.
pub fn require_idle(fd: RawFd) -> io::Result<()> {
    let mut ready = libc::pollfd {
        fd,
        events: libc::POLLIN | libc::POLLRDHUP,
        revents: 0,
    };
    // SAFETY: one live pollfd, inspected without blocking or consuming data.
    match unsafe { libc::poll(&mut ready, 1, 0) } {
        0 => Ok(()),
        -1 => Err(io::Error::last_os_error()),
        _ => Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "grant channel is not idle before installation",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, os::fd::AsRawFd, os::unix::net::UnixStream};

    #[test]
    fn only_a_quiet_open_channel_is_idle() {
        let (ours, mut peer) = UnixStream::pair().unwrap();
        require_idle(ours.as_raw_fd()).unwrap();
        peer.write_all(b"x").unwrap();
        let queued = require_idle(ours.as_raw_fd()).unwrap_err();
        assert_eq!(queued.kind(), io::ErrorKind::Unsupported);

        let (ours, peer) = UnixStream::pair().unwrap();
        drop(peer);
        let ended = require_idle(ours.as_raw_fd()).unwrap_err();
        assert_eq!(ended.kind(), io::ErrorKind::Unsupported);
    }
}

//! A TAP backend: the stack of a jail, where a VM has virtio-net.
//!
//! ```text
//! jail eth0 ── TAP fd ──read──> tx_ring ──> smoltcp poll loop
//!                      <─write── rx_ring <──
//! ```
//!
//! One `read` of a TAP opened with `IFF_TAP | IFF_NO_PI` is one Ethernet
//! frame, and one `write` sends one: the same frames `SmoltcpBackend` moves
//! without the virtio-net header.

use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::sync::Arc;
use std::time::Duration;

use crate::shared::SharedState;

/// Room for a frame of any MTU the stack uses, with its 14-byte header.
const FRAME_BUF: usize = 65_536;

/// Start the two threads that move frames between `tap` and `shared`. They
/// end when the TAP is closed on the other side (the jail is gone).
pub fn spawn(tap: OwnedFd, shared: Arc<SharedState>) -> io::Result<()> {
    let tap = Arc::new(tap);
    let (from_tap, to_tap) = (tap.clone(), tap);
    let (for_tx, for_rx) = (shared.clone(), shared);
    std::thread::Builder::new()
        .name("tap-to-stack".into())
        .spawn(move || tap_to_stack(&from_tap, &for_tx))?;
    std::thread::Builder::new()
        .name("stack-to-tap".into())
        .spawn(move || stack_to_tap(&to_tap, &for_rx))?;
    Ok(())
}

/// A frame the jail sends. A full queue waits for the stack instead of
/// dropping the frame, as the virtio backend's `NothingWritten` does.
fn tap_to_stack(tap: &OwnedFd, shared: &SharedState) {
    let mut buf = vec![0u8; FRAME_BUF];
    loop {
        // SAFETY: `buf` is valid for `buf.len()` bytes; the fd stays open
        // while `tap` lives.
        let n = unsafe { libc::read(tap.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
        if n < 0 {
            if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return;
        }
        if n == 0 {
            return;
        }
        let mut frame = buf[..n as usize].to_vec();
        shared.add_tx_bytes(frame.len());
        loop {
            match shared.tx_ring.push(frame) {
                Ok(()) => break,
                Err(back) => {
                    frame = back;
                    shared.tx_wake.wake();
                    std::thread::sleep(Duration::from_micros(200));
                }
            }
        }
        shared.tx_wake.wake();
    }
}

/// A frame the stack sends: one `write` to the TAP.
fn stack_to_tap(tap: &OwnedFd, shared: &SharedState) {
    let mut poll = libc::pollfd {
        fd: shared.rx_wake.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    loop {
        // SAFETY: one valid pollfd.
        if unsafe { libc::poll(&mut poll, 1, -1) } < 0 {
            if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return;
        }
        // Drain before the pops: a frame pushed after the last pop leaves a
        // new byte in the pipe, and the next poll returns at once.
        shared.rx_wake.drain();
        while let Some(frame) = shared.rx_ring.pop() {
            // SAFETY: `frame` is valid for its length.
            let n = unsafe { libc::write(tap.as_raw_fd(), frame.as_ptr().cast(), frame.len()) };
            if n < 0 {
                match io::Error::last_os_error().raw_os_error() {
                    // The jail is gone.
                    Some(libc::EBADFD) | Some(libc::EIO) | Some(libc::EBADF) => return,
                    // A frame the interface refuses (down, too big): drop
                    // it, as a NIC would.
                    _ => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::FromRawFd;

    /// A SEQPACKET pair keeps frame borders, as a TAP does.
    fn pair() -> (OwnedFd, OwnedFd) {
        let mut fds = [0; 2];
        // SAFETY: `fds` has room for two descriptors.
        let ret = unsafe {
            libc::socketpair(
                libc::AF_UNIX,
                libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC,
                0,
                fds.as_mut_ptr(),
            )
        };
        assert_eq!(ret, 0);
        // SAFETY: both fds are new and owned here.
        unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) }
    }

    fn wait_for<T>(mut f: impl FnMut() -> Option<T>) -> T {
        for _ in 0..500 {
            if let Some(v) = f() {
                return v;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("timed out");
    }

    #[test]
    fn frames_cross_both_ways_whole() {
        let (tap, jail) = pair();
        let shared = Arc::new(SharedState::new(16));
        spawn(tap, shared.clone()).unwrap();

        let out = [0xAAu8; 60];
        // SAFETY: valid buffer and fd.
        let n = unsafe { libc::write(jail.as_raw_fd(), out.as_ptr().cast(), out.len()) };
        assert_eq!(n, 60);
        let got = wait_for(|| shared.tx_ring.pop());
        assert_eq!(got, out.to_vec());
        assert_eq!(shared.tx_bytes(), 60);

        shared.rx_ring.push(vec![0xBB; 1514]).unwrap();
        shared.rx_wake.wake();
        let mut buf = [0u8; 4096];
        // SAFETY: valid buffer and fd.
        let n = unsafe { libc::read(jail.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
        assert_eq!(n, 1514);
        assert!(buf[..1514].iter().all(|b| *b == 0xBB));
    }

    /// A full queue holds the frame until the stack takes one.
    #[test]
    fn a_full_queue_waits_instead_of_dropping() {
        let (tap, jail) = pair();
        let shared = Arc::new(SharedState::new(1));
        spawn(tap, shared.clone()).unwrap();
        for byte in [1u8, 2, 3] {
            let frame = [byte; 64];
            // SAFETY: valid buffer and fd.
            unsafe { libc::write(jail.as_raw_fd(), frame.as_ptr().cast(), frame.len()) };
        }
        let mut seen = vec![];
        while seen.len() < 3 {
            seen.push(wait_for(|| shared.tx_ring.pop())[0]);
        }
        assert_eq!(seen, vec![1, 2, 3]);
    }
}

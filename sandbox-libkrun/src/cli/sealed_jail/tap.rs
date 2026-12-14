//! A cancellable TAP-to-NetBackend frame pump. Unlike the ordinary detached
//! TAP threads, either direction failing here terminates this particular jail.
use super::owner::Stop;
use msb_krun::backends::net::{NetBackend, ReadError, WriteError};
use std::{
    fs::File,
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, OwnedFd},
        unix::net::UnixStream,
    },
    thread,
};

pub(super) struct Relay {
    cancel: UnixStream,
    thread: Option<thread::JoinHandle<()>>,
}
impl Relay {
    pub fn connect(
        tap: OwnedFd,
        backend: Box<dyn NetBackend + Send>,
        stop: Stop,
    ) -> io::Result<Self> {
        // TUNGETIFF verifies the actual connected queue, not just a passed fd
        // or an unsealed "ready" tag. No interface is created on the host.
        let mut ifr: libc::ifreq = unsafe { std::mem::zeroed() };
        if unsafe { libc::ioctl(tap.as_raw_fd(), libc::TUNGETIFF, &mut ifr) } < 0 {
            return Err(io::Error::last_os_error());
        }
        let flags = unsafe { ifr.ifr_ifru.ifru_flags } as i32;
        if !ifr
            .ifr_name
            .starts_with(&[b'e' as _, b't' as _, b'h' as _, b'0' as _, 0])
            || flags & (libc::IFF_TAP | libc::IFF_NO_PI) != libc::IFF_TAP | libc::IFF_NO_PI
        {
            return Err(super::unsupported("wrong sealed TAP interface"));
        }
        nix::fcntl::fcntl(
            &tap,
            nix::fcntl::FcntlArg::F_SETFL(nix::fcntl::OFlag::O_NONBLOCK),
        )?;
        let (cancel, wake) = UnixStream::pair()?;
        let thread = thread::Builder::new()
            .name("sealed-jail-tap".into())
            .spawn(move || {
                // A panic also fails closed. Normal teardown wakes the loop;
                // cancelling an already-reaped launcher is harmless via pidfd.
                let _guard = super::owner::Guard(stop);
                let _ = pump(tap.into(), backend, wake);
            })?;
        Ok(Self {
            cancel,
            thread: Some(thread),
        })
    }
}
impl Drop for Relay {
    fn drop(&mut self) {
        let _ = self.cancel.shutdown(std::net::Shutdown::Both);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn pump(
    mut tap: File,
    mut backend: Box<dyn NetBackend + Send>,
    wake: UnixStream,
) -> io::Result<()> {
    let pollfd = |fd, events| libc::pollfd {
        fd,
        events,
        revents: 0,
    };
    let mut from = vec![0; 65536];
    let mut to = vec![0; 65536 + 12];
    let mut tx_len = 0;
    let mut rx_len = 0;
    loop {
        let mut fds = [
            pollfd(wake.as_raw_fd(), libc::POLLIN),
            pollfd(
                tap.as_raw_fd(),
                if tx_len == 0 { libc::POLLIN } else { 0 }
                    | if rx_len > 0 { libc::POLLOUT } else { 0 },
            ),
            pollfd(
                backend.raw_socket_fd(),
                if rx_len == 0 { libc::POLLIN } else { 0 },
            ),
        ];
        if unsafe { libc::poll(fds.as_mut_ptr(), 3, if tx_len > 0 { 2 } else { -1 }) } < 0 {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(e);
        }
        if fds[0].revents != 0 {
            return Ok(());
        }
        if fds[1..]
            .iter()
            .any(|p| p.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0)
        {
            return Err(io::Error::other("sealed TAP disconnected"));
        }
        if fds[1].revents & libc::POLLIN != 0 {
            match tap.read(&mut from) {
                Ok(0) => return Err(io::Error::other("sealed TAP closed")),
                Ok(n) => tx_len = n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
                Err(e) => return Err(e),
            }
        }
        if tx_len > 0 {
            match backend.write_frame(0, &mut from[..tx_len]) {
                Ok(()) => tx_len = 0,
                Err(WriteError::NothingWritten) => (),
                Err(_) => return Err(io::Error::other("sealed TAP ingress failed")),
            }
        }
        if fds[2].revents & libc::POLLIN != 0 {
            match backend.read_frame(&mut to) {
                Ok(n) if n > 12 => rx_len = n,
                Err(ReadError::NothingRead) => (),
                _ => return Err(io::Error::other("sealed TAP egress failed")),
            }
        }
        // smoltcp's RX ABI prepends 12 zero virtio header bytes, unlike TAP.
        if rx_len > 0 {
            match tap.write(&to[12..rx_len]) {
                Ok(n) if n == rx_len - 12 => rx_len = 0,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
                _ => return Err(io::Error::other("sealed TAP write failed")),
            }
        }
    }
}

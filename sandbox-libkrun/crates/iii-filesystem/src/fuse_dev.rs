//! Serve a mounted Linux FUSE device (`/dev/fuse`) with the vendored virtio-fs
//! `Server`. A host mount and a VM guest then decode requests with the same
//! code and reach the same `DynFileSystem` backends. One request at a time.

use crate::DynFileSystem;
use msb_krun_devices::virtio::descriptor_utils::{Reader, Writer};
use msb_krun_devices::virtio::fs::{DynFileSystemAdapter, Server};
use std::{
    fs::File,
    io::{self, Read, Write},
    os::fd::AsRawFd,
    sync::{Arc, atomic::AtomicI32},
};

#[cfg(test)]
mod tests;

/// The server's request limit (`MAX_BUFFER_SIZE` + `BUFFER_HEADER_SIZE` in
/// its `server.rs`). The kernel refuses a read buffer that cannot hold a full
/// write request.
pub const BUFFER: usize = (1 << 20) + 0x1000;
const IN_HEADER: usize = 40;
const OUT_HEADER: usize = 16;

/// A FUSE connection: one whole request per read, one whole reply per write.
pub trait Device {
    fn receive(&self, request: &mut [u8]) -> io::Result<usize>;
    fn reply(&self, reply: &[u8]) -> io::Result<usize>;
}

impl Device for File {
    fn receive(&self, request: &mut [u8]) -> io::Result<usize> {
        let mut device = self;
        device.read(request)
    }
    fn reply(&self, reply: &[u8]) -> io::Result<usize> {
        let mut device = self;
        device.write(reply)
    }
}

/// Serve until the kernel ends the connection. `Ok` only when a read fails
/// with ENODEV (unmounted or aborted): every other end is an error.
pub fn serve(device: &impl Device, fs: Arc<dyn DynFileSystem>) -> io::Result<()> {
    let connection = Connection::new(fs);
    let mut buffers = Buffers::new();
    while connection.turn(device, &mut buffers)? {}
    Ok(())
}

/// Serve several devices on this one thread: wait until one has a request,
/// answer it, repeat. `Ok` only when every device read failed with ENODEV.
/// The devices must be non-blocking: a request its caller withdrew between
/// the wait and the read is `EAGAIN`, not a read that blocks the others.
pub fn serve_all<D: Device + AsRawFd>(devices: Vec<(D, Arc<dyn DynFileSystem>)>) -> io::Result<()> {
    let mut live: Vec<_> = devices
        .into_iter()
        .map(|(device, fs)| (device, Connection::new(fs)))
        .collect();
    let mut buffers = Buffers::new();
    while !live.is_empty() {
        let mut ready: Vec<_> = live
            .iter()
            .map(|(device, _)| libc::pollfd {
                fd: device.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            })
            .collect();
        // SAFETY: `ready` is ours; every descriptor in it is held by `live`.
        if unsafe { libc::poll(ready.as_mut_ptr(), ready.len() as libc::nfds_t, -1) } < 0 {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(e);
        }
        // Back to front, so removing an ended device keeps the other indexes.
        for (i, p) in ready.iter().enumerate().rev() {
            if p.revents != 0 && !live[i].1.turn(&Ready(&live[i].0), &mut buffers)? {
                live.remove(i);
            }
        }
    }
    Ok(())
}

/// A device the wait found ready: EAGAIN now is a withdrawn request.
struct Ready<'a, D>(&'a D);
impl<D: Device> Device for Ready<'_, D> {
    fn receive(&self, request: &mut [u8]) -> io::Result<usize> {
        self.0.receive(request).map_err(|e| match e.raw_os_error() {
            Some(libc::EAGAIN) => io::Error::from_raw_os_error(libc::ENOENT),
            _ => e,
        })
    }
    fn reply(&self, reply: &[u8]) -> io::Result<usize> {
        self.0.reply(reply)
    }
}

struct Buffers {
    request: Vec<u8>,
    reply: Vec<u8>,
}
impl Buffers {
    fn new() -> Self {
        Self {
            request: vec![0; BUFFER],
            reply: vec![0; BUFFER],
        }
    }
}

struct Connection {
    server: Server<DynFileSystemAdapter>,
    // The guest exit-code ioctl of libkrun; nothing reads it on a host mount.
    exit: Arc<AtomicI32>,
}
impl Connection {
    fn new(fs: Arc<dyn DynFileSystem>) -> Self {
        Self {
            server: Server::new(Arc::new(DynFileSystemAdapter::new(fs)), 0),
            exit: Arc::new(AtomicI32::new(0)),
        }
    }
    /// One request and its reply. `false` once the kernel ended the connection.
    fn turn(&self, device: &impl Device, buffers: &mut Buffers) -> io::Result<bool> {
        let Buffers { request, reply } = buffers;
        let n = match device.receive(request) {
            Ok(n) => n,
            Err(e) => {
                return match e.raw_os_error() {
                    Some(libc::ENODEV) => Ok(false),
                    // As libfuse: a restarted read, or a request its caller withdrew.
                    Some(libc::EINTR | libc::ENOENT) => Ok(true),
                    _ => Err(e),
                };
            }
        };
        if n < IN_HEADER {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "short FUSE request",
            ));
        }
        let len = u32::from_ne_bytes(request[..4].try_into().unwrap_or_default());
        let unique = u64::from_ne_bytes(request[8..16].try_into().unwrap_or_default());
        let size = if len as usize != n {
            error(reply, unique, libc::EIO)
        } else {
            // The out header is its own buffer: the server splits the reply
            // there (see `Writer::from_slices`).
            let (header, body) = reply.split_at_mut(OUT_HEADER);
            match self.server.handle_message(
                Reader::from_slices([&mut request[..n]]),
                Writer::from_slices([header, body]),
                &None,
                &self.exit,
            ) {
                Ok(size) => size,
                // Virtio only logs this. Here the caller would wait forever.
                Err(_) => error(reply, unique, libc::EIO),
            }
        };
        // FORGET, BATCH_FORGET and INTERRUPT have no reply.
        if size == 0 {
            return Ok(true);
        }
        match device.reply(&reply[..size]) {
            Ok(written) if written == size => Ok(true),
            Ok(_) => Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "partial FUSE reply",
            )),
            // The caller was interrupted and the kernel dropped its request.
            Err(e) if e.raw_os_error() == Some(libc::ENOENT) => Ok(true),
            Err(e) => Err(e),
        }
    }
}

fn error(reply: &mut [u8], unique: u64, errno: i32) -> usize {
    reply[..4].copy_from_slice(&(OUT_HEADER as u32).to_ne_bytes());
    reply[4..8].copy_from_slice(&(-errno).to_ne_bytes());
    reply[8..OUT_HEADER].copy_from_slice(&unique.to_ne_bytes());
    OUT_HEADER
}

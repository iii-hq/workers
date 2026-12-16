//! Serve a mounted Linux FUSE device (`/dev/fuse`) with the vendored virtio-fs
//! `Server`. A host mount and a VM guest then decode requests with the same
//! code and reach the same `DynFileSystem` backends. One request at a time.

use crate::DynFileSystem;
use msb_krun_devices::virtio::descriptor_utils::{Reader, Writer};
use msb_krun_devices::virtio::fs::{DynFileSystemAdapter, Server};
use std::{
    fs::File,
    io::{self, Read, Write},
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
    let server = Server::new(Arc::new(DynFileSystemAdapter::new(fs)), 0);
    // The guest exit-code ioctl of libkrun; nothing reads it on a host mount.
    let exit = Arc::new(AtomicI32::new(0));
    let mut request = vec![0; BUFFER];
    let mut reply = vec![0; BUFFER];
    loop {
        let n = match device.receive(&mut request) {
            Ok(n) => n,
            Err(e) => match e.raw_os_error() {
                Some(libc::ENODEV) => return Ok(()),
                // As libfuse: a restarted read, or a request its caller withdrew.
                Some(libc::EINTR | libc::ENOENT) => continue,
                _ => return Err(e),
            },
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
            error(&mut reply, unique, libc::EIO)
        } else {
            // The out header is its own buffer: the server splits the reply
            // there (see `Writer::from_slices`).
            let (header, body) = reply.split_at_mut(OUT_HEADER);
            match server.handle_message(
                Reader::from_slices([&mut request[..n]]),
                Writer::from_slices([header, body]),
                &None,
                &exit,
            ) {
                Ok(size) => size,
                // Virtio only logs this. Here the caller would wait forever.
                Err(_) => error(&mut reply, unique, libc::EIO),
            }
        };
        // FORGET, BATCH_FORGET and INTERRUPT have no reply.
        if size == 0 {
            continue;
        }
        match device.reply(&reply[..size]) {
            Ok(written) if written == size => (),
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "partial FUSE reply",
                ));
            }
            // The caller was interrupted and the kernel dropped its request.
            Err(e) if e.raw_os_error() == Some(libc::ENOENT) => (),
            Err(e) => return Err(e),
        }
    }
}

fn error(reply: &mut [u8], unique: u64, errno: i32) -> usize {
    reply[..4].copy_from_slice(&(OUT_HEADER as u32).to_ne_bytes());
    reply[4..8].copy_from_slice(&(-errno).to_ne_bytes());
    reply[8..OUT_HEADER].copy_from_slice(&unique.to_ne_bytes());
    OUT_HEADER
}

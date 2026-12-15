//! A synthetic root for one live direct-child grant. No backing FS objects
//! exist on this side of the socket. No cache, writeback or DAX is requested.
//! DIRECT_IO is not evidence about private mmap on a particular guest.
use crate::live_read::Client;
use crate::{
    AddDirEntry, Context, DirEntry, DynFileSystem, Entry, OpenOptions, ZeroCopyReader,
    ZeroCopyWriter, stat64, statvfs64,
};
use std::{
    collections::HashMap,
    ffi::CStr,
    fs::File,
    io::{self, Write},
    net::Shutdown,
    os::{
        fd::{AsRawFd, FromRawFd, RawFd},
        unix::net::UnixStream,
    },
    sync::{Mutex, MutexGuard},
    time::Duration,
};

#[cfg(test)]
mod tests;
const ROOT: u64 = 1;
const LIMIT: usize = 4096;
const ZERO: Duration = Duration::ZERO;
#[cfg(target_arch = "aarch64")]
const LARGEFILE: u32 = 0x20000;
#[cfg(not(target_arch = "aarch64"))]
const LARGEFILE: u32 = 0x8000;
fn err(code: i32) -> io::Error {
    io::Error::from_raw_os_error(code)
}
// FUSE serializes errno, not Rust ErrorKind. Do not leak transport errors.
fn guest(e: io::Error) -> io::Error {
    use io::ErrorKind::*;
    err(match e.kind() {
        NotFound => libc::ENOENT,
        PermissionDenied => libc::EACCES,
        FileTooLarge => libc::EFBIG,
        OutOfMemory => libc::ENOSPC,
        _ => libc::EIO,
    })
}
fn flags_ok(flags: u32, dir: bool) -> io::Result<()> {
    if flags & (libc::O_ACCMODE | libc::O_APPEND | libc::O_TRUNC | libc::O_CREAT) as u32 != 0 {
        return Err(err(libc::EROFS));
    }
    let allowed = LARGEFILE
        | (libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK) as u32
        | if dir { libc::O_DIRECTORY as u32 } else { 0 };
    if flags & !allowed != 0 {
        return Err(err(libc::EOPNOTSUPP));
    }
    Ok(())
}
fn attr(node: u64, size: u64) -> io::Result<stat64> {
    // SAFETY: stat64 consists of integer fields; expose only synthetic metadata.
    let mut a: stat64 = unsafe { std::mem::zeroed() };
    a.st_ino = node;
    a.st_size = size.try_into().map_err(|_| err(libc::EOVERFLOW))?;
    (a.st_mode, a.st_nlink) = if node == ROOT {
        (libc::S_IFDIR | 0o555, 2)
    } else {
        (libc::S_IFREG | 0o444, 1)
    };
    Ok(a)
}

struct Session {
    peer: Client,
    refs: HashMap<u64, u64>,
    handles: HashMap<u64, u64>,
    last: u64,
}
impl Session {
    fn handle(&mut self, node: u64) -> io::Result<u64> {
        if self.handles.len() >= LIMIT {
            return Err(err(libc::EMFILE));
        }
        self.last = self
            .last
            .checked_add(1)
            .ok_or_else(|| err(libc::EOVERFLOW))?;
        self.handles.insert(self.last, node);
        Ok(self.last)
    }
    fn check(&self, node: u64, handle: Option<u64>) -> io::Result<()> {
        if let Some(h) = handle {
            if self.handles.get(&h) != Some(&node) {
                return Err(err(libc::EBADF));
            }
        } else if node != ROOT
            && !self.refs.contains_key(&node)
            && !self.handles.values().any(|&n| n == node)
        {
            return Err(err(libc::ENOENT));
        }
        Ok(())
    }
    fn release(&mut self, node: u64, h: u64) -> io::Result<()> {
        self.check(node, Some(h))?;
        self.handles.remove(&h);
        Ok(())
    }
}

/// Fixed statfs values for a synthetic tree: block sizes and the name limit,
/// no host numbers.
pub fn synthetic_statfs() -> statvfs64 {
    // SAFETY: statvfs64 consists of integer fields.
    let mut st: statvfs64 = unsafe { std::mem::zeroed() };
    st.f_bsize = 4096;
    st.f_frsize = 4096;
    st.f_namemax = 255;
    st
}

/// The protocol is request/reply. Before the first request neither bytes nor
/// EOF are valid; a queued stale reply must not satisfy the root probe.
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

/// Virtio-fs backend for a *connected*, private grant. Constructing it does
/// not admit a directory, authenticate a peer or enable a VM launch path.
pub struct LiveViewFs(Mutex<Session>);
impl LiveViewFs {
    pub fn from_endpoint(peer: UnixStream) -> Self {
        Self(Mutex::new(Session {
            peer: Client(peer),
            refs: HashMap::new(),
            handles: HashMap::new(),
            last: 0,
        }))
    }
    /// The VM and the jail admit an endpoint the same way: idle, and the
    /// bounded read protocol answers the root probe with an empty root. A
    /// closed or revoked service fails here, not at the first worker request.
    pub fn connect(peer: UnixStream) -> io::Result<Self> {
        require_idle(peer.as_raw_fd())?;
        let fs = Self::from_endpoint(peer);
        let ctx = Context {
            uid: 0,
            gid: 0,
            pid: 0,
        };
        if fs.getattr(ctx, ROOT, None)?.0.st_size != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid filtered root",
            ));
        }
        Ok(fs)
    }
    fn session(&self) -> io::Result<MutexGuard<'_, Session>> {
        self.0.lock().map_err(|_| err(libc::EIO))
    }
}

impl DynFileSystem for LiveViewFs {
    fn lookup(&self, _: Context, parent: u64, name: &CStr) -> io::Result<Entry> {
        if parent != ROOT {
            return Err(err(libc::ENOTDIR));
        }
        let mut s = self.session()?;
        let (node, size) = s.peer.lookup(name.to_bytes()).map_err(guest)?;
        let attr = attr(node, size)?;
        if s.refs.len() >= LIMIT && !s.refs.contains_key(&node) {
            return Err(err(libc::ENOSPC));
        }
        let count = s.refs.entry(node).or_default();
        *count = count.checked_add(1).ok_or_else(|| err(libc::EOVERFLOW))?;
        Ok(Entry {
            inode: node,
            generation: node,
            attr,
            attr_flags: 0,
            attr_timeout: ZERO,
            entry_timeout: ZERO,
        })
    }
    fn forget(&self, _: Context, node: u64, count: u64) {
        if let Ok(mut s) = self.session()
            && let Some(n) = s.refs.get_mut(&node)
        {
            *n = n.saturating_sub(count);
            if *n == 0 {
                s.refs.remove(&node);
            }
        }
    }
    fn getattr(&self, _: Context, node: u64, h: Option<u64>) -> io::Result<(stat64, Duration)> {
        let mut s = self.session()?;
        s.check(node, h)?;
        Ok((attr(node, s.peer.size(node).map_err(guest)?)?, ZERO))
    }
    fn open(
        &self,
        _: Context,
        node: u64,
        kill: bool,
        flags: u32,
    ) -> io::Result<(Option<u64>, OpenOptions)> {
        flags_ok(flags, false)?;
        if kill {
            return Err(err(libc::EROFS));
        }
        if node == ROOT {
            return Err(err(libc::EISDIR));
        }
        let mut s = self.session()?;
        s.check(node, None)?;
        s.peer.size(node).map_err(guest)?;
        Ok((Some(s.handle(node)?), OpenOptions::DIRECT_IO))
    }
    fn read(
        &self,
        _: Context,
        node: u64,
        h: u64,
        w: &mut dyn ZeroCopyWriter,
        size: u32,
        offset: u64,
        _: Option<u64>,
        _: u32,
    ) -> io::Result<usize> {
        if node == ROOT {
            return Err(err(libc::EISDIR));
        }
        let data = {
            let mut s = self.session()?;
            s.check(node, Some(h))?;
            s.peer.bytes(node, offset, size).map_err(guest)?
        };
        if data.is_empty() {
            return Ok(0);
        }
        // The locked writer requires a File. This anonymous, per-reply buffer
        // contains only returned bytes, never the host data or directory fd.
        // SAFETY: static NUL-terminated name, no variadic arguments.
        let fd = unsafe { libc::memfd_create(c"live-reply".as_ptr(), libc::MFD_CLOEXEC) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: memfd_create transferred this fresh descriptor to us.
        let mut file = unsafe { File::from_raw_fd(fd) };
        file.write_all(&data)?;
        w.write_from(&file, data.len(), 0)
    }
    fn release(
        &self,
        _: Context,
        node: u64,
        _: u32,
        h: u64,
        _: bool,
        _: bool,
        _: Option<u64>,
    ) -> io::Result<()> {
        if node == ROOT {
            return Err(err(libc::EBADF));
        }
        self.session()?.release(node, h)
    }
    fn opendir(&self, _: Context, node: u64, flags: u32) -> io::Result<(Option<u64>, OpenOptions)> {
        if node != ROOT {
            return Err(err(libc::ENOTDIR));
        }
        flags_ok(flags, true)?;
        let mut s = self.session()?;
        s.peer.size(ROOT).map_err(guest)?;
        Ok((Some(s.handle(ROOT)?), OpenOptions::empty()))
    }
    fn readdir_for_each(
        &self,
        _: Context,
        node: u64,
        h: u64,
        _: u32,
        offset: u64,
        add: &mut AddDirEntry<'_>,
    ) -> io::Result<()> {
        if node != ROOT {
            return Err(err(libc::ENOTDIR));
        }
        let entries = {
            let mut s = self.session()?;
            s.check(ROOT, Some(h))?;
            s.peer.entries().map_err(guest)?
        };
        for (ino, name) in entries {
            if ino > offset
                && add(DirEntry {
                    ino,
                    offset: ino,
                    type_: libc::DT_REG.into(),
                    name: &name,
                })? == 0
            {
                break;
            }
        }
        Ok(())
    }
    fn releasedir(&self, _: Context, node: u64, _: u32, h: u64) -> io::Result<()> {
        if node != ROOT {
            return Err(err(libc::ENOTDIR));
        }
        self.session()?.release(ROOT, h)
    }
    fn write(
        &self,
        _: Context,
        _: u64,
        _: u64,
        _: &mut dyn ZeroCopyReader,
        _: u32,
        _: u64,
        _: Option<u64>,
        _: bool,
        _: bool,
        _: u32,
    ) -> io::Result<usize> {
        Err(err(libc::EROFS))
    }
    fn access(&self, ctx: Context, node: u64, mask: u32) -> io::Result<()> {
        self.getattr(ctx, node, None)?;
        if mask & libc::W_OK as u32 != 0 {
            return Err(err(libc::EROFS));
        }
        let allowed = libc::R_OK | if node == ROOT { libc::X_OK } else { 0 };
        if mask & !(allowed as u32) != 0 {
            return Err(err(libc::EACCES));
        }
        Ok(())
    }
    /// The jail launcher checks the mount with fstatfs, so an error here
    /// fails its install.
    fn statfs(&self, _: Context, _: u64) -> io::Result<statvfs64> {
        Ok(synthetic_statfs())
    }
    fn destroy(&self) {
        if let Ok(mut s) = self.session() {
            let _ = s.peer.0.shutdown(Shutdown::Both);
            s.refs.clear();
            s.handles.clear();
        }
    }
}

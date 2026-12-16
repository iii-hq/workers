// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! `__folder-publisher`: this binary as the notes mount's FUSE server. fd 0 is
//! the private writer connection of `publish.rs`, fd 1 the device that
//! fusermount3 bound. The vendored virtio-fs server decodes the kernel's
//! requests (`iii_filesystem::fuse_dev`); this file only maps them to that
//! connection. No backing filenames, listener or mount discovery.
use super::data::MAX_SIZE;
use iii_filesystem::{
    AddDirEntry, Context, DirEntry, DynFileSystem, Entry, Extensions, OpenOptions, SetattrValid,
    ZeroCopyReader, ZeroCopyWriter, fuse_dev, stat64, statvfs64, synthetic_statfs,
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::{
    ffi::CStr,
    fs::File,
    io::{self, Read, Write},
    net::Shutdown,
    os::{
        fd::{AsRawFd, OwnedFd},
        unix::{
            fs::{FileTypeExt, MetadataExt},
            net::UnixStream,
        },
    },
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

#[cfg(test)]
pub(super) mod tests;

/// The hidden mode of this binary that serves the notes mount.
pub(crate) const MODE: &str = "__folder-publisher";
const LIMIT: Duration = Duration::from_secs(5);
/// The writer's own frame limit (`publish.rs`).
const FRAME: usize = 2 * MAX_SIZE + 512;
const ROOT: u64 = 1;
const ZERO: Duration = Duration::ZERO;

fn err(code: i32) -> io::Error {
    io::Error::from_raw_os_error(code)
}

/// Exit 0 only when the kernel ends the connection (ENODEV). The session
/// reads any exit as the publisher's end.
pub(crate) fn serve(endpoint: OwnedFd, device: OwnedFd) -> i32 {
    match run(endpoint, device) {
        Ok(()) => 0,
        Err(_) => 1,
    }
}

fn run(endpoint: OwnedFd, device: OwnedFd) -> io::Result<()> {
    // SAFETY: credential getters without arguments.
    let (uid, euid) = unsafe { (libc::getuid(), libc::geteuid()) };
    if uid != euid || euid == 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let device = File::from(device);
    let m = device.metadata()?;
    if !m.file_type().is_char_device() || m.rdev() != libc::makedev(10, 229) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let endpoint = File::from(endpoint);
    if !endpoint.metadata()?.file_type().is_socket() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let peer = UnixStream::from(OwnedFd::from(endpoint));
    peer.set_read_timeout(Some(LIMIT))?;
    peer.set_write_timeout(Some(LIMIT))?;
    let watch = peer.try_clone()?;
    (&peer).write_all(b"P")?;
    // HUP/ERR does not wait for another kernel request.
    thread::Builder::new()
        .name("iii-note-lifeline".into())
        .spawn(move || {
            hangup(&watch);
            std::process::exit(1);
        })?;
    fuse_dev::serve(&device, Arc::new(Notes::new(peer)))
}

/// Returns when the writer connection hangs up or fails.
fn hangup(peer: &UnixStream) {
    let mut fd = libc::pollfd {
        fd: peer.as_raw_fd(),
        events: libc::POLLRDHUP,
        revents: 0,
    };
    // SAFETY: one live pollfd; poll neither reads nor consumes data.
    while unsafe { libc::poll(&mut fd, 1, -1) } < 0
        && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted
    {}
}

/// The kernel's requests mapped to the writer connection, one at a time.
pub(super) struct Notes {
    rpc: Mutex<UnixStream>,
    uid: u32,
    gid: u32,
}

impl Notes {
    pub(super) fn new(rpc: UnixStream) -> Self {
        // SAFETY: credential getters without arguments.
        let (uid, gid) = unsafe { (libc::geteuid(), libc::getegid()) };
        Self {
            rpc: Mutex::new(rpc),
            uid,
            gid,
        }
    }
    fn call<T: DeserializeOwned>(&self, op: Value) -> io::Result<T> {
        let mut rpc = self.rpc.lock().map_err(|_| err(libc::EIO))?;
        let answer = exchange(&mut rpc, &op).and_then(|answer| reply(&answer));
        match answer {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(errno)) => Err(err(errno)),
            // Lost framing is terminal, not a retry: the lifeline ends this process.
            Err(_) => {
                let _ = rpc.shutdown(Shutdown::Both);
                Err(err(libc::EIO))
            }
        }
    }
    fn size(&self, node: u64) -> io::Result<u64> {
        self.call(json!({"op": "Size", "node": node}))
    }
    fn truncate(&self, node: u64, size: u64) -> io::Result<()> {
        self.call(json!({"op": "Truncate", "node": node, "size": size}))
    }
    fn sync(&self) -> io::Result<()> {
        self.call(json!({"op": "Sync"}))
    }
    fn attr(&self, node: u64, size: u64) -> stat64 {
        // SAFETY: stat64 consists of integer fields.
        let mut a: stat64 = unsafe { std::mem::zeroed() };
        a.st_ino = node;
        a.st_size = size as i64;
        (a.st_mode, a.st_nlink) = if node == ROOT {
            (libc::S_IFDIR | 0o770, 2)
        } else {
            (libc::S_IFREG | 0o660, 1)
        };
        a.st_uid = self.uid;
        a.st_gid = self.gid;
        a
    }
    fn entry(&self, node: u64, size: u64) -> Entry {
        Entry {
            inode: node,
            generation: 1,
            attr: self.attr(node, size),
            attr_flags: 0,
            attr_timeout: ZERO,
            entry_timeout: ZERO,
        }
    }
}

/// One request and its reply, framed as `publish.rs` reads them.
fn exchange(rpc: &mut UnixStream, op: &Value) -> io::Result<Value> {
    let body = serde_json::to_vec(op)?;
    let mut frame = (body.len() as u32).to_be_bytes().to_vec();
    frame.extend(body);
    rpc.write_all(&frame)?;
    let mut len = [0; 4];
    rpc.read_exact(&mut len)?;
    let len = u32::from_be_bytes(len) as usize;
    if !(1..=FRAME).contains(&len) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut answer = vec![0; len];
    rpc.read_exact(&mut answer)?;
    Ok(serde_json::from_slice(&answer)?)
}

/// `{"ok": value}` or `{"errno": n}`; any other shape is lost framing.
fn reply<T: DeserializeOwned>(answer: &Value) -> io::Result<Result<T, i32>> {
    let invalid = || io::Error::from(io::ErrorKind::InvalidData);
    let answer = answer.as_object().ok_or_else(invalid)?;
    if let Some(errno) = answer.get("errno") {
        return match errno.as_i64().and_then(|n| i32::try_from(n).ok()) {
            Some(n) if n > 0 => Ok(Err(n)),
            _ => Err(invalid()),
        };
    }
    let value = answer.get("ok").ok_or_else(invalid)?;
    Ok(Ok(T::deserialize(value).map_err(|_| invalid())?))
}

fn unhex(text: &str) -> io::Result<Vec<u8>> {
    hex::decode(text).map_err(|_| err(libc::EIO))
}

impl DynFileSystem for Notes {
    fn lookup(&self, _: Context, parent: u64, name: &CStr) -> io::Result<Entry> {
        if parent != ROOT {
            return Err(err(libc::ENOTDIR));
        }
        let (node, size): (u64, u64) =
            self.call(json!({"op": "Lookup", "name": hex::encode(name.to_bytes())}))?;
        Ok(self.entry(node, size))
    }
    fn getattr(&self, _: Context, node: u64, _: Option<u64>) -> io::Result<(stat64, Duration)> {
        Ok((self.attr(node, self.size(node)?), ZERO))
    }
    /// Only a size change. CTIME, KILL_SUIDGID and the handle flag are not
    /// stored attributes: notes have no times, owners or set-ID bits.
    fn setattr(
        &self,
        _: Context,
        node: u64,
        attr: stat64,
        _: Option<u64>,
        valid: SetattrValid,
    ) -> io::Result<(stat64, Duration)> {
        let stored = SetattrValid::MODE
            | SetattrValid::UID
            | SetattrValid::GID
            | SetattrValid::ATIME
            | SetattrValid::MTIME
            | SetattrValid::ATIME_NOW
            | SetattrValid::MTIME_NOW;
        if !valid.contains(SetattrValid::SIZE) || valid.intersects(stored) {
            return Err(err(libc::EOPNOTSUPP));
        }
        let size = u64::try_from(attr.st_size).map_err(|_| err(libc::EINVAL))?;
        self.truncate(node, size)?;
        Ok((self.attr(node, size), ZERO))
    }
    fn opendir(&self, _: Context, node: u64, _: u32) -> io::Result<(Option<u64>, OpenOptions)> {
        if node != ROOT {
            return Err(err(libc::ENOTDIR));
        }
        Ok((Some(ROOT), OpenOptions::empty()))
    }
    fn readdir_for_each(
        &self,
        _: Context,
        node: u64,
        _: u64,
        _: u32,
        offset: u64,
        add: &mut AddDirEntry<'_>,
    ) -> io::Result<()> {
        if node != ROOT {
            return Err(err(libc::ENOTDIR));
        }
        let entries: Vec<(u64, String)> = self.call(json!({"op": "List"}))?;
        for (ino, name) in entries {
            if ino <= offset {
                continue;
            }
            let name = unhex(&name)?;
            let entry = DirEntry {
                ino,
                offset: ino,
                type_: libc::DT_REG.into(),
                name: &name,
            };
            if add(entry)? == 0 {
                break;
            }
        }
        Ok(())
    }
    fn releasedir(&self, _: Context, _: u64, _: u32, _: u64) -> io::Result<()> {
        Ok(())
    }
    fn create(
        &self,
        _: Context,
        parent: u64,
        name: &CStr,
        mode: u32,
        _: bool,
        _: u32,
        _: u32,
        _: Extensions,
    ) -> io::Result<(Entry, Option<u64>, OpenOptions)> {
        if parent != ROOT || !matches!(mode & libc::S_IFMT, 0 | libc::S_IFREG) {
            return Err(err(libc::EACCES));
        }
        let node: u64 = self.call(json!({"op": "Create", "name": hex::encode(name.to_bytes())}))?;
        Ok((self.entry(node, 0), Some(node), OpenOptions::DIRECT_IO))
    }
    fn open(
        &self,
        _: Context,
        node: u64,
        _: bool,
        flags: u32,
    ) -> io::Result<(Option<u64>, OpenOptions)> {
        if node == ROOT {
            return Err(err(libc::EISDIR));
        }
        self.size(node)?;
        // ATOMIC_O_TRUNC is negotiated: the kernel sends O_TRUNC here.
        if flags & libc::O_TRUNC as u32 != 0 {
            self.truncate(node, 0)?;
        }
        Ok((Some(node), OpenOptions::DIRECT_IO))
    }
    fn read(
        &self,
        _: Context,
        _: u64,
        handle: u64,
        w: &mut dyn ZeroCopyWriter,
        size: u32,
        offset: u64,
        _: Option<u64>,
        _: u32,
    ) -> io::Result<usize> {
        let count = size.min(MAX_SIZE as u32);
        let data: String =
            self.call(json!({"op": "Read", "node": handle, "offset": offset, "count": count}))?;
        let data = unhex(&data)?;
        if data.len() > count as usize {
            return Err(err(libc::EIO));
        }
        let out = w.as_sequential_writer().ok_or_else(|| err(libc::EIO))?;
        out.write_all(&data)?;
        Ok(data.len())
    }
    fn write(
        &self,
        _: Context,
        _: u64,
        handle: u64,
        r: &mut dyn ZeroCopyReader,
        size: u32,
        offset: u64,
        _: Option<u64>,
        _: bool,
        _: bool,
        _: u32,
    ) -> io::Result<usize> {
        if size as usize > MAX_SIZE {
            return Err(err(libc::EFBIG));
        }
        let mut data = vec![0; size as usize];
        r.as_sequential_reader()
            .ok_or_else(|| err(libc::EIO))?
            .read_exact(&mut data)?;
        self.call::<()>(json!({
            "op": "Write", "node": handle, "offset": offset, "bytes": hex::encode(&data),
        }))?;
        Ok(data.len())
    }
    // Writes have already synced the store image before their replies.
    fn flush(&self, _: Context, _: u64, _: u64, _: u64) -> io::Result<()> {
        self.sync()
    }
    fn fsync(&self, _: Context, _: u64, _: bool, _: u64) -> io::Result<()> {
        self.sync()
    }
    fn release(
        &self,
        _: Context,
        _: u64,
        _: u32,
        _: u64,
        _: bool,
        _: bool,
        _: Option<u64>,
    ) -> io::Result<()> {
        Ok(())
    }
    fn statfs(&self, _: Context, _: u64) -> io::Result<statvfs64> {
        Ok(synthetic_statfs())
    }
}

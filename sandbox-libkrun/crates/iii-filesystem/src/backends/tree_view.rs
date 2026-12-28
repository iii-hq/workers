//! The one `folders` device of a sealed run (R7 rev 3): a FUSE client of the
//! folder proxy over one TreeFs stream (`crate::tree_proto`). FUSE inode =
//! proxy node; inode 1 = `TOP`, entry `"{j}"` = root of folder `j`. Entry
//! and attribute TTL 0; `AUTO_INVAL_DATA`; no `DIRECT_IO`, no writeback
//! cache; at most `tree_proto::MAX_DATA` per READ or WRITE. SYMLINK, LINK
//! and MKNOD give `EPERM`; xattr ops `ENOTSUP`. The proxy enforces every
//! rule; this view only translates.
//!
//! ```text
//! FUSE thread --request id--> writer lock --> stream --> proxy
//!      ^                                                  |
//!      +---- channel of id <-- reader thread <-- reply ---+
//! ```
//!
//! Many requests are in flight; one on a view marked
//! `one_request_at_a_time` (the jail's). When the stream ends, every
//! waiting and later request fails with EIO. Callers and the reader use
//! the one stream descriptor (no clone): a confinement can name it. On its
//! own fault (a send error, an undecodable reply, a reply to no request)
//! the view sends `ABORT` (best effort) and shuts its write side only. A
//! frame cut part way gets its real rest first, so the proxy reads `ABORT`
//! as a frame. The reader never blocks on that write (poll), except where
//! a filter refuses poll: then it blocks, safe with one request in flight
//! (`one_request_at_a_time`). The reader reads on and drops every reply
//! until the proxy ends the stream: no reply write of the proxy fails
//! before it reads the `ABORT`, so the proxy never takes the end for an
//! orderly close.
//!
//! macOS (R8): the guest speaks Linux values, the proxy and this host
//! macOS ones. OPEN and CREATE flags go to host values before the mask
//! (`translate_open_flags`); every error, the proxy's and this view's, goes
//! to its Linux errno (`linux_errno`) as the FUSE reply. RENAME flags and
//! file modes are the same numbers on both.
use crate::tree_proto::{self, Attr, RawReply, Reply, Request, TOP, VERSION};
use crate::{
    AddDirEntry, Context, DirEntry, DynFileSystem, Entry, Extensions, FsOptions, GetxattrReply,
    ListxattrReply, OpenOptions, SetattrValid, ZeroCopyReader, ZeroCopyWriter, stat64, statvfs64,
};
use std::{
    collections::HashMap,
    ffi::CStr,
    fs::File,
    io,
    io::{Read, Write},
    net::Shutdown,
    os::{fd::AsRawFd, unix::fs::FileExt, unix::net::UnixStream},
    sync::{
        Arc, Mutex, MutexGuard, TryLockError,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{SyncSender, sync_channel},
    },
    thread::JoinHandle,
    time::Duration,
};

const ZERO: Duration = Duration::ZERO;
/// Host values: OPEN and CREATE flags are host values after `host_flags`.
const OPEN_FLAGS: u32 = (libc::O_ACCMODE | libc::O_APPEND | libc::O_TRUNC) as u32;
const CREATE_FLAGS: u32 = OPEN_FLAGS | libc::O_EXCL as u32;
/// The smallest page the proxy accepts: one entry with a 255-byte name.
const MIN_PAGE: u32 = 18 + tree_proto::MAX_NAME as u32;

/// The FUSE error for the host errno `code` (macOS: its Linux value).
fn err(code: i32) -> io::Error {
    io::Error::from_raw_os_error(linux_errno(code))
}

/// The Linux errno of the host errno `code`, as a FUSE reply carries it.
/// Linux: `code`. macOS: the shared map; `ENOTSUP` is Linux `EOPNOTSUPP`
/// (one value there); an errno with no Linux twin is `EIO`.
#[cfg(target_os = "linux")]
pub fn linux_errno(code: i32) -> i32 {
    code
}

#[cfg(target_os = "macos")]
pub fn linux_errno(code: i32) -> i32 {
    use crate::backends::shared::platform;
    if code == libc::ENOTSUP {
        return platform::eopnotsupp().raw_os_error().unwrap_or(95);
    }
    platform::linux_error(io::Error::from_raw_os_error(code))
        .raw_os_error()
        .unwrap_or(5)
}

/// A host `io::Error` as a FUSE error (`EIO` when it has no errno).
fn linux(e: io::Error) -> io::Error {
    err(e.raw_os_error().unwrap_or(libc::EIO))
}

/// OPEN and CREATE flags from the guest (Linux values) as host values.
#[cfg(target_os = "linux")]
fn host_flags(flags: u32) -> u32 {
    flags
}

#[cfg(target_os = "macos")]
fn host_flags(flags: u32) -> u32 {
    crate::backends::passthroughfs::inode::translate_open_flags(flags as i32) as u32
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Default)]
struct Waiting {
    replies: HashMap<u64, SyncSender<RawReply>>,
    closed: bool,
}

/// The frame on the stream now. A send that fails or panics part way
/// keeps its unsent tail here: the `ABORT` that follows goes after the
/// real rest of that frame, so the proxy never reads it as frame bytes.
#[derive(Default)]
struct Frame {
    bytes: Vec<u8>,
    sent: usize,
}

impl Frame {
    fn unsent(&self) -> &[u8] {
        &self.bytes[self.sent..]
    }

    /// Write the unsent bytes (blocking).
    fn flush(&mut self, mut stream: &UnixStream) -> io::Result<()> {
        while self.sent < self.bytes.len() {
            match stream.write(&self.bytes[self.sent..]) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(n) => self.sent += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        self.bytes.clear();
        self.sent = 0;
        Ok(())
    }
}

/// `ABORT`'s bytes.
fn abort_frame() -> Vec<u8> {
    let mut bytes = Vec::new();
    tree_proto::write_request(&mut bytes, 0, &Request::Abort).expect("ABORT encodes");
    bytes
}

/// Bytes per write in the reader's `ABORT`. After poll says the stream
/// takes writes (at most a quarter of its send buffer in use), one write
/// of this many goes in one buffer and never blocks (the smallest send
/// buffer takes about 2.2 KiB in one buffer).
const NO_WAIT: usize = 2048;

struct Shared {
    stream: UnixStream,
    /// One frame at a time on the stream.
    write: Mutex<Frame>,
    /// An `ABORT` the reader left for the holder of `write`. Lock order:
    /// a blocking lock takes `write` before `abort`; the reader holds
    /// `abort` and only tries `write`.
    abort: Mutex<bool>,
    waiting: Mutex<Waiting>,
    next: AtomicU64,
    /// At most one request waits for a reply (`one_request_at_a_time`).
    serial: AtomicBool,
}

/// `write`, held for one frame. Its drop (also on a panic) sends the
/// `ABORT` the reader left, then lets `write` go while it still holds
/// `abort`: the reader's try never falls between that check and the
/// release.
struct Held<'a> {
    shared: &'a Shared,
    frame: Option<MutexGuard<'a, Frame>>,
}

impl Held<'_> {
    fn frame(&mut self) -> &mut Frame {
        self.frame.as_mut().expect("held until drop")
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        let mut pending = lock(&self.shared.abort);
        if std::mem::take(&mut *pending) {
            let shared = self.shared;
            shared.abort(self.frame());
        }
        drop(self.frame.take());
        drop(pending);
    }
}

impl Shared {
    /// Fail every waiting request and refuse new ones. `false` if already
    /// closed.
    fn fail_all(&self) -> bool {
        let mut w = lock(&self.waiting);
        let open = !w.closed;
        w.closed = true;
        w.replies.clear();
        open
    }

    /// The orderly close (the view goes away, or the proxy ended the stream).
    fn close(&self) {
        self.fail_all();
        let _ = self.stream.shutdown(Shutdown::Both);
        // macOS: once the read side is shut (the proxy's EOF), SHUT_RDWR
        // fails (ENOTCONN) and shuts nothing; SHUT_WR alone still works.
        #[cfg(target_os = "macos")]
        let _ = self.stream.shutdown(Shutdown::Write);
    }

    /// The real tail of a cut frame, then `ABORT`, then the end of the
    /// write side (best effort). The caller holds `write`. It blocks: never
    /// on the reader's thread. If the tail cannot be written the stream is
    /// lost, and no `ABORT` follows (the proxy would read it as frame
    /// bytes).
    fn abort(&self, frame: &mut Frame) {
        if frame.flush(&self.stream).is_ok() {
            frame.bytes = abort_frame();
            let _ = frame.flush(&self.stream);
        }
        let _ = self.stream.shutdown(Shutdown::Write);
    }

    /// The reader's `abort`. The proxy may wait for this reader to take a
    /// reply before it reads on, so it never blocks on a write: `NO_WAIT`
    /// bytes at a time when poll says the stream takes them, and the
    /// replies in between are dropped. Where poll is refused (the jail's
    /// folder filter), the blocking `abort`: that view has one request in
    /// flight (`one_request_at_a_time`), so the proxy never waits for this
    /// reader.
    fn abort_reading(&self, frame: &mut Frame) {
        frame.bytes.extend_from_slice(&abort_frame());
        let mut scratch = [0; 4096];
        while !frame.unsent().is_empty() {
            let mut p = libc::pollfd {
                fd: self.stream.as_raw_fd(),
                events: libc::POLLIN | libc::POLLOUT,
                revents: 0,
            };
            // SAFETY: one valid pollfd.
            if unsafe { libc::poll(&mut p, 1, -1) } < 0 {
                if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                let _ = frame.flush(&self.stream);
                break;
            }
            if p.revents & libc::POLLOUT != 0 {
                let end = frame.bytes.len().min(frame.sent + NO_WAIT);
                match (&self.stream).write(&frame.bytes[frame.sent..end]) {
                    Ok(0) => break,
                    Ok(n) => frame.sent += n,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            } else {
                match (&self.stream).read(&mut scratch) {
                    Ok(0) => break,
                    Ok(_) => {}
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
        }
        frame.bytes.clear();
        frame.sent = 0;
        let _ = self.stream.shutdown(Shutdown::Write);
    }

    /// The view's own fault on a caller's thread. The reader reads on, so
    /// a caller that holds `write` mid-frame finishes.
    fn fault(&self) {
        if self.fail_all() {
            self.abort(&mut lock(&self.write));
        }
    }

    /// The view's own fault on the reader's thread: it never waits for
    /// `write` (its holder may wait for this reader); the holder sends the
    /// `ABORT` after its frame. Then it drops every reply until the end.
    fn fault_reading(&self) {
        if self.fail_all() {
            let mut pending = lock(&self.abort);
            match self.write.try_lock() {
                Ok(mut frame) => self.abort_reading(&mut frame),
                Err(TryLockError::Poisoned(e)) => self.abort_reading(&mut e.into_inner()),
                Err(TryLockError::WouldBlock) => *pending = true,
            }
        }
        let mut scratch = [0; 4096];
        loop {
            match (&self.stream).read(&mut scratch) {
                Ok(0) => break,
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        self.close();
    }

    fn send(&self, id: u64, req: &Request) -> io::Result<()> {
        let mut bytes = Vec::new();
        tree_proto::write_request(&mut bytes, id, req).map_err(|_| err(libc::EIO))?;
        let mut held = Held {
            shared: self,
            frame: Some(lock(&self.write)),
        };
        let frame = held.frame();
        // A tail a panic left: the rest of a whole frame, so it goes first.
        let sent = frame.flush(&self.stream).and_then(|()| {
            frame.bytes = bytes;
            frame.flush(&self.stream)
        });
        sent.map_err(|_| err(libc::EIO))
    }

    fn call(&self, req: &Request) -> io::Result<Reply> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = sync_channel(1);
        {
            let mut w = lock(&self.waiting);
            if w.closed {
                return Err(err(libc::EIO));
            }
            if self.serial.load(Ordering::Relaxed) && !w.replies.is_empty() {
                // More than one caller: fail closed, before the blocking
                // `ABORT` could wait for a proxy that waits for this view.
                drop(w);
                self.fault();
                return Err(err(libc::EIO));
            }
            w.replies.insert(id, tx);
        }
        if let Err(e) = self.send(id, req) {
            // A partial frame leaves the stream unusable.
            self.fault();
            return Err(e);
        }
        match rx.recv() {
            Ok(Ok(body)) => Reply::decode(req.op(), &body).map_err(|_| {
                self.fault();
                err(libc::EIO)
            }),
            Ok(Err(errno)) => Err(err(errno)),
            Err(_) => Err(err(libc::EIO)),
        }
    }

    fn read_replies(&self) {
        loop {
            let (id, raw) = match tree_proto::read_reply(&mut &self.stream) {
                Ok(Some(frame)) => frame,
                // The proxy ended the stream, or this view closed it.
                Ok(None) => return self.close(),
                Err(e) if e.kind() == io::ErrorKind::InvalidData => return self.fault_reading(),
                Err(_) => return self.close(),
            };
            let tx = {
                let mut w = lock(&self.waiting);
                if w.closed {
                    // After a caller's fault: drop it, read on to the end.
                    continue;
                }
                w.replies.remove(&id)
            };
            match tx {
                Some(tx) => {
                    let _ = tx.send(raw);
                }
                // A reply to no request: the stream is not the proxy's.
                None => return self.fault_reading(),
            }
        }
    }
}

pub struct TreeViewFs {
    shared: Arc<Shared>,
    reader: Option<JoinHandle<()>>,
    folders: u64,
    /// The uid and gid every object reports: the boundary's worker, never
    /// the host's owner.
    owner: (u32, u32),
}

impl TreeViewFs {
    /// Sends `HELLO` and checks the reply before it returns.
    pub fn new(stream: UnixStream) -> io::Result<Self> {
        let shared = Arc::new(Shared {
            stream,
            write: Mutex::default(),
            abort: Mutex::new(false),
            waiting: Mutex::default(),
            next: AtomicU64::new(1),
            serial: AtomicBool::new(false),
        });
        let thread = {
            let shared = shared.clone();
            std::thread::Builder::new()
                .name("tree-view".into())
                .spawn(move || shared.read_replies())?
        };
        let mut view = TreeViewFs {
            shared,
            reader: Some(thread),
            folders: 0,
            owner: (0, 0),
        };
        match view.shared.call(&Request::Hello { version: VERSION }) {
            Ok(Reply::Hello { folders }) => view.folders = folders,
            Ok(_) => return Err(io::Error::other("folder proxy: wrong HELLO reply")),
            Err(e) => {
                return Err(io::Error::new(
                    e.kind(),
                    format!("folder proxy: HELLO failed: {e}"),
                ));
            }
        }
        Ok(view)
    }

    /// Every object reports `uid` and `gid` as its owner (default 0). A
    /// guest kernel that checks modes (virtiofs forces `default_permissions`)
    /// then applies the owner bits to the worker with these ids.
    pub fn owned_by(mut self, uid: u32, gid: u32) -> Self {
        self.owner = (uid, gid);
        self
    }

    /// For a view whose filter refuses poll (the jail's folders view): the
    /// reader's `ABORT` then blocks, safe only while one request waits for
    /// a reply (one FUSE thread). A second request in flight ends the view
    /// (EIO, `ABORT`): more FUSE threads need poll in that filter first.
    pub fn one_request_at_a_time(self) -> Self {
        self.shared.serial.store(true, Ordering::Relaxed);
        self
    }

    /// The folder count from `HELLO`.
    pub fn folders(&self) -> u64 {
        self.folders
    }

    fn call(&self, req: Request) -> io::Result<Reply> {
        self.shared.call(&req)
    }
}

impl Drop for TreeViewFs {
    fn drop(&mut self) {
        self.shared.close();
        if let Some(thread) = self.reader.take() {
            let _ = thread.join();
        }
    }
}

fn wrong() -> io::Error {
    err(libc::EIO)
}

/// The kernel passes names up to 1024 bytes; TreeFs carries 255. A longer
/// name fails here, before it reaches the stream.
fn name(name: &CStr) -> io::Result<Vec<u8>> {
    let name = name.to_bytes();
    if name.len() > tree_proto::MAX_NAME {
        return Err(err(libc::ENAMETOOLONG));
    }
    Ok(name.to_vec())
}

fn stat(a: &Attr, (uid, gid): (u32, u32)) -> io::Result<stat64> {
    // SAFETY: stat64 is plain integers.
    let mut s: stat64 = unsafe { std::mem::zeroed() };
    s.st_ino = a.node;
    s.st_uid = uid;
    s.st_gid = gid;
    s.st_mode = a.mode as _;
    // macOS `nlink_t` is u16: saturate, never wrap (u32 on aarch64 Linux,
    // u64 on x86_64 Linux).
    #[allow(clippy::unnecessary_fallible_conversions, clippy::useless_conversion)]
    let nlink = a.nlink.try_into().unwrap_or(!0);
    s.st_nlink = nlink;
    s.st_size = a.size.try_into().map_err(|_| err(libc::EOVERFLOW))?;
    s.st_blocks = a.blocks.try_into().map_err(|_| err(libc::EOVERFLOW))?;
    s.st_blksize = a.blksize as _;
    s.st_atime = a.atime.sec as _;
    s.st_atime_nsec = a.atime.nsec as _;
    s.st_mtime = a.mtime.sec as _;
    s.st_mtime_nsec = a.mtime.nsec as _;
    s.st_ctime = a.ctime.sec as _;
    s.st_ctime_nsec = a.ctime.nsec as _;
    Ok(s)
}

fn entry(a: &Attr, owner: (u32, u32)) -> io::Result<Entry> {
    Ok(Entry {
        inode: a.node,
        generation: 0,
        attr: stat(a, owner)?,
        attr_flags: 0,
        attr_timeout: ZERO,
        entry_timeout: ZERO,
    })
}

fn time(sec: i64, nsec: i64) -> tree_proto::Time {
    tree_proto::Time {
        sec,
        nsec: nsec.clamp(0, 999_999_999) as u32,
    }
}

/// The `size` bytes of a WRITE request.
fn take(r: &mut dyn ZeroCopyReader, size: usize) -> io::Result<Vec<u8>> {
    let mut data = vec![0; size];
    if let Some(r) = r.as_sequential_reader() {
        r.read_exact(&mut data).map_err(linux)?;
        return Ok(data);
    }
    let file = memfd()?;
    let mut done = 0;
    while done < size {
        match r.read_to(&file, size - done, done as u64)? {
            0 => return Err(io::ErrorKind::UnexpectedEof.into()),
            n => done += n,
        }
    }
    file.read_exact_at(&mut data, 0)?;
    Ok(data)
}

/// Put `data` in a READ reply.
fn give(w: &mut dyn ZeroCopyWriter, data: &[u8]) -> io::Result<usize> {
    if data.is_empty() {
        return Ok(0);
    }
    if let Some(w) = w.as_sequential_writer() {
        w.write_all(data).map_err(linux)?;
        return Ok(data.len());
    }
    let file = memfd()?;
    file.write_all_at(data, 0)?;
    w.write_from(&file, data.len(), 0)
}

/// The bounce file of `take` and `give`. Unused with the vendored server
/// (its reader and writer are sequential). macOS has no `memfd_create`:
/// `EIO` there, fail closed.
#[cfg(target_os = "macos")]
fn memfd() -> io::Result<File> {
    Err(err(libc::EIO))
}

#[cfg(target_os = "linux")]
fn memfd() -> io::Result<File> {
    use std::os::fd::FromRawFd;
    // SAFETY: static NUL-terminated name; the new fd is ours.
    let fd = unsafe { libc::memfd_create(c"tree-view".as_ptr(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: memfd_create gave us this fresh descriptor.
    Ok(unsafe { File::from_raw_fd(fd) })
}

impl DynFileSystem for TreeViewFs {
    fn init(&self, _: FsOptions) -> io::Result<FsOptions> {
        Ok(FsOptions::AUTO_INVAL_DATA)
    }

    fn destroy(&self) {}

    fn lookup(&self, _: Context, parent: u64, n: &CStr) -> io::Result<Entry> {
        match self.call(Request::Lookup {
            parent,
            name: name(n)?,
        })? {
            Reply::Entry(a) => entry(&a, self.owner),
            _ => Err(wrong()),
        }
    }

    fn forget(&self, _: Context, node: u64, count: u64) {
        if node == TOP {
            return;
        }
        let id = self.shared.next.fetch_add(1, Ordering::Relaxed);
        if self
            .shared
            .send(id, &Request::Forget { node, count })
            .is_err()
        {
            self.shared.fault();
        }
    }

    fn getattr(&self, _: Context, node: u64, _: Option<u64>) -> io::Result<(stat64, Duration)> {
        match self.call(Request::Getattr { node })? {
            Reply::Attr(a) => Ok((stat(&a, self.owner)?, ZERO)),
            _ => Err(wrong()),
        }
    }

    fn setattr(
        &self,
        ctx: Context,
        node: u64,
        attr: stat64,
        _: Option<u64>,
        valid: SetattrValid,
    ) -> io::Result<(stat64, Duration)> {
        use tree_proto::set;
        // No owner change reaches the host: a chown to the reported owner
        // changes nothing, any other is EPERM.
        if valid.contains(SetattrValid::UID) && attr.st_uid != self.owner.0
            || valid.contains(SetattrValid::GID) && attr.st_gid != self.owner.1
        {
            return Err(err(libc::EPERM));
        }
        let mut bits = 0;
        for (fuse, ours) in [
            (SetattrValid::MODE, set::MODE),
            (SetattrValid::SIZE, set::SIZE),
            (SetattrValid::ATIME, set::ATIME),
            (SetattrValid::MTIME, set::MTIME),
            (SetattrValid::ATIME_NOW, set::ATIME_NOW),
            (SetattrValid::MTIME_NOW, set::MTIME_NOW),
        ] {
            if valid.contains(fuse) {
                bits |= ours;
            }
        }
        if bits == 0 {
            return self.getattr(ctx, node, None);
        }
        // `mode_t` is u16 on macOS.
        #[allow(clippy::unnecessary_cast)]
        let mode = attr.st_mode as u32 & 0o7777;
        let req = Request::Setattr {
            node,
            valid: bits,
            mode,
            size: if bits & set::SIZE != 0 {
                attr.st_size.try_into().map_err(|_| err(libc::EINVAL))?
            } else {
                0
            },
            atime: time(attr.st_atime, attr.st_atime_nsec),
            mtime: time(attr.st_mtime, attr.st_mtime_nsec),
        };
        match self.call(req)? {
            Reply::Attr(a) => Ok((stat(&a, self.owner)?, ZERO)),
            _ => Err(wrong()),
        }
    }

    fn readlink(&self, _: Context, _: u64) -> io::Result<Vec<u8>> {
        // The proxy shows no symlink.
        Err(err(libc::EINVAL))
    }

    fn symlink(&self, _: Context, _: &CStr, _: u64, _: &CStr, _: Extensions) -> io::Result<Entry> {
        Err(err(libc::EPERM))
    }

    fn mknod(
        &self,
        _: Context,
        _: u64,
        _: &CStr,
        _: u32,
        _: u32,
        _: u32,
        _: Extensions,
    ) -> io::Result<Entry> {
        Err(err(libc::EPERM))
    }

    fn mkdir(
        &self,
        _: Context,
        parent: u64,
        n: &CStr,
        mode: u32,
        umask: u32,
        _: Extensions,
    ) -> io::Result<Entry> {
        match self.call(Request::Mkdir {
            parent,
            mode: mode & !umask & 0o7777,
            name: name(n)?,
        })? {
            Reply::Entry(a) => entry(&a, self.owner),
            _ => Err(wrong()),
        }
    }

    fn unlink(&self, _: Context, parent: u64, n: &CStr) -> io::Result<()> {
        match self.call(Request::Unlink {
            parent,
            name: name(n)?,
        })? {
            Reply::Empty => Ok(()),
            _ => Err(wrong()),
        }
    }

    fn rmdir(&self, _: Context, parent: u64, n: &CStr) -> io::Result<()> {
        match self.call(Request::Rmdir {
            parent,
            name: name(n)?,
        })? {
            Reply::Empty => Ok(()),
            _ => Err(wrong()),
        }
    }

    fn rename(
        &self,
        _: Context,
        old_parent: u64,
        old: &CStr,
        new_parent: u64,
        new: &CStr,
        flags: u32,
    ) -> io::Result<()> {
        if flags & !(tree_proto::RENAME_NOREPLACE | tree_proto::RENAME_EXCHANGE) != 0 {
            return Err(err(libc::EINVAL));
        }
        match self.call(Request::Rename {
            old_parent,
            new_parent,
            flags,
            old_name: name(old)?,
            new_name: name(new)?,
        })? {
            Reply::Empty => Ok(()),
            _ => Err(wrong()),
        }
    }

    fn link(&self, _: Context, _: u64, _: u64, _: &CStr) -> io::Result<Entry> {
        Err(err(libc::EPERM))
    }

    fn open(
        &self,
        _: Context,
        node: u64,
        _: bool,
        flags: u32,
    ) -> io::Result<(Option<u64>, OpenOptions)> {
        match self.call(Request::Open {
            node,
            flags: host_flags(flags) & OPEN_FLAGS,
        })? {
            Reply::Handle(h) => Ok((Some(h), OpenOptions::empty())),
            _ => Err(wrong()),
        }
    }

    fn create(
        &self,
        _: Context,
        parent: u64,
        n: &CStr,
        mode: u32,
        _: bool,
        flags: u32,
        umask: u32,
        _: Extensions,
    ) -> io::Result<(Entry, Option<u64>, OpenOptions)> {
        match self.call(Request::Create {
            parent,
            mode: mode & !umask & 0o7777,
            flags: host_flags(flags) & CREATE_FLAGS,
            name: name(n)?,
        })? {
            Reply::Created(a, h) => Ok((entry(&a, self.owner)?, Some(h), OpenOptions::empty())),
            _ => Err(wrong()),
        }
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
        let size = size.min(tree_proto::MAX_DATA as u32);
        match self.call(Request::Read {
            handle,
            offset,
            size,
        })? {
            Reply::Data(data) if data.len() <= size as usize => give(w, &data),
            _ => Err(wrong()),
        }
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
        if size as usize > tree_proto::MAX_DATA {
            return Err(err(libc::EINVAL));
        }
        let data = take(r, size as usize)?;
        match self.call(Request::Write {
            handle,
            offset,
            data,
        })? {
            Reply::Written(n) if n <= size => Ok(n as usize),
            _ => Err(wrong()),
        }
    }

    fn flush(&self, _: Context, _: u64, _: u64, _: u64) -> io::Result<()> {
        // Write-through: nothing waits here.
        Ok(())
    }

    fn fsync(&self, _: Context, _: u64, datasync: bool, handle: u64) -> io::Result<()> {
        match self.call(Request::Fsync { handle, datasync })? {
            Reply::Empty => Ok(()),
            _ => Err(wrong()),
        }
    }

    fn fallocate(&self, _: Context, _: u64, _: u64, _: u32, _: u64, _: u64) -> io::Result<()> {
        Err(err(libc::EOPNOTSUPP))
    }

    fn release(
        &self,
        _: Context,
        _: u64,
        _: u32,
        handle: u64,
        _: bool,
        _: bool,
        _: Option<u64>,
    ) -> io::Result<()> {
        match self.call(Request::Release { handle })? {
            Reply::Empty => Ok(()),
            _ => Err(wrong()),
        }
    }

    fn statfs(&self, _: Context, node: u64) -> io::Result<statvfs64> {
        let Reply::Statfs(s) = self.call(Request::Statfs { node })? else {
            return Err(wrong());
        };
        // SAFETY: statvfs64 is plain integers.
        let mut out: statvfs64 = unsafe { std::mem::zeroed() };
        out.f_bsize = s.bsize as _;
        out.f_frsize = s.frsize as _;
        out.f_blocks = s.blocks as _;
        out.f_bfree = s.bfree as _;
        out.f_bavail = s.bavail as _;
        out.f_files = s.files as _;
        out.f_ffree = s.ffree as _;
        out.f_favail = s.ffree as _;
        out.f_namemax = s.namelen as _;
        Ok(out)
    }

    fn setxattr(&self, _: Context, _: u64, _: &CStr, _: &[u8], _: u32) -> io::Result<()> {
        Err(err(libc::ENOTSUP))
    }

    fn getxattr(&self, _: Context, _: u64, _: &CStr, _: u32) -> io::Result<GetxattrReply> {
        Err(err(libc::ENOTSUP))
    }

    fn listxattr(&self, _: Context, _: u64, _: u32) -> io::Result<ListxattrReply> {
        Err(err(libc::ENOTSUP))
    }

    fn removexattr(&self, _: Context, _: u64, _: &CStr) -> io::Result<()> {
        Err(err(libc::ENOTSUP))
    }

    fn opendir(&self, _: Context, node: u64, _: u32) -> io::Result<(Option<u64>, OpenOptions)> {
        match self.call(Request::Opendir { node })? {
            Reply::Handle(h) => Ok((Some(h), OpenOptions::empty())),
            _ => Err(wrong()),
        }
    }

    fn readdir_for_each(
        &self,
        _: Context,
        _: u64,
        handle: u64,
        size: u32,
        offset: u64,
        add: &mut AddDirEntry<'_>,
    ) -> io::Result<()> {
        let max = size.clamp(MIN_PAGE, tree_proto::MAX_DIR_PAGE as u32);
        let Reply::Dir(entries) = self.call(Request::Readdir {
            handle,
            cookie: offset,
            max,
        })?
        else {
            return Err(wrong());
        };
        for e in &entries {
            let added = add(DirEntry {
                ino: e.ino,
                offset: e.next,
                type_: e.kind as u32,
                name: &e.name,
            })?;
            // A full buffer: the next READDIR starts at the last added cookie.
            if added == 0 {
                break;
            }
        }
        Ok(())
    }

    fn fsyncdir(&self, _: Context, _: u64, _: bool, _: u64) -> io::Result<()> {
        Ok(())
    }

    fn releasedir(&self, _: Context, _: u64, _: u32, handle: u64) -> io::Result<()> {
        match self.call(Request::Releasedir { handle })? {
            Reply::Empty => Ok(()),
            _ => Err(wrong()),
        }
    }
}

#[cfg(test)]
mod tests;

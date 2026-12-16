use super::*;
use crate::{Context, Entry, FlatRead, LiveViewFs, OpenOptions, SetattrValid, stat64};
use msb_krun_devices::virtio::fs::fuse::{
    AttrOut, CreateIn, Dirent, EntryOut, ForgetIn, GetattrIn, InHeader, InitInCompat, InitOut,
    Kstatfs, Opcode, OpenIn, OpenOut, OutHeader, ReadIn, ReleaseIn, SetattrIn, WriteIn, WriteOut,
};
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    ffi::CStr,
    os::{fd::FromRawFd, unix::net::UnixStream},
    sync::Mutex,
    thread,
    time::Duration,
};
use vm_memory::ByteValued;

/// The kernel side of a SOCK_SEQPACKET pair: one message per request or reply.
struct Kernel {
    dev: File,
    unique: u64,
}
impl Kernel {
    fn send(&mut self, opcode: Opcode, nodeid: u64, body: &[u8]) -> u64 {
        self.unique += 1;
        let header = InHeader {
            len: (IN_HEADER + body.len()) as u32,
            opcode: opcode as u32,
            unique: self.unique,
            nodeid,
            uid: 1000,
            gid: 1000,
            pid: 1,
            padding: 0,
        };
        let message = [header.as_slice(), body].concat();
        assert_eq!((&self.dev).write(&message).unwrap(), message.len());
        self.unique
    }
    fn reply(&mut self, unique: u64) -> (i32, Vec<u8>) {
        let mut buf = vec![0; BUFFER];
        let n = (&self.dev).read(&mut buf).unwrap();
        let header = *OutHeader::from_slice(&buf[..OUT_HEADER]).unwrap();
        assert_eq!((header.len as usize, header.unique), (n, unique));
        (header.error, buf[OUT_HEADER..n].to_vec())
    }
    fn call(&mut self, opcode: Opcode, nodeid: u64, body: &[u8]) -> (i32, Vec<u8>) {
        let unique = self.send(opcode, nodeid, body);
        self.reply(unique)
    }
    fn ok<T: ByteValued>(&mut self, opcode: Opcode, nodeid: u64, body: &[u8]) -> T {
        let (error, payload) = self.call(opcode, nodeid, body);
        assert_eq!(error, 0, "{opcode:?}");
        *T::from_slice(&payload[..std::mem::size_of::<T>()]).unwrap()
    }
    fn init(&mut self) -> InitOut {
        let body = InitInCompat {
            major: 7,
            minor: 39,
            max_readahead: 128 * 1024,
            flags: 0,
        };
        self.ok(Opcode::Init, 0, body.as_slice())
    }
}

fn device_pair() -> (Kernel, File) {
    let mut fds = [0; 2];
    // SAFETY: fresh descriptors written into a two-element array.
    let rc = unsafe {
        libc::socketpair(
            libc::AF_UNIX,
            libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC,
            0,
            fds.as_mut_ptr(),
        )
    };
    assert_eq!(rc, 0);
    // SAFETY: socketpair transferred both descriptors to us.
    let (kernel, device) = unsafe { (File::from_raw_fd(fds[0]), File::from_raw_fd(fds[1])) };
    (
        Kernel {
            dev: kernel,
            unique: 0,
        },
        device,
    )
}

fn serving(fs: Arc<dyn DynFileSystem>) -> (Kernel, thread::JoinHandle<io::Result<()>>) {
    let (kernel, device) = device_pair();
    (kernel, thread::spawn(move || serve(&device, fs)))
}

struct Notes;
impl FlatRead for Notes {
    fn list(&mut self) -> io::Result<Vec<(u64, Vec<u8>)>> {
        Ok(vec![(3, b"second".to_vec())])
    }
    fn lookup(&mut self, name: &[u8]) -> io::Result<(u64, u64)> {
        match name {
            b"second" => Ok((3, 5)),
            _ => Err(io::ErrorKind::NotFound.into()),
        }
    }
    fn size(&mut self, node: u64) -> io::Result<u64> {
        match node {
            1 => Ok(0),
            3 => Ok(5),
            _ => Err(io::ErrorKind::NotFound.into()),
        }
    }
    fn bytes(&mut self, node: u64, off: u64, count: u32) -> io::Result<Vec<u8>> {
        assert_eq!(node, 3);
        let data = b"hello";
        let start = (off as usize).min(data.len());
        Ok(data[start..][..(count as usize).min(data.len() - start)].to_vec())
    }
}

fn name(s: &CStr) -> &[u8] {
    s.to_bytes_with_nul()
}

#[test]
fn the_live_view_answers_a_kernel_through_the_device_loop() {
    let (host, peer) = UnixStream::pair().unwrap();
    let issuer = thread::spawn(move || crate::serve_flat_read(host, Notes));
    let fs = LiveViewFs::connect(peer).unwrap();
    let (mut kernel, server) = serving(Arc::new(fs));

    let init = kernel.init();
    assert_eq!((init.major, init.minor), (7, 27));
    assert_eq!(init.max_write, 1 << 20);

    let entry: EntryOut = kernel.ok(Opcode::Lookup, 1, name(c"second"));
    assert_eq!((entry.nodeid, entry.attr.size), (3, 5));
    assert_eq!(entry.attr.mode, libc::S_IFREG | 0o444);
    assert_eq!((entry.entry_valid, entry.attr_valid), (0, 0));
    // A reserved or absent name is not asked for and not found.
    let (error, _) = kernel.call(Opcode::Lookup, 1, name(c".III"));
    assert_eq!(error, -libc::ENOENT);

    let attr: AttrOut = kernel.ok(Opcode::Getattr, 3, GetattrIn::default().as_slice());
    assert_eq!(attr.attr.size, 5);
    let root: AttrOut = kernel.ok(Opcode::Getattr, 1, GetattrIn::default().as_slice());
    assert_eq!((root.attr.mode, root.attr.size), (libc::S_IFDIR | 0o555, 0));

    let (error, _) = kernel.call(
        Opcode::Open,
        3,
        OpenIn {
            flags: libc::O_WRONLY as u32,
            open_flags: 0,
        }
        .as_slice(),
    );
    assert_eq!(error, -libc::EROFS);
    let open: OpenOut = kernel.ok(Opcode::Open, 3, OpenIn::default().as_slice());
    assert_eq!(open.open_flags, 1, "FOPEN_DIRECT_IO only");

    let read = ReadIn {
        fh: open.fh,
        offset: 1,
        size: 2,
        ..Default::default()
    };
    let (error, data) = kernel.call(Opcode::Read, 3, read.as_slice());
    assert_eq!((error, data.as_slice()), (0, &b"el"[..]));

    let dir: OpenOut = kernel.ok(
        Opcode::Opendir,
        1,
        OpenIn {
            flags: libc::O_DIRECTORY as u32,
            open_flags: 0,
        }
        .as_slice(),
    );
    let list = ReadIn {
        fh: dir.fh,
        size: 4096,
        ..Default::default()
    };
    let (error, entries) = kernel.call(Opcode::Readdir, 1, list.as_slice());
    assert_eq!(error, 0);
    let entry = *Dirent::from_slice(&entries[..std::mem::size_of::<Dirent>()]).unwrap();
    assert_eq!((entry.ino, entry.off, entry.namelen), (3, 3, 6));
    assert_eq!(entry.type_, u32::from(libc::DT_REG));
    assert_eq!(&entries[24..30], b"second");
    assert_eq!(entries.len(), 32, "one entry, padded to 8 bytes");
    let after = ReadIn { offset: 3, ..list };
    let (error, rest) = kernel.call(Opcode::Readdir, 1, after.as_slice());
    assert_eq!((error, rest.len()), (0, 0));
    let done = ReleaseIn {
        fh: dir.fh,
        ..Default::default()
    };
    assert_eq!(kernel.call(Opcode::Releasedir, 1, done.as_slice()).0, 0);

    let statfs: Kstatfs = kernel.ok(Opcode::Statfs, 1, &[]);
    assert_eq!(
        (statfs.bsize, statfs.frsize, statfs.namelen),
        (4096, 4096, 255)
    );

    let release = ReleaseIn {
        fh: open.fh,
        ..Default::default()
    };
    assert_eq!(kernel.call(Opcode::Release, 3, release.as_slice()).0, 0);
    // FORGET has no reply: the next reply is the next request's.
    kernel.send(Opcode::Forget, 3, ForgetIn { nlookup: 1 }.as_slice());
    let (error, _) = kernel.call(Opcode::Getattr, 3, GetattrIn::default().as_slice());
    assert_eq!(error, -libc::ENOENT);

    // A closed device is not an unmount: only ENODEV ends the loop cleanly.
    drop(kernel);
    assert!(server.join().unwrap().is_err());
    issuer.join().unwrap().unwrap();
}

fn take(s: &mut UnixStream, n: usize) -> io::Result<Vec<u8>> {
    let mut b = vec![0; n];
    s.read_exact(&mut b).map(|()| b)
}
/// An issuer that answers the live-read protocol as the test says, including
/// replies a correct issuer never sends. `None` is a correct reply.
fn raw_issuer(mut s: UnixStream, mut statuses: Vec<Option<u8>>) -> thread::JoinHandle<()> {
    statuses.reverse();
    thread::spawn(move || {
        let mut op = [0];
        while s.read_exact(&mut op).is_ok() {
            let answer = (|| -> io::Result<Vec<u8>> {
                Ok(match op[0] {
                    // LIST: a count over the 1024-entry limit.
                    1 => vec![0, 0x04, 0x01],
                    // LOOKUP: any name is node 2, five bytes.
                    2 => {
                        let n = take(&mut s, 1)?[0] as usize;
                        take(&mut s, n)?;
                        [&[0u8][..], &2u64.to_be_bytes(), &5u64.to_be_bytes()].concat()
                    }
                    3 => {
                        let node = u64::from_be_bytes(take(&mut s, 8)?.try_into().unwrap());
                        match statuses.pop().flatten() {
                            Some(status) => vec![status],
                            None => [&[0u8][..], &u64::from(node != 1).to_be_bytes()].concat(),
                        }
                    }
                    // READ: one byte more than requested.
                    4 => {
                        take(&mut s, 16)?;
                        let count = u32::from_be_bytes(take(&mut s, 4)?.try_into().unwrap());
                        let data = vec![b'x'; count as usize + 1];
                        [&[0u8][..], &(count + 1).to_be_bytes(), &data].concat()
                    }
                    _ => return Err(io::ErrorKind::InvalidData.into()),
                })
            })();
            match answer {
                Ok(answer) if s.write_all(&answer).is_ok() => (),
                _ => return,
            }
        }
    })
}

/// The Python view's error edges, now the VM backend's, through the loop.
#[test]
fn issuer_failures_reach_the_kernel_as_the_python_view_mapped_them() {
    let getattr = GetattrIn::default();
    let (host, peer) = UnixStream::pair().unwrap();
    // Status 1..5 of the probe after the root probe.
    let statuses = [None, Some(1), Some(2), Some(3), Some(4), Some(5)];
    let issuer = raw_issuer(host, statuses.to_vec());
    let (mut kernel, server) = serving(Arc::new(LiveViewFs::connect(peer).unwrap()));
    kernel.init();
    for errno in [
        libc::ENOENT,
        libc::EACCES,
        libc::EFBIG,
        libc::ENOSPC,
        libc::EIO,
    ] {
        assert_eq!(
            kernel.call(Opcode::Getattr, 1, getattr.as_slice()).0,
            -errno
        );
    }
    // A reserved name is refused here; the issuer would have answered node 2.
    assert_eq!(
        kernel.call(Opcode::Lookup, 1, name(c".iIi")).0,
        -libc::ENOENT
    );
    assert_eq!(kernel.call(Opcode::Lookup, 3, name(c"n")).0, -libc::ENOTDIR);
    let entry: EntryOut = kernel.ok(Opcode::Lookup, 1, name(c"n"));
    assert_eq!(entry.nodeid, 2);
    let (error, _) = kernel.call(Opcode::Opendir, 2, OpenIn::default().as_slice());
    assert_eq!(error, -libc::ENOTDIR);
    let (error, _) = kernel.call(Opcode::Open, 1, OpenIn::default().as_slice());
    assert_eq!(error, -libc::EISDIR);
    let open: OpenOut = kernel.ok(Opcode::Open, 2, OpenIn::default().as_slice());
    let read = ReadIn {
        fh: open.fh,
        size: 3,
        ..Default::default()
    };
    // A longer reply than requested loses the lane: EIO now and after.
    assert_eq!(kernel.call(Opcode::Read, 2, read.as_slice()).0, -libc::EIO);
    assert_eq!(
        kernel.call(Opcode::Getattr, 1, getattr.as_slice()).0,
        -libc::EIO
    );
    issuer.join().unwrap();
    drop(kernel);
    assert!(server.join().unwrap().is_err());

    // A listing over 1024 entries.
    let (host, peer) = UnixStream::pair().unwrap();
    let issuer = raw_issuer(host, Vec::new());
    let (mut kernel, server) = serving(Arc::new(LiveViewFs::connect(peer).unwrap()));
    kernel.init();
    let dir: OpenOut = kernel.ok(Opcode::Opendir, 1, OpenIn::default().as_slice());
    let list = ReadIn {
        fh: dir.fh,
        size: 4096,
        ..Default::default()
    };
    assert_eq!(
        kernel.call(Opcode::Readdir, 1, list.as_slice()).0,
        -libc::EIO
    );
    issuer.join().unwrap();
    drop(kernel);
    assert!(server.join().unwrap().is_err());
}

/// A small read-write backend: only what the loop must carry.
#[derive(Default)]
struct Memory(Mutex<HashMap<u64, Vec<u8>>>);
fn attr(node: u64, size: usize) -> stat64 {
    // SAFETY: stat64 consists of integer fields.
    let mut a: stat64 = unsafe { std::mem::zeroed() };
    a.st_ino = node;
    a.st_size = size as i64;
    a.st_mode = if node == 1 {
        libc::S_IFDIR | 0o755
    } else {
        libc::S_IFREG | 0o644
    };
    a.st_nlink = 1;
    a
}
impl DynFileSystem for Memory {
    fn getattr(&self, _: Context, node: u64, _: Option<u64>) -> io::Result<(stat64, Duration)> {
        let files = self.0.lock().unwrap();
        let size = if node == 1 {
            0
        } else {
            files
                .get(&node)
                .ok_or(io::Error::from_raw_os_error(libc::ENOENT))?
                .len()
        };
        Ok((attr(node, size), Duration::ZERO))
    }
    fn create(
        &self,
        _: Context,
        parent: u64,
        name: &CStr,
        _: u32,
        _: bool,
        _: u32,
        _: u32,
        _: crate::Extensions,
    ) -> io::Result<(Entry, Option<u64>, OpenOptions)> {
        assert_eq!((parent, name), (1, c"n"));
        self.0.lock().unwrap().insert(2, Vec::new());
        let entry = Entry {
            inode: 2,
            generation: 1,
            attr: attr(2, 0),
            attr_flags: 0,
            attr_timeout: Duration::ZERO,
            entry_timeout: Duration::ZERO,
        };
        Ok((entry, Some(2), OpenOptions::DIRECT_IO))
    }
    fn write(
        &self,
        _: Context,
        node: u64,
        _: u64,
        r: &mut dyn crate::ZeroCopyReader,
        size: u32,
        offset: u64,
        _: Option<u64>,
        _: bool,
        _: bool,
        _: u32,
    ) -> io::Result<usize> {
        let mut data = vec![0; size as usize];
        r.as_sequential_reader().unwrap().read_exact(&mut data)?;
        let mut files = self.0.lock().unwrap();
        let file = files.get_mut(&node).unwrap();
        let end = offset as usize + data.len();
        file.resize(file.len().max(end), 0);
        file[offset as usize..end].copy_from_slice(&data);
        Ok(data.len())
    }
    fn setattr(
        &self,
        _: Context,
        node: u64,
        a: stat64,
        _: Option<u64>,
        valid: SetattrValid,
    ) -> io::Result<(stat64, Duration)> {
        assert_eq!(valid, SetattrValid::SIZE);
        let mut files = self.0.lock().unwrap();
        files.get_mut(&node).unwrap().resize(a.st_size as usize, 0);
        Ok((attr(node, a.st_size as usize), Duration::ZERO))
    }
}

#[test]
fn creates_writes_and_truncates_reach_a_read_write_backend() {
    let fs = Arc::new(Memory::default());
    let (mut kernel, server) = serving(fs.clone());
    kernel.init();
    let create = CreateIn {
        flags: libc::O_RDWR as u32,
        mode: libc::S_IFREG | 0o644,
        umask: 0o022,
        open_flags: 0,
    };
    let (error, reply) = kernel.call(Opcode::Create, 1, &[create.as_slice(), name(c"n")].concat());
    assert_eq!(error, 0);
    let entry = *EntryOut::from_slice(&reply[..std::mem::size_of::<EntryOut>()]).unwrap();
    let open = *OpenOut::from_slice(&reply[std::mem::size_of::<EntryOut>()..]).unwrap();
    assert_eq!((entry.nodeid, open.fh, open.open_flags), (2, 2, 1));

    let write = WriteIn {
        fh: 2,
        offset: 3,
        size: 5,
        ..Default::default()
    };
    let written: WriteOut = kernel.ok(Opcode::Write, 2, &[write.as_slice(), b"hello"].concat());
    assert_eq!(written.size, 5);
    assert_eq!(fs.0.lock().unwrap()[&2], b"\0\0\0hello");

    let truncate = SetattrIn {
        valid: SetattrValid::SIZE.bits(),
        size: 4,
        ..Default::default()
    };
    let attr: AttrOut = kernel.ok(Opcode::Setattr, 2, truncate.as_slice());
    assert_eq!(attr.attr.size, 4);
    assert_eq!(fs.0.lock().unwrap()[&2], b"\0\0\0h");
    drop(kernel);
    assert!(server.join().unwrap().is_err());
}

#[test]
fn a_request_the_server_cannot_decode_still_gets_eio() {
    let (mut kernel, server) = serving(Arc::new(Memory::default()));
    kernel.init();
    // No GetattrIn body: the server fails to decode it.
    let (error, payload) = kernel.call(Opcode::Getattr, 1, &[]);
    assert_eq!((error, payload.len()), (-libc::EIO, 0));
    // A header whose length is not the message length.
    kernel.unique += 1;
    let header = InHeader {
        len: 200,
        opcode: Opcode::Getattr as u32,
        unique: kernel.unique,
        nodeid: 1,
        ..Default::default()
    };
    let message = [header.as_slice(), GetattrIn::default().as_slice()].concat();
    (&kernel.dev).write_all(&message).unwrap();
    assert_eq!(kernel.reply(kernel.unique).0, -libc::EIO);
    // The loop still serves.
    let root: AttrOut = kernel.ok(Opcode::Getattr, 1, GetattrIn::default().as_slice());
    assert_eq!(root.attr.ino, 1);
    // Shorter than a request header: no unique to answer, so the loop stops.
    (&kernel.dev).write_all(&[0; 8]).unwrap();
    assert_eq!(
        server.join().unwrap().unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
}

/// A device that returns a fixed sequence of read results.
struct Script {
    reads: RefCell<VecDeque<io::Result<Vec<u8>>>>,
    replies: RefCell<VecDeque<io::Result<usize>>>,
}
impl Device for Script {
    fn receive(&self, request: &mut [u8]) -> io::Result<usize> {
        let next = self.reads.borrow_mut().pop_front().expect("no more reads");
        next.map(|bytes| {
            request[..bytes.len()].copy_from_slice(&bytes);
            bytes.len()
        })
    }
    fn reply(&self, reply: &[u8]) -> io::Result<usize> {
        self.replies
            .borrow_mut()
            .pop_front()
            .unwrap_or(Ok(reply.len()))
    }
}
fn os(code: i32) -> io::Result<Vec<u8>> {
    Err(io::Error::from_raw_os_error(code))
}
fn run(reads: Vec<io::Result<Vec<u8>>>, replies: Vec<io::Result<usize>>) -> io::Result<()> {
    let device = Script {
        reads: RefCell::new(reads.into()),
        replies: RefCell::new(replies.into()),
    };
    serve(&device, Arc::new(Memory::default()))
}

#[test]
fn only_enodev_ends_the_loop_cleanly() {
    assert!(run(vec![os(libc::ENODEV)], vec![]).is_ok());
    // Interrupted reads and withdrawn requests are retried.
    assert!(
        run(
            vec![os(libc::EINTR), os(libc::ENOENT), os(libc::ENODEV)],
            vec![]
        )
        .is_ok()
    );
    assert!(run(vec![Ok(Vec::new())], vec![]).is_err());
    assert!(run(vec![os(libc::EIO)], vec![]).is_err());
    assert!(run(vec![os(libc::EAGAIN)], vec![]).is_err());

    let getattr = InHeader {
        len: (IN_HEADER + std::mem::size_of::<GetattrIn>()) as u32,
        opcode: Opcode::Getattr as u32,
        unique: 9,
        nodeid: 1,
        ..Default::default()
    };
    let request = [getattr.as_slice(), GetattrIn::default().as_slice()].concat();
    // A reply to a request the kernel dropped (ENOENT) is not an error.
    assert!(
        run(
            vec![Ok(request.clone()), os(libc::ENODEV)],
            vec![Err(io::Error::from_raw_os_error(libc::ENOENT))]
        )
        .is_ok()
    );
    assert!(run(vec![Ok(request.clone()), os(libc::ENODEV)], vec![Ok(3)]).is_err());
    assert!(
        run(
            vec![Ok(request), os(libc::ENODEV)],
            vec![Err(io::Error::from_raw_os_error(libc::EIO))]
        )
        .is_err()
    );
}

/// fusermount3 with `_FUSE_COMMFD`: the device it bound, sent over fd 1.
fn fusermount(mnt: &std::path::Path, options: &str) -> File {
    let (local, comm) = UnixStream::pair().unwrap();
    let mut child = std::process::Command::new("/usr/bin/fusermount3")
        .env_clear()
        .env("_FUSE_COMMFD", "1")
        .args(["-o", options, "--"])
        .arg(mnt)
        .stdout(std::os::fd::OwnedFd::from(comm))
        .spawn()
        .unwrap();
    let mut byte = [0u8; 1];
    let mut iov = libc::iovec {
        iov_base: byte.as_mut_ptr().cast(),
        iov_len: 1,
    };
    let mut space = [0u64; 8];
    // SAFETY: msghdr consists of integers and pointers; null is valid for each.
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = space.as_mut_ptr().cast();
    msg.msg_controllen = std::mem::size_of_val(&space) as _;
    // SAFETY: the buffers above outlive the call.
    let n = unsafe {
        libc::recvmsg(
            std::os::fd::AsRawFd::as_raw_fd(&local),
            &mut msg,
            libc::MSG_CMSG_CLOEXEC,
        )
    };
    assert_eq!(n, 1);
    // SAFETY: recvmsg filled the control buffer; the header is checked first.
    let fd = unsafe {
        let cmsg = libc::CMSG_FIRSTHDR(&msg);
        assert!(!cmsg.is_null());
        assert_eq!(
            ((*cmsg).cmsg_level, (*cmsg).cmsg_type),
            (libc::SOL_SOCKET, libc::SCM_RIGHTS)
        );
        std::ptr::read_unaligned(libc::CMSG_DATA(cmsg) as *const i32)
    };
    assert!(child.wait().unwrap().success());
    // SAFETY: SCM_RIGHTS transferred this descriptor to us.
    unsafe { File::from_raw_fd(fd) }
}

/// The host kernel against the protocol 7.27 server, as the jail mounts the
/// view: read-only, no set-ID, devices or exec. Needs /dev/fuse and
/// fusermount3: run with `--ignored`.
#[test]
#[ignore]
fn kernel_fuse_mount_serves_the_live_view() {
    let dir = tempfile::tempdir().unwrap();
    let mnt = dir.path();
    let device = fusermount(mnt, "ro,nosuid,nodev,noexec,default_permissions");
    let (host, peer) = UnixStream::pair().unwrap();
    let issuer = thread::spawn(move || crate::serve_flat_read(host, Notes));
    let fs = LiveViewFs::connect(peer).unwrap();
    let served = thread::spawn(move || serve(&device, Arc::new(fs)));

    // The jail launcher's `verify_root`: fstatfs and the restricted flags.
    let root = File::open(mnt).unwrap();
    let mut st = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: live descriptor and writable output, read only on success.
    assert_eq!(
        unsafe { libc::fstatfs(std::os::fd::AsRawFd::as_raw_fd(&root), st.as_mut_ptr()) },
        0
    );
    // SAFETY: fstatfs succeeded.
    let st = unsafe { st.assume_init() };
    assert_eq!(
        (st.f_type, st.f_bsize, st.f_namelen),
        (0x65735546, 4096, 255)
    );
    let mut vfs = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: as above.
    assert_eq!(
        unsafe { libc::fstatvfs(std::os::fd::AsRawFd::as_raw_fd(&root), vfs.as_mut_ptr()) },
        0
    );
    let restricted = libc::ST_RDONLY | libc::ST_NOSUID | libc::ST_NODEV | libc::ST_NOEXEC;
    // SAFETY: fstatvfs succeeded.
    assert_eq!(unsafe { vfs.assume_init() }.f_flag & restricted, restricted);
    drop(root);

    let listed: Vec<_> = std::fs::read_dir(mnt)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(listed, ["second"]);
    let path = mnt.join("second");
    assert_eq!(std::fs::read(&path).unwrap(), b"hello");
    assert_eq!(std::fs::metadata(&path).unwrap().len(), 5);
    assert!(std::fs::metadata(mnt.join("absent")).is_err());
    let write = std::fs::OpenOptions::new().write(true).open(&path);
    assert_eq!(errno(write), Some(libc::EROFS));
    assert_eq!(errno(File::create(mnt.join("new"))), Some(libc::EROFS));

    let status = std::process::Command::new("/usr/bin/fusermount3")
        .env_clear()
        .args(["-u", "--"])
        .arg(mnt)
        .status()
        .unwrap();
    assert!(status.success());
    // Unmount ends the connection with ENODEV: the only clean end.
    served.join().unwrap().unwrap();
    issuer.join().unwrap().unwrap();
}
fn errno<T>(result: io::Result<T>) -> Option<i32> {
    result.err().and_then(|e| e.raw_os_error())
}

/// A socket device whose end of file reads as the kernel's ENODEV.
struct Ending(File);
impl Device for Ending {
    fn receive(&self, request: &mut [u8]) -> io::Result<usize> {
        match self.0.receive(request)? {
            0 => Err(io::Error::from_raw_os_error(libc::ENODEV)),
            n => Ok(n),
        }
    }
    fn reply(&self, reply: &[u8]) -> io::Result<usize> {
        self.0.reply(reply)
    }
}
impl AsRawFd for Ending {
    fn as_raw_fd(&self) -> std::os::fd::RawFd {
        self.0.as_raw_fd()
    }
}

fn live_view() -> (Arc<dyn DynFileSystem>, thread::JoinHandle<io::Result<()>>) {
    let (host, peer) = UnixStream::pair().unwrap();
    let issuer = thread::spawn(move || crate::serve_flat_read(host, Notes));
    (Arc::new(LiveViewFs::connect(peer).unwrap()), issuer)
}

#[test]
fn one_thread_serves_every_device_until_each_ends() {
    let (mut first, a) = device_pair();
    let (mut second, b) = device_pair();
    let ((fs_a, issuer_a), (fs_b, issuer_b)) = (live_view(), live_view());
    let server = thread::spawn(move || serve_all(vec![(Ending(a), fs_a), (Ending(b), fs_b)]));
    first.init();
    second.init();
    // Requests on both devices before either reply: each gets its own answer.
    let on_second = second.send(Opcode::Lookup, 1, name(c"second"));
    let on_first = first.send(Opcode::Lookup, 1, name(c"absent"));
    let (error, payload) = second.reply(on_second);
    assert_eq!(
        (error, EntryOut::from_slice(&payload).unwrap().nodeid),
        (0, 3)
    );
    assert_eq!(first.reply(on_first).0, -libc::ENOENT);
    // One device ends; the other is still served.
    drop(first);
    let entry: EntryOut = second.ok(Opcode::Lookup, 1, name(c"second"));
    assert_eq!(entry.attr.size, 5);
    assert!(!server.is_finished());
    drop(second);
    server.join().unwrap().unwrap();
    for issuer in [issuer_a, issuer_b] {
        issuer.join().unwrap().unwrap();
    }
}

/// A request its caller withdrew between the wait and the read: on a
/// non-blocking device that read is EAGAIN (here the second request).
struct Withdrawn(Ending, std::sync::atomic::AtomicUsize);
impl Device for Withdrawn {
    fn receive(&self, request: &mut [u8]) -> io::Result<usize> {
        let n = self.0.receive(request)?;
        if self.1.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 1 {
            return Err(io::Error::from_raw_os_error(libc::EAGAIN));
        }
        Ok(n)
    }
    fn reply(&self, reply: &[u8]) -> io::Result<usize> {
        self.0.reply(reply)
    }
}
impl AsRawFd for Withdrawn {
    fn as_raw_fd(&self) -> std::os::fd::RawFd {
        self.0.as_raw_fd()
    }
}

#[test]
fn a_withdrawn_request_stops_no_device() {
    let (mut first, a) = device_pair();
    let (mut second, b) = device_pair();
    let ((fs_a, issuer_a), (fs_b, issuer_b)) = (live_view(), live_view());
    let a = Withdrawn(Ending(a), Default::default());
    let b = Withdrawn(Ending(b), 2.into()); // never withdraws
    let server = thread::spawn(move || serve_all(vec![(a, fs_a), (b, fs_b)]));
    first.init();
    second.init();
    first.send(Opcode::Lookup, 1, name(c"second")); // withdrawn: no reply
    assert_eq!(
        second
            .ok::<EntryOut>(Opcode::Lookup, 1, name(c"second"))
            .nodeid,
        3
    );
    assert_eq!(
        first
            .ok::<EntryOut>(Opcode::Lookup, 1, name(c"second"))
            .nodeid,
        3
    );
    drop((first, second));
    server.join().unwrap().unwrap();
    for issuer in [issuer_a, issuer_b] {
        issuer.join().unwrap().unwrap();
    }
}

#[test]
fn a_failed_device_stops_the_whole_loop() {
    let (mut first, a) = device_pair();
    let (second, b) = device_pair();
    let ((fs_a, _issuer_a), (fs_b, _issuer_b)) = (live_view(), live_view());
    let server = thread::spawn(move || serve_all(vec![(Ending(a), fs_a), (Ending(b), fs_b)]));
    first.init();
    // A request shorter than its header is no FUSE request.
    assert_eq!((&second.dev).write(&[0; 8]).unwrap(), 8);
    let e = server.join().unwrap().unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::InvalidData);
}

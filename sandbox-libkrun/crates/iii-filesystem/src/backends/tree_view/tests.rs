//! The view against a scripted peer. The real proxy runs in the
//! sandbox-libkrun tests (`folder_proxy::view_tests`).
// `mode_t` is u16 on macOS.
#![allow(clippy::unnecessary_cast)]
use super::*;
use crate::tree_proto::{DirEntry as Dirent, Statfs, Time, op};
use std::{sync::mpsc, thread};

const CTX: Context = Context {
    uid: 1000,
    gid: 1000,
    pid: 1,
};

fn attr(node: u64) -> Attr {
    Attr {
        node,
        size: 5,
        blocks: 8,
        atime: Time { sec: 1, nsec: 2 },
        mtime: Time { sec: 3, nsec: 4 },
        ctime: Time { sec: 5, nsec: 6 },
        mode: libc::S_IFREG as u32 | 0o644,
        nlink: 1,
        blksize: 4096,
    }
}

/// A peer that answers HELLO with `folders`, then hands each request to
/// the test and writes the replies the test sends back.
struct Peer {
    requests: mpsc::Receiver<(u64, Request)>,
    stream: UnixStream,
}

impl Peer {
    fn new(folders: u64) -> (TreeViewFs, Peer) {
        let (view, mut peer) = UnixStream::pair().unwrap();
        let hello = thread::spawn(move || {
            let (id, req) = tree_proto::read_request(&mut peer).unwrap().unwrap();
            assert_eq!(req, Request::Hello { version: VERSION });
            tree_proto::write_reply(&mut peer, id, Ok(&Reply::Hello { folders })).unwrap();
            peer
        });
        let view = TreeViewFs::new(view).unwrap();
        let peer = hello.join().unwrap();
        let (tx, rx) = mpsc::channel();
        let mut reader = peer.try_clone().unwrap();
        thread::spawn(move || {
            while let Ok(Some(r)) = tree_proto::read_request(&mut reader) {
                if tx.send(r).is_err() {
                    break;
                }
            }
        });
        (
            view,
            Peer {
                requests: rx,
                stream: peer,
            },
        )
    }

    fn next(&self) -> (u64, Request) {
        self.requests
            .recv_timeout(Duration::from_secs(10))
            .expect("a request")
    }

    fn reply(&self, id: u64, reply: Result<&Reply, i32>) {
        tree_proto::write_reply(&mut &self.stream, id, reply).unwrap();
    }

    /// Answer the next request with `reply` and return it.
    fn answer(&self, reply: Result<&Reply, i32>) -> Request {
        let (id, req) = self.next();
        self.reply(id, reply);
        req
    }

    fn quiet(&self) -> bool {
        self.requests
            .recv_timeout(Duration::from_millis(100))
            .is_err()
    }
}

/// The reader thread holds a clone: end the stream itself.
impl Drop for Peer {
    fn drop(&mut self) {
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}

/// The FUSE errno of `e`, as the host errno it stands for: a test names
/// host constants (macOS: the view sends their Linux values).
fn errno(e: io::Error) -> i32 {
    let got = e.raw_os_error().unwrap();
    (1..200)
        .find(|&host| linux_errno(host) == got)
        .unwrap_or(got)
}

/// Linux open flags as a guest sends them (equal on x86_64 and aarch64).
mod guest {
    pub(super) const O_WRONLY: u32 = 0o1;
    pub(super) const O_RDWR: u32 = 0o2;
    pub(super) const O_CREAT: u32 = 0o100;
    pub(super) const O_EXCL: u32 = 0o200;
    pub(super) const O_TRUNC: u32 = 0o1000;
    pub(super) const O_APPEND: u32 = 0o2000;
    pub(super) const O_CLOEXEC: u32 = 0o2000000;
}

#[test]
fn errors_reach_the_guest_as_linux_errnos() {
    for (host, linux) in [
        (libc::ENOENT, 2),
        (libc::EACCES, 13),
        (libc::EXDEV, 18),
        (libc::ESTALE, 116),
        (libc::ENAMETOOLONG, 36),
        (libc::ENOTEMPTY, 39),
        (libc::ELOOP, 40),
        (libc::EOVERFLOW, 75),
        (libc::ENOTSUP, 95),
        (libc::EOPNOTSUPP, 95),
    ] {
        assert_eq!(linux_errno(host), linux, "host errno {host}");
        assert_eq!(err(host).raw_os_error(), Some(linux));
    }
}

#[test]
fn hello_gives_the_folder_count_and_a_bad_peer_fails_new() {
    let (view, _peer) = Peer::new(3);
    assert_eq!(view.folders(), 3);

    for bad in [Some(Ok(Reply::Empty)), Some(Err(libc::EPROTO)), None] {
        let (ours, mut peer) = UnixStream::pair().unwrap();
        let answer = thread::spawn(move || {
            let (id, _) = tree_proto::read_request(&mut peer).unwrap().unwrap();
            match bad {
                Some(reply) => {
                    tree_proto::write_reply(&mut peer, id, reply.as_ref().map_err(|&e| e)).unwrap()
                }
                None => drop(peer),
            }
        });
        assert!(TreeViewFs::new(ours).is_err());
        answer.join().unwrap();
    }
}

#[test]
fn many_requests_wait_at_once_and_each_gets_its_own_reply() {
    let (view, peer) = Peer::new(1);
    let view = Arc::new(view);
    let callers: Vec<_> = (10..18u64)
        .map(|node| {
            let view = view.clone();
            thread::spawn(move || view.getattr(CTX, node, None).unwrap().0.st_ino)
        })
        .collect();
    let mut asked: Vec<_> = (0..8).map(|_| peer.next()).collect();
    asked.reverse();
    for (id, req) in asked {
        let Request::Getattr { node } = req else {
            panic!("{req:?}")
        };
        peer.reply(id, Ok(&Reply::Attr(attr(node))));
    }
    let got: Vec<_> = callers.into_iter().map(|c| c.join().unwrap()).collect();
    assert_eq!(got, (10..18).collect::<Vec<_>>());
}

#[test]
fn attributes_and_entries_have_no_ttl_and_no_owner() {
    let (view, peer) = Peer::new(1);
    let t = thread::spawn(move || {
        assert_eq!(
            peer.answer(Ok(&Reply::Entry(attr(7)))),
            Request::Lookup {
                parent: TOP,
                name: b"0".to_vec()
            }
        );
        peer
    });
    let e = view.lookup(CTX, TOP, c"0").unwrap();
    let peer = t.join().unwrap();
    assert_eq!((e.inode, e.generation), (7, 0));
    assert_eq!((e.entry_timeout, e.attr_timeout), (ZERO, ZERO));
    let a = e.attr;
    assert_eq!(
        (a.st_ino, a.st_mode as u32, a.st_size, a.st_blocks),
        (7, libc::S_IFREG as u32 | 0o644, 5, 8)
    );
    assert_eq!((a.st_uid, a.st_gid), (0, 0));
    assert_eq!(a.st_nlink, 1);
    assert_eq!(
        (a.st_atime, a.st_atime_nsec, a.st_mtime, a.st_ctime_nsec),
        (1, 2, 3, 6)
    );
    drop(peer);
    assert_eq!(
        view.init(FsOptions::all()).unwrap(),
        FsOptions::AUTO_INVAL_DATA
    );
}

#[test]
fn open_and_create_send_only_the_protocol_flags() {
    let (view, peer) = Peer::new(1);
    let view = Arc::new(view);
    let v = view.clone();
    let open = thread::spawn(move || {
        // Guest (Linux) values; 0x8000 is no flag the view keeps.
        let flags = guest::O_WRONLY | guest::O_TRUNC | guest::O_CREAT | 0x8000;
        v.open(CTX, 9, true, flags).unwrap()
    });
    assert_eq!(
        peer.answer(Ok(&Reply::Handle(4))),
        Request::Open {
            node: 9,
            flags: (libc::O_WRONLY | libc::O_TRUNC) as u32
        }
    );
    let (h, options) = open.join().unwrap();
    assert_eq!(h, Some(4));
    assert!(options.is_empty(), "no DIRECT_IO, no KEEP_CACHE");

    let v = view.clone();
    let create = thread::spawn(move || {
        let flags =
            guest::O_RDWR | guest::O_CREAT | guest::O_EXCL | guest::O_APPEND | guest::O_CLOEXEC;
        v.create(
            CTX,
            9,
            c"new",
            0o4777,
            false,
            flags,
            0o022,
            Extensions::default(),
        )
        .unwrap()
    });
    assert_eq!(
        peer.answer(Ok(&Reply::Created(attr(11), 5))),
        Request::Create {
            parent: 9,
            mode: 0o4755,
            flags: (libc::O_RDWR | libc::O_EXCL | libc::O_APPEND) as u32,
            name: b"new".to_vec()
        }
    );
    let (e, h, options) = create.join().unwrap();
    assert_eq!((e.inode, h, options.is_empty()), (11, Some(5), true));

    let v = view.clone();
    let mkdir = thread::spawn(move || {
        v.mkdir(CTX, 9, c"d", 0o1777, 0o027, Extensions::default())
            .unwrap()
    });
    assert_eq!(
        peer.answer(Ok(&Reply::Entry(attr(12)))),
        Request::Mkdir {
            parent: 9,
            mode: 0o1750,
            name: b"d".to_vec()
        }
    );
    assert_eq!(mkdir.join().unwrap().inode, 12);
}

#[test]
fn links_special_files_and_xattrs_never_reach_the_proxy() {
    let (view, peer) = Peer::new(1);
    let ext = Extensions::default;
    assert_eq!(
        errno(view.symlink(CTX, c"/etc", TOP, c"l", ext()).err().unwrap()),
        libc::EPERM
    );
    assert_eq!(
        errno(view.link(CTX, 5, 2, c"l").err().unwrap()),
        libc::EPERM
    );
    let mknod = view.mknod(CTX, 2, c"f", libc::S_IFIFO as u32 | 0o600, 0, 0, ext());
    assert_eq!(errno(mknod.err().unwrap()), libc::EPERM);
    assert_eq!(
        errno(view.setxattr(CTX, 5, c"user.a", b"x", 0).unwrap_err()),
        libc::ENOTSUP
    );
    assert_eq!(
        errno(view.getxattr(CTX, 5, c"user.a", 64).err().unwrap()),
        libc::ENOTSUP
    );
    assert_eq!(
        errno(view.listxattr(CTX, 5, 64).err().unwrap()),
        libc::ENOTSUP
    );
    assert_eq!(
        errno(view.removexattr(CTX, 5, c"user.a").unwrap_err()),
        libc::ENOTSUP
    );
    assert_eq!(errno(view.readlink(CTX, 5).unwrap_err()), libc::EINVAL);
    let whiteout = view.rename(CTX, 2, c"a", 2, c"b", 4);
    assert_eq!(errno(whiteout.unwrap_err()), libc::EINVAL);
    assert!(peer.quiet());
}

#[test]
fn setattr_maps_its_fields_and_refuses_owners() {
    let (view, peer) = Peer::new(1);
    let view = Arc::new(view);
    // SAFETY: plain integers.
    let mut a: stat64 = unsafe { std::mem::zeroed() };
    a.st_mode = libc::S_IFREG | 0o6755;
    a.st_size = 1 << 33;
    a.st_mtime = 99;
    a.st_mtime_nsec = 7;
    a.st_uid = 1000;
    let chown = view.setattr(CTX, 5, a, None, SetattrValid::UID);
    assert_eq!(errno(chown.unwrap_err()), libc::EPERM);
    let v = view.clone();
    let set = thread::spawn(move || {
        let valid = SetattrValid::MODE
            | SetattrValid::SIZE
            | SetattrValid::MTIME
            | SetattrValid::ATIME_NOW
            | SetattrValid::CTIME;
        v.setattr(CTX, 5, a, Some(3), valid).unwrap()
    });
    use tree_proto::set;
    let req = peer.answer(Ok(&Reply::Attr(attr(5))));
    let Request::Setattr {
        node,
        valid,
        mode,
        size,
        mtime,
        ..
    } = req
    else {
        panic!("{req:?}")
    };
    assert_eq!(node, 5);
    assert_eq!(valid, set::MODE | set::SIZE | set::MTIME | set::ATIME_NOW);
    assert_eq!(
        (mode, size, mtime),
        (0o6755, 1 << 33, Time { sec: 99, nsec: 7 })
    );
    assert_eq!(set.join().unwrap().0.st_ino, 5);
}

/// The view reports its boundary's worker as every object's owner. A chown
/// to it changes nothing on the host; any other owner is EPERM.
#[test]
fn the_reported_owner_is_the_boundarys_worker_and_never_changes() {
    const WORKER: u32 = 65534;
    let (view, peer) = Peer::new(1);
    let view = Arc::new(view.owned_by(WORKER, WORKER));
    let v = view.clone();
    let looked = thread::spawn(move || v.lookup(CTX, TOP, c"0").unwrap());
    peer.answer(Ok(&Reply::Entry(attr(7))));
    let e = looked.join().unwrap();
    assert_eq!((e.attr.st_uid, e.attr.st_gid), (WORKER, WORKER));
    // SAFETY: plain integers.
    let mut a: stat64 = unsafe { std::mem::zeroed() };
    for (uid, gid, valid) in [
        (1000, WORKER, SetattrValid::UID),
        (WORKER, 1000, SetattrValid::GID),
        (0, 0, SetattrValid::UID | SetattrValid::GID),
        (WORKER, 0, SetattrValid::UID | SetattrValid::GID),
        (1000, WORKER, SetattrValid::UID | SetattrValid::MODE),
    ] {
        (a.st_uid, a.st_gid) = (uid, gid);
        let refused = view.setattr(CTX, 7, a, None, valid).unwrap_err();
        assert_eq!(errno(refused), libc::EPERM, "{uid}:{gid}");
    }
    assert!(peer.quiet(), "a refused chown reached the proxy");
    // A chown to the reported owner is a GETATTR, never a SETATTR.
    (a.st_uid, a.st_gid) = (WORKER, WORKER);
    let v = view.clone();
    let same = thread::spawn(move || {
        v.setattr(CTX, 7, a, None, SetattrValid::UID | SetattrValid::GID)
            .unwrap()
    });
    assert_eq!(
        peer.answer(Ok(&Reply::Attr(attr(7)))),
        Request::Getattr { node: 7 }
    );
    assert_eq!(same.join().unwrap().0.st_uid, WORKER);
    // With a mode change, only the mode reaches the proxy.
    a.st_mode = libc::S_IFREG | 0o600;
    let v = view.clone();
    let chmod = thread::spawn(move || {
        v.setattr(CTX, 7, a, None, SetattrValid::UID | SetattrValid::MODE)
            .unwrap()
    });
    let req = peer.answer(Ok(&Reply::Attr(attr(7))));
    let Request::Setattr { valid, mode, .. } = req else {
        panic!("{req:?}")
    };
    assert_eq!((valid, mode), (tree_proto::set::MODE, 0o600));
    chmod.join().unwrap();
}

/// Linux: through the memfd bounce, 3 bytes a call. macOS (no memfd):
/// sequential, as the vendored server's reader and writer always are.
#[derive(Default)]
struct Bytes(Vec<u8>, usize);
#[cfg(target_os = "macos")]
impl io::Read for Bytes {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = buf.len().min(self.0.len() - self.1).min(3);
        buf[..n].copy_from_slice(&self.0[self.1..self.1 + n]);
        self.1 += n;
        Ok(n)
    }
}
#[cfg(target_os = "macos")]
impl io::Write for Bytes {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl ZeroCopyWriter for Bytes {
    #[cfg(target_os = "macos")]
    fn as_sequential_writer(&mut self) -> Option<&mut dyn io::Write> {
        Some(self)
    }
    fn write_from(&mut self, f: &File, count: usize, off: u64) -> io::Result<usize> {
        let mut buf = vec![0; count];
        f.read_exact_at(&mut buf, off)?;
        self.0.extend_from_slice(&buf);
        Ok(count)
    }
}
impl ZeroCopyReader for Bytes {
    #[cfg(target_os = "macos")]
    fn as_sequential_reader(&mut self) -> Option<&mut dyn io::Read> {
        Some(self)
    }
    fn read_to(&mut self, f: &File, count: usize, off: u64) -> io::Result<usize> {
        let n = count.min(self.0.len() - self.1).min(3);
        f.write_all_at(&self.0[self.1..self.1 + n], off)?;
        self.1 += n;
        Ok(n)
    }
}

#[test]
fn read_write_and_listing_carry_their_bytes() {
    let (view, peer) = Peer::new(1);
    let view = Arc::new(view);
    let v = view.clone();
    let read = thread::spawn(move || {
        let mut out = Bytes::default();
        let n = v
            .read(CTX, 5, 3, &mut out, 8 << 20, 1 << 32, None, 0)
            .unwrap();
        (n, out.0)
    });
    let req = peer.answer(Ok(&Reply::Data(b"hello".to_vec())));
    assert_eq!(
        req,
        Request::Read {
            handle: 3,
            offset: 1 << 32,
            size: tree_proto::MAX_DATA as u32
        }
    );
    assert_eq!(read.join().unwrap(), (5, b"hello".to_vec()));

    let v = view.clone();
    let write = thread::spawn(move || {
        let mut input = Bytes(b"0123456789".to_vec(), 0);
        v.write(CTX, 5, 3, &mut input, 10, 7, None, false, false, 0)
            .unwrap()
    });
    let req = peer.answer(Ok(&Reply::Written(10)));
    assert_eq!(
        req,
        Request::Write {
            handle: 3,
            offset: 7,
            data: b"0123456789".to_vec()
        }
    );
    assert_eq!(write.join().unwrap(), 10);

    let v = view.clone();
    let list = thread::spawn(move || {
        let mut seen = Vec::new();
        let mut add = |e: DirEntry<'_>| -> io::Result<usize> {
            if seen.len() == 2 {
                return Ok(0);
            }
            seen.push((e.ino, e.offset, e.type_, e.name.to_vec()));
            Ok(1)
        };
        v.readdir_for_each(CTX, 2, 6, 100, 0, &mut add).unwrap();
        seen
    });
    let page: Vec<_> = (1..=3u64)
        .map(|i| Dirent {
            ino: 40 + i,
            next: i,
            kind: libc::DT_REG,
            name: format!("f{i}").into_bytes(),
        })
        .collect();
    let req = peer.answer(Ok(&Reply::Dir(page)));
    assert_eq!(
        req,
        Request::Readdir {
            handle: 6,
            cookie: 0,
            max: MIN_PAGE
        }
    );
    let seen = list.join().unwrap();
    let dt = libc::DT_REG as u32;
    assert_eq!(
        seen,
        vec![(41, 1, dt, b"f1".to_vec()), (42, 2, dt, b"f2".to_vec())]
    );

    let v = view.clone();
    let statfs = thread::spawn(move || v.statfs(CTX, TOP).unwrap());
    let s = Statfs {
        blocks: 10,
        bfree: 4,
        bavail: 3,
        files: 9,
        ffree: 2,
        bsize: 4096,
        namelen: 255,
        frsize: 4096,
    };
    assert_eq!(
        peer.answer(Ok(&Reply::Statfs(s))),
        Request::Statfs { node: TOP }
    );
    let s = statfs.join().unwrap();
    assert_eq!(
        (s.f_blocks, s.f_bavail, s.f_namemax, s.f_bsize),
        (10, 3, 255, 4096)
    );
}

#[test]
fn errnos_pass_through_and_a_lost_stream_is_eio_for_all() {
    let (view, peer) = Peer::new(1);
    let view = Arc::new(view);
    let v = view.clone();
    let stale = thread::spawn(move || v.getattr(CTX, 5, None).unwrap_err());
    peer.answer(Err(libc::ESTALE));
    assert_eq!(errno(stale.join().unwrap()), libc::ESTALE);

    // FORGET has no reply and TOP is never forgotten.
    view.forget(CTX, TOP, 1);
    view.forget(CTX, 5, 2);
    assert_eq!(peer.next().1, Request::Forget { node: 5, count: 2 });

    let v = view.clone();
    let waiting = thread::spawn(move || v.getattr(CTX, 6, None).unwrap_err());
    let _ = peer.next();
    drop(peer);
    assert_eq!(errno(waiting.join().unwrap()), libc::EIO);
    assert_eq!(errno(view.getattr(CTX, 6, None).unwrap_err()), libc::EIO);
}

#[test]
fn a_reply_to_no_request_ends_the_view() {
    let (view, peer) = Peer::new(1);
    let view = Arc::new(view);
    let v = view.clone();
    let waiting = thread::spawn(move || v.getattr(CTX, 6, None).unwrap_err());
    let (id, _) = peer.next();
    peer.reply(id + 100, Ok(&Reply::Attr(attr(6))));
    assert_eq!(errno(waiting.join().unwrap()), libc::EIO);
    assert_eq!(op::GETATTR, Request::Getattr { node: 1 }.op());
    // The view's own fault: ABORT before its close (rev 3.5).
    assert_eq!(peer.next().1, Request::Abort);
}

/// Every fault close of the view sends ABORT first; its orderly close
/// (drop) and the peer's close send nothing.
#[test]
fn a_fault_close_sends_abort_and_an_orderly_close_does_not() {
    // A reply body that does not decode for its op.
    let (view, peer) = Peer::new(1);
    let view = Arc::new(view);
    let v = view.clone();
    let waiting = thread::spawn(move || v.getattr(CTX, 6, None).unwrap_err());
    let (id, _) = peer.next();
    tree_proto::write_reply(&mut &peer.stream, id, Ok(&Reply::Written(1))).unwrap();
    assert_eq!(errno(waiting.join().unwrap()), libc::EIO);
    assert_eq!(peer.next().1, Request::Abort);
    assert!(peer.quiet());

    // A malformed reply frame: a negative errno.
    let (view, peer) = Peer::new(1);
    let view = Arc::new(view);
    let v = view.clone();
    let waiting = thread::spawn(move || v.getattr(CTX, 6, None).unwrap_err());
    let (id, _) = peer.next();
    let mut frame = Vec::new();
    frame.extend_from_slice(&12u32.to_le_bytes());
    frame.extend_from_slice(&id.to_le_bytes());
    frame.extend_from_slice(&(-1i32).to_le_bytes());
    io::Write::write_all(&mut &peer.stream, &frame).unwrap();
    assert_eq!(errno(waiting.join().unwrap()), libc::EIO);
    assert_eq!(peer.next().1, Request::Abort);

    // The view goes away: no ABORT.
    let (view, peer) = Peer::new(1);
    drop(view);
    assert!(peer.quiet());
}

#[test]
fn a_name_over_255_bytes_fails_alone_and_the_stream_stays_up() {
    let (view, peer) = Peer::new(1);
    let long = std::ffi::CString::new(vec![b'a'; 300]).unwrap();
    let long = long.as_c_str();
    let ext = Extensions::default;
    let refused = [
        view.lookup(CTX, 2, long).err(),
        view.create(CTX, 2, long, 0o644, false, libc::O_RDWR as u32, 0, ext())
            .err(),
        view.mkdir(CTX, 2, long, 0o755, 0, ext()).err(),
        view.unlink(CTX, 2, long).err(),
        view.rmdir(CTX, 2, long).err(),
        view.rename(CTX, 2, long, 2, c"b", 0).err(),
        view.rename(CTX, 2, c"a", 2, long, 0).err(),
    ];
    for e in refused {
        assert_eq!(errno(e.expect("refused")), libc::ENAMETOOLONG);
    }
    assert!(peer.quiet(), "no long name reaches the proxy");

    let view = Arc::new(view);
    let v = view.clone();
    let max = thread::spawn(move || {
        let max = std::ffi::CString::new(vec![b'a'; 255]).unwrap();
        v.lookup(CTX, 2, &max).map(|e| e.inode)
    });
    assert_eq!(
        peer.answer(Ok(&Reply::Entry(attr(7)))),
        Request::Lookup {
            parent: 2,
            name: vec![b'a'; 255]
        }
    );
    assert_eq!(max.join().unwrap().unwrap(), 7);
}

/// Review: the reader's fault never waits for a caller that holds the
/// stream mid-frame (that caller may wait for this reader); the caller
/// sends ABORT after its whole frame. The view then shuts its write side
/// only and reads on: the peer's replies after the fault never fail.
#[test]
fn a_reader_fault_mid_frame_sends_abort_after_the_frame_and_reads_on() {
    struct Whole(Vec<u8>);
    #[cfg(target_os = "macos")]
    impl io::Read for Whole {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = buf.len().min(self.0.len());
            buf[..n].copy_from_slice(&self.0[..n]);
            self.0.drain(..n);
            Ok(n)
        }
    }
    impl ZeroCopyReader for Whole {
        #[cfg(target_os = "macos")]
        fn as_sequential_reader(&mut self) -> Option<&mut dyn io::Read> {
            Some(self)
        }
        fn read_to(&mut self, f: &File, count: usize, off: u64) -> io::Result<usize> {
            f.write_all_at(&self.0[..count], off)?;
            Ok(count)
        }
    }
    let (view, mut peer) = UnixStream::pair().unwrap();
    let hello = thread::spawn(move || {
        let (id, _) = tree_proto::read_request(&mut peer).unwrap().unwrap();
        tree_proto::write_reply(&mut peer, id, Ok(&Reply::Hello { folders: 1 })).unwrap();
        peer
    });
    let view = Arc::new(TreeViewFs::new(view).unwrap());
    let mut peer = hello.join().unwrap();
    peer.set_write_timeout(Some(Duration::from_secs(5)))
        .unwrap();

    // A 1 MiB WRITE that the peer does not read: its caller holds the
    // stream mid-frame.
    let v = view.clone();
    let size = tree_proto::MAX_DATA;
    let big = thread::spawn(move || {
        let mut data = Whole(vec![7; size]);
        v.write(CTX, 5, 3, &mut data, size as u32, 0, None, false, false, 0)
            .unwrap_err()
    });
    // The frame has started (its head is here); the rest cannot fit.
    let mut head = [0; 13];
    io::Read::read_exact(&mut peer, &mut head).unwrap();
    assert_eq!(head[12], op::WRITE);
    // A reply to no request, then 3 MiB more: the reader drops them all
    // and never waits for the stream (a write timeout here if it did).
    tree_proto::write_reply(&mut peer, 9_999, Ok(&Reply::Empty)).unwrap();
    for id in 0..3 {
        let data = Reply::Data(vec![1; size]);
        tree_proto::write_reply(&mut peer, id, Ok(&data)).unwrap();
    }
    // The peer now reads: the rest of the WRITE frame, then ABORT, then
    // the end.
    let len = u32::from_le_bytes(head[..4].try_into().unwrap()) as usize;
    let mut frame = head.to_vec();
    frame.resize(4 + len, 0);
    io::Read::read_exact(&mut peer, &mut frame[13..]).unwrap();
    let (_, first) = tree_proto::read_request(&mut &frame[..]).unwrap().unwrap();
    assert!(matches!(first, Request::Write { ref data, .. } if data.len() == size));
    assert_eq!(
        tree_proto::read_request(&mut peer).unwrap().unwrap().1,
        Request::Abort
    );
    assert!(tree_proto::read_request(&mut peer).unwrap().is_none());
    assert_eq!(errno(big.join().unwrap()), libc::EIO);
    // Still read: a late reply finds the view there.
    tree_proto::write_reply(&mut peer, 1, Ok(&Reply::Empty)).unwrap();
    drop(peer);
    assert_eq!(errno(view.getattr(CTX, 6, None).unwrap_err()), libc::EIO);
}

/// Review M1: a frame cut by a failed send keeps its real tail; the ABORT
/// goes after it, so the proxy reads one whole frame, then ABORT, never
/// ABORT's bytes as the cut frame's rest. A panic mid-frame (a poisoned
/// lock) the same, on the reader's fault.
#[test]
fn an_abort_after_a_cut_frame_follows_its_real_tail() {
    let cut = |view: &TreeViewFs| {
        let mut bytes = Vec::new();
        tree_proto::write_request(&mut bytes, 42, &Request::Getattr { node: 7 }).unwrap();
        io::Write::write_all(&mut &view.shared.stream, &bytes[..5]).unwrap();
        let mut frame = lock(&view.shared.write);
        frame.bytes = bytes;
        frame.sent = 5;
    };
    // A caller's fault after a send that failed part way.
    let (view, peer) = Peer::new(1);
    cut(&view);
    view.shared.fault();
    assert_eq!(peer.next(), (42, Request::Getattr { node: 7 }));
    assert_eq!(peer.next().1, Request::Abort);
    assert!(peer.quiet());

    // A panic mid-frame, then the reader's fault.
    let (view, peer) = Peer::new(1);
    let view = Arc::new(view);
    let v = view.clone();
    let panicked = thread::spawn(move || {
        cut(&v);
        let _held = v.shared.write.lock();
        panic!("mid-frame");
    });
    assert!(panicked.join().is_err());
    assert!(view.shared.write.is_poisoned());
    peer.reply(9_999, Ok(&Reply::Empty));
    assert_eq!(peer.next(), (42, Request::Getattr { node: 7 }));
    assert_eq!(peer.next().1, Request::Abort);
}

/// Review L3: the reader's ABORT never blocks on a full stream. Whole
/// requests fill the send buffer (no caller holds the stream); the peer
/// reads none and sends 3 MiB of replies. The reader drops them while it
/// waits to send ABORT (the peer's writes time out if it blocked).
#[test]
fn the_readers_abort_never_blocks_on_a_full_stream() {
    let (view, mut peer) = UnixStream::pair().unwrap();
    let fd = std::os::fd::AsRawFd::as_raw_fd(&view);
    let int = size_of::<libc::c_int>() as libc::socklen_t;
    let small: libc::c_int = 4096;
    // SAFETY: a valid socket and an int option of its size.
    let set = unsafe {
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_SNDBUF,
            (&small as *const libc::c_int).cast(),
            int,
        )
    };
    assert_eq!(set, 0);
    let hello = thread::spawn(move || {
        let (id, _) = tree_proto::read_request(&mut peer).unwrap().unwrap();
        tree_proto::write_reply(&mut peer, id, Ok(&Reply::Hello { folders: 1 })).unwrap();
        peer
    });
    let view = Arc::new(TreeViewFs::new(view).unwrap());
    let mut peer = hello.join().unwrap();
    peer.set_write_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let (mut sndbuf, mut len): (libc::c_int, libc::socklen_t) = (0, int);
    // SAFETY: a valid socket and an int option of its size.
    let got = unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_SNDBUF,
            (&mut sndbuf as *mut libc::c_int).cast(),
            &mut len,
        )
    };
    assert_eq!(got, 0);
    #[cfg(target_os = "linux")]
    let queued = || {
        let mut n: libc::c_int = 0;
        // SAFETY: TIOCOUTQ writes one int: the bytes the send buffer holds.
        assert_eq!(unsafe { libc::ioctl(fd, libc::TIOCOUTQ, &mut n) }, 0);
        n
    };
    // macOS: a Unix stream queues at the receiver (the sender's SO_NWRITE
    // stays 0); the bytes the peer has not read yet.
    #[cfg(target_os = "macos")]
    let unread = std::os::fd::AsRawFd::as_raw_fd(&peer);
    #[cfg(target_os = "macos")]
    let queued = || {
        let mut n: libc::c_int = 0;
        // SAFETY: FIONREAD writes one int: the bytes ready to read.
        assert_eq!(unsafe { libc::ioctl(unread, libc::FIONREAD, &mut n) }, 0);
        n
    };
    let mut calls = Vec::new();
    #[cfg_attr(target_os = "linux", allow(unused_labels))]
    'fill: while queued() < sndbuf {
        let before = queued();
        let v = view.clone();
        calls.push(thread::spawn(move || v.getattr(CTX, 6, None).unwrap_err()));
        let start = std::time::Instant::now();
        while queued() == before {
            // macOS counts mbufs, not bytes: the stream is full before
            // SO_SNDBUF bytes wait; a request that does not arrive is
            // blocked on it.
            #[cfg(target_os = "macos")]
            if before > 0 && start.elapsed() > Duration::from_millis(500) {
                break 'fill;
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "a request is sent"
            );
            thread::sleep(Duration::from_millis(1));
        }
    }
    tree_proto::write_reply(&mut peer, 9_999, Ok(&Reply::Empty)).unwrap();
    for id in 0..3 {
        let data = Reply::Data(vec![1; tree_proto::MAX_DATA]);
        tree_proto::write_reply(&mut peer, id, Ok(&data)).unwrap();
    }
    let mut getattrs = 0;
    loop {
        match tree_proto::read_request(&mut peer).unwrap().unwrap().1 {
            Request::Getattr { node: 6 } => getattrs += 1,
            Request::Abort => break,
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(getattrs, calls.len());
    assert!(tree_proto::read_request(&mut peer).unwrap().is_none());
    for call in calls {
        assert_eq!(errno(call.join().unwrap()), libc::EIO);
    }
}

/// The jail's folders view (no poll there): requests one after another
/// pass; a second request in flight ends the view, fail closed.
#[test]
fn a_one_request_at_a_time_view_ends_on_a_second_request_in_flight() {
    let (view, peer) = Peer::new(1);
    let view = Arc::new(view.one_request_at_a_time());
    for node in [5, 6] {
        let v = view.clone();
        let call = thread::spawn(move || v.getattr(CTX, node, None).map(|(st, _)| st.st_ino));
        assert_eq!(
            peer.answer(Ok(&Reply::Attr(attr(node)))),
            Request::Getattr { node }
        );
        assert_eq!(call.join().unwrap().unwrap(), node);
    }

    let v = view.clone();
    let first = thread::spawn(move || v.getattr(CTX, 7, None).unwrap_err());
    assert_eq!(peer.next().1, Request::Getattr { node: 7 });
    let v = view.clone();
    let second = thread::spawn(move || v.getattr(CTX, 8, None).unwrap_err());
    // Not GETATTR 8: the second request never goes out.
    assert_eq!(peer.next().1, Request::Abort);
    assert!(peer.quiet());
    assert_eq!(errno(second.join().unwrap()), libc::EIO);
    assert_eq!(errno(first.join().unwrap()), libc::EIO);
}

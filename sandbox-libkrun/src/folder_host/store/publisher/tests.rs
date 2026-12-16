// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Each kernel operation the Python publisher (pyfuse3) served, against the
//! real writer connection of `publish.rs`. The FUSE decoding itself is tested
//! in `iii_filesystem::fuse_dev`.
use super::super::{Owner, Publisher};
use super::*;
use std::{fs, os::unix::fs::FileExt, thread::JoinHandle};

/// The test build's publisher process (`session::publisher_process`): a test binary
/// does not dispatch `__folder-publisher`, and libtest prints on fd 1, so
/// the device is on fd 2.
pub(in crate::folder_host::store) const PROCESS: &str =
    "folder_host::store::publisher::tests::publisher_process";
pub(in crate::folder_host::store) const PROCESS_ENV: &str = "III_TEST_PUBLISHER_PROCESS";
#[test]
fn publisher_process() {
    if std::env::var_os(PROCESS_ENV).is_none() {
        return;
    }
    use std::os::fd::FromRawFd;
    // SAFETY: `session::publisher_process` set fd 0 and fd 2 for this process only.
    let (rpc, device) = unsafe { (OwnedFd::from_raw_fd(0), OwnedFd::from_raw_fd(2)) };
    std::process::exit(serve(rpc, device));
}

fn ctx() -> Context {
    Context {
        uid: 0,
        gid: 0,
        pid: 0,
    }
}
fn errno<T>(result: io::Result<T>) -> Option<i32> {
    result.err().and_then(|e| e.raw_os_error())
}

struct Store {
    _dir: tempfile::TempDir,
    fd: File,
    owner: Owner,
}
fn store() -> Store {
    let dir = tempfile::tempdir().unwrap();
    let fd = File::open(dir.path()).unwrap();
    let owner = Owner::provision(&fd).unwrap();
    Store {
        _dir: dir,
        fd,
        owner,
    }
}
/// The publisher's side of a writer connection served by the store.
fn notes(publisher: Publisher) -> (Notes, JoinHandle<io::Result<()>>) {
    let (rpc, server) = UnixStream::pair().unwrap();
    let writer = thread::spawn(move || publisher.serve_writer(server));
    (Notes::new(rpc), writer)
}

/// What the kernel's read handler supplies: sequential output.
struct Out(Vec<u8>);
impl ZeroCopyWriter for Out {
    fn write_from(&mut self, f: &File, count: usize, off: u64) -> io::Result<usize> {
        let mut buf = vec![0; count];
        let n = f.read_at(&mut buf, off)?;
        self.0.extend_from_slice(&buf[..n]);
        Ok(n)
    }
    fn as_sequential_writer(&mut self) -> Option<&mut dyn io::Write> {
        Some(&mut self.0)
    }
}
/// What the kernel's write handler supplies: the request's data.
struct In(io::Cursor<Vec<u8>>);
impl ZeroCopyReader for In {
    fn read_to(&mut self, f: &File, count: usize, off: u64) -> io::Result<usize> {
        let mut buf = vec![0; count];
        let n = self.0.read(&mut buf)?;
        f.write_at(&buf[..n], off)
    }
    fn as_sequential_reader(&mut self) -> Option<&mut dyn io::Read> {
        Some(&mut self.0)
    }
}
fn read(fs: &Notes, handle: u64, size: u32, offset: u64) -> io::Result<Vec<u8>> {
    let mut out = Out(Vec::new());
    let n = fs.read(ctx(), handle, handle, &mut out, size, offset, None, 0)?;
    assert_eq!(n, out.0.len());
    Ok(out.0)
}
fn write(fs: &Notes, handle: u64, data: &[u8], offset: u64) -> io::Result<usize> {
    let mut r = In(io::Cursor::new(data.to_vec()));
    let size = data.len() as u32;
    fs.write(
        ctx(),
        handle,
        handle,
        &mut r,
        size,
        offset,
        None,
        false,
        false,
        0,
    )
}
fn create(
    fs: &Notes,
    parent: u64,
    name: &CStr,
    mode: u32,
) -> io::Result<(Entry, Option<u64>, OpenOptions)> {
    let flags = (libc::O_CREAT | libc::O_EXCL | libc::O_WRONLY) as u32;
    fs.create(
        ctx(),
        parent,
        name,
        mode,
        false,
        flags,
        0o022,
        Extensions::default(),
    )
}
fn names(fs: &Notes, offset: u64, room: usize) -> Vec<(u64, u64, Vec<u8>)> {
    let mut seen = Vec::new();
    fs.readdir_for_each(ctx(), ROOT, ROOT, 4096, offset, &mut |e: DirEntry<'_>| {
        if seen.len() == room {
            return Ok(0);
        }
        assert_eq!(e.type_, u32::from(libc::DT_REG));
        seen.push((e.ino, e.offset, e.name.to_vec()));
        Ok(1)
    })
    .unwrap();
    seen
}

#[test]
fn attributes_lookup_and_create_match_the_python_publisher() {
    let store = store();
    let (fs, writer) = notes(store.owner.publisher());
    // SAFETY: credential getters without arguments.
    let (uid, gid) = unsafe { (libc::geteuid(), libc::getegid()) };
    let (root, timeout) = fs.getattr(ctx(), ROOT, None).unwrap();
    assert_eq!(timeout, ZERO);
    assert_eq!(
        (root.st_mode, root.st_nlink, root.st_size),
        (libc::S_IFDIR | 0o770, 2, 0)
    );
    assert_eq!((root.st_uid, root.st_gid), (uid, gid));

    let (entry, handle, options) = create(&fs, ROOT, c"jan.csv", libc::S_IFREG | 0o644).unwrap();
    let node = entry.inode;
    assert_eq!((handle, options), (Some(node), OpenOptions::DIRECT_IO));
    assert_eq!(
        (entry.generation, entry.attr_timeout, entry.entry_timeout),
        (1, ZERO, ZERO)
    );
    assert_eq!(
        (entry.attr.st_mode, entry.attr.st_nlink),
        (libc::S_IFREG | 0o660, 1)
    );
    assert_eq!(
        (entry.attr.st_ino, entry.attr.st_size, entry.attr.st_uid),
        (node, 0, uid)
    );
    // The requested permission bits are not stored: every note is 0660.
    let (other, ..) = create(&fs, ROOT, c"feb.csv", 0).unwrap();
    assert_eq!(other.attr.st_mode, libc::S_IFREG | 0o660);

    assert_eq!(
        errno(create(&fs, node, c"x", libc::S_IFREG)),
        Some(libc::EACCES)
    );
    assert_eq!(
        errno(create(&fs, ROOT, c"x", libc::S_IFDIR)),
        Some(libc::EACCES)
    );
    assert_eq!(
        errno(create(&fs, ROOT, c"x", libc::S_IFIFO)),
        Some(libc::EACCES)
    );
    assert_eq!(
        errno(create(&fs, ROOT, c"jan.csv", libc::S_IFREG)),
        Some(libc::EEXIST)
    );
    for name in [c".IiI", c"..", c"."] {
        assert_eq!(
            errno(create(&fs, ROOT, name, libc::S_IFREG)),
            Some(libc::EACCES)
        );
    }

    assert_eq!(write(&fs, node, b"January", 0).unwrap(), 7);
    let found = fs.lookup(ctx(), ROOT, c"jan.csv").unwrap();
    assert_eq!(
        (found.inode, found.attr.st_size, found.generation),
        (node, 7, 1)
    );
    assert_eq!((found.attr_timeout, found.entry_timeout), (ZERO, ZERO));
    assert_eq!(fs.getattr(ctx(), node, None).unwrap().0.st_size, 7);
    assert_eq!(
        errno(fs.lookup(ctx(), node, c"jan.csv")),
        Some(libc::ENOTDIR)
    );
    for name in [c"absent", c".iii"] {
        assert_eq!(errno(fs.lookup(ctx(), ROOT, name)), Some(libc::ENOENT));
    }
    assert_eq!(errno(fs.getattr(ctx(), 99, None)), Some(libc::ENOENT));
    drop(fs);
    writer.join().unwrap().unwrap();
}

#[test]
fn open_read_write_and_truncate_reach_the_store() {
    let store = store();
    let (fs, writer) = notes(store.owner.publisher());
    let node = create(&fs, ROOT, c"note", libc::S_IFREG).unwrap().0.inode;
    assert_eq!(write(&fs, node, b"hello world", 0).unwrap(), 11);
    assert_eq!(write(&fs, node, b"W", 6).unwrap(), 1);

    assert_eq!(errno(fs.open(ctx(), ROOT, false, 0)), Some(libc::EISDIR));
    assert_eq!(errno(fs.open(ctx(), 99, false, 0)), Some(libc::ENOENT));
    let opened = fs.open(ctx(), node, false, libc::O_RDONLY as u32).unwrap();
    assert_eq!(opened, (Some(node), OpenOptions::DIRECT_IO));
    assert_eq!(read(&fs, node, 4096, 0).unwrap(), b"hello World");
    assert_eq!(read(&fs, node, 3, 2).unwrap(), b"llo");
    assert_eq!(read(&fs, node, 10, 100).unwrap(), b"");
    assert_eq!(errno(read(&fs, 99, 10, 0)), Some(libc::ENOENT));

    // Requests larger than one note are bounded, as the writer protocol is.
    let big = vec![7; MAX_SIZE];
    assert_eq!(write(&fs, node, &big, 0).unwrap(), MAX_SIZE);
    assert_eq!(read(&fs, node, u32::MAX, 0).unwrap().len(), MAX_SIZE);
    let mut never = In(io::Cursor::new(Vec::new()));
    let over = (MAX_SIZE + 1) as u32;
    let refused = fs.write(
        ctx(),
        node,
        node,
        &mut never,
        over,
        0,
        None,
        false,
        false,
        0,
    );
    assert_eq!(errno(refused), Some(libc::EFBIG));
    assert_eq!(
        errno(write(&fs, node, b"x", MAX_SIZE as u64)),
        Some(libc::EFBIG)
    );

    // open(O_TRUNC) truncates; ATOMIC_O_TRUNC sends it with the open.
    fs.open(ctx(), node, false, (libc::O_WRONLY | libc::O_TRUNC) as u32)
        .unwrap();
    assert_eq!(fs.getattr(ctx(), node, None).unwrap().0.st_size, 0);

    let mut attr = fs.getattr(ctx(), node, None).unwrap().0;
    attr.st_size = 5;
    let (after, _) = fs
        .setattr(ctx(), node, attr, None, SetattrValid::SIZE)
        .unwrap();
    assert_eq!(after.st_size, 5);
    assert_eq!(read(&fs, node, 10, 0).unwrap(), [0; 5]);
    // Not stored, but sent along with a size change: still a truncate.
    let along = SetattrValid::SIZE | SetattrValid::CTIME | SetattrValid::KILL_SUIDGID;
    attr.st_size = 2;
    assert_eq!(
        fs.setattr(ctx(), node, attr, Some(node), along)
            .unwrap()
            .0
            .st_size,
        2
    );
    for refused in [
        SetattrValid::MODE,
        SetattrValid::CTIME,
        SetattrValid::SIZE | SetattrValid::MODE,
        SetattrValid::SIZE | SetattrValid::UID,
        SetattrValid::SIZE | SetattrValid::GID,
        SetattrValid::SIZE | SetattrValid::ATIME,
        SetattrValid::SIZE | SetattrValid::MTIME,
        SetattrValid::SIZE | SetattrValid::ATIME_NOW,
        SetattrValid::SIZE | SetattrValid::MTIME_NOW,
    ] {
        let result = fs.setattr(ctx(), node, attr, None, refused);
        assert_eq!(errno(result), Some(libc::EOPNOTSUPP), "{refused:?}");
    }
    assert_eq!(fs.getattr(ctx(), node, None).unwrap().0.st_size, 2);
    attr.st_size = MAX_SIZE as i64 + 1;
    let result = fs.setattr(ctx(), node, attr, None, SetattrValid::SIZE);
    assert_eq!(errno(result), Some(libc::EFBIG));
    assert!(fs.release(ctx(), node, 0, node, false, false, None).is_ok());
    drop(fs);
    writer.join().unwrap().unwrap();
}

#[test]
fn the_directory_lists_notes_after_the_kernel_offset() {
    let store = store();
    let (fs, writer) = notes(store.owner.publisher());
    let a = create(&fs, ROOT, c"a", libc::S_IFREG).unwrap().0.inode;
    let b = create(&fs, ROOT, c"b", libc::S_IFREG).unwrap().0.inode;
    let (entry, ..) = create(&fs, ROOT, c"c", libc::S_IFREG).unwrap();
    let c = entry.inode;
    assert_eq!(
        fs.opendir(ctx(), ROOT, 0).unwrap(),
        (Some(ROOT), OpenOptions::empty())
    );
    assert_eq!(errno(fs.opendir(ctx(), a, 0)), Some(libc::ENOTDIR));
    let all = vec![
        (a, a, b"a".to_vec()),
        (b, b, b"b".to_vec()),
        (c, c, b"c".to_vec()),
    ];
    assert_eq!(names(&fs, 0, 9), all);
    assert_eq!(names(&fs, a, 9), all[1..]);
    // A full kernel buffer stops the listing; the next call resumes.
    assert_eq!(names(&fs, 0, 1), all[..1]);
    assert_eq!(names(&fs, c, 9), []);
    let mut none = |_: DirEntry<'_>| -> io::Result<usize> { unreachable!() };
    assert_eq!(
        errno(fs.readdir_for_each(ctx(), a, a, 4096, 0, &mut none)),
        Some(libc::ENOTDIR)
    );
    assert!(fs.releasedir(ctx(), ROOT, 0, ROOT).is_ok());
    drop(fs);
    writer.join().unwrap().unwrap();
}

#[test]
fn flush_and_fsync_ask_the_store_to_sync() {
    // No committed persistent store: the writer's EIO reaches close().
    let store = store();
    let (fs, writer) = notes(store.owner.publisher());
    assert_eq!(errno(fs.flush(ctx(), 2, 2, 0)), Some(libc::EIO));
    assert_eq!(errno(fs.fsync(ctx(), 2, false, 2)), Some(libc::EIO));
    drop(fs);
    writer.join().unwrap().unwrap();

    store
        .owner
        .persist_new(&store.fd, "image".as_ref())
        .unwrap();
    let (fs, writer) = notes(store.owner.publisher());
    let node = create(&fs, ROOT, c"kept", libc::S_IFREG).unwrap().0.inode;
    write(&fs, node, b"data", 0).unwrap();
    fs.flush(ctx(), node, node, 0).unwrap();
    fs.fsync(ctx(), node, true, node).unwrap();
    let st = fs.statfs(ctx(), ROOT).unwrap();
    assert_eq!((st.f_bsize, st.f_frsize, st.f_namemax), (4096, 4096, 255));
    drop(fs);
    writer.join().unwrap().unwrap();
}

/// A writer that answers each request with the next scripted frame.
fn scripted(frames: Vec<Vec<u8>>) -> (Notes, JoinHandle<()>) {
    let (rpc, mut server) = UnixStream::pair().unwrap();
    let task = thread::spawn(move || {
        for frame in frames {
            let mut len = [0; 4];
            if server.read_exact(&mut len).is_err() {
                return;
            }
            let mut body = vec![0; u32::from_be_bytes(len) as usize];
            server.read_exact(&mut body).unwrap();
            let _ = server.write_all(&frame);
        }
    });
    (Notes::new(rpc), task)
}
fn frame(answer: &[u8]) -> Vec<u8> {
    [&(answer.len() as u32).to_be_bytes()[..], answer].concat()
}

#[test]
fn a_store_errno_is_relayed_and_lost_framing_is_terminal() {
    let (fs, task) = scripted(vec![frame(br#"{"errno":28}"#), frame(br#"{"ok":3}"#)]);
    assert_eq!(errno(fs.getattr(ctx(), 2, None)), Some(libc::ENOSPC));
    assert_eq!(fs.getattr(ctx(), 2, None).unwrap().0.st_size, 3);
    task.join().unwrap();

    let lost = [
        Vec::new(),                  // the writer closed
        0u32.to_be_bytes().to_vec(), // empty frame
        ((FRAME + 1) as u32).to_be_bytes().to_vec(),
        frame(b"not json"),
        frame(br#"{"other":1}"#),
        frame(br#"{"ok":"text"}"#), // wrong type for a size
        frame(br#"{"errno":0}"#),
        frame(br#"{"errno":-5}"#),
        frame(br#"[1]"#),
    ];
    for answer in lost {
        let (fs, task) = scripted(vec![answer.clone()]);
        assert_eq!(
            errno(fs.getattr(ctx(), 2, None)),
            Some(libc::EIO),
            "{answer:?}"
        );
        task.join().unwrap();
        // The connection was shut down: the lifeline sees it at once.
        let rpc = fs.rpc.lock().unwrap();
        let mut fd = libc::pollfd {
            fd: rpc.as_raw_fd(),
            events: libc::POLLRDHUP,
            revents: 0,
        };
        // SAFETY: one live pollfd, no data consumed.
        assert_eq!(unsafe { libc::poll(&mut fd, 1, 0) }, 1);
        assert_ne!(fd.revents & libc::POLLHUP, 0);
    }
}

#[test]
fn the_lifeline_returns_when_the_writer_hangs_up() {
    let (local, remote) = UnixStream::pair().unwrap();
    let watch = thread::spawn(move || hangup(&local));
    thread::sleep(Duration::from_millis(50));
    assert!(!watch.is_finished());
    drop(remote);
    watch.join().unwrap();
}

#[test]
fn the_mode_refuses_a_device_that_is_not_fuse_before_ready() {
    let (endpoint, mut store) = UnixStream::pair().unwrap();
    let (device, _other) = UnixStream::pair().unwrap();
    assert_eq!(serve(endpoint.into(), device.into()), 1);
    let mut ready = Vec::new();
    store.read_to_end(&mut ready).unwrap();
    assert!(ready.is_empty(), "no P before the device is checked");
    let null = File::open("/dev/null").unwrap();
    let (endpoint, _store) = UnixStream::pair().unwrap();
    assert_eq!(serve(endpoint.into(), null.into()), 1);
}

/// A real kernel mount through fusermount3, as the session does but without
/// `allow_other`. Needs /dev/fuse and fusermount3: run with `--ignored`.
#[test]
#[ignore]
fn kernel_fuse_mount_serves_the_python_witness_operations() {
    use crate::sealed::handoff::packet;
    use std::os::unix::process::CommandExt;
    let store = store();
    let dir = tempfile::tempdir().unwrap();
    let mnt = dir.path().join("notes");
    fs::create_dir(&mnt).unwrap();
    let (local, comm) = UnixStream::pair().unwrap();
    local.set_read_timeout(Some(LIMIT)).unwrap();
    let mut mount = std::process::Command::new("/usr/bin/fusermount3");
    mount
        .env_clear()
        .env("_FUSE_COMMFD", "1")
        .args(["-o", "rw,nosuid,nodev,noexec,default_permissions", "--"])
        .arg(&mnt)
        .stdout(OwnedFd::from(comm));
    // SAFETY: async-signal-safe syscall only.
    unsafe {
        mount.pre_exec(|| {
            libc::syscall(
                libc::SYS_close_range,
                3u32,
                u32::MAX,
                libc::CLOSE_RANGE_CLOEXEC,
            );
            Ok(())
        });
    }
    let mut mount = mount.spawn().unwrap();
    let (_, fds) = packet::receive(&local, &mut [0]).unwrap();
    let [device]: [File; 1] = fds.try_into().unwrap();
    assert!(mount.wait().unwrap().success());

    // The process `Session::start` runs, here this test binary's own serving test.
    let (mut rpc, peer) = UnixStream::pair().unwrap();
    rpc.set_read_timeout(Some(LIMIT)).unwrap();
    let mut child = super::super::session::publisher_process(peer, device)
        .spawn()
        .unwrap();
    let mut ready = [0];
    rpc.read_exact(&mut ready).unwrap();
    assert_eq!(&ready, b"P");
    rpc.set_read_timeout(None).unwrap();
    let publisher = store.owner.publisher();
    let writer = thread::spawn(move || publisher.serve_writer(rpc));

    // The R7 witness: create exclusively, write, list, reopen, stat, pread.
    let path = mnt.join("witness.txt");
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .unwrap();
    f.write_all(b"sixteen bytes!!\n").unwrap();
    drop(f);
    let listed: Vec<_> = fs::read_dir(&mnt)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(listed, ["witness.txt"]);
    let f = File::open(&path).unwrap();
    assert_eq!(f.metadata().unwrap().len(), 16);
    let mut buf = [0; 7];
    assert_eq!(f.read_at(&mut buf, 8).unwrap(), 7);
    assert_eq!(&buf, b"bytes!!");
    drop(f);
    let meta = fs::metadata(&mnt).unwrap();
    assert_eq!(meta.mode(), libc::S_IFDIR | 0o770);
    assert_eq!(fs::metadata(&path).unwrap().mode(), libc::S_IFREG | 0o660);
    // statfs: the jail launcher's check, here for the RW mount.
    let mut st = std::mem::MaybeUninit::<libc::statfs>::uninit();
    let c = std::ffi::CString::new(mnt.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: valid C path and writable output, read only on success.
    assert_eq!(unsafe { libc::statfs(c.as_ptr(), st.as_mut_ptr()) }, 0);
    let st = unsafe { st.assume_init() };
    assert_eq!((st.f_type, st.f_bsize), (0x65735546, 4096));
    // open(O_TRUNC), then ftruncate and truncate(2).
    let f = fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(&path)
        .unwrap();
    assert_eq!(f.metadata().unwrap().len(), 0);
    f.write_at(b"abc", 0).unwrap();
    // Neither sends a stored time with the size: both are plain truncates.
    f.set_len(1).unwrap();
    drop(f);
    let c = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: valid C path.
    assert_eq!(unsafe { libc::truncate(c.as_ptr(), 2) }, 0);
    assert_eq!(fs::read(&path).unwrap(), b"a\0");
    // Not served, as in Python: no directories, removal or renames.
    assert!(fs::create_dir(mnt.join("dir")).is_err());
    assert!(fs::remove_file(&path).is_err());
    assert!(fs::rename(&path, mnt.join("renamed")).is_err());

    let status = std::process::Command::new("/usr/bin/fusermount3")
        .env_clear()
        .args(["-u", "--"])
        .arg(&mnt)
        .status()
        .unwrap();
    assert!(status.success());
    // Unmount ends the connection with ENODEV: the only clean end.
    assert!(child.wait().unwrap().success());
    writer.join().unwrap().unwrap();
}

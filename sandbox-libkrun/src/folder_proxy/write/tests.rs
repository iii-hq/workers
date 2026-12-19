//! D's operations on temporary folders, through C's `Tree`.
use super::*;
use iii_filesystem::tree_proto::{self, Attr, Request};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

const RW: u64 = 2;
const RO: u64 = 3;
const RW2: u64 = 4;
const WR: u32 = libc::O_WRONLY as u32;
const RDWR: u32 = libc::O_RDWR as u32;
const RDONLY: u32 = libc::O_RDONLY as u32;
const TRUNC: u32 = libc::O_TRUNC as u32;
const NOW: Time = Time { sec: 0, nsec: 0 };

struct Env {
    _dir: tempfile::TempDir,
    rw: PathBuf,
    ro: PathBuf,
    rw2: PathBuf,
    t: Tree,
}

/// Folder 0 (node 2) RW, folder 1 (node 3) RO, folder 2 (node 4) RW. In
/// folder 0, `state` is a reserved (empty) directory. `max_nodes` counts
/// nodes other than the roots.
fn env_with(max_nodes: usize) -> Env {
    let dir = tempfile::tempdir().unwrap();
    let [rw, ro, rw2] = ["rw", "ro", "rw2"].map(|n| dir.path().join(n));
    for d in [&rw, &ro, &rw2] {
        fs::create_dir(d).unwrap();
    }
    fs::create_dir(rw.join("state")).unwrap();
    fs::write(ro.join("file"), b"ro data").unwrap();
    fs::create_dir(ro.join("dir")).unwrap();
    let roots = [(&rw, false), (&ro, true), (&rw2, false)]
        .map(|(p, ro)| (OwnedFd::from(File::open(p).unwrap()), ro));
    let state = stat(&File::open(rw.join("state")).unwrap()).unwrap().id;
    let t = Tree::new(roots.into(), [state].into(), max_nodes).unwrap();
    Env {
        _dir: dir,
        rw,
        ro,
        rw2,
        t,
    }
}

fn env() -> Env {
    env_with(1 << 20)
}

/// LOOKUP as C's `read` does it: walk, admit, remember.
fn lookup(t: &Tree, parent: u64, name: &[u8]) -> Result<u64, Errno> {
    let w = t.walk(parent)?;
    let fd = t.admit(&w.object, name)?.ok_or(libc::ENOENT)?;
    Ok(t.remember(parent, name, &fd)?.node)
}

/// C's OPEN, which calls `opened_for_write`.
fn open(t: &Tree, node: u64, flags: u32) -> Result<u64, Errno> {
    match super::super::read::open(t, node, flags)? {
        Reply::Handle(h) => Ok(h),
        other => panic!("not a handle: {other:?}"),
    }
}

fn mode(p: &Path) -> u32 {
    fs::symlink_metadata(p).unwrap().mode() & 0o7777
}

fn created(r: Result<Reply, Errno>) -> (Attr, u64) {
    match r {
        Ok(Reply::Created(a, h)) => (a, h),
        other => panic!("not created: {other:?}"),
    }
}

fn entry(r: Result<Reply, Errno>) -> Attr {
    match r {
        Ok(Reply::Entry(a)) => a,
        other => panic!("not an entry: {other:?}"),
    }
}

fn written(r: Result<Reply, Errno>) -> u32 {
    match r {
        Ok(Reply::Written(n)) => n,
        other => panic!("not written: {other:?}"),
    }
}

fn attr(r: Result<Reply, Errno>) -> Attr {
    match r {
        Ok(Reply::Attr(a)) => a,
        other => panic!("not an attr: {other:?}"),
    }
}

fn err(r: Result<Reply, Errno>) -> Errno {
    match r {
        Err(e) => e,
        Ok(reply) => panic!("not an error: {reply:?}"),
    }
}

fn size(t: &Tree, node: u64, size: u64) -> Result<Reply, Errno> {
    setattr(t, node, set::SIZE, 0, size, NOW, NOW)
}

fn chmod_node(t: &Tree, node: u64, mode: u32) -> Result<Reply, Errno> {
    setattr(t, node, set::MODE, mode, 0, NOW, NOW)
}

fn mkfifo(p: &Path) {
    let c = CString::new(p.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: a NUL-terminated path.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o644) }, 0);
}

// ---- create ----

#[test]
fn create_makes_a_regular_file_with_the_exact_mode_and_a_writable_handle() {
    let e = env();
    let (a, h) = created(create(&e.t, RW, b"new", 0o666, RDWR));
    let p = e.rw.join("new");
    // The proxy's umask (002 or 022) plays no part.
    assert_eq!(mode(&p), 0o666);
    assert_eq!(a.mode, crate::folder_proxy::sys::mode::S_IFREG | 0o666);
    assert_eq!((a.size, a.nlink), (0, 1));
    assert_eq!(e.t.recorded(), 1);
    assert_eq!(written(write(&e.t, h, 0, b"hello")), 5);
    // Write-through: the host sees it before any fsync.
    assert_eq!(fs::read(&p).unwrap(), b"hello");
}

#[test]
fn create_clears_set_id_bits() {
    let e = env();
    created(create(&e.t, RW, b"suid", 0o6755, WR));
    assert_eq!(mode(&e.rw.join("suid")), 0o755);
    created(create(&e.t, RW, b"setuid", 0o4755, WR));
    assert_eq!(mode(&e.rw.join("setuid")), 0o755);
}

#[test]
fn create_opens_an_existing_file_and_honours_excl_and_trunc() {
    let e = env();
    fs::write(e.rw.join("f"), b"old data").unwrap();
    assert_eq!(
        err(create(&e.t, RW, b"f", 0o600, WR | libc::O_EXCL as u32)),
        libc::EEXIST
    );
    let (a, h) = created(create(&e.t, RW, b"f", 0o600, RDWR));
    assert_eq!(a.size, 8);
    // An existing file keeps its mode.
    assert_ne!(mode(&e.rw.join("f")), 0o600);
    assert_eq!(written(write(&e.t, h, 0, b"NEW")), 3);
    assert_eq!(fs::read(e.rw.join("f")).unwrap(), b"NEW data");
    let (a, _) = created(create(&e.t, RW, b"f", 0o600, WR | TRUNC));
    assert_eq!(a.size, 0);
    assert_eq!(fs::read(e.rw.join("f")).unwrap(), b"");
}

#[test]
fn create_append_writes_at_the_end() {
    let e = env();
    fs::write(e.rw.join("log"), b"one").unwrap();
    let (_, h) = created(create(&e.t, RW, b"log", 0o600, WR | libc::O_APPEND as u32));
    written(write(&e.t, h, 0, b"two"));
    assert_eq!(fs::read(e.rw.join("log")).unwrap(), b"onetwo");
}

#[test]
fn create_refuses_hidden_existing_names_and_directories() {
    let e = env();
    std::os::unix::fs::symlink("/etc/passwd", e.rw.join("link")).unwrap();
    mkfifo(&e.rw.join("fifo"));
    fs::create_dir(e.rw.join("dir")).unwrap();
    for name in [&b"link"[..], b"fifo", b"state"] {
        assert_eq!(err(create(&e.t, RW, name, 0o644, WR)), libc::EACCES);
    }
    assert_eq!(err(create(&e.t, RW, b"dir", 0o644, WR)), libc::EISDIR);
    assert!(
        fs::symlink_metadata(e.rw.join("link"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
}

#[test]
fn create_and_mkdir_refuse_a_bad_access_mode_and_top() {
    let e = env();
    assert_eq!(
        err(create(&e.t, RW, b"x", 0o644, libc::O_ACCMODE as u32)),
        libc::EINVAL
    );
    assert_eq!(err(create(&e.t, TOP, b"x", 0o644, WR)), libc::EROFS);
    assert_eq!(err(mkdir(&e.t, TOP, b"x", 0o755)), libc::EROFS);
    assert_eq!(
        err(setattr(&e.t, TOP, set::MODE, 0o777, 0, NOW, NOW)),
        libc::EROFS
    );
    assert!(!e.rw.join("x").exists());
}

#[test]
fn a_full_node_table_is_enfile_and_leaves_nothing_on_the_host() {
    // One node besides the roots.
    let e = env_with(1);
    created(create(&e.t, RW, b"one", 0o644, WR));
    assert_eq!(err(create(&e.t, RW, b"two", 0o644, WR)), libc::ENFILE);
    assert_eq!(err(mkdir(&e.t, RW, b"dir", 0o755)), libc::ENFILE);
    assert!(!e.rw.join("two").exists());
    assert!(!e.rw.join("dir").exists());
}

// ---- mkdir ----

#[test]
fn mkdir_makes_a_directory_with_the_exact_mode_and_no_set_id() {
    let e = env();
    let a = entry(mkdir(&e.t, RW, b"d", 0o777));
    assert_eq!(mode(&e.rw.join("d")), 0o777);
    assert_eq!(a.mode, crate::folder_proxy::sys::mode::S_IFDIR | 0o777);
    // Sticky stays; the asked set-ID bits go.
    let sub = lookup(&e.t, RW, b"d").unwrap();
    entry(mkdir(&e.t, sub, b"s", 0o7777));
    assert_eq!(mode(&e.rw.join("d/s")), 0o1777);
    entry(mkdir(&e.t, sub, b"asked", 0o2755));
    assert_eq!(mode(&e.rw.join("d/asked")), 0o755);
    // A set-group-ID parent passes its bit on (host inheritance, rev 3.5d).
    // macOS (BSD) passes the group on, never the bit.
    #[cfg(target_os = "linux")]
    let g = 0o2000;
    #[cfg(target_os = "macos")]
    let g = 0;
    fs::set_permissions(e.rw.join("d"), fs::Permissions::from_mode(0o2777)).unwrap();
    let a = entry(mkdir(&e.t, sub, b"g", 0o755));
    assert_eq!(mode(&e.rw.join("d/g")), g | 0o755);
    assert_eq!(a.mode, crate::folder_proxy::sys::mode::S_IFDIR | g | 0o755);
    // A mode with no owner bits still works (Linux: the fd is O_PATH;
    // macOS: made u+rwx, then the chmod); g+s is the parent's.
    entry(mkdir(&e.t, sub, b"none", 0));
    assert_eq!(mode(&e.rw.join("d/none")), g);
    assert_eq!(err(mkdir(&e.t, RW, b"d", 0o755)), libc::EEXIST);
}

// ---- write ----

#[test]
fn write_lands_at_the_offset() {
    let e = env();
    let (_, h) = created(create(&e.t, RW, b"f", 0o644, RDWR));
    written(write(&e.t, h, 4, b"tail"));
    assert_eq!(fs::read(e.rw.join("f")).unwrap(), b"\0\0\0\0tail");
    assert_eq!(written(write(&e.t, h, 0, b"")), 0);
    assert_eq!(err(write(&e.t, h, u64::MAX, b"x")), libc::EFBIG);
    assert_eq!(err(write(&e.t, h, i64::MAX as u64, b"x")), libc::EFBIG);
}

#[test]
fn a_sparse_five_gib_file_takes_writes_above_four_gib() {
    let e = env();
    let (a, h) = created(create(&e.t, RW, b"big", 0o644, RDWR));
    let five = 5u64 << 30;
    let at = (4u64 << 30) + (512 << 20) + 3;
    assert_eq!(attr(size(&e.t, a.node, five)).size, five);
    assert_eq!(written(write(&e.t, h, at, b"above 4 GiB")), 11);
    let host = File::open(e.rw.join("big")).unwrap();
    let mut back = [0u8; 11];
    host.read_exact_at(&mut back, at).unwrap();
    assert_eq!(&back, b"above 4 GiB");
    let meta = host.metadata().unwrap();
    assert_eq!(meta.len(), five);
    // Sparse: far less than 5 GiB on disk.
    assert!(meta.blocks() * 512 < 1 << 20, "{} blocks", meta.blocks());
}

#[test]
fn a_moved_file_is_stale_for_write_and_setattr() {
    let e = env();
    let (a, h) = created(create(&e.t, RW, b"f", 0o644, RDWR));
    fs::rename(e.rw.join("f"), e.rw2.join("f")).unwrap();
    assert_eq!(err(write(&e.t, h, 0, b"x")), libc::ESTALE);
    assert_eq!(err(size(&e.t, a.node, 0)), libc::ESTALE);
    assert_eq!(err(fsync(&e.t, h, false)), libc::ESTALE);
    assert_eq!(fs::read(e.rw2.join("f")).unwrap(), b"");
}

// ---- nlink > 1 ----

#[test]
fn a_shared_file_refuses_write_at_open() {
    let e = env();
    fs::write(e.rw.join("shared"), b"store").unwrap();
    fs::hard_link(e.rw.join("shared"), e.rw2.join("outside")).unwrap();
    let node = lookup(&e.t, RW, b"shared").unwrap();
    // Read is allowed.
    open(&e.t, node, RDONLY).unwrap();
    for flags in [WR, RDWR, WR | TRUNC, RDONLY | TRUNC] {
        assert_eq!(open(&e.t, node, flags), Err(libc::EPERM), "{flags:o}");
    }
    for flags in [WR, RDWR, WR | TRUNC] {
        assert_eq!(err(create(&e.t, RW, b"shared", 0o644, flags)), libc::EPERM);
    }
    assert_eq!(fs::read(e.rw2.join("outside")).unwrap(), b"store");
}

#[test]
fn a_file_shared_after_open_refuses_each_write() {
    let e = env();
    let (_, h) = created(create(&e.t, RW, b"f", 0o644, RDWR));
    written(write(&e.t, h, 0, b"mine"));
    fs::hard_link(e.rw.join("f"), e.rw2.join("outside")).unwrap();
    assert_eq!(err(write(&e.t, h, 0, b"evil")), libc::EPERM);
    assert_eq!(fs::read(e.rw2.join("outside")).unwrap(), b"mine");
}

#[test]
fn a_shared_file_refuses_every_setattr() {
    let e = env();
    fs::write(e.rw.join("shared"), b"store").unwrap();
    fs::hard_link(e.rw.join("shared"), e.rw.join("twin")).unwrap();
    let before = mode(&e.rw.join("shared"));
    let node = lookup(&e.t, RW, b"shared").unwrap();
    let t = Time { sec: 7, nsec: 0 };
    for valid in [set::SIZE, set::MODE, set::ATIME, set::MTIME, set::MTIME_NOW] {
        assert_eq!(
            err(setattr(&e.t, node, valid, 0o777, 0, t, t)),
            libc::EPERM,
            "{valid}"
        );
    }
    assert_eq!(fs::read(e.rw.join("shared")).unwrap(), b"store");
    assert_eq!(mode(&e.rw.join("shared")), before);
    // A no-op setattr is a getattr.
    assert_eq!(attr(setattr(&e.t, node, 0, 0, 0, t, t)).nlink, 2);
    // Rename and unlink change only the link in the tree.
    rename(&e.t, (RW, b"twin"), (RW, b"moved"), 0).unwrap();
    unlink(&e.t, RW, b"moved").unwrap();
    assert_eq!(attr(size(&e.t, node, 1)).size, 1);
}

// ---- setattr ----

#[test]
fn setattr_sets_size_mode_and_times() {
    let e = env();
    fs::write(e.rw.join("f"), b"0123456789").unwrap();
    let node = lookup(&e.t, RW, b"f").unwrap();
    assert_eq!(attr(size(&e.t, node, 4)).size, 4);
    assert_eq!(fs::read(e.rw.join("f")).unwrap(), b"0123");
    // Adding a set-ID bit is EPERM, and nothing changes (rev 3.5).
    let before = mode(&e.rw.join("f"));
    for set_id in [0o4755, 0o2755, 0o6777] {
        assert_eq!(err(chmod_node(&e.t, node, set_id)), libc::EPERM);
        let both = set::MODE | set::SIZE;
        assert_eq!(
            err(setattr(&e.t, node, both, set_id, 1, NOW, NOW)),
            libc::EPERM
        );
        assert_eq!(mode(&e.rw.join("f")), before);
        assert_eq!(fs::read(e.rw.join("f")).unwrap(), b"0123");
    }
    let a = attr(chmod_node(&e.t, node, 0o777));
    assert_eq!(a.mode, crate::folder_proxy::sys::mode::S_IFREG | 0o777);
    assert_eq!(mode(&e.rw.join("f")), 0o777);
    attr(chmod_node(&e.t, node, 0o755));
    assert_eq!(mode(&e.rw.join("f")), 0o755);
    // A mode with no owner bits, then back: chmod needs no open. macOS:
    // the probe needs read or execute (`sys/macos.rs`): x only, then back.
    #[cfg(target_os = "linux")]
    let bare = 0;
    #[cfg(target_os = "macos")]
    let bare = 0o100;
    attr(chmod_node(&e.t, node, bare));
    assert_eq!(mode(&e.rw.join("f")), bare);
    attr(chmod_node(&e.t, node, 0o644));
    let at = Time {
        sec: 1_000_000,
        nsec: 5,
    };
    let mt = Time {
        sec: 2_000_000,
        nsec: 7,
    };
    let a = attr(setattr(&e.t, node, set::ATIME | set::MTIME, 0, 0, at, mt));
    assert_eq!((a.atime, a.mtime), (at, mt));
    let m = fs::metadata(e.rw.join("f")).unwrap();
    assert_eq!(
        (m.atime(), m.mtime(), m.mtime_nsec()),
        (1_000_000, 2_000_000, 7)
    );
    // MTIME_NOW wins over a given time; ATIME stays.
    let now = set::MTIME | set::MTIME_NOW;
    let a = attr(setattr(&e.t, node, now, 0, 0, NOW, mt));
    assert!(a.mtime.sec > 2_000_000);
    assert_eq!(a.atime, at);
    // Size, mode and times on a directory.
    let d = entry(mkdir(&e.t, RW, b"d", 0o755)).node;
    assert_eq!(err(size(&e.t, d, 0)), libc::EISDIR);
    assert_eq!(err(chmod_node(&e.t, d, 0o3700)), libc::EPERM);
    assert_eq!(mode(&e.rw.join("d")), 0o755);
    attr(chmod_node(&e.t, d, 0o1700));
    assert_eq!(mode(&e.rw.join("d")), 0o1700);
    attr(setattr(&e.t, d, set::MTIME, 0, 0, NOW, mt));
    assert_eq!(fs::metadata(e.rw.join("d")).unwrap().mtime(), 2_000_000);
    // A folder root takes mode and times.
    attr(chmod_node(&e.t, RW, 0o750));
    assert_eq!(mode(&e.rw), 0o750);
    assert_eq!(err(size(&e.t, RW, 0)), libc::EISDIR);
    assert_eq!(err(setattr(&e.t, node, 64, 0, 0, NOW, NOW)), libc::EINVAL);
}

/// Rev 3.5e: a directory's MODE may keep or clear its own set-ID bits (the
/// attributes show them, and chmod tools send them back), never add one. A
/// file's MODE with set-user-ID, or set-group-ID with group execute, is
/// EPERM; clearing works.
#[test]
fn setattr_keeps_or_clears_set_id_bits_but_never_adds_one() {
    let e = env();
    let perm = |a: Attr| a.mode & 0o7777;
    // A shared project directory with g+s: `chmod u+x` keeps g+s.
    fs::create_dir(e.rw.join("g")).unwrap();
    fs::set_permissions(e.rw.join("g"), fs::Permissions::from_mode(0o2655)).unwrap();
    let g = lookup(&e.t, RW, b"g").unwrap();
    let shown = perm(attr(setattr(&e.t, g, 0, 0, 0, NOW, NOW)));
    assert_eq!(shown, 0o2655);
    assert_eq!(perm(attr(chmod_node(&e.t, g, shown | 0o100))), 0o2755);
    assert_eq!(mode(&e.rw.join("g")), 0o2755);
    assert_eq!(perm(attr(chmod_node(&e.t, g, 0o2775))), 0o2775);
    assert_eq!(mode(&e.rw.join("g")), 0o2775);
    // Clearing g+s passes; adding it back is EPERM.
    assert_eq!(perm(attr(chmod_node(&e.t, g, 0o755))), 0o755);
    assert_eq!(mode(&e.rw.join("g")), 0o755);
    assert_eq!(err(chmod_node(&e.t, g, 0o2755)), libc::EPERM);
    assert_eq!(mode(&e.rw.join("g")), 0o755);

    // A plain 0755 file: 04755 is EPERM, nothing changes.
    fs::write(e.rw.join("f"), b"data").unwrap();
    fs::set_permissions(e.rw.join("f"), fs::Permissions::from_mode(0o755)).unwrap();
    let f = lookup(&e.t, RW, b"f").unwrap();
    assert_eq!(err(chmod_node(&e.t, f, 0o4755)), libc::EPERM);
    assert_eq!(mode(&e.rw.join("f")), 0o755);
    assert_eq!(fs::read(e.rw.join("f")).unwrap(), b"data");

    // A set-user-ID file: keeping the bit is EPERM (`chmod u+x` too), and
    // so is SIZE with it; nothing changes. Clearing works.
    fs::set_permissions(e.rw.join("f"), fs::Permissions::from_mode(0o4755)).unwrap();
    for keep in [0o4755 | 0o100, 0o4700, 0o6700] {
        assert_eq!(err(chmod_node(&e.t, f, keep)), libc::EPERM, "{keep:o}");
        let both = set::MODE | set::SIZE;
        assert_eq!(err(setattr(&e.t, f, both, keep, 1, NOW, NOW)), libc::EPERM);
        assert_eq!(mode(&e.rw.join("f")), 0o4755);
        assert_eq!(fs::read(e.rw.join("f")).unwrap(), b"data");
    }
    assert_eq!(perm(attr(chmod_node(&e.t, f, 0o700))), 0o700);
    assert_eq!(mode(&e.rw.join("f")), 0o700);
    // A set-group-ID file with g+x: keeping is EPERM, clearing works.
    fs::set_permissions(e.rw.join("f"), fs::Permissions::from_mode(0o2755)).unwrap();
    assert_eq!(err(chmod_node(&e.t, f, 0o2755)), libc::EPERM);
    assert_eq!(mode(&e.rw.join("f")), 0o2755);
    assert_eq!(perm(attr(chmod_node(&e.t, f, 0o755))), 0o755);
    assert_eq!(mode(&e.rw.join("f")), 0o755);
    // Rev 3.5e: set-group-ID without g+x grants nothing and passes;
    // set-user-ID never does.
    fs::set_permissions(e.rw.join("f"), fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(err(chmod_node(&e.t, f, 0o2755)), libc::EPERM);
    assert_eq!(err(chmod_node(&e.t, f, 0o4644)), libc::EPERM);
    assert_eq!(mode(&e.rw.join("f")), 0o644);
    assert_eq!(perm(attr(chmod_node(&e.t, f, 0o2644))), 0o2644);
    assert_eq!(mode(&e.rw.join("f")), 0o2644);

    // A plain directory: adding g+s is EPERM.
    let d = entry(mkdir(&e.t, RW, b"d", 0o755)).node;
    assert_eq!(err(chmod_node(&e.t, d, 0o2755)), libc::EPERM);
    assert_eq!(mode(&e.rw.join("d")), 0o755);
}

/// Rev 3.5e: a write or a truncation of a 0o6745 file. The guest kernel
/// sends SETATTR MODE (with the file type) without set-user-ID first; the
/// host's write or truncation clears that bit too. Both pass and the file
/// ends 0o2745.
#[test]
fn a_write_or_truncation_of_a_set_id_file_passes_and_keeps_set_group_id() {
    let e = env();
    const KILLPRIV: u32 = crate::folder_proxy::sys::mode::S_IFREG | 0o2745;
    let p = e.rw.join("f");
    fs::write(&p, b"data").unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o6745)).unwrap();
    let f = lookup(&e.t, RW, b"f").unwrap();
    let h = open(&e.t, f, RDWR).unwrap();
    assert_eq!(attr(chmod_node(&e.t, f, KILLPRIV)).mode & 0o7777, 0o2745);
    // A write clears set-user-ID; Linux keeps a set-group-ID without group
    // execute, macOS clears it too.
    #[cfg(target_os = "linux")]
    let kept = 0o2745;
    #[cfg(target_os = "macos")]
    let kept = 0o745;
    assert_eq!(written(write(&e.t, h, 0, b"DATA")), 4);
    assert_eq!(fs::read(&p).unwrap(), b"DATA");
    assert_eq!(mode(&p), kept);
    // A write alone: the host clears set-user-ID the same way.
    fs::set_permissions(&p, fs::Permissions::from_mode(0o6745)).unwrap();
    assert_eq!(written(write(&e.t, h, 4, b"!")), 1);
    assert_eq!(mode(&p), kept);

    fs::set_permissions(&p, fs::Permissions::from_mode(0o6745)).unwrap();
    let both = set::MODE | set::SIZE;
    let a = attr(setattr(&e.t, f, both, KILLPRIV, 1, NOW, NOW));
    assert_eq!((a.mode & 0o7777, a.size), (0o2745, 1));
    assert_eq!(fs::read(&p).unwrap(), b"D");
    assert_eq!(mode(&p), 0o2745);
}

#[cfg(target_os = "linux")]
#[test]
fn chmod_through_proc_acts_on_the_walked_object() {
    let e = env();
    fs::write(e.rw.join("f"), b"").unwrap();
    let w = e.t.walk(lookup(&e.t, RW, b"f").unwrap()).unwrap();
    chmod_proc(w.object.as_fd(), 0o710).unwrap();
    assert_eq!(mode(&e.rw.join("f")), 0o710);
}

// ---- rename ----

#[test]
fn rename_moves_replaces_exchanges_and_keeps_nodes() {
    let e = env();
    fs::write(e.rw.join("a"), b"A").unwrap();
    fs::write(e.rw.join("b"), b"B").unwrap();
    let d = entry(mkdir(&e.t, RW, b"d", 0o755)).node;
    let a = lookup(&e.t, RW, b"a").unwrap();
    let h = open(&e.t, a, RDWR).unwrap();
    rename(&e.t, (RW, b"a"), (d, b"a2"), 0).unwrap();
    assert_eq!(fs::read(e.rw.join("d/a2")).unwrap(), b"A");
    // The node and its handle follow the rename.
    written(write(&e.t, h, 1, b"!"));
    assert_eq!(fs::read(e.rw.join("d/a2")).unwrap(), b"A!");
    assert_eq!(attr(size(&e.t, a, 1)).size, 1);
    assert_eq!(
        err(rename(&e.t, (d, b"a2"), (RW, b"b"), RENAME_NOREPLACE)),
        libc::EEXIST
    );
    rename(&e.t, (d, b"a2"), (RW, b"b"), RENAME_EXCHANGE).unwrap();
    assert_eq!(fs::read(e.rw.join("b")).unwrap(), b"A");
    assert_eq!(fs::read(e.rw.join("d/a2")).unwrap(), b"B");
    assert_eq!(
        err(rename(&e.t, (RW, b"b"), (RW, b"none"), RENAME_EXCHANGE)),
        libc::ENOENT
    );
    rename(&e.t, (RW, b"b"), (d, b"a2"), 0).unwrap();
    assert_eq!(fs::read(e.rw.join("d/a2")).unwrap(), b"A");
    assert!(!e.rw.join("b").exists());
    assert_eq!(
        err(rename(&e.t, (RW, b"none"), (RW, b"x"), 0)),
        libc::ENOENT
    );
    for flags in [4, RENAME_NOREPLACE | RENAME_EXCHANGE] {
        assert_eq!(
            err(rename(&e.t, (d, b"a2"), (RW, b"x"), flags)),
            libc::EINVAL
        );
    }
}

#[test]
fn rename_across_folders_is_exdev_and_a_root_is_ebusy() {
    let e = env();
    fs::write(e.rw.join("a"), b"A").unwrap();
    assert_eq!(err(rename(&e.t, (RW, b"a"), (RW2, b"a"), 0)), libc::EXDEV);
    assert_eq!(err(rename(&e.t, (RW, b"a"), (RO, b"a"), 0)), libc::EXDEV);
    assert_eq!(err(rename(&e.t, (TOP, b"0"), (TOP, b"9"), 0)), libc::EBUSY);
    assert_eq!(err(rename(&e.t, (RW, b"a"), (TOP, b"1"), 0)), libc::EBUSY);
    assert_eq!(err(unlink(&e.t, TOP, b"0")), libc::EBUSY);
    assert_eq!(err(rmdir(&e.t, TOP, b"0")), libc::EBUSY);
    assert!(e.rw.join("a").exists());
}

#[test]
fn rename_refuses_hidden_sources_and_targets() {
    let e = env();
    fs::write(e.rw.join("a"), b"A").unwrap();
    fs::create_dir(e.rw.join("empty")).unwrap();
    std::os::unix::fs::symlink("/etc", e.rw.join("link")).unwrap();
    mkfifo(&e.rw.join("fifo"));
    fs::write(e.rw.join(".iii"), b"state").unwrap();
    // A hidden target: EACCES (the reserved `state` is an empty directory).
    for target in [&b"link"[..], b"fifo", b".iii", b".IiI"] {
        assert_eq!(err(rename(&e.t, (RW, b"a"), (RW, target), 0)), libc::EACCES);
    }
    assert_eq!(
        err(rename(&e.t, (RW, b"empty"), (RW, b"state"), 0)),
        libc::EACCES
    );
    assert_eq!(
        err(rename(&e.t, (RW, b"a"), (RW, b"link"), RENAME_EXCHANGE)),
        libc::EACCES
    );
    // A hidden source: ENOENT.
    for source in [&b"link"[..], b"fifo", b".iii", b"state"] {
        assert_eq!(err(rename(&e.t, (RW, source), (RW, b"x"), 0)), libc::ENOENT);
    }
    assert!(
        fs::symlink_metadata(e.rw.join("link"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(e.rw.join("state").is_dir());
    assert_eq!(fs::read(e.rw.join(".iii")).unwrap(), b"state");
    assert!(!e.rw.join("x").exists());
}

// ---- unlink, rmdir ----

#[test]
fn unlink_and_rmdir_remove_only_their_own_kind() {
    let e = env();
    fs::write(e.rw.join("f"), b"").unwrap();
    fs::create_dir(e.rw.join("d")).unwrap();
    let f = lookup(&e.t, RW, b"f").unwrap();
    assert_eq!(err(unlink(&e.t, RW, b"d")), libc::EISDIR);
    assert_eq!(err(rmdir(&e.t, RW, b"f")), libc::ENOTDIR);
    unlink(&e.t, RW, b"f").unwrap();
    rmdir(&e.t, RW, b"d").unwrap();
    assert!(!e.rw.join("f").exists() && !e.rw.join("d").exists());
    // The removed node is stale.
    assert_eq!(err(size(&e.t, f, 0)), libc::ESTALE);
    assert_eq!(err(unlink(&e.t, RW, b"f")), libc::ENOENT);
}

#[test]
fn unlink_and_rmdir_do_not_see_hidden_objects() {
    let e = env();
    std::os::unix::fs::symlink("/etc/passwd", e.rw.join("link")).unwrap();
    mkfifo(&e.rw.join("fifo"));
    fs::create_dir(e.rw.join(".iii")).unwrap();
    for name in [&b"link"[..], b"fifo", b".iii", b".III"] {
        assert_eq!(err(unlink(&e.t, RW, name)), libc::ENOENT);
        assert_eq!(err(rmdir(&e.t, RW, name)), libc::ENOENT);
    }
    assert_eq!(err(rmdir(&e.t, RW, b"state")), libc::ENOENT);
    assert!(e.rw.join("link").symlink_metadata().is_ok());
    assert!(e.rw.join("fifo").exists() && e.rw.join(".iii").is_dir());
    assert!(e.rw.join("state").is_dir());
}

#[test]
fn a_directory_that_holds_hidden_entries_stays() {
    let e = env();
    for hidden in ["iii/.iii", "link/l"] {
        let (dir, name) = hidden.split_once('/').unwrap();
        fs::create_dir(e.rw.join(dir)).unwrap();
        if name == ".iii" {
            fs::write(e.rw.join(hidden), b"").unwrap();
        } else {
            std::os::unix::fs::symlink("/", e.rw.join(hidden)).unwrap();
        }
        assert_eq!(err(rmdir(&e.t, RW, dir.as_bytes())), libc::ENOTEMPTY);
        fs::create_dir(e.rw.join("other")).unwrap();
        // Nor can a rename replace it.
        assert_eq!(
            err(rename(&e.t, (RW, b"other"), (RW, dir.as_bytes()), 0)),
            libc::ENOTEMPTY
        );
        fs::remove_dir(e.rw.join("other")).unwrap();
        assert!(e.rw.join(hidden).symlink_metadata().is_ok());
    }
}

// ---- `.iii` at depth ----

#[test]
fn a_new_iii_name_is_eacces_at_any_depth() {
    let e = env();
    let a = entry(mkdir(&e.t, RW, b"a", 0o755)).node;
    let b = entry(mkdir(&e.t, a, b"b", 0o755)).node;
    let c = entry(mkdir(&e.t, b, b"c", 0o755)).node;
    let (f, _) = created(create(&e.t, c, b"f", 0o644, WR));
    for name in [&b".iii"[..], b".III", b".Iii"] {
        assert_eq!(err(create(&e.t, c, name, 0o644, WR)), libc::EACCES);
        assert_eq!(err(mkdir(&e.t, c, name, 0o755)), libc::EACCES);
        assert_eq!(err(rename(&e.t, (c, b"f"), (c, name), 0)), libc::EACCES);
        assert_eq!(err(rename(&e.t, (c, b"f"), (RW, name), 0)), libc::EACCES);
    }
    // Other names that only look alike are fine.
    created(create(&e.t, c, b".iiii", 0o644, WR));
    entry(mkdir(&e.t, c, b"iii", 0o755));
    assert_eq!(f.nlink, 1);
    let names: Vec<_> = fs::read_dir(e.rw.join("a/b/c"))
        .unwrap()
        .map(|d| d.unwrap().file_name())
        .collect();
    assert_eq!(names.len(), 3, "{names:?}");
}

/// A create or mkdir under any `.iii` spelling never removes or changes the
/// `.iii` that is there (C1): only an object the op itself made is undone.
#[test]
fn a_create_over_an_existing_iii_never_removes_it() {
    let e = env();
    fs::write(e.rw.join(".iii"), b"state").unwrap();
    let before = fs::metadata(e.rw.join(".iii")).unwrap().ino();
    for name in [&b".iii"[..], b".III", b".Iii", b".iii.", b".III "] {
        for flags in [WR, WR | libc::O_EXCL as u32, WR | TRUNC] {
            assert_eq!(err(create(&e.t, RW, name, 0o644, flags)), libc::EACCES);
        }
        assert_eq!(err(mkdir(&e.t, RW, name, 0o755)), libc::EACCES);
    }
    assert_eq!(fs::read(e.rw.join(".iii")).unwrap(), b"state");
    assert_eq!(fs::metadata(e.rw.join(".iii")).unwrap().ino(), before);
}

// ---- read-only folder ----

#[test]
fn every_mutation_in_a_read_only_folder_is_erofs() {
    let e = env();
    let file = lookup(&e.t, RO, b"file").unwrap();
    let dir = lookup(&e.t, RO, b"dir").unwrap();
    let h = open(&e.t, file, RDONLY).unwrap();
    assert_eq!(err(create(&e.t, RO, b"new", 0o644, WR)), libc::EROFS);
    assert_eq!(err(create(&e.t, dir, b"new", 0o644, RDONLY)), libc::EROFS);
    assert_eq!(err(mkdir(&e.t, RO, b"new", 0o755)), libc::EROFS);
    assert_eq!(err(write(&e.t, h, 0, b"x")), libc::EROFS);
    for valid in [set::SIZE, set::MODE, set::ATIME, set::MTIME_NOW] {
        assert_eq!(
            err(setattr(&e.t, file, valid, 0o777, 0, NOW, NOW)),
            libc::EROFS
        );
    }
    assert_eq!(
        err(rename(&e.t, (RO, b"file"), (dir, b"f"), 0)),
        libc::EROFS
    );
    assert_eq!(err(unlink(&e.t, RO, b"file")), libc::EROFS);
    assert_eq!(err(rmdir(&e.t, RO, b"dir")), libc::EROFS);
    for flags in [WR, RDWR, RDONLY | TRUNC] {
        assert_eq!(open(&e.t, file, flags), Err(libc::EROFS));
    }
    // Not mutations: a getattr-only setattr (the host mode, rev 3.6b) and
    // fsync.
    let host_mode = mode(&e.ro.join("file"));
    assert_eq!(
        attr(setattr(&e.t, file, 0, 0, 0, NOW, NOW)).mode & 0o7777,
        host_mode
    );
    assert_eq!(fsync(&e.t, h, true), Ok(Reply::Empty));
    assert_eq!(fs::read(e.ro.join("file")).unwrap(), b"ro data");
    assert!(e.ro.join("dir").is_dir() && !e.ro.join("new").exists());
}

// ---- fsync, opened_for_write ----

#[test]
fn fsync_syncs_a_writable_handle() {
    let e = env();
    let (_, h) = created(create(&e.t, RW, b"f", 0o644, WR));
    written(write(&e.t, h, 0, b"x"));
    assert_eq!(fsync(&e.t, h, false), Ok(Reply::Empty));
    assert_eq!(fsync(&e.t, h, true), Ok(Reply::Empty));
    assert_eq!(fsync(&e.t, 999, true), Err(libc::EBADF));
}

#[test]
fn opened_for_write_truncates_only_after_its_checks() {
    let e = env();
    fs::write(e.rw.join("f"), b"data").unwrap();
    let f = lookup(&e.t, RW, b"f").unwrap();
    let h = open(&e.t, f, WR | TRUNC).unwrap();
    assert_eq!(fs::read(e.rw.join("f")).unwrap(), b"");
    written(write(&e.t, h, 0, b"again"));
    // O_RDONLY | O_TRUNC: the handle cannot write, so nothing is cut.
    open(&e.t, f, RDONLY | TRUNC).unwrap();
    assert_eq!(fs::read(e.rw.join("f")).unwrap(), b"again");
    let file = File::open(e.rw.join("f")).unwrap();
    let folder = Folder {
        index: 0,
        read_only: false,
    };
    assert_eq!(
        opened_for_write(folder, &file, libc::O_ACCMODE as u32),
        Err(libc::EINVAL)
    );
}

// ---- through the proxy's stream ----

fn call(s: &mut std::os::unix::net::UnixStream, id: u64, req: &Request) -> Result<Reply, Errno> {
    tree_proto::write_request(s, id, req).unwrap();
    let (got, raw) = tree_proto::read_reply(s).unwrap().unwrap();
    assert_eq!(got, id);
    raw.map(|body| Reply::decode(req.op(), &body).unwrap())
}

#[test]
fn every_rw_op_answers_through_the_stream_with_many_in_flight() {
    let dir = tempfile::tempdir().unwrap();
    let [rw, ro] = ["rw", "ro"].map(|n| dir.path().join(n));
    fs::create_dir(&rw).unwrap();
    fs::create_dir(&ro).unwrap();
    let (mut s, manager, served) = super::super::serve::tests::proxy(&[(&rw, false), (&ro, true)]);
    let hello = Request::Hello {
        version: tree_proto::VERSION,
    };
    assert_eq!(call(&mut s, 1, &hello), Ok(Reply::Hello { folders: 2 }));
    let (a, h) = created(call(
        &mut s,
        2,
        &Request::Create {
            parent: RW,
            mode: 0o640,
            flags: RDWR,
            name: b"f".to_vec(),
        },
    ));
    // 64 writes in flight, then their replies in any order.
    let chunk = vec![7u8; 4096];
    for i in 0..64u64 {
        let req = Request::Write {
            handle: h,
            offset: i * 4096,
            data: chunk.clone(),
        };
        tree_proto::write_request(&mut s, 100 + i, &req).unwrap();
    }
    let mut ids: Vec<u64> = (0..64)
        .map(|_| {
            let (id, raw) = tree_proto::read_reply(&mut s).unwrap().unwrap();
            let reply = Reply::decode(tree_proto::op::WRITE, &raw.unwrap()).unwrap();
            assert_eq!(reply, Reply::Written(4096));
            id
        })
        .collect();
    ids.sort_unstable();
    assert_eq!(ids, (100..164).collect::<Vec<_>>());
    assert_eq!(fs::read(rw.join("f")).unwrap(), vec![7u8; 64 * 4096]);
    let fsync_req = Request::Fsync {
        handle: h,
        datasync: false,
    };
    assert_eq!(call(&mut s, 3, &fsync_req), Ok(Reply::Empty));
    let shrink = Request::Setattr {
        node: a.node,
        valid: set::SIZE,
        mode: 0,
        size: 1,
        atime: NOW,
        mtime: NOW,
    };
    assert_eq!(attr(call(&mut s, 4, &shrink)).size, 1);
    let d = entry(call(
        &mut s,
        5,
        &Request::Mkdir {
            parent: RW,
            mode: 0o700,
            name: b"d".to_vec(),
        },
    ))
    .node;
    let mv = |old_parent, new_parent, new_name: &[u8]| Request::Rename {
        old_parent,
        new_parent,
        flags: 0,
        old_name: b"f".to_vec(),
        new_name: new_name.to_vec(),
    };
    assert_eq!(call(&mut s, 6, &mv(RW, d, b"f")), Ok(Reply::Empty));
    assert_eq!(call(&mut s, 7, &mv(d, RO, b"f")), Err(libc::EXDEV));
    assert_eq!(call(&mut s, 8, &mv(d, d, b".iii")), Err(libc::EACCES));
    let ro_create = Request::Create {
        parent: RO,
        mode: 0o644,
        flags: WR,
        name: b"x".to_vec(),
    };
    assert_eq!(call(&mut s, 9, &ro_create), Err(libc::EROFS));
    let unlink_req = Request::Unlink {
        parent: d,
        name: b"f".to_vec(),
    };
    assert_eq!(call(&mut s, 10, &unlink_req), Ok(Reply::Empty));
    let rmdir_req = Request::Rmdir {
        parent: RW,
        name: b"d".to_vec(),
    };
    assert_eq!(call(&mut s, 11, &rmdir_req), Ok(Reply::Empty));
    assert_eq!(fs::read_dir(&rw).unwrap().count(), 0);
    // Revoke: the proxy drains and ends cleanly.
    drop(manager);
    served.join().unwrap().unwrap();
}

// ---- review follow-ups ----

#[test]
fn a_new_name_over_a_hidden_object_is_eacces_not_eexist() {
    let e = env();
    std::os::unix::fs::symlink("/etc", e.rw.join("link")).unwrap();
    mkfifo(&e.rw.join("fifo"));
    fs::write(e.rw.join("file"), b"").unwrap();
    let excl = WR | libc::O_EXCL as u32;
    for hidden in [&b"link"[..], b"fifo", b"state"] {
        assert_eq!(err(create(&e.t, RW, hidden, 0o644, excl)), libc::EACCES);
        assert_eq!(err(mkdir(&e.t, RW, hidden, 0o755)), libc::EACCES);
    }
    assert_eq!(err(create(&e.t, RW, b"file", 0o644, excl)), libc::EEXIST);
    assert_eq!(err(mkdir(&e.t, RW, b"file", 0o755)), libc::EEXIST);
}

#[test]
fn create_of_a_shared_file_with_o_trunc_is_eperm_like_open() {
    let e = env();
    fs::write(e.rw.join("shared"), b"store").unwrap();
    fs::hard_link(e.rw.join("shared"), e.rw2.join("outside")).unwrap();
    let node = lookup(&e.t, RW, b"shared").unwrap();
    assert_eq!(open(&e.t, node, RDONLY | TRUNC), Err(libc::EPERM));
    assert_eq!(
        err(create(&e.t, RW, b"shared", 0o644, RDONLY | TRUNC)),
        libc::EPERM
    );
    created(create(&e.t, RW, b"shared", 0o644, RDONLY));
    assert_eq!(fs::read(e.rw2.join("outside")).unwrap(), b"store");
}

#[test]
fn another_folders_root_inside_a_writable_folder_is_ebusy() {
    let dir = tempfile::tempdir().unwrap();
    let outer = dir.path().join("outer");
    fs::create_dir_all(outer.join("inner")).unwrap();
    fs::create_dir(outer.join("empty")).unwrap();
    fs::create_dir(outer.join("other")).unwrap();
    let roots = [(&outer, false), (&outer.join("inner"), true)]
        .map(|(p, ro)| (OwnedFd::from(File::open(p).unwrap()), ro));
    let t = Tree::new(roots.into(), Default::default(), 1 << 20).unwrap();
    assert_eq!(err(rmdir(&t, RW, b"inner")), libc::EBUSY);
    assert_eq!(err(rename(&t, (RW, b"inner"), (RW, b"x"), 0)), libc::EBUSY);
    assert_eq!(
        err(rename(&t, (RW, b"empty"), (RW, b"inner"), 0)),
        libc::EBUSY
    );
    assert_eq!(
        err(rename(&t, (RW, b"other"), (RW, b"inner"), RENAME_EXCHANGE)),
        libc::EBUSY
    );
    assert!(outer.join("inner").is_dir() && outer.join("empty").is_dir());
    // Plain directories still move.
    rename(&t, (RW, b"empty"), (RW, b"moved"), 0).unwrap();
    rmdir(&t, RW, b"moved").unwrap();
}

#[test]
fn iii_with_trailing_dots_or_spaces_is_eacces_as_a_new_name() {
    let e = env();
    fs::write(e.rw.join("f"), b"").unwrap();
    for name in [&b".iii."[..], b".iii ", b".III. .", b".iii.."] {
        assert_eq!(err(create(&e.t, RW, name, 0o644, WR)), libc::EACCES);
        assert_eq!(err(mkdir(&e.t, RW, name, 0o755)), libc::EACCES);
        assert_eq!(err(rename(&e.t, (RW, b"f"), (RW, name), 0)), libc::EACCES);
    }
    assert_eq!(fs::read_dir(&e.rw).unwrap().count(), 2, "f and state only");
}

// ---- detached handles (rev 3.3) ----

fn data(t: &Tree, h: u64) -> Vec<u8> {
    match super::super::read::read(t, h, 0, 64) {
        Ok(Reply::Data(d)) => d,
        other => panic!("not data: {other:?}"),
    }
}

#[test]
fn a_handle_keeps_its_file_after_the_workers_own_unlink() {
    let e = env();
    fs::write(e.rw.join("f"), b"abc").unwrap();
    let f = lookup(&e.t, RW, b"f").unwrap();
    let (w, r) = (open(&e.t, f, RDWR).unwrap(), open(&e.t, f, RDONLY).unwrap());
    unlink(&e.t, RW, b"f").unwrap();
    assert!(!e.rw.join("f").exists());
    assert_eq!(written(write(&e.t, w, 3, b"def")), 3);
    assert_eq!(data(&e.t, r), b"abcdef");
    fsync(&e.t, w, false).unwrap();
    // GETATTR and SETATTR of the node (the view sends no handle) reach the
    // open file: fstat, ftruncate, fchmod, futimens.
    assert_eq!(attr(super::super::read::getattr(&e.t, f)).size, 6);
    assert_eq!(attr(size(&e.t, f, 2)).size, 2);
    assert_eq!(attr(chmod_node(&e.t, f, 0o600)).mode & 0o777, 0o600);
    let t = Time { sec: 7, nsec: 0 };
    let a = attr(setattr(&e.t, f, set::MTIME, 0, 0, NOW, t));
    assert_eq!(a.mtime.sec, 7);
    assert_eq!(data(&e.t, r), b"ab");
    // A new file of the same name is not the detached one.
    fs::write(e.rw.join("f"), b"new").unwrap();
    assert_eq!(data(&e.t, r), b"ab");
    assert_eq!(attr(super::super::read::getattr(&e.t, f)).size, 2);
    // A truncate needs a handle opened for write.
    e.t.release(w).unwrap();
    assert_eq!(err(size(&e.t, f, 0)), errno::STALE);
    assert_eq!(attr(chmod_node(&e.t, f, 0o644)).mode & 0o777, 0o644);
    e.t.release(r).unwrap();
    assert_eq!(err(super::super::read::getattr(&e.t, f)), errno::STALE);
}

/// A file with another link stays a walked handle after the unlink: it
/// never reads the object through a name outside the folder.
#[test]
fn a_handle_on_a_file_with_another_link_is_stale_after_the_unlink() {
    let e = env();
    fs::write(e.rw.join("f"), b"store").unwrap();
    let f = lookup(&e.t, RW, b"f").unwrap();
    let r = open(&e.t, f, RDONLY).unwrap();
    fs::hard_link(e.rw.join("f"), e.rw2.join("outside")).unwrap();
    unlink(&e.t, RW, b"f").unwrap();
    assert_eq!(super::super::read::read(&e.t, r, 0, 8), Err(errno::STALE));
    assert_eq!(err(super::super::read::getattr(&e.t, f)), errno::STALE);
}

/// A rename between two links of one file is a host no-op: the records
/// and the handles stay as they are.
#[test]
fn a_rename_between_two_links_of_one_file_changes_nothing() {
    let e = env();
    fs::write(e.rw.join("a"), b"one").unwrap();
    fs::hard_link(e.rw.join("a"), e.rw.join("b")).unwrap();
    let (a, b) = (
        lookup(&e.t, RW, b"a").unwrap(),
        lookup(&e.t, RW, b"b").unwrap(),
    );
    let hb = open(&e.t, b, RDONLY).unwrap();
    rename(&e.t, (RW, b"a"), (RW, b"b"), 0).unwrap();
    assert!(e.rw.join("a").exists() && e.rw.join("b").exists());
    assert_eq!(e.t.walk(a).unwrap().name, b"a");
    assert_eq!(e.t.walk(b).unwrap().name, b"b");
    assert_eq!(data(&e.t, hb), b"one");
    assert_eq!(lookup(&e.t, RW, b"a").unwrap(), a);
}

#[test]
fn a_handle_keeps_its_file_after_a_rename_over_it() {
    let e = env();
    fs::write(e.rw.join("old"), b"old").unwrap();
    fs::write(e.rw.join("src"), b"src").unwrap();
    let old = lookup(&e.t, RW, b"old").unwrap();
    let h = open(&e.t, old, RDWR).unwrap();
    let src = lookup(&e.t, RW, b"src").unwrap();
    let s = open(&e.t, src, RDONLY).unwrap();
    rename(&e.t, (RW, b"src"), (RW, b"old"), 0).unwrap();
    assert_eq!(fs::read(e.rw.join("old")).unwrap(), b"src");
    assert_eq!(data(&e.t, h), b"old");
    assert_eq!(written(write(&e.t, h, 3, b"!")), 1);
    assert_eq!(data(&e.t, h), b"old!");
    assert_eq!(fs::read(e.rw.join("old")).unwrap(), b"src");
    // The moved source still walks, under its new name.
    assert_eq!(data(&e.t, s), b"src");
    // A rmdir'd directory's listing handle reaches its fd too: the host's
    // own answer for a removed directory (Linux: ENOENT; APFS: empty),
    // not ESTALE.
    let d = entry(mkdir(&e.t, RW, b"d", 0o755)).node;
    let Ok(Reply::Handle(dh)) = super::super::read::opendir(&e.t, d) else {
        panic!()
    };
    rmdir(&e.t, RW, b"d").unwrap();
    let max = tree_proto::MAX_DIR_PAGE as u32;
    #[cfg(target_os = "linux")]
    let removed = Err(libc::ENOENT);
    #[cfg(target_os = "macos")]
    let removed = Ok(Reply::Dir(Vec::new()));
    assert_eq!(super::super::read::readdir(&e.t, dh, 0, max), removed);
}

#[test]
fn a_host_move_still_makes_a_handle_stale() {
    let e = env();
    fs::write(e.rw.join("f"), b"f").unwrap();
    let f = lookup(&e.t, RW, b"f").unwrap();
    let h = open(&e.t, f, RDWR).unwrap();
    fs::rename(e.rw.join("f"), e.rw.join("g")).unwrap();
    assert_eq!(err(write(&e.t, h, 0, b"x")), errno::STALE);
    fs::remove_file(e.rw.join("g")).unwrap();
    assert_eq!(err(write(&e.t, h, 0, b"x")), errno::STALE);
}

/// The worker's rename and the walks of other ops never interleave: no op
/// sees the host renamed while the record is not (or the reverse).
#[test]
fn ops_during_the_workers_renames_never_see_stale() {
    let e = env();
    fs::write(e.rw.join("a"), b"data").unwrap();
    let d = entry(mkdir(&e.t, RW, b"d", 0o755)).node;
    let a = lookup(&e.t, RW, b"a").unwrap();
    let h = open(&e.t, a, RDWR).unwrap();
    let done = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| {
            for _ in 0..500 {
                rename(&e.t, (RW, b"a"), (d, b"b"), 0).unwrap();
                rename(&e.t, (d, b"b"), (RW, b"a"), 0).unwrap();
            }
            done.store(true, std::sync::atomic::Ordering::Release);
        });
        for _ in 0..2 {
            s.spawn(|| {
                while !done.load(std::sync::atomic::Ordering::Acquire) {
                    assert_eq!(data(&e.t, h), b"data");
                    assert_eq!(written(write(&e.t, h, 0, b"d")), 1);
                    assert_eq!(attr(super::super::read::getattr(&e.t, a)).size, 4);
                }
            });
        }
    });
}

/// A handle opened through one link of a file detaches when the last link
/// goes, through any node: the match is on the object.
#[test]
fn a_handle_through_the_first_removed_link_detaches_at_the_last() {
    let e = env();
    fs::write(e.rw.join("a"), b"one").unwrap();
    fs::hard_link(e.rw.join("a"), e.rw.join("b")).unwrap();
    let a = lookup(&e.t, RW, b"a").unwrap();
    lookup(&e.t, RW, b"b").unwrap();
    let ha = open(&e.t, a, RDONLY).unwrap();
    unlink(&e.t, RW, b"a").unwrap();
    // One link left: the handle still walks, and its name is gone.
    assert_eq!(super::super::read::read(&e.t, ha, 0, 8), Err(errno::STALE));
    unlink(&e.t, RW, b"b").unwrap();
    assert_eq!(data(&e.t, ha), b"one");
    assert_eq!(attr(super::super::read::getattr(&e.t, a)).size, 3);
}

/// `O_RDONLY | O_TRUNC` makes a read-only handle: a truncate of the
/// detached node never uses it.
#[test]
fn a_read_only_trunc_handle_is_never_used_to_truncate() {
    let e = env();
    fs::write(e.rw.join("f"), b"abc").unwrap();
    let f = lookup(&e.t, RW, b"f").unwrap();
    let h = open(&e.t, f, RDONLY | TRUNC).unwrap();
    unlink(&e.t, RW, b"f").unwrap();
    assert_eq!(err(size(&e.t, f, 0)), errno::STALE);
    // The read side still works through it.
    assert_eq!(attr(super::super::read::getattr(&e.t, f)).size, 3);
    assert_eq!(data(&e.t, h), b"abc");
}

// ---- R8 escapes (both OSes; macOS: the walk of `sys/macos.rs`) ----

#[test]
fn a_host_link_to_a_file_outside_is_never_followed() {
    let e = env();
    let outside = e._dir.path().join("secret");
    fs::write(&outside, b"secret").unwrap();
    std::os::unix::fs::symlink(&outside, e.rw.join("pw")).unwrap();
    std::os::unix::fs::symlink("/etc/passwd", e.rw.join("passwd")).unwrap();
    for name in [&b"pw"[..], b"passwd"] {
        assert_eq!(lookup(&e.t, RW, name), Err(errno::HIDDEN));
        // A create over the link neither follows nor replaces it.
        let made = create(&e.t, RW, name, 0o644, WR | TRUNC);
        assert!(made.is_err(), "{made:?}");
        // A new name over a hidden object: EACCES, as for `.iii`.
        assert_eq!(err(mkdir(&e.t, RW, name, 0o755)), errno::RESERVED);
        assert_eq!(err(unlink(&e.t, RW, name)), errno::HIDDEN);
    }
    // A rename onto the link is refused; nothing outside changes.
    let (f, _) = created(create(&e.t, RW, b"f", 0o644, WR));
    assert!(rename(&e.t, (RW, b"f"), (RW, b"pw"), 0).is_err());
    assert_eq!(fs::read(&outside).unwrap(), b"secret");
    assert!(
        fs::symlink_metadata(e.rw.join("pw"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(f.nlink, 1);
}

#[test]
fn a_host_link_to_a_directory_outside_is_never_walked() {
    let e = env();
    let outside = e._dir.path().join("out");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("f"), b"out").unwrap();
    std::os::unix::fs::symlink(&outside, e.rw.join("d")).unwrap();
    std::os::unix::fs::symlink("/etc", e.rw.join("etc")).unwrap();
    std::os::unix::fs::symlink("..", e.rw.join("up")).unwrap();
    // (`.` and `..` never get here: the TreeFs codec refuses them.)
    for name in [&b"d"[..], b"etc", b"up", b".."] {
        assert_eq!(lookup(&e.t, RW, name), Err(errno::HIDDEN), "{name:?}");
        assert!(create(&e.t, RW, name, 0o644, WR).is_err(), "{name:?}");
    }
    assert!(!outside.join("new").exists());
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 1);
}

#[test]
fn a_directory_swapped_for_a_link_makes_its_nodes_stale() {
    let e = env();
    let outside = e._dir.path().join("out");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("f"), b"outside").unwrap();
    let d = entry(mkdir(&e.t, RW, b"d", 0o755)).node;
    let (f, h) = created(create(&e.t, d, b"f", 0o644, RDWR));
    fs::rename(e.rw.join("d"), e.rw.join("d.old")).unwrap();
    std::os::unix::fs::symlink(&outside, e.rw.join("d")).unwrap();
    // Every op on the old nodes is stale; none reaches `outside`.
    assert_eq!(err(super::super::read::getattr(&e.t, f.node)), errno::STALE);
    assert_eq!(err(create(&e.t, d, b"g", 0o644, WR)), errno::STALE);
    assert_eq!(err(mkdir(&e.t, d, b"g", 0o755)), errno::STALE);
    assert_eq!(err(unlink(&e.t, d, b"f")), errno::STALE);
    assert_eq!(err(size(&e.t, f.node, 0)), errno::STALE);
    assert_eq!(err(write(&e.t, h, 0, b"x")), errno::STALE);
    assert_eq!(fs::read(outside.join("f")).unwrap(), b"outside");
    assert!(!outside.join("g").exists());
}

#[test]
fn a_hard_link_to_a_file_outside_is_never_written() {
    let e = env();
    let outside = e._dir.path().join("outside");
    fs::write(&outside, b"keep").unwrap();
    fs::hard_link(&outside, e.rw.join("h")).unwrap();
    let h = lookup(&e.t, RW, b"h").unwrap();
    assert_eq!(open(&e.t, h, WR), Err(errno::SHARED_FILE));
    assert_eq!(err(size(&e.t, h, 0)), errno::SHARED_FILE);
    let made = create(&e.t, RW, b"h", 0o644, WR | TRUNC);
    assert!(made.is_err(), "{made:?}");
    assert_eq!(fs::read(&outside).unwrap(), b"keep");
}

#[test]
fn renames_racing_the_walk_never_leave_the_folder() {
    let e = env();
    let outside = e._dir.path().join("out");
    fs::create_dir_all(outside.join("b")).unwrap();
    fs::write(outside.join("b/f"), b"outside").unwrap();
    let a = entry(mkdir(&e.t, RW, b"a", 0o755)).node;
    let b = entry(mkdir(&e.t, a, b"b", 0o755)).node;
    let (f, _) = created(create(&e.t, b, b"f", 0o644, WR));
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let racer = {
        let (rw, outside, stop) = (e.rw.clone(), outside.clone(), stop.clone());
        std::thread::spawn(move || {
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                // `a` flips between the real directory and a link outside.
                let _ = fs::rename(rw.join("a"), rw.join("a.real"));
                let _ = std::os::unix::fs::symlink(&outside, rw.join("a"));
                let _ = fs::remove_file(rw.join("a"));
                let _ = fs::rename(rw.join("a.real"), rw.join("a"));
            }
        })
    };
    for _ in 0..2000 {
        if let Ok(h) = open(&e.t, f.node, WR) {
            let _ = write(&e.t, h, 0, b"in");
            let _ = super::super::read::release(&e.t, h);
        }
        let _ = create(&e.t, b, b"g", 0o644, WR);
        let _ = unlink(&e.t, b, b"g");
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    racer.join().unwrap();
    assert_eq!(fs::read(outside.join("b/f")).unwrap(), b"outside");
    assert!(!outside.join("b/g").exists());
}

/// Review G6 L8: what the proxy makes takes no access control entry from
/// its folder, which here lets everyone write what is made in it.
#[cfg(target_os = "macos")]
#[test]
fn what_the_proxy_makes_takes_no_inherited_acl() {
    use std::os::fd::AsFd;
    let e = env();
    let shared = e.rw.join("shared");
    fs::create_dir(&shared).unwrap();
    let out = std::process::Command::new("/bin/chmod")
        .args([
            "+a",
            "everyone allow add_file,add_subdirectory,delete_child,file_inherit,directory_inherit",
        ])
        .arg(&shared)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let others_write =
        |p: &Path| crate::sealed::platform::others_may_write_acl(File::open(p).unwrap().as_fd());
    // What the host makes there inherits the entry.
    fs::write(shared.join("host"), b"").unwrap();
    assert!(others_write(&shared.join("host")).unwrap());
    let sub = lookup(&e.t, RW, b"shared").unwrap();
    created(create(&e.t, sub, b"f", 0o644, RDWR));
    entry(mkdir(&e.t, sub, b"g", 0o755));
    for name in ["f", "g"] {
        assert!(!others_write(&shared.join(name)).unwrap(), "{name}");
    }
}

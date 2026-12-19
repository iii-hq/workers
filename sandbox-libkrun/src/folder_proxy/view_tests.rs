//! `TreeViewFs` against the in-process proxy: RO and RW folders through the
//! FUSE calls the VMM and the jail view make.
use super::serve::tests::proxy;
use iii_filesystem::tree_proto::TOP;
use iii_filesystem::{
    Context, DirEntry, DynFileSystem, Extensions, SetattrValid, TreeViewFs, ZeroCopyReader,
    ZeroCopyWriter, stat64,
};
use std::ffi::CString;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;
use std::sync::Arc;
use std::thread;

const CTX: Context = Context {
    uid: 0,
    gid: 0,
    pid: 1,
};

/// The vendored server's writer and reader: sequential streams.
struct Out(Vec<u8>);
impl ZeroCopyWriter for Out {
    fn as_sequential_writer(&mut self) -> Option<&mut dyn Write> {
        Some(&mut self.0)
    }
    fn write_from(&mut self, _: &File, _: usize, _: u64) -> io::Result<usize> {
        unreachable!()
    }
}
struct In<'a>(&'a [u8]);
impl ZeroCopyReader for In<'_> {
    fn as_sequential_reader(&mut self) -> Option<&mut dyn Read> {
        Some(&mut self.0)
    }
    fn read_to(&mut self, _: &File, _: usize, _: u64) -> io::Result<usize> {
        unreachable!()
    }
}

/// Linux open flags as a guest sends them (equal on x86_64 and aarch64).
mod guest {
    pub(super) const O_RDONLY: u32 = 0;
    pub(super) const O_WRONLY: u32 = 0o1;
    pub(super) const O_RDWR: u32 = 0o2;
    pub(super) const O_CREAT: u32 = 0o100;
    pub(super) const O_EXCL: u32 = 0o200;
    pub(super) const O_TRUNC: u32 = 0o1000;
    pub(super) const O_CLOEXEC: u32 = 0o2000000;
}

fn c(name: &str) -> CString {
    CString::new(name).unwrap()
}
/// The host errno a FUSE error stands for (macOS: from its Linux value).
fn errno<T>(r: io::Result<T>) -> i32 {
    let got = r.err().expect("an error").raw_os_error().unwrap();
    if got == iii_filesystem::linux_errno(libc::EOPNOTSUPP) {
        return libc::EOPNOTSUPP;
    }
    (1..200)
        .find(|&host| iii_filesystem::linux_errno(host) == got)
        .unwrap_or(got)
}
fn lookup(v: &TreeViewFs, parent: u64, name: &str) -> io::Result<stat64> {
    v.lookup(CTX, parent, &c(name)).map(|e| e.attr)
}
fn walk(v: &TreeViewFs, path: &str) -> io::Result<u64> {
    let mut node = TOP;
    for part in path.split('/') {
        node = lookup(v, node, part)?.st_ino;
    }
    Ok(node)
}
fn read_all(v: &TreeViewFs, node: u64) -> Vec<u8> {
    let (h, _) = v.open(CTX, node, false, guest::O_RDONLY).unwrap();
    let h = h.unwrap();
    let mut data = Vec::new();
    loop {
        let mut out = Out(Vec::new());
        let n = v
            .read(CTX, node, h, &mut out, 1 << 20, data.len() as u64, None, 0)
            .unwrap();
        if n == 0 {
            break;
        }
        data.extend_from_slice(&out.0);
    }
    v.release(CTX, node, 0, h, false, false, None).unwrap();
    data
}
/// List like the kernel: a 4 KiB reply buffer, each FUSE dirent padded.
fn list(v: &TreeViewFs, node: u64) -> Vec<String> {
    let (h, _) = v.opendir(CTX, node, 0).unwrap();
    let h = h.unwrap();
    let (mut names, mut offset) = (Vec::new(), 0);
    loop {
        let mut room = 4096usize;
        let mut page = Vec::new();
        let mut add = |e: DirEntry<'_>| -> io::Result<usize> {
            let need = (24 + e.name.len()).next_multiple_of(8);
            if need > room {
                return Ok(0);
            }
            room -= need;
            page.push((e.offset, String::from_utf8(e.name.to_vec()).unwrap()));
            Ok(need)
        };
        v.readdir_for_each(CTX, node, h, 4096, offset, &mut add)
            .unwrap();
        let Some(&(last, _)) = page.last() else {
            break;
        };
        offset = last;
        names.extend(page.into_iter().map(|(_, n)| n));
    }
    v.releasedir(CTX, node, 0, h).unwrap();
    names.sort();
    names
}

fn view(folders: &[(&Path, bool)]) -> (TreeViewFs, std::os::unix::net::UnixStream) {
    let (stream, manager, _served) = proxy(folders);
    (TreeViewFs::new(stream).unwrap(), manager)
}

#[test]
fn read_only_folders_read_list_and_refuse_every_change() {
    let d = tempfile::tempdir().unwrap();
    let (a, b) = (d.path().join("a"), d.path().join("b"));
    fs::create_dir_all(a.join("x/y/z")).unwrap();
    fs::create_dir(&b).unwrap();
    fs::write(a.join("x/y/z/deep"), b"deep").unwrap();
    fs::set_permissions(a.join("x/y/z/deep"), fs::Permissions::from_mode(0o644)).unwrap();
    fs::set_permissions(&a, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(b.join("top"), b"b").unwrap();
    for i in 0..500 {
        fs::write(a.join(format!("f{i:03}-{}", "n".repeat(200))), [i as u8]).unwrap();
    }
    std::os::unix::fs::symlink("/etc", a.join("out")).unwrap();
    fs::create_dir(a.join("x/.iii")).unwrap();
    fs::write(a.join(".III"), b"").unwrap();
    let (v, _manager) = view(&[(&a, true), (&b, false)]);
    assert_eq!(v.folders(), 2);

    let deep = walk(&v, "0/x/y/z/deep").unwrap();
    assert_eq!(read_all(&v, deep), b"deep");
    let names = list(&v, walk(&v, "0").unwrap());
    assert_eq!(names.len(), 501, "500 files and x; no link, no .III");
    assert!(names.contains(&"x".into()) && !names.contains(&"out".into()));
    assert!(list(&v, walk(&v, "0/x").unwrap()) == ["y"]);
    assert_eq!(errno(walk(&v, "0/out")), libc::ENOENT);
    assert_eq!(errno(walk(&v, "0/x/.iii")), libc::ENOENT);
    assert_eq!(errno(lookup(&v, TOP, "2")), libc::ENOENT);

    let root = walk(&v, "0").unwrap();
    // The host modes, write bits too (rev 3.6b); the proxy refuses writes.
    assert_eq!(lookup(&v, TOP, "0").unwrap().st_mode & 0o7777, 0o755);
    let (s, _) = v.getattr(CTX, deep, None).unwrap();
    assert_eq!(s.st_mode & 0o7777, 0o644);
    let w = v.open(CTX, deep, false, guest::O_WRONLY);
    assert_eq!(errno(w), libc::EROFS);
    let t = v.open(CTX, deep, false, guest::O_RDONLY | guest::O_TRUNC);
    assert_eq!(errno(t), libc::EROFS);
    let create = v.create(
        CTX,
        root,
        &c("n"),
        0o644,
        false,
        guest::O_WRONLY,
        0,
        Extensions::default(),
    );
    assert_eq!(errno(create), libc::EROFS);
    assert_eq!(
        errno(v.mkdir(CTX, root, &c("d"), 0o755, 0, Extensions::default())),
        libc::EROFS
    );
    assert_eq!(
        errno(v.unlink(CTX, walk(&v, "0/x/y/z").unwrap(), &c("deep"))),
        libc::EROFS
    );
    assert_eq!(
        errno(v.rename(CTX, root, &c("x"), root, &c("w"), 0)),
        libc::EROFS
    );
    assert_eq!(errno(v.link(CTX, deep, root, &c("l"))), libc::EPERM);
    let sym = v.symlink(CTX, &c("/etc"), root, &c("s"), Extensions::default());
    assert_eq!(errno(sym), libc::EPERM);
    assert!(!a.join("n").exists() && !a.join("l").exists() && !a.join("s").exists());
    assert_eq!(fs::read(a.join("x/y/z/deep")).unwrap(), b"deep");
    let s = v.statfs(CTX, TOP).unwrap();
    assert!(s.f_namemax > 0 && s.f_bsize > 0);
}

#[test]
fn writable_folders_take_every_change_on_the_host() {
    let d = tempfile::tempdir().unwrap();
    let (v, _manager) = view(&[(d.path(), false)]);
    let root = walk(&v, "0").unwrap();
    let ext = Extensions::default;

    let dir = v.mkdir(CTX, root, &c("d"), 0o777, 0o022, ext()).unwrap();
    assert_eq!(
        fs::metadata(d.path().join("d")).unwrap().mode() & 0o7777,
        0o755
    );
    let flags = guest::O_RDWR | guest::O_CREAT | guest::O_EXCL | guest::O_CLOEXEC;
    let (e, h, _) = v
        .create(CTX, dir.inode, &c("f"), 0o666, false, flags, 0o022, ext())
        .unwrap();
    let h = h.unwrap();
    let n = v
        .write(
            CTX,
            e.inode,
            h,
            &mut In(b"hello world"),
            11,
            0,
            None,
            false,
            false,
            0,
        )
        .unwrap();
    assert_eq!(n, 11);
    v.fsync(CTX, e.inode, false, h).unwrap();
    v.flush(CTX, e.inode, h, 0).unwrap();
    v.release(CTX, e.inode, 0, h, false, false, None).unwrap();
    let host = d.path().join("d/f");
    assert_eq!(fs::read(&host).unwrap(), b"hello world");
    assert_eq!(fs::metadata(&host).unwrap().mode() & 0o7777, 0o644);

    // SAFETY: plain integers.
    let mut a: stat64 = unsafe { std::mem::zeroed() };
    a.st_size = 5;
    a.st_mode = 0o600;
    let (s, _) = v
        .setattr(
            CTX,
            e.inode,
            a,
            None,
            SetattrValid::SIZE | SetattrValid::MODE,
        )
        .unwrap();
    assert_eq!((s.st_size, s.st_mode & 0o7777), (5, 0o600));
    assert_eq!(fs::read(&host).unwrap(), b"hello");
    // A chown to the reported owner (0 here) changes nothing; another is EPERM.
    a.st_uid = 0;
    v.setattr(CTX, e.inode, a, None, SetattrValid::UID).unwrap();
    a.st_uid = 1000;
    let chown = v.setattr(CTX, e.inode, a, None, SetattrValid::UID);
    assert_eq!(errno(chown), libc::EPERM);
    // Adding a set-ID bit is EPERM; the mode stays (rev 3.5).
    for set_id in [0o4755, 0o2755] {
        a.st_mode = set_id;
        let chmod = v.setattr(CTX, e.inode, a, None, SetattrValid::MODE);
        assert_eq!(errno(chmod), libc::EPERM);
        assert_eq!(fs::metadata(&host).unwrap().mode() & 0o7777, 0o600);
    }
    a.st_mode = 0o755;
    v.setattr(CTX, e.inode, a, None, SetattrValid::MODE)
        .unwrap();
    assert_eq!(fs::metadata(&host).unwrap().mode() & 0o7777, 0o755);
    // A g+s directory shows the bit; `chmod u+x` keeps it, a clear works.
    let host_d = d.path().join("d");
    fs::set_permissions(&host_d, fs::Permissions::from_mode(0o2655)).unwrap();
    let (s, _) = v.getattr(CTX, dir.inode, None).unwrap();
    assert_eq!(s.st_mode & 0o7777, 0o2655);
    a.st_mode = s.st_mode | 0o100;
    let (s, _) = v
        .setattr(CTX, dir.inode, a, None, SetattrValid::MODE)
        .unwrap();
    assert_eq!(s.st_mode & 0o7777, 0o2755);
    assert_eq!(fs::metadata(&host_d).unwrap().mode() & 0o7777, 0o2755);
    a.st_mode = 0o755;
    v.setattr(CTX, dir.inode, a, None, SetattrValid::MODE)
        .unwrap();
    assert_eq!(fs::metadata(&host_d).unwrap().mode() & 0o7777, 0o755);

    v.rename(CTX, dir.inode, &c("f"), root, &c("g"), 0).unwrap();
    assert_eq!(
        read_all(&v, e.inode),
        b"hello",
        "the node follows the rename"
    );
    assert_eq!(fs::read(d.path().join("g")).unwrap(), b"hello");
    let (h, _) = v
        .open(CTX, e.inode, false, guest::O_WRONLY | guest::O_TRUNC)
        .unwrap();
    v.release(CTX, e.inode, 0, h.unwrap(), false, false, None)
        .unwrap();
    assert_eq!(fs::metadata(d.path().join("g")).unwrap().len(), 0);

    fs::hard_link(d.path().join("g"), d.path().join("g2")).unwrap();
    let shared = v.open(CTX, e.inode, false, guest::O_WRONLY);
    assert_eq!(errno(shared), libc::EPERM);

    let iii = v.mkdir(CTX, root, &c(".iii"), 0o755, 0, ext());
    assert_eq!(errno(iii), libc::EACCES);
    v.unlink(CTX, root, &c("g")).unwrap();
    v.rmdir(CTX, root, &c("d")).unwrap();
    assert!(!d.path().join("g").exists() && !d.path().join("d").exists());
    assert_eq!(errno(v.rmdir(CTX, TOP, &c("0"))), libc::EBUSY);
    v.forget(CTX, e.inode, 1);
    v.forget(CTX, dir.inode, 1);
}

#[test]
fn many_fuse_threads_share_one_view() {
    let d = tempfile::tempdir().unwrap();
    for i in 0..32 {
        fs::write(d.path().join(format!("f{i}")), vec![i as u8; 300_000]).unwrap();
    }
    fs::set_permissions(d.path(), fs::Permissions::from_mode(0o755)).unwrap();
    let (v, _manager) = view(&[(d.path(), true)]);
    let v = Arc::new(v);
    let workers: Vec<_> = (0..32u8)
        .map(|i| {
            let v = v.clone();
            thread::spawn(move || {
                let node = walk(&v, &format!("0/f{i}")).unwrap();
                read_all(&v, node) == vec![i; 300_000]
            })
        })
        .collect();
    assert!(workers.into_iter().all(|w| w.join().unwrap()));
}

#[test]
fn a_revoked_proxy_fails_the_view_with_eio() {
    let d = tempfile::tempdir().unwrap();
    fs::write(d.path().join("f"), b"x").unwrap();
    let (stream, mut manager, served) = proxy(&[(d.path(), false)]);
    let v = TreeViewFs::new(stream).unwrap();
    let f = walk(&v, "0/f").unwrap();
    manager.write_all(b"R").unwrap();
    served.join().unwrap().unwrap();
    assert_eq!(errno(v.getattr(CTX, f, None)), libc::EIO);
    assert_eq!(errno(lookup(&v, TOP, "0")), libc::EIO);
    // A view dropped after the end does not hang.
    drop(v);
}

/// Rev 3.5: a reply to no request is the view's own fault. The view sends
/// ABORT before it closes, and the proxy ends as a fault (exit 3), never as
/// an orderly close.
#[test]
fn a_view_fault_close_sends_abort_and_the_proxy_ends_with_a_fault() {
    use super::serve::End;
    use iii_filesystem::tree_proto;
    let d = tempfile::tempdir().unwrap();
    let (stream, _manager, served, mut tap) = super::serve::tests::tapped(&[(d.path(), true)]);
    let v = TreeViewFs::new(stream).unwrap();
    lookup(&v, TOP, "0").unwrap();
    // A frame "from the proxy" with an id the view never sent.
    tree_proto::write_reply(&mut tap, 9_999, Ok(&tree_proto::Reply::Empty)).unwrap();
    assert_eq!(served.join().unwrap().unwrap(), End::Fault);
    assert_eq!(errno(lookup(&v, TOP, "0")), libc::EIO);
    // The view's orderly close (drop) is not a fault.
    let (stream, _manager, served) = proxy(&[(d.path(), true)]);
    drop(TreeViewFs::new(stream).unwrap());
    assert_eq!(served.join().unwrap().unwrap(), End::Closed);
}

/// R7 rev 3, no caps: a writable folder with 20,000 entries and a path 70
/// folders deep lists, reads and writes; a nested `.iii` stays hidden and
/// cannot be made.
#[test]
fn a_big_deep_writable_folder_has_no_count_or_depth_cap() {
    let d = tempfile::tempdir().unwrap();
    let a = d.path().join("a");
    fs::create_dir(&a).unwrap();
    for i in 0..20_000 {
        fs::write(a.join(format!("f{i}")), b"").unwrap();
    }
    let parts: Vec<String> = (0..70).map(|i| format!("d{i}")).collect();
    let deep = parts.join("/");
    fs::create_dir_all(a.join(&deep)).unwrap();
    fs::write(a.join(&deep).join("leaf"), b"deep").unwrap();
    fs::create_dir_all(a.join("x/.iii")).unwrap();
    let (v, _manager) = view(&[(&a, false)]);
    let ext = Extensions::default;

    let names = list(&v, walk(&v, "0").unwrap());
    assert_eq!(names.len(), 20_002, "20,000 files, d0 and x");
    let leaf = walk(&v, &format!("0/{deep}/leaf")).unwrap();
    assert_eq!(read_all(&v, leaf), b"deep");
    let bottom = walk(&v, &format!("0/{deep}")).unwrap();
    let flags = guest::O_RDWR | guest::O_CREAT | guest::O_EXCL | guest::O_CLOEXEC;
    let (e, h, _) = v
        .create(CTX, bottom, &c("new"), 0o644, false, flags, 0o022, ext())
        .unwrap();
    v.release(CTX, e.inode, 0, h.unwrap(), false, false, None)
        .unwrap();
    assert!(a.join(&deep).join("new").exists());

    let x = walk(&v, "0/x").unwrap();
    assert_eq!(errno(lookup(&v, x, ".iii")), libc::ENOENT);
    assert!(list(&v, x).is_empty());
    assert_eq!(
        errno(v.mkdir(CTX, bottom, &c(".iii"), 0o755, 0, ext())),
        libc::EACCES
    );
}

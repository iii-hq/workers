//! `PassthroughFsBuilder::read_only(true)`, the mode the sandbox adapter
//! boots its per-sandbox trampoline root with
//! (`__vm-boot --rootfs-readonly`).
//!
//! Every mutating FUSE op a guest can send must fail with Linux `EROFS` and
//! leave the host tree unchanged; reads keep working. The default share stays
//! writable, so worker VMs (which do not opt in) are unaffected.

use std::collections::BTreeMap;
use std::ffi::CString;
use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use iii_filesystem::{
    Context, DynFileSystem, Extensions, FsOptions, PassthroughFs, SetattrValid, ZeroCopyReader,
    ZeroCopyWriter, stat64,
};

const ROOT_ID: u64 = 1;
const LINUX_EROFS: i32 = 30;
// Guest (Linux) open flags, as they arrive over virtio-fs.
const LINUX_O_RDONLY: u32 = 0;
const LINUX_O_WRONLY: u32 = 0o1;
const LINUX_O_RDWR: u32 = 0o2;
const LINUX_O_TRUNC: u32 = 0o1000;
const LINUX_O_APPEND: u32 = 0o2000;

#[test]
fn exact_file_handle_quota() {
    use iii_filesystem::{ExactFileFs, GrantMode};
    let fixture = || ExactFileFs::new(tempfile::tempfile().unwrap(), GrantMode::ReadOnly).unwrap();
    let fs = fixture();
    let ino = fs
        .lookup(root_ctx(), ROOT_ID, ExactFileFs::NAME)
        .unwrap()
        .inode;
    let open = |fs: &ExactFileFs| fs.open(root_ctx(), ino, false, LINUX_O_RDONLY);
    let first = open(&fs).unwrap().0.unwrap();
    for _ in 1..4096 {
        open(&fs).unwrap();
    }
    assert_eq!(open(&fs).unwrap_err().raw_os_error(), Some(libc::EMFILE));
    open(&fixture()).unwrap();
    fs.release(root_ctx(), ino, 0, first, false, false, None)
        .unwrap();
    assert!(
        fs.release(root_ctx(), ino, 0, first, false, false, None)
            .is_err()
    );
    open(&fs).unwrap();
    assert_eq!(open(&fs).unwrap_err().raw_os_error(), Some(libc::EMFILE));
}

/// Guest write payload (what a FUSE WRITE carries).
struct Payload(Vec<u8>);
impl ZeroCopyReader for Payload {
    fn read_to(&mut self, f: &File, count: usize, off: u64) -> io::Result<usize> {
        let n = count.min(self.0.len());
        f.write_at(&self.0[..n], off)
    }
}

/// Collects what a FUSE READ returns to the guest.
struct Sink(Vec<u8>);
impl ZeroCopyWriter for Sink {
    fn write_from(&mut self, f: &File, count: usize, off: u64) -> io::Result<usize> {
        let mut buf = vec![0u8; count];
        let n = f.read_at(&mut buf, off)?;
        self.0.extend_from_slice(&buf[..n]);
        Ok(n)
    }
}

fn cstr(s: &str) -> CString {
    CString::new(s).unwrap()
}

fn root_ctx() -> Context {
    Context {
        uid: 0,
        gid: 0,
        pid: 1,
    }
}

fn share(root: &Path, read_only: bool) -> PassthroughFs {
    let fs = PassthroughFs::builder()
        .root_dir(root)
        .read_only(read_only)
        .build()
        .unwrap();
    fs.init(FsOptions::empty()).unwrap();
    fs
}

fn lookup_path(fs: &PassthroughFs, path: &str) -> io::Result<u64> {
    let mut ino = ROOT_ID;
    for comp in path.split('/').filter(|c| !c.is_empty()) {
        ino = fs.lookup(root_ctx(), ino, &cstr(comp))?.inode;
    }
    Ok(ino)
}

fn fake_tree(dir: &Path) {
    std::fs::create_dir_all(dir.join("usr/bin")).unwrap();
    std::fs::create_dir_all(dir.join("etc/empty.d")).unwrap();
    std::fs::write(dir.join("usr/bin/tool"), b"ORIGINAL").unwrap();
    std::fs::set_permissions(
        dir.join("usr/bin/tool"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    std::fs::write(dir.join("etc/passwd"), b"root:x:0:0::/root:/bin/sh\n").unwrap();
}

/// Relative path -> (kind, mode, content) for every entry under `dir`.
fn snapshot(dir: &Path) -> BTreeMap<String, (&'static str, u32, Vec<u8>)> {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<String, (&'static str, u32, Vec<u8>)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let meta = std::fs::symlink_metadata(&path).unwrap();
            let rel = path.strip_prefix(base).unwrap().display().to_string();
            let mode = meta.permissions().mode();
            if meta.file_type().is_symlink() {
                let target = std::fs::read_link(&path).unwrap();
                out.insert(
                    rel,
                    ("symlink", mode, target.display().to_string().into_bytes()),
                );
            } else if meta.is_dir() {
                out.insert(rel, ("dir", mode, Vec::new()));
                walk(base, &path, out);
            } else {
                out.insert(rel, ("file", mode, std::fs::read(&path).unwrap()));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

fn assert_erofs<T>(op: &str, r: io::Result<T>) {
    match r {
        Err(e) => assert_eq!(
            e.raw_os_error(),
            Some(LINUX_EROFS),
            "{op}: expected EROFS, got {e:?}"
        ),
        Ok(_) => panic!("{op}: expected EROFS, got Ok"),
    }
}

#[test]
fn read_only_share_rejects_every_mutation_and_host_is_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    fake_tree(dir.path());
    let before = snapshot(dir.path());
    let fs = share(dir.path(), true);
    let ctx = root_ctx();
    let tool = lookup_path(&fs, "usr/bin/tool").unwrap();
    let bin = lookup_path(&fs, "usr/bin").unwrap();
    let etc = lookup_path(&fs, "etc").unwrap();

    assert_erofs("open O_WRONLY", fs.open(ctx, tool, false, LINUX_O_WRONLY));
    assert_erofs("open O_RDWR", fs.open(ctx, tool, false, LINUX_O_RDWR));
    assert_erofs(
        "open O_RDONLY|O_TRUNC",
        fs.open(ctx, tool, false, LINUX_O_RDONLY | LINUX_O_TRUNC),
    );
    assert_erofs(
        "create",
        fs.create(
            ctx,
            etc,
            &cstr("new.sh"),
            0o755,
            false,
            LINUX_O_RDWR,
            0,
            Extensions::default(),
        ),
    );
    assert_erofs(
        "mkdir",
        fs.mkdir(ctx, etc, &cstr("newdir"), 0o755, 0, Extensions::default()),
    );
    assert_erofs("unlink", fs.unlink(ctx, etc, &cstr("passwd")));
    assert_erofs("rmdir", fs.rmdir(ctx, etc, &cstr("empty.d")));
    assert_erofs(
        "rename",
        fs.rename(ctx, bin, &cstr("tool"), etc, &cstr("tool"), 0),
    );
    assert_erofs(
        "symlink",
        fs.symlink(
            ctx,
            &cstr("/usr/bin/tool"),
            etc,
            &cstr("link"),
            Extensions::default(),
        ),
    );
    assert_erofs("link", fs.link(ctx, tool, etc, &cstr("hardlink")));

    // WRITE on a handle the guest legitimately opened read-only.
    let (h, _) = fs.open(ctx, tool, false, LINUX_O_RDONLY).unwrap();
    let h = h.expect("read-only open returns a handle");
    assert_erofs(
        "write via read-only handle",
        fs.write(
            ctx,
            tool,
            h,
            &mut Payload(b"evil".to_vec()),
            4,
            0,
            None,
            false,
            false,
            0,
        ),
    );
    fs.release(ctx, tool, 0, h, false, false, None).unwrap();

    let mut attr: stat64 = unsafe { std::mem::zeroed() };
    attr.st_mode = 0o777;
    assert_erofs(
        "setattr chmod",
        fs.setattr(ctx, tool, attr, None, SetattrValid::MODE),
    );
    attr.st_size = 0;
    assert_erofs(
        "setattr truncate",
        fs.setattr(ctx, tool, attr, None, SetattrValid::SIZE),
    );

    assert_eq!(
        snapshot(dir.path()),
        before,
        "a read-only share changed the host tree"
    );
}

#[test]
fn read_only_share_still_serves_reads() {
    let dir = tempfile::tempdir().unwrap();
    fake_tree(dir.path());
    let fs = share(dir.path(), true);
    let ctx = root_ctx();

    let tool = lookup_path(&fs, "usr/bin/tool").unwrap();
    let (st, _) = fs.getattr(ctx, tool, None).unwrap();
    assert_eq!(st.st_size, 8);
    let (h, _) = fs.open(ctx, tool, false, LINUX_O_RDONLY).unwrap();
    let h = h.expect("read-only open returns a handle");
    let mut sink = Sink(Vec::new());
    let n = fs.read(ctx, tool, h, &mut sink, 64, 0, None, 0).unwrap();
    assert_eq!(n, 8);
    assert_eq!(sink.0, b"ORIGINAL");
    fs.release(ctx, tool, 0, h, false, false, None).unwrap();
}

#[test]
fn read_only_share_never_negotiates_writeback() {
    let dir = tempfile::tempdir().unwrap();
    fake_tree(dir.path());
    let negotiated = |read_only: bool| {
        PassthroughFs::builder()
            .root_dir(dir.path())
            .writeback(true)
            .read_only(read_only)
            .build()
            .unwrap()
            .init(FsOptions::WRITEBACK_CACHE)
            .unwrap()
    };
    assert!(
        negotiated(false).contains(FsOptions::WRITEBACK_CACHE),
        "control: a writable share with writeback(true) negotiates it"
    );
    assert!(
        !negotiated(true).contains(FsOptions::WRITEBACK_CACHE),
        "a read-only share must not negotiate the writeback cache"
    );
}

#[test]
fn default_share_stays_writable() {
    let dir = tempfile::tempdir().unwrap();
    fake_tree(dir.path());
    let fs = share(dir.path(), false);
    let etc = lookup_path(&fs, "etc").unwrap();

    fs.unlink(root_ctx(), etc, &cstr("passwd")).unwrap();
    assert!(
        !dir.path().join("etc/passwd").exists(),
        "the default (writable) share must keep working for worker VMs"
    );
}

fn open_for(fs: &dyn DynFileSystem, ino: u64, flags: u32) -> u64 {
    fs.open(root_ctx(), ino, false, flags).unwrap().0.unwrap()
}

fn read_from(fs: &dyn DynFileSystem, ino: u64, handle: u64) -> io::Result<Vec<u8>> {
    let mut sink = Sink(Vec::new());
    fs.read(root_ctx(), ino, handle, &mut sink, 64, 0, None, 0)?;
    Ok(sink.0)
}

fn overwrite(fs: &dyn DynFileSystem, ino: u64, handle: u64) -> io::Result<usize> {
    fs.write(
        root_ctx(),
        ino,
        handle,
        &mut Payload(b"XY".to_vec()),
        2,
        1,
        None,
        false,
        false,
        0,
    )
}

#[test]
fn exact_file_serves_only_the_pinned_leaf_and_releases_it() {
    use iii_filesystem::{EXACT_FILE_OPEN_FLAGS, ExactFileFs, GrantMode};
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source");
    let moved = dir.path().join("moved");
    std::fs::write(&source, b"abcd").unwrap();
    let data = File::options()
        .read(true)
        .write(true)
        .open(&source)
        .unwrap();
    data.try_lock().unwrap();
    std::fs::rename(&source, &moved).unwrap();
    std::fs::write(&source, b"replacement").unwrap();
    let fs = ExactFileFs::new(data, GrantMode::ReadWrite).unwrap();
    let ctx = root_ctx();
    assert!(
        !fs.init(FsOptions::WRITEBACK_CACHE)
            .unwrap()
            .contains(FsOptions::WRITEBACK_CACHE)
    );
    let ino = fs.lookup(ctx, ROOT_ID, ExactFileFs::NAME).unwrap().inode;
    assert!(fs.lookup(ctx, ROOT_ID, c"source").is_err());
    assert!(fs.lookup(ctx, ROOT_ID, c"moved").is_err());
    assert!(fs.unlink(ctx, ROOT_ID, ExactFileFs::NAME).is_err());
    for flags in [LINUX_O_TRUNC, LINUX_O_APPEND] {
        assert!(fs.open(ctx, ino, false, LINUX_O_RDWR | flags).is_err());
    }
    let ro = open_for(&fs, ino, LINUX_O_RDONLY | EXACT_FILE_OPEN_FLAGS);
    assert_eq!(read_from(&fs, ino, ro).unwrap(), b"abcd");
    assert!(overwrite(&fs, ino, ro).is_err());
    fs.release(ctx, ino, 0, ro, false, false, None).unwrap();
    assert!(read_from(&fs, ino, ro).is_err());
    let rw = open_for(&fs, ino, LINUX_O_RDWR);
    assert_eq!(overwrite(&fs, ino, rw).unwrap(), 2);
    assert_eq!(read_from(&fs, ino, rw).unwrap(), b"aXYd");
    fs.destroy();
    assert!(overwrite(&fs, ino, rw).is_err());
    let observer = File::open(&moved).unwrap();
    assert!(matches!(
        observer.try_lock(),
        Err(std::fs::TryLockError::WouldBlock)
    ));
    drop(fs);
    observer.try_lock().unwrap();
    assert_eq!(std::fs::read(moved).unwrap(), b"aXYd");
    assert_eq!(std::fs::read(source).unwrap(), b"replacement");
    dir.close().unwrap();
}

#[test]
fn exact_file_requires_a_compatible_descriptor_and_honors_read_only() {
    use iii_filesystem::{ExactFileFs, GrantMode};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("data");
    std::fs::write(&path, b"unchanged").unwrap();
    assert!(ExactFileFs::new(File::open(dir.path()).unwrap(), GrantMode::ReadOnly).is_err());
    assert!(ExactFileFs::new(File::open(&path).unwrap(), GrantMode::ReadWrite).is_err());
    assert!(
        PassthroughFs::from_directory(File::open(&path).unwrap(), GrantMode::ReadOnly).is_err()
    );
    let data = File::options().read(true).write(true).open(&path).unwrap();
    let fs = ExactFileFs::new(data, GrantMode::ReadOnly).unwrap();
    let ino = fs
        .lookup(root_ctx(), ROOT_ID, ExactFileFs::NAME)
        .unwrap()
        .inode;
    for flags in [LINUX_O_RDWR, LINUX_O_WRONLY, LINUX_O_TRUNC] {
        assert_erofs("RO open", fs.open(root_ctx(), ino, false, flags));
    }
    let h = open_for(&fs, ino, LINUX_O_RDONLY);
    assert_erofs("RO write", overwrite(&fs, ino, h));
    assert_eq!(read_from(&fs, ino, h).unwrap(), b"unchanged");
    assert_eq!(std::fs::read(path).unwrap(), b"unchanged");
}

#[test]
fn ordinary_descriptor_share_sees_live_changes_at_the_pinned_root() {
    use iii_filesystem::GrantMode;

    for mode in [GrantMode::ReadOnly, GrantMode::ReadWrite] {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        let moved = dir.path().join("moved");
        std::fs::create_dir(&source).unwrap();
        let fs = PassthroughFs::from_directory(File::open(&source).unwrap(), mode).unwrap();
        assert!(!fs.serves_init());
        fs.init(FsOptions::empty()).unwrap();

        // Add an ordinary file after init and after the host renamed the share.
        std::fs::rename(&source, &moved).unwrap();
        std::fs::create_dir(&source).unwrap();
        std::fs::write(source.join("init.krun"), b"replacement").unwrap();
        let data = moved.join("init.krun");
        std::fs::write(&data, b"data").unwrap();
        let ino = lookup_path(&fs, "init.krun").unwrap();
        let ro = open_for(&fs, ino, LINUX_O_RDONLY);
        assert_eq!(read_from(&fs, ino, ro).unwrap(), b"data");
        std::fs::write(&data, b"live").unwrap();
        assert_eq!(read_from(&fs, ino, ro).unwrap(), b"live");

        match mode {
            GrantMode::ReadOnly => {
                assert_erofs("RO open", fs.open(root_ctx(), ino, false, LINUX_O_RDWR));
                assert_erofs("RO write", overwrite(&fs, ino, ro));
                assert_eq!(std::fs::read(&data).unwrap(), b"live");
            }
            GrantMode::ReadWrite => {
                let rw = open_for(&fs, ino, LINUX_O_RDWR);
                assert_eq!(overwrite(&fs, ino, rw).unwrap(), 2);
                assert_eq!(std::fs::read(&data).unwrap(), b"lXYe");
            }
        }
        assert_eq!(
            std::fs::read(source.join("init.krun")).unwrap(),
            b"replacement"
        );
        fs.destroy();
    }
}

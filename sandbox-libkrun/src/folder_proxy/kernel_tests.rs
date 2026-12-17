//! D: the host kernel against `TreeViewFs` and the in-process proxy, on a
//! writable folder. Needs /dev/fuse and fusermount3: run with `--ignored`.
use super::serve::tests::proxy;
use crate::cli::test_support::FuseMount;
use iii_filesystem::TreeViewFs;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::Arc;
use std::thread;

/// The view reports owner 0 and the mount needs `default_permissions`
/// (the server enables FUSE_ALLOW_IDMAP), so a non-root test reaches the
/// proxy only through the "other" bits: the host side opens them.
/// A test artifact: this host uid is not 0, but the jail's worker is uid 0
/// and gets the owner bits.
fn open_to_all(p: &Path, mode: u32) {
    fs::set_permissions(p, fs::Permissions::from_mode(mode)).unwrap();
}

fn errno<T>(r: io::Result<T>) -> Option<i32> {
    r.err().and_then(|e| e.raw_os_error())
}

fn mkfifo(p: &Path) -> io::Result<()> {
    let c = std::ffi::CString::new(p.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: a NUL-terminated path.
    if unsafe { libc::mkfifo(c.as_ptr(), 0o644) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// A shared writable mapping of `file`: `data` stored at 0, then `msync`.
fn store_mapped(file: &File, data: &[u8]) {
    let len = 4096;
    // SAFETY: a fresh shared mapping of a live descriptor, `len` bytes.
    let p = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            len,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED,
            file.as_raw_fd(),
            0,
        )
    };
    assert_ne!(p, libc::MAP_FAILED, "{}", io::Error::last_os_error());
    // SAFETY: `p` maps `len` >= `data.len()` writable bytes; msync and
    // munmap take the same range.
    unsafe {
        std::ptr::copy_nonoverlapping(data.as_ptr(), p.cast::<u8>(), data.len());
        assert_eq!(libc::msync(p, len, libc::MS_SYNC), 0);
        assert_eq!(libc::munmap(p, len), 0);
    }
}

/// The run's descriptors still open in this process (the drain closes all).
fn open_under(dir: &Path) -> Vec<std::path::PathBuf> {
    fs::read_dir("/proc/self/fd")
        .unwrap()
        .filter_map(|e| fs::read_link(e.ok()?.path()).ok())
        .filter(|target| target.starts_with(dir))
        .collect()
}

#[test]
#[ignore]
fn kernel_fuse_mount_writes_through_the_proxy() {
    let dir = tempfile::tempdir().unwrap();
    let (rw, other, mnt) = (
        dir.path().join("rw"),
        dir.path().join("other"),
        dir.path().join("mnt"),
    );
    for d in [&rw, &other, &mnt] {
        fs::create_dir(d).unwrap();
    }
    open_to_all(&rw, 0o777);
    open_to_all(&other, 0o777);
    fs::write(rw.join("shared"), b"store").unwrap();
    open_to_all(&rw.join("shared"), 0o666);
    fs::hard_link(rw.join("shared"), dir.path().join("outside")).unwrap();

    let (view, manager, served) = proxy(&[(&rw, false), (&other, false)]);
    let fs = TreeViewFs::new(view).unwrap();
    let options = "rw,nosuid,nodev,noexec,default_permissions";
    let (mut mount, device) = FuseMount::new(&mnt, options);
    let kernel = thread::spawn(move || iii_filesystem::fuse_dev::serve(&device, Arc::new(fs)));
    let top = mnt.join("0");

    // Write-through: the host sees a write at close, no fsync needed.
    fs::write(top.join("a"), b"hello").unwrap();
    assert_eq!(fs::read(rw.join("a")).unwrap(), b"hello");
    assert_eq!(fs::read(top.join("a")).unwrap(), b"hello");

    // A shared writable mapping reaches the host at msync; fsync works.
    let m = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(top.join("m"))
        .unwrap();
    m.set_len(4096).unwrap();
    store_mapped(&m, b"mapped");
    m.sync_all().unwrap();
    m.sync_data().unwrap();
    assert_eq!(&fs::read(rw.join("m")).unwrap()[..6], b"mapped");
    drop(m);

    // A sparse 5 GiB file, written and read above 4 GiB.
    let big = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(top.join("big"))
        .unwrap();
    let at = (4u64 << 30) + 12345;
    big.set_len(5 << 30).unwrap();
    big.write_all_at(b"far", at).unwrap();
    let mut back = [0; 3];
    big.read_exact_at(&mut back, at).unwrap();
    assert_eq!(&back, b"far");
    File::open(rw.join("big"))
        .unwrap()
        .read_exact_at(&mut back, at)
        .unwrap();
    assert_eq!(&back, b"far");
    drop(big);

    // Set-ID bits never reach the host.
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o4755)
        .open(top.join("suid"))
        .unwrap();
    assert_eq!(fs::metadata(rw.join("suid")).unwrap().mode() & 0o7000, 0);
    // The set-ID rule through the kernel needs the reported owner:
    // `kernel_set_id_bits_are_kept_or_cleared_never_added`.

    // Rename, mkdir, unlink, rmdir.
    fs::create_dir(top.join("d")).unwrap();
    open_to_all(&rw.join("d"), 0o777);
    fs::rename(top.join("a"), top.join("d/b")).unwrap();
    assert!(!rw.join("a").exists());
    assert_eq!(fs::read(rw.join("d/b")).unwrap(), b"hello");
    // protected_hardlinks would refuse the link before the view does.
    open_to_all(&rw.join("d/b"), 0o666);

    // No symlink, hard link or FIFO; no `.iii`; no rename between folders.
    let link = std::os::unix::fs::symlink("/etc/passwd", top.join("l"));
    assert_eq!(errno(link), Some(libc::EPERM));
    assert_eq!(
        errno(fs::hard_link(top.join("d/b"), top.join("h"))),
        Some(libc::EPERM)
    );
    assert_eq!(errno(mkfifo(&top.join("p"))), Some(libc::EPERM));
    assert_eq!(errno(File::create(top.join(".iii"))), Some(libc::EACCES));
    assert_eq!(
        errno(fs::create_dir(top.join("d/.III"))),
        Some(libc::EACCES)
    );
    assert_eq!(
        errno(fs::rename(top.join("d/b"), mnt.join("1/b"))),
        Some(libc::EXDEV)
    );

    // A file with two links: read yes, write no.
    assert_eq!(fs::read(top.join("shared")).unwrap(), b"store");
    let w = OpenOptions::new().write(true).open(top.join("shared"));
    assert_eq!(errno(w), Some(libc::EPERM));
    assert_eq!(fs::read(dir.path().join("outside")).unwrap(), b"store");

    fs::remove_file(top.join("d/b")).unwrap();
    fs::remove_dir(top.join("d")).unwrap();
    assert!(!rw.join("d").exists());

    // Unmount ends the device loop with ENODEV; the revoke drains the proxy.
    mount.unmount();
    kernel.join().unwrap().unwrap();
    drop(manager);
    served.join().unwrap().unwrap();
    // The control thread lets go of the tree a moment after the revoke.
    let mut left = open_under(dir.path());
    for _ in 0..40 {
        if left.is_empty() {
            break;
        }
        thread::sleep(std::time::Duration::from_millis(25));
        left = open_under(dir.path());
    }
    assert_eq!(left, Vec::<std::path::PathBuf>::new());
}

/// Rev 3.3 detached handles through the kernel: with attribute TTL 0 the
/// kernel asks GETATTR on the node (no handle) before a read, an fstat or
/// an `lseek(SEEK_END)`, and SETATTR for an ftruncate. After the worker's
/// own unlink or rename-over, those still reach the open file.
#[test]
#[ignore]
fn kernel_open_files_survive_the_workers_unlink_and_rename_over() {
    use std::io::{Read, Seek, SeekFrom};
    let dir = tempfile::tempdir().unwrap();
    let (rw, mnt) = (dir.path().join("rw"), dir.path().join("mnt"));
    for d in [&rw, &mnt] {
        fs::create_dir(d).unwrap();
    }
    open_to_all(&rw, 0o777);
    for (name, data) in [("f", "data"), ("old", "old"), ("new", "new")] {
        fs::write(rw.join(name), data).unwrap();
        open_to_all(&rw.join(name), 0o666);
    }
    let (view, manager, served) = proxy(&[(&rw, false)]);
    let fs = TreeViewFs::new(view).unwrap();
    let options = "rw,nosuid,nodev,noexec,default_permissions";
    let (mut mount, device) = FuseMount::new(&mnt, options);
    let kernel = thread::spawn(move || iii_filesystem::fuse_dev::serve(&device, Arc::new(fs)));
    let top = mnt.join("0");

    // Unlink with the file open: read, fstat, seek to the end, write and
    // ftruncate still reach it (fchmod and utimes need the owner here).
    let mut f = OpenOptions::new()
        .read(true)
        .write(true)
        .open(top.join("f"))
        .unwrap();
    fs::remove_file(top.join("f")).unwrap();
    assert!(!rw.join("f").exists());
    assert_eq!(f.metadata().unwrap().len(), 4);
    let mut got = String::new();
    f.read_to_string(&mut got).unwrap();
    assert_eq!(got, "data");
    f.write_all_at(b"!", 4).unwrap();
    assert_eq!(f.seek(SeekFrom::End(0)).unwrap(), 5);
    f.set_len(2).unwrap();
    assert_eq!(f.metadata().unwrap().len(), 2);
    assert_eq!(f.read_at(&mut [0; 8], 0).unwrap(), 2);
    drop(f);

    // Rename over an open file: the old descriptor keeps the old file.
    let old = File::open(top.join("old")).unwrap();
    fs::rename(top.join("new"), top.join("old")).unwrap();
    let mut buf = [0; 8];
    assert_eq!(old.read_at(&mut buf, 0).unwrap(), 3);
    assert_eq!(&buf[..3], b"old");
    assert_eq!(old.metadata().unwrap().len(), 3);
    assert_eq!(fs::read(top.join("old")).unwrap(), b"new");
    drop(old);

    mount.unmount();
    kernel.join().unwrap().unwrap();
    drop(manager);
    served.join().unwrap().unwrap();
}

/// The R7 lane layout (folder 0755, file 0600, both the host user's) under a
/// mode-checking mount, as virtiofs does in the guest: the worker reads and
/// creates only when the view reports it as the owner. With owner 0 a
/// non-root worker is "other": EACCES. A chown to another id is EPERM.
#[test]
#[ignore]
fn the_reported_owner_gets_the_owner_bits() {
    // SAFETY: plain id queries.
    let me = unsafe { (libc::geteuid(), libc::getegid()) };
    assert_ne!(me.0, 0, "run as a non-root user");
    for (owner, works) in [(me, true), ((0, 0), false)] {
        let dir = tempfile::tempdir().unwrap();
        let (rw, mnt) = (dir.path().join("rw"), dir.path().join("mnt"));
        fs::create_dir(&rw).unwrap();
        fs::create_dir(&mnt).unwrap();
        open_to_all(&rw, 0o755);
        fs::write(rw.join("x"), b"data").unwrap();
        open_to_all(&rw.join("x"), 0o600);

        let (view, manager, served) = proxy(&[(&rw, false)]);
        let fs = TreeViewFs::new(view).unwrap().owned_by(owner.0, owner.1);
        let options = "rw,nosuid,nodev,noexec,default_permissions";
        let (mut mount, device) = FuseMount::new(&mnt, options);
        let kernel = thread::spawn(move || iii_filesystem::fuse_dev::serve(&device, Arc::new(fs)));
        let top = mnt.join("0");

        let read = fs::read(top.join("x"));
        let made = fs::write(top.join("new"), b"n");
        if works {
            assert_eq!(read.unwrap(), b"data");
            made.unwrap();
            assert_eq!(fs::read(rw.join("new")).unwrap(), b"n");
            let meta = fs::metadata(top.join("x")).unwrap();
            assert_eq!((meta.uid(), meta.gid()), me);
            // A chown to the reported owner changes nothing; another is EPERM.
            std::os::unix::fs::chown(top.join("x"), Some(me.0), Some(me.1)).unwrap();
            let other = std::os::unix::fs::chown(top.join("x"), Some(me.0 + 1), None);
            assert_eq!(errno(other), Some(libc::EPERM));
            assert_eq!(fs::metadata(rw.join("x")).unwrap().mode() & 0o7777, 0o600);
        } else {
            assert_eq!(errno(read), Some(libc::EACCES));
            assert_eq!(errno(made), Some(libc::EACCES));
            assert!(!rw.join("new").exists());
        }

        mount.unmount();
        kernel.join().unwrap().unwrap();
        drop(manager);
        served.join().unwrap().unwrap();
    }
}

/// Rev 3.6b: a read-only folder shows the host mode, write bits too, so a
/// mode-checking kernel lets the owner's write reach the mount's or the
/// proxy's EROFS (not EACCES). With the `ro` mount flag the kernel refuses
/// first; on a `rw` mount the proxy does. A host file that is really 0444
/// stays EACCES where the kernel checks the mode first.
#[test]
#[ignore]
fn kernel_a_read_only_folder_shows_the_host_mode_and_writes_get_erofs() {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    // SAFETY: plain id queries.
    let me = unsafe { (libc::geteuid(), libc::getegid()) };
    let truncate = |p: &Path| {
        let c = CString::new(p.as_os_str().as_bytes()).unwrap();
        // SAFETY: a valid C path.
        if unsafe { libc::truncate(c.as_ptr(), 0) } == 0 {
            None
        } else {
            Some(io::Error::last_os_error().raw_os_error().unwrap())
        }
    };
    let write_open = |p: &Path| errno(OpenOptions::new().write(true).open(p));
    for (options, locked) in [
        ("ro,nosuid,nodev,noexec,default_permissions", libc::EROFS),
        ("rw,nosuid,nodev,noexec,default_permissions", libc::EACCES),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (ro, mnt) = (dir.path().join("ro"), dir.path().join("mnt"));
        fs::create_dir(&ro).unwrap();
        fs::create_dir(&mnt).unwrap();
        open_to_all(&ro, 0o755);
        fs::write(ro.join("f"), b"data").unwrap();
        open_to_all(&ro.join("f"), 0o644);
        fs::write(ro.join("g"), b"lock").unwrap();
        open_to_all(&ro.join("g"), 0o444);

        let (view, manager, served) = proxy(&[(&ro, true)]);
        let fs = TreeViewFs::new(view).unwrap().owned_by(me.0, me.1);
        let (mut mount, device) = FuseMount::new(&mnt, options);
        let kernel = thread::spawn(move || iii_filesystem::fuse_dev::serve(&device, Arc::new(fs)));
        let top = mnt.join("0");

        let shown = fs::metadata(top.join("f")).unwrap().mode() & 0o7777;
        assert_eq!(shown, 0o644, "{options}");
        assert_eq!(fs::metadata(&top).unwrap().mode() & 0o7777, 0o755);
        assert_eq!(fs::read(top.join("f")).unwrap(), b"data");
        assert_eq!(truncate(&top.join("f")), Some(libc::EROFS), "{options}");
        assert_eq!(write_open(&top.join("f")), Some(libc::EROFS), "{options}");
        assert_eq!(write_open(&top.join("g")), Some(locked), "{options}");
        assert_eq!(fs::read(ro.join("f")).unwrap(), b"data");

        mount.unmount();
        kernel.join().unwrap().unwrap();
        drop(manager);
        served.join().unwrap().unwrap();
    }
}

/// Rev 3.5e set-ID rule through a real kernel. The view reports the test
/// user as the owner, so the kernel passes each chmod on to the proxy. A
/// file's chmod with set-user-ID, or set-group-ID with group execute, is
/// EPERM, clearing works; a write or truncation of a set-ID file passes; a
/// directory's may keep or clear its own bits, never add one. CREATE
/// strips them; a new directory under a g+s parent inherits g+s.
#[test]
#[ignore]
fn kernel_set_id_bits_are_kept_or_cleared_never_added() {
    // SAFETY: plain id queries; umask sets this process's creation mask (a
    // known one for the permission bits below; the proxy runs here too).
    let (me, umask) = unsafe { ((libc::geteuid(), libc::getegid()), libc::umask(0o022)) };
    let dir = tempfile::tempdir().unwrap();
    let (rw, mnt) = (dir.path().join("rw"), dir.path().join("mnt"));
    fs::create_dir(&rw).unwrap();
    fs::create_dir(&mnt).unwrap();
    open_to_all(&rw, 0o755);
    fs::write(rw.join("plain"), b"data").unwrap();
    open_to_all(&rw.join("plain"), 0o755);
    fs::write(rw.join("suid"), b"").unwrap();
    open_to_all(&rw.join("suid"), 0o4755);
    fs::create_dir(rw.join("shared")).unwrap();
    open_to_all(&rw.join("shared"), 0o2755);
    fs::write(rw.join("six"), b"data").unwrap();
    open_to_all(&rw.join("six"), 0o6745);

    let (view, manager, served) = proxy(&[(&rw, false)]);
    let fs = TreeViewFs::new(view).unwrap().owned_by(me.0, me.1);
    let options = "rw,nosuid,nodev,noexec,default_permissions";
    let (mut mount, device) = FuseMount::new(&mnt, options);
    let kernel = thread::spawn(move || iii_filesystem::fuse_dev::serve(&device, Arc::new(fs)));
    let top = mnt.join("0");
    let host = |name: &str| fs::metadata(rw.join(name)).unwrap().mode() & 0o7777;
    let chmod = |name: &str, mode: u32| {
        errno(fs::set_permissions(
            top.join(name),
            fs::Permissions::from_mode(mode),
        ))
    };

    // Adding a set-ID bit that grants is EPERM; nothing changes.
    for grants in [0o4755, 0o2755, 0o4644] {
        assert_eq!(chmod("plain", grants), Some(libc::EPERM), "{grants:o}");
        assert_eq!(host("plain"), 0o755);
    }
    assert_eq!(fs::read(rw.join("plain")).unwrap(), b"data");
    // Rev 3.5e: set-group-ID without g+x grants nothing and passes.
    assert_eq!(chmod("plain", 0o2644), None);
    assert_eq!(host("plain"), 0o2644);
    // A write, then a truncation, of a 0o6745 file pass; the file ends
    // 0o2745. A guest kernel may send SETATTR MODE 0o2745 first (killpriv;
    // the unit test covers it); this host kernel sends none, and the host's
    // write or truncation clears set-user-ID itself.
    let mut six = OpenOptions::new()
        .write(true)
        .open(top.join("six"))
        .unwrap();
    six.write_all(b"DATA").unwrap();
    drop(six);
    assert_eq!(fs::read(rw.join("six")).unwrap(), b"DATA");
    assert_eq!(host("six"), 0o2745);
    open_to_all(&rw.join("six"), 0o6745);
    let six = OpenOptions::new()
        .write(true)
        .open(top.join("six"))
        .unwrap();
    six.set_len(1).unwrap();
    drop(six);
    assert_eq!(fs::read(rw.join("six")).unwrap(), b"D");
    assert_eq!(host("six"), 0o2745);
    // A g+s directory shows its bit; a chmod that keeps it passes, so does
    // one that clears it; adding it back is EPERM.
    assert_eq!(
        fs::metadata(top.join("shared")).unwrap().mode() & 0o7777,
        0o2755
    );
    assert_eq!(chmod("shared", 0o2775), None);
    assert_eq!(host("shared"), 0o2775);
    // A new directory inherits g+s from the host; an asked one is not set.
    fs::create_dir(top.join("shared/sub")).unwrap();
    assert_eq!(host("shared/sub"), 0o2755);
    // The guest's vfs_mkdir strips an asked S_ISGID before MKDIR, so this
    // passes without the proxy's mask too (the unit test covers the mask).
    std::os::unix::fs::DirBuilderExt::mode(&mut fs::DirBuilder::new(), 0o2755)
        .create(top.join("asked"))
        .unwrap();
    assert_eq!(host("asked"), 0o755);
    assert_eq!(chmod("shared", 0o755), None);
    assert_eq!(host("shared"), 0o755);
    assert_eq!(chmod("shared", 0o2755), Some(libc::EPERM));
    assert_eq!(host("shared"), 0o755);
    // A set-user-ID file cannot keep its bit; clearing works.
    assert_eq!(chmod("suid", 0o4700), Some(libc::EPERM));
    assert_eq!(host("suid"), 0o4755);
    assert_eq!(chmod("suid", 0o700), None);
    assert_eq!(host("suid"), 0o700);
    // CREATE strips the bits.
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o4755)
        .open(top.join("new"))
        .unwrap();
    assert_eq!(host("new"), 0o755);

    mount.unmount();
    kernel.join().unwrap().unwrap();
    drop(manager);
    served.join().unwrap().unwrap();
    // SAFETY: as above.
    unsafe { libc::umask(umask) };
}

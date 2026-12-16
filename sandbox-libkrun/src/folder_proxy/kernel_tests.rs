//! D: the host kernel against `TreeViewFs` and the in-process proxy, on a
//! writable folder. Needs /dev/fuse and fusermount3: run with `--ignored`.
use super::serve::tests::proxy;
use crate::cli::test_support::FuseMount;
use iii_filesystem::TreeViewFs;
use std::fs::{self, File, OpenOptions};
use std::io;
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

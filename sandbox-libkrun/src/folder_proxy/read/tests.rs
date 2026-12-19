use super::*;
use crate::folder_proxy::MAX_NODES;
use std::collections::BTreeSet;
#[cfg(target_os = "linux")]
use std::os::unix::fs::PermissionsExt;
use std::os::unix::fs::symlink;
use std::path::Path;

fn tree(folders: &[(&Path, bool)]) -> Tree {
    let roots = folders
        .iter()
        .map(|(p, ro)| (OwnedFd::from(File::open(p).unwrap()), *ro))
        .collect();
    Tree::new(roots, Default::default(), MAX_NODES).unwrap()
}
fn entry_of(r: Result<Reply, Errno>) -> Attr {
    match r.unwrap() {
        Reply::Entry(a) | Reply::Attr(a) => a,
        other => panic!("{other:?}"),
    }
}
fn handle_of(r: Result<Reply, Errno>) -> u64 {
    match r.unwrap() {
        Reply::Handle(h) => h,
        other => panic!("{other:?}"),
    }
}
fn data_of(r: Result<Reply, Errno>) -> Vec<u8> {
    match r.unwrap() {
        Reply::Data(d) => d,
        other => panic!("{other:?}"),
    }
}
fn lookup_path(t: &Tree, folder: &str, path: &str) -> Attr {
    let mut a = entry_of(lookup(t, TOP, folder.as_bytes()));
    for name in path.split('/').filter(|n| !n.is_empty()) {
        a = entry_of(lookup(t, a.node, name.as_bytes()));
    }
    a
}
fn listing(t: &Tree, node: u64, max: u32) -> Vec<DirEntry> {
    let h = handle_of(opendir(t, node));
    let (mut all, mut cookie) = (Vec::new(), 0);
    loop {
        let Reply::Dir(page) = readdir(t, h, cookie, max).unwrap() else {
            panic!()
        };
        let Some(last) = page.last() else { break };
        cookie = last.next;
        all.extend(page);
    }
    releasedir(t, h).unwrap();
    all
}

#[test]
fn top_has_one_entry_per_folder_and_no_listing() {
    let d = tempfile::tempdir().unwrap();
    let (a, b) = (d.path().join("a"), d.path().join("b"));
    std::fs::create_dir(&a).unwrap();
    std::fs::create_dir(&b).unwrap();
    let t = tree(&[(&a, true), (&b, false)]);
    assert_eq!(hello(&t, VERSION), Ok(Reply::Hello { folders: 2 }));
    assert_eq!(hello(&t, VERSION + 1), Err(libc::EPROTO));
    let top = entry_of(getattr(&t, TOP));
    assert_eq!(
        (top.node, top.mode),
        (TOP, crate::folder_proxy::sys::mode::S_IFDIR | 0o555)
    );
    let r0 = entry_of(lookup(&t, TOP, b"0"));
    let r1 = entry_of(lookup(&t, TOP, b"1"));
    assert_eq!((r0.node, r1.node), (2, 3));
    // Each root shows its host mode, a read-only one too (rev 3.6b).
    use std::os::unix::fs::MetadataExt;
    for (r, host) in [(r0, &a), (r1, &b)] {
        let host_mode = std::fs::metadata(host).unwrap().mode();
        assert_eq!(r.mode, host_mode);
    }
    for bad in [&b"2"[..], b"00", b"+1", b"a"] {
        assert_eq!(lookup(&t, TOP, bad), Err(libc::ENOENT));
    }
    assert_eq!(opendir(&t, TOP), Err(libc::EACCES));
    assert_eq!(open(&t, TOP, 0), Err(libc::EISDIR));
    assert!(matches!(statfs(&t, TOP), Ok(Reply::Statfs(_))));
}

#[test]
fn nested_files_open_and_read_through_their_handles() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("x/y")).unwrap();
    std::fs::write(d.path().join("x/y/f"), b"hello world").unwrap();
    let t = tree(&[(d.path(), true)]);
    let f = lookup_path(&t, "0", "x/y/f");
    assert_eq!(f.size, 11);
    let h = handle_of(open(&t, f.node, libc::O_RDONLY as u32));
    assert_eq!(data_of(read(&t, h, 6, 100)), b"world");
    assert_eq!(data_of(read(&t, h, 11, 100)), b"");
    assert_eq!(data_of(read(&t, h, u64::MAX, 100)), b"");
    release(&t, h).unwrap();
    assert_eq!(read(&t, h, 0, 1), Err(libc::EBADF));
    let y = lookup_path(&t, "0", "x/y");
    assert_eq!(open(&t, y.node, 0), Err(libc::EISDIR));
    assert_eq!(opendir(&t, f.node), Err(libc::ENOTDIR));
    // Other bits are ignored; O_ACCMODE itself is no access mode.
    let h = handle_of(open(&t, f.node, (libc::O_CREAT | libc::O_EXCL) as u32));
    assert_eq!(data_of(read(&t, h, 0, 5)), b"hello");
    assert_eq!(open(&t, f.node, libc::O_ACCMODE as u32), Err(libc::EINVAL));
    // A read-only folder: every open for write or truncate is EROFS.
    for flags in [libc::O_WRONLY, libc::O_RDWR, libc::O_RDONLY | libc::O_TRUNC] {
        assert_eq!(open(&t, f.node, flags as u32), Err(errno::READ_ONLY));
    }
    assert_eq!(
        std::fs::read(d.path().join("x/y/f")).unwrap(),
        b"hello world"
    );
}

#[test]
fn a_sparse_file_reads_past_four_gibibytes() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("big");
    let file = File::create(&path).unwrap();
    file.set_len(5 << 30).unwrap();
    let at = (4 << 30) + 12345;
    file.write_at(b"far", at).unwrap();
    let t = tree(&[(d.path(), true)]);
    let big = lookup_path(&t, "0", "big");
    assert_eq!(big.size, 5 << 30);
    let h = handle_of(open(&t, big.node, 0));
    assert_eq!(data_of(read(&t, h, at, 3)), b"far");
    let whole = data_of(read(&t, h, at - 1, MAX_DATA as u32));
    assert_eq!(whole.len(), MAX_DATA);
    assert_eq!(&whole[..4], b"\0far");
}

#[test]
fn listings_page_through_admitted_entries_only() {
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    let mut expected = BTreeSet::new();
    for i in 0..10_000 {
        let name = format!("file-{i:05}-{}", "n".repeat(i % 200));
        std::fs::write(r.join(&name), b"").unwrap();
        expected.insert(name);
    }
    std::fs::create_dir(r.join("sub")).unwrap();
    expected.insert("sub".into());
    symlink("/etc/passwd", r.join("link")).unwrap();
    std::fs::create_dir(r.join(".iii")).unwrap();
    // APFS folds case: `.IIi` is `.iii` there.
    #[cfg(target_os = "linux")]
    std::fs::write(r.join(".IIi"), b"").unwrap();
    nix::unistd::mkfifo(&r.join("fifo"), nix::sys::stat::Mode::S_IRWXU).unwrap();
    let t = tree(&[(r, false)]);
    let root = entry_of(lookup(&t, TOP, b"0"));
    for max in [MAX_DIR_PAGE as u32, 4096] {
        let all = listing(&t, root.node, max);
        let names: BTreeSet<String> = all
            .iter()
            .map(|e| String::from_utf8(e.name.clone()).unwrap())
            .collect();
        assert_eq!(all.len(), names.len(), "no entry twice");
        assert_eq!(names, expected);
        for e in &all {
            let want = if e.name == b"sub" {
                libc::DT_DIR
            } else {
                libc::DT_REG
            };
            assert_eq!(e.kind, want);
            assert_ne!(e.ino, 0);
        }
    }
    // Too small for one entry of the longest name.
    let h = handle_of(opendir(&t, root.node));
    assert_eq!(readdir(&t, h, 0, 100), Err(libc::EINVAL));
    // Listing a node creates no node.
    assert_eq!(t.recorded(), 0);
}

#[test]
fn hard_links_read_as_their_own_nodes() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("a"), b"same").unwrap();
    std::fs::hard_link(d.path().join("a"), d.path().join("b")).unwrap();
    let t = tree(&[(d.path(), true)]);
    let (a, b) = (lookup_path(&t, "0", "a"), lookup_path(&t, "0", "b"));
    assert_ne!(a.node, b.node);
    assert_eq!(a.nlink, 2);
    for node in [a.node, b.node] {
        let h = handle_of(open(&t, node, 0));
        assert_eq!(data_of(read(&t, h, 0, 10)), b"same");
    }
}

#[test]
fn a_host_rename_out_stales_the_node_and_its_handles() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("r");
    std::fs::create_dir_all(root.join("dir")).unwrap();
    std::fs::write(root.join("dir/f"), b"data").unwrap();
    let t = tree(&[(&root, true)]);
    let f = lookup_path(&t, "0", "dir/f");
    let dir = lookup_path(&t, "0", "dir");
    let h = handle_of(open(&t, f.node, 0));
    let dh = handle_of(opendir(&t, dir.node));
    std::fs::rename(root.join("dir"), d.path().join("out")).unwrap();
    assert_eq!(read(&t, h, 0, 4), Err(errno::STALE));
    assert_eq!(readdir(&t, dh, 0, 4096), Err(errno::STALE));
    assert_eq!(getattr(&t, f.node), Err(errno::STALE));
    assert_eq!(open(&t, f.node, 0), Err(errno::STALE));
    assert_eq!(lookup(&t, dir.node, b"f"), Err(errno::STALE));
}

/// Whether `act` closes a write open of `path` (IN_CLOSE_WRITE).
#[cfg(target_os = "linux")]
fn closed_after_write(path: &Path, act: impl FnOnce()) -> bool {
    // SAFETY: plain inotify calls on our own descriptor.
    unsafe {
        let fd = libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC);
        assert!(fd >= 0);
        let c = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
        assert!(libc::inotify_add_watch(fd, c.as_ptr(), libc::IN_CLOSE_WRITE) >= 0);
        act();
        let mut buf = [0u8; 256];
        let n = libc::read(fd, buf.as_mut_ptr().cast(), buf.len());
        libc::close(fd);
        n > 0
    }
}

#[cfg(target_os = "linux")] // inotify
#[test]
fn a_refused_write_open_never_opens_the_host_file_for_write() {
    let d = tempfile::tempdir().unwrap();
    let (ro, rw) = (d.path().join("ro"), d.path().join("rw"));
    std::fs::create_dir(&ro).unwrap();
    std::fs::create_dir(&rw).unwrap();
    std::fs::write(ro.join("locked"), b"x").unwrap();
    std::fs::set_permissions(ro.join("locked"), std::fs::Permissions::from_mode(0o444)).unwrap();
    std::fs::write(rw.join("a"), b"shared").unwrap();
    std::fs::hard_link(rw.join("a"), d.path().join("outside")).unwrap();
    let t = tree(&[(&ro, true), (&rw, false)]);
    let locked = lookup_path(&t, "0", "locked");
    let shared = lookup_path(&t, "1", "a");
    let wr = libc::O_WRONLY as u32;
    let trunc = (libc::O_RDONLY | libc::O_TRUNC) as u32;
    // A 0444 file in a read-only folder: EROFS, not the host's EACCES.
    assert_eq!(open(&t, locked.node, wr), Err(errno::READ_ONLY));
    for flags in [wr, trunc, libc::O_RDWR as u32] {
        let wrote = closed_after_write(&d.path().join("outside"), || {
            assert_eq!(open(&t, shared.node, flags), Err(errno::SHARED_FILE));
        });
        assert!(
            !wrote,
            "flags {flags:#o}: the shared inode was opened for write"
        );
    }
    assert_eq!(std::fs::read(d.path().join("outside")).unwrap(), b"shared");
}

/// Rev 3.3: a host name over 255 bytes (possible on some filesystems, not
/// on the ext4 or tmpfs of the tests) is not listed: the codec cannot send
/// it. This feeds such a name to the listing step directly.
#[test]
fn a_host_name_over_255_bytes_is_not_listed() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("f"), b"f").unwrap();
    let t = tree(&[(d.path(), false)]);
    let dir = OwnedFd::from(File::open(d.path()).unwrap());
    let long = vec![b'a'; MAX_NAME + 1];
    assert_eq!(listed(&t, &dir, (7, 1, long)), Ok(None));
    let shown = listed(&t, &dir, (7, 2, b"f".to_vec())).unwrap().unwrap();
    assert_eq!((shown.name, shown.next), (b"f".to_vec(), 2));
    // LOOKUP cannot reach one either.
    let root = entry_of(lookup(&t, TOP, b"0")).node;
    assert!(lookup(&t, root, &vec![b'a'; MAX_NAME + 1]).is_err());
}

/// Review G6 M2: an entry that macOS refuses with `EPERM` (privacy, Full
/// Disk Access; here a Seatbelt rule of a child process) is not listed, and
/// the rest of the folder is. A folder that its own rule refuses (the root
/// renamed out of its path rule) is stale.
#[cfg(target_os = "macos")]
mod refused_entries {
    use super::*;
    use std::ffi::{CString, c_char};
    use std::path::PathBuf;

    unsafe extern "C" {
        fn sandbox_init(profile: *const c_char, flags: u64, errorbuf: *mut *mut c_char) -> i32;
    }

    const CHILD: &str = "III_TEST_REFUSED_ENTRY_ROOT";

    fn deny(paths: &[PathBuf]) {
        let rules: String = paths
            .iter()
            .map(|p| format!(" (subpath \"{}\")", p.display()))
            .collect();
        let profile = format!("(version 1)(allow default)(deny file-read* file-write*{rules})");
        let profile = CString::new(profile).unwrap();
        let mut error = std::ptr::null_mut();
        // SAFETY: a C string profile (flags 0) and a writable error pointer.
        assert_eq!(unsafe { sandbox_init(profile.as_ptr(), 0, &mut error) }, 0);
    }

    #[test]
    fn an_entry_refused_with_eperm_is_hidden_not_the_listing() {
        if let Some(root) = std::env::var_os(CHILD) {
            return child(Path::new(&root));
        }
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap();
        std::fs::write(root.join("a"), b"x").unwrap();
        std::fs::create_dir(root.join("secret")).unwrap();
        std::fs::create_dir(root.join("out")).unwrap();
        std::fs::write(root.join("out/f"), b"x").unwrap();
        let name = format!(
            "{}::an_entry_refused_with_eperm_is_hidden_not_the_listing",
            module_path!().split_once("::").unwrap().1
        );
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([&name, "--exact", "--nocapture", "--test-threads=1"])
            .env(CHILD, &root)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && stdout.contains("1 passed"),
            "{stdout}{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// Under the child's own Seatbelt profile. `out` stands for a folder
    /// that no longer passes its rule.
    fn child(root: &Path) {
        let t = tree(&[(root, true)]);
        let top = lookup_path(&t, "0", "");
        let out = OwnedFd::from(File::open(root.join("out")).unwrap());
        deny(&[root.join("secret"), root.join("out")]);
        let names: Vec<_> = listing(&t, top.node, 4096)
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(names, [b"a".to_vec()]);
        assert_eq!(lookup(&t, top.node, b"secret"), Err(libc::EPERM));
        assert_eq!(
            listed(&t, &out, (1, 1, b"f".to_vec())).err(),
            Some(errno::STALE)
        );
    }
}

//! The macOS walk on real APFS folders (R8, C2).
use super::*;
use std::fs::{self, File};
use std::os::unix::fs::{PermissionsExt, symlink};

fn dir(p: &std::path::Path) -> OwnedFd {
    OwnedFd::from(File::open(p).unwrap())
}

#[test]
fn a_walk_takes_plain_names_only_and_follows_no_link() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("root");
    fs::create_dir_all(root.join("a/b")).unwrap();
    fs::write(root.join("a/b/f"), b"in").unwrap();
    fs::write(d.path().join("secret"), b"out").unwrap();
    symlink(d.path().join("secret"), root.join("a/link")).unwrap();
    symlink(d.path(), root.join("a/up")).unwrap();
    let r = dir(&root);
    assert!(open(r.as_fd(), b"a/b/f", O_PATH | libc::O_NOFOLLOW, 0).is_ok());
    assert!(open(r.as_fd(), b"a/b", O_PATH | libc::O_DIRECTORY, 0).is_ok());
    assert!(open(r.as_fd(), b"a/b/f", libc::O_RDONLY | libc::O_NOFOLLOW, 0).is_ok());
    for bad in [
        &b"a/../a/b/f"[..],
        b"./a",
        b"a//b",
        b"/a",
        b"a/b/",
        b"..",
        b"",
    ] {
        assert_eq!(
            open(r.as_fd(), bad, O_PATH, 0).err(),
            Some(libc::EXDEV),
            "{bad:?}"
        );
    }
    // A link: refused as the last name and on the way, for probes and opens.
    assert_eq!(
        open(r.as_fd(), b"a/link", O_PATH, 0).err(),
        Some(libc::ELOOP)
    );
    assert_eq!(
        open(r.as_fd(), b"a/link", libc::O_RDONLY | libc::O_NOFOLLOW, 0).err(),
        Some(libc::ELOOP)
    );
    assert_eq!(
        open(r.as_fd(), b"a/up/secret", O_PATH, 0).err(),
        Some(libc::ELOOP)
    );
    assert_eq!(
        open(r.as_fd(), b"a/up/secret", libc::O_RDONLY, 0).err(),
        Some(libc::ELOOP)
    );
    // O_CREAT never writes through a link.
    let made = open(
        r.as_fd(),
        b"a/link",
        libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC | libc::O_NOFOLLOW,
        0o644,
    );
    assert!(made.is_err());
    assert_eq!(fs::read(d.path().join("secret")).unwrap(), b"out");
    // A directory probe of a file is ENOTDIR.
    assert_eq!(
        open(r.as_fd(), b"a/b/f", O_PATH | libc::O_DIRECTORY, 0).err(),
        Some(libc::ENOTDIR)
    );
    // `.` reopens the directory itself.
    let again = open(r.as_fd(), b".", libc::O_RDONLY | libc::O_DIRECTORY, 0).unwrap();
    assert_eq!(stat(again.as_fd()).unwrap().id, stat(r.as_fd()).unwrap().id);
}

#[test]
fn a_walk_never_crosses_a_mount() {
    // devfs is mounted at /dev: another device than the root volume.
    let r = dir(std::path::Path::new("/"));
    assert_eq!(open(r.as_fd(), b"dev", O_PATH, 0).err(), Some(libc::EXDEV));
    assert_eq!(
        open(r.as_fd(), b"dev/null", O_PATH, 0).err(),
        Some(libc::EXDEV)
    );
    assert_eq!(
        open(r.as_fd(), b"dev/null", libc::O_RDONLY | libc::O_NOFOLLOW, 0).err(),
        Some(libc::EXDEV)
    );
}

#[test]
fn a_probe_opens_no_fifo_socket_or_device_and_never_blocks() {
    let d = tempfile::tempdir().unwrap();
    let r = dir(d.path());
    let fifo =
        std::ffi::CString::new(d.path().join("fifo").as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: a C path.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    let _sock = std::os::unix::net::UnixListener::bind(d.path().join("sock")).unwrap();
    for name in [&b"fifo"[..], b"sock"] {
        assert_eq!(
            open(r.as_fd(), name, O_PATH, 0).err(),
            Some(libc::ELOOP),
            "{name:?}"
        );
    }
}

#[test]
fn a_probe_needs_one_permission_and_keeps_the_identity() {
    let d = tempfile::tempdir().unwrap();
    let r = dir(d.path());
    let probe = |name: &str, mode: u32, directory: bool| {
        let p = d.path().join(name);
        if directory {
            fs::create_dir(&p).unwrap();
        } else {
            fs::write(&p, b"x").unwrap();
        }
        let before = stat(open(r.as_fd(), name.as_bytes(), O_PATH, 0).unwrap().as_fd()).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(mode)).unwrap();
        let got = open(r.as_fd(), name.as_bytes(), O_PATH | libc::O_NOFOLLOW, 0)
            .map(|fd| stat(fd.as_fd()).unwrap().id);
        fs::set_permissions(&p, fs::Permissions::from_mode(0o700)).unwrap();
        got.map(|id| assert_eq!(id, before.id))
    };
    // A file: read, else execute. A directory: search, else read.
    for (name, mode, dir, ok) in [
        ("f400", 0o400, false, true),
        ("f100", 0o100, false, true),
        ("f200", 0o200, false, false),
        ("f000", 0o000, false, false),
        ("d100", 0o100, true, true),
        ("d600", 0o600, true, true),
        ("d2655", 0o2655, true, true),
        ("d000", 0o000, true, false),
    ] {
        let got = probe(name, mode, dir);
        assert_eq!(got.is_ok(), ok, "{name}: {got:?}");
        if !ok {
            assert_eq!(got.err(), Some(libc::EACCES), "{name}");
        }
    }
    fs::write(d.path().join("f"), b"x").unwrap();
    fs::create_dir(d.path().join("sub")).unwrap();
    // A probe fd takes fchmod and futimens (setattr acts on it).
    let p = open(r.as_fd(), b"f", O_PATH, 0).unwrap();
    // SAFETY: a live fd and a scalar mode.
    assert_eq!(unsafe { libc::fchmod(p.as_raw_fd(), 0o640) }, 0);
    let times = [libc::timespec {
        tv_sec: 5,
        tv_nsec: 0,
    }; 2];
    // SAFETY: a live fd and two timespecs.
    assert_eq!(unsafe { libc::futimens(p.as_raw_fd(), times.as_ptr()) }, 0);
    let st = stat(p.as_fd()).unwrap();
    assert_eq!((st.mode & 0o7777, st.mtime.0), (0o640, 5));
    // A search probe of a directory, and fchmod on it.
    let s = open(r.as_fd(), b"sub", O_PATH | libc::O_DIRECTORY, 0).unwrap();
    // SAFETY: as above.
    assert_eq!(unsafe { libc::fchmod(s.as_raw_fd(), 0o700) }, 0);
    assert!(open(s.as_fd(), b".", libc::O_RDONLY | libc::O_DIRECTORY, 0).is_ok());
}

#[test]
fn a_stream_pages_every_name_once_and_resumes_at_any_cookie() {
    let d = tempfile::tempdir().unwrap();
    for i in 0..300 {
        fs::write(d.path().join(format!("f{i}")), b"").unwrap();
    }
    let mut h = DirFd::from(dir(d.path()));
    let take = |h: &mut DirFd, cookie: u64, n: usize| {
        h.seek(cookie).unwrap();
        let mut got = Vec::new();
        while got.len() < n {
            let Some((_, name)) = h.peek().unwrap().cloned() else {
                break;
            };
            got.push(String::from_utf8(name).unwrap());
            h.advance();
        }
        got
    };
    let all = take(&mut h, 0, usize::MAX);
    assert_eq!(all.len(), 300);
    assert!(!all.iter().any(|n| n == "." || n == ".."));
    // Read on at the stream's position, after a rewind, and at an old cookie.
    let first = take(&mut h, 0, 100);
    let rest = take(&mut h, 100, usize::MAX);
    assert_eq!([first, rest].concat(), all);
    assert_eq!(take(&mut h, 250, usize::MAX), all[250..]);
    // `rm -r`: what was listed goes; the stream still lists the rest once.
    let first = take(&mut h, 0, 150);
    for n in &first {
        fs::remove_file(d.path().join(n)).unwrap();
    }
    let rest = take(&mut h, 150, usize::MAX);
    let mut seen = [first, rest].concat();
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), 300);
}

//! The proxy process: start bytes, roots check, confinement, drain. Each
//! case runs the proxy in a child exec of this test binary (the filter and
//! the Landlock domain hold for the whole process).
use super::*;
use crate::sealed::handoff::packet;
use iii_filesystem::tree_proto::{self, Reply, Request, TOP, VERSION};
use std::io::Read;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};

const CHILD: &str = "folder_proxy::tests::child";
const MODE_ENV: &str = "III_TEST_FOLDER_PROXY";

/// The child side: fds 3 (control) and 4 (stream) for `run`, or a
/// confinement probe on the roots at fds 3.. (RO, then RW).
#[test]
fn child() {
    let Some(mode) = std::env::var_os(MODE_ENV) else {
        return;
    };
    // SAFETY: the parent placed these descriptors for this process only.
    let fd = |n: RawFd| unsafe { OwnedFd::from_raw_fd(n) };
    let code = match mode.to_str() {
        Some("run") => match run(UnixStream::from(fd(3)), UnixStream::from(fd(4))) {
            Ok(end) => end.code(),
            Err(e) => {
                eprintln!("proxy: {e}");
                1
            }
        },
        Some("confine") => probe(fd(3), fd(4)),
        _ => 3,
    };
    std::process::exit(code);
}

/// Confine with an RO root and an RW root, then report what each path does.
fn probe(ro: OwnedFd, rw: OwnedFd) -> i32 {
    let roots = vec![(ro, true), (rw, false)];
    let abi = confine::landlock(&roots).unwrap();
    confine::seccomp().unwrap();
    let at = |root: &OwnedFd, name: &[u8], flags: i32| {
        let mode = if flags & libc::O_CREAT != 0 { 0o600 } else { 0 };
        sys::open(std::os::fd::AsFd::as_fd(root), name, flags, mode)
            .err()
            .unwrap_or(0)
    };
    let outside = || {
        let fd = unsafe {
            libc::syscall(
                libc::SYS_openat2,
                libc::AT_FDCWD,
                c"/etc/hostname".as_ptr(),
                &[libc::O_RDONLY as u64 | libc::O_CLOEXEC as u64, 0, 0],
                24usize,
            )
        };
        if fd >= 0 { 0 } else { sys::errno() }
    };
    let socket = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
    let socket = if socket >= 0 { 0 } else { sys::errno() };
    let std_open = std::fs::File::open("/etc/hostname")
        .err()
        .and_then(|e| e.raw_os_error())
        .unwrap_or(0);
    println!(
        "\nprobe landlock={} read_ro={} write_ro={} create_rw={} outside={} std_open={} socket={}",
        abi.is_some(),
        at(&roots[0].0, b"f", libc::O_RDONLY),
        at(&roots[0].0, b"f", libc::O_WRONLY),
        at(&roots[1].0, b"new", libc::O_WRONLY | libc::O_CREAT),
        outside(),
        std_open,
        socket,
    );
    0
}

fn spawn(mode: &str, fds: Vec<OwnedFd>) -> Child {
    spawn_with(mode, fds, None)
}

/// `soft_nofile`: the child's soft descriptor limit (hard unchanged).
fn spawn_with(mode: &str, fds: Vec<OwnedFd>, soft_nofile: Option<u64>) -> Child {
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args(["--exact", CHILD, "--test-threads=1", "--nocapture", "-q"])
        .env(MODE_ENV, mode)
        .stdin(Stdio::null())
        .stdout(Stdio::piped());
    let raw: Vec<RawFd> = fds.iter().map(AsRawFd::as_raw_fd).collect();
    // SAFETY: only fcntl and dup2 between fork and exec.
    unsafe {
        cmd.pre_exec(move || {
            let mut high = [-1; 8];
            for (i, &fd) in raw.iter().enumerate() {
                high[i] = libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 64);
            }
            for (i, &fd) in high[..raw.len()].iter().enumerate() {
                if libc::dup2(fd, 3 + i as RawFd) < 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            if let Some(soft) = soft_nofile {
                let mut lim = libc::rlimit {
                    rlim_cur: 0,
                    rlim_max: 0,
                };
                libc::getrlimit(libc::RLIMIT_NOFILE, &mut lim);
                lim.rlim_cur = soft;
                if libc::setrlimit(libc::RLIMIT_NOFILE, &lim) != 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    let child = cmd.spawn().unwrap();
    drop(fds);
    child
}

fn start_frame(dirs: &[&Path], read_only: impl Fn(usize) -> bool) -> Vec<u8> {
    let folders = dirs
        .iter()
        .enumerate()
        .map(|(j, d)| {
            let m = std::fs::metadata(d).unwrap();
            ProxyRoot {
                read_only: read_only(j),
                device: m.dev(),
                inode: m.ino(),
            }
        })
        .collect();
    let start = ProxyStart {
        run: SealRun {
            vm_id: "test".into(),
            instance: std::num::NonZeroU64::MIN,
            seal_id: "a".repeat(32).try_into().unwrap(),
        },
        folders,
        reserved: vec![],
    };
    let body = serde_json::to_vec(&start).unwrap();
    [(body.len() as u32).to_le_bytes().as_slice(), &body].concat()
}

fn send_roots(manager: &UnixStream, dirs: &[&Path]) {
    let files: Vec<_> = dirs
        .iter()
        .map(|d| std::fs::File::open(d).unwrap())
        .collect();
    let raw: Vec<RawFd> = files.iter().map(AsRawFd::as_raw_fd).collect();
    for chunk in raw.chunks(FDS_PER_MESSAGE) {
        packet::send(manager, &[ROOTS_BYTE], chunk).unwrap();
    }
}

fn call(s: &mut UnixStream, id: u64, req: &Request) -> Reply {
    tree_proto::write_request(s, id, req).unwrap();
    let (got, raw) = tree_proto::read_reply(s).unwrap().unwrap();
    assert_eq!(got, id);
    Reply::decode(req.op(), &raw.unwrap()).unwrap()
}

#[test]
fn three_hundred_roots_in_two_messages_serve_then_drain_on_revoke() {
    let d = tempfile::tempdir().unwrap();
    let paths: Vec<_> = (0..300).map(|j| d.path().join(format!("f{j}"))).collect();
    for (j, p) in paths.iter().enumerate() {
        std::fs::create_dir(p).unwrap();
        std::fs::write(p.join("n"), j.to_string()).unwrap();
    }
    let dirs: Vec<&Path> = paths.iter().map(|p| p.as_path()).collect();
    let (mut manager, control) = UnixStream::pair().unwrap();
    let (mut view, stream) = UnixStream::pair().unwrap();
    let mut child = spawn("run", vec![control.into(), stream.into()]);
    manager
        .write_all(&start_frame(&dirs, |j| j % 2 == 0))
        .unwrap();
    send_roots(&manager, &dirs);
    let mut ready = [0];
    manager.read_exact(&mut ready).unwrap();
    assert_eq!(ready, [READY]);
    assert_eq!(
        call(&mut view, 1, &Request::Hello { version: VERSION }),
        Reply::Hello { folders: 300 }
    );
    for j in [0u64, 249, 250, 299] {
        let Reply::Entry(root) = call(
            &mut view,
            2,
            &Request::Lookup {
                parent: TOP,
                name: j.to_string().into_bytes(),
            },
        ) else {
            panic!()
        };
        let Reply::Entry(n) = call(
            &mut view,
            3,
            &Request::Lookup {
                parent: root.node,
                name: b"n".to_vec(),
            },
        ) else {
            panic!()
        };
        // The mode shows the host's (rev 3.6b): a write open tells the folder.
        let write = Request::Open {
            node: n.node,
            flags: libc::O_WRONLY as u32,
        };
        let opened = try_call(&mut view, 6, &write);
        if j % 2 == 0 {
            assert_eq!(opened, Err(libc::EROFS), "folder {j} is read-only");
        } else {
            assert!(opened.is_ok(), "folder {j} is writable");
        }
        let Reply::Handle(h) = call(
            &mut view,
            4,
            &Request::Open {
                node: n.node,
                flags: 0,
            },
        ) else {
            panic!()
        };
        let Reply::Data(data) = call(
            &mut view,
            5,
            &Request::Read {
                handle: h,
                offset: 0,
                size: 16,
            },
        ) else {
            panic!()
        };
        assert_eq!(data, j.to_string().into_bytes());
    }
    manager.write_all(&[REVOKE]).unwrap();
    assert!(child.wait().unwrap().success(), "drained: exit 0");
    assert!(tree_proto::read_reply(&mut view).unwrap().is_none());
}

#[test]
fn a_root_that_is_not_the_admitted_directory_never_gets_ready() {
    let d = tempfile::tempdir().unwrap();
    let (a, b) = (d.path().join("a"), d.path().join("b"));
    std::fs::create_dir(&a).unwrap();
    std::fs::create_dir(&b).unwrap();
    for case in ["identity", "count", "byte"] {
        let (mut manager, control) = UnixStream::pair().unwrap();
        let (_view, stream) = UnixStream::pair().unwrap();
        let mut child = spawn("run", vec![control.into(), stream.into()]);
        let stated: &[&Path] = if case == "count" { &[&a, &b] } else { &[&a] };
        manager.write_all(&start_frame(stated, |_| true)).unwrap();
        match case {
            // The frame names `a`; the fd is `b`.
            "identity" => send_roots(&manager, &[&b]),
            // Two stated, one fd in the only message.
            "count" => send_roots(&manager, &[&a]),
            _ => {
                let fd = std::fs::File::open(&a).unwrap();
                packet::send(&manager, b"X", &[fd.as_raw_fd()]).unwrap();
            }
        }
        let mut ready = [0];
        assert_eq!(manager.read(&mut ready).unwrap_or(0), 0, "{case}: no READY");
        assert!(!child.wait().unwrap().success(), "{case}");
    }
}

#[test]
fn the_confined_proxy_reaches_only_beneath_its_roots() {
    let d = tempfile::tempdir().unwrap();
    let (ro, rw) = (d.path().join("ro"), d.path().join("rw"));
    std::fs::create_dir(&ro).unwrap();
    std::fs::create_dir(&rw).unwrap();
    std::fs::write(ro.join("f"), b"x").unwrap();
    let roots = vec![
        OwnedFd::from(std::fs::File::open(&ro).unwrap()),
        OwnedFd::from(std::fs::File::open(&rw).unwrap()),
    ];
    let child = spawn("confine", roots);
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().find(|l| l.starts_with("probe ")).unwrap();
    let eperm = libc::EPERM;
    let eacces = libc::EACCES;
    if line.contains("landlock=true") {
        assert_eq!(
            line,
            format!(
                "probe landlock=true read_ro=0 write_ro={eacces} create_rw=0 outside={eacces} std_open={eperm} socket={eperm}"
            )
        );
    } else {
        // The filter alone: openat2 by path is the rules' to refuse.
        assert!(
            line.contains(&format!("std_open={eperm} socket={eperm}")),
            "{line}"
        );
    }
    assert!(rw.join("new").exists() || !line.contains("create_rw=0"));
}

fn try_call(s: &mut UnixStream, id: u64, req: &Request) -> Result<Reply, i32> {
    tree_proto::write_request(s, id, req).unwrap();
    let (got, raw) = tree_proto::read_reply(s).unwrap().unwrap();
    assert_eq!(got, id);
    raw.map(|body| Reply::decode(req.op(), &body).unwrap())
}

/// A confined proxy on `dirs` (all writable): `(manager, view, child)`.
fn confined_rw(dirs: &[&Path]) -> (UnixStream, UnixStream, Child) {
    let (mut manager, control) = UnixStream::pair().unwrap();
    let (mut view, stream) = UnixStream::pair().unwrap();
    let child = spawn("run", vec![control.into(), stream.into()]);
    manager.write_all(&start_frame(dirs, |_| false)).unwrap();
    send_roots(&manager, dirs);
    let mut ready = [0];
    manager.read_exact(&mut ready).unwrap();
    assert_eq!(ready, [READY]);
    let hello = Request::Hello { version: VERSION };
    assert!(matches!(call(&mut view, 0, &hello), Reply::Hello { .. }));
    (manager, view, child)
}

/// Every RW op under the real seccomp filter and Landlock domain: a host
/// call outside the allowlist (glibc picks its own syscall) shows as EPERM.
#[test]
fn the_confined_proxy_serves_every_rw_op() {
    use iii_filesystem::tree_proto::{Time, set};
    let d = tempfile::tempdir().unwrap();
    let rw = d.path().join("rw");
    std::fs::create_dir(&rw).unwrap();
    let (mut manager, mut view, mut child) = confined_rw(&[&rw]);
    let v = &mut view;
    let root = 2;
    let entry = |r: Result<Reply, i32>, what: &str| match r {
        Ok(Reply::Entry(a)) => a.node,
        other => panic!("{what}: {other:?}"),
    };
    let ok = |r: Result<Reply, i32>, what: &str| match r {
        Ok(reply) => reply,
        Err(e) => panic!("{what}: {}", io::Error::from_raw_os_error(e)),
    };
    let created = ok(
        try_call(
            v,
            1,
            &Request::Create {
                parent: root,
                mode: 0o644,
                flags: libc::O_RDWR as u32,
                name: b"f".to_vec(),
            },
        ),
        "create",
    );
    let Reply::Created(f, h) = created else {
        panic!("{created:?}")
    };
    let write = Request::Write {
        handle: h,
        offset: 0,
        data: b"0123456789".to_vec(),
    };
    assert_eq!(ok(try_call(v, 2, &write), "write"), Reply::Written(10));
    for datasync in [false, true] {
        let fsync = Request::Fsync {
            handle: h,
            datasync,
        };
        assert_eq!(ok(try_call(v, 3, &fsync), "fsync"), Reply::Empty);
    }
    let t = Time {
        sec: 1_000_000,
        nsec: 0,
    };
    for (valid, what) in [
        (set::MODE, "chmod"),
        (set::SIZE, "truncate"),
        (set::ATIME | set::MTIME, "utimes"),
        (set::MTIME_NOW, "touch"),
    ] {
        let req = Request::Setattr {
            node: f.node,
            valid,
            mode: 0o600,
            size: 4,
            atime: t,
            mtime: t,
        };
        ok(try_call(v, 4, &req), what);
    }
    let suid = Request::Setattr {
        node: f.node,
        valid: set::MODE,
        mode: 0o4755,
        size: 0,
        atime: t,
        mtime: t,
    };
    assert_eq!(try_call(v, 4, &suid), Err(libc::EPERM), "set-ID chmod");
    // An existing file: CREATE and OPEN with O_TRUNC, then the read side.
    let trunc = (libc::O_RDWR | libc::O_TRUNC) as u32;
    let again = Request::Create {
        parent: root,
        mode: 0o644,
        flags: trunc,
        name: b"f".to_vec(),
    };
    assert!(matches!(
        ok(try_call(v, 15, &again), "create existing"),
        Reply::Created(..)
    ));
    let open = Request::Open {
        node: f.node,
        flags: trunc,
    };
    assert!(matches!(
        ok(try_call(v, 16, &open), "open trunc"),
        Reply::Handle(_)
    ));
    let lookup = Request::Lookup {
        parent: root,
        name: b"f".to_vec(),
    };
    assert_eq!(entry(try_call(v, 17, &lookup), "lookup"), f.node);
    ok(
        try_call(v, 18, &Request::Getattr { node: f.node }),
        "getattr",
    );
    ok(try_call(v, 19, &Request::Statfs { node: root }), "statfs");
    let mkdir = |name: &[u8], parent| Request::Mkdir {
        parent,
        mode: 0o755,
        name: name.to_vec(),
    };
    let dir = entry(try_call(v, 5, &mkdir(b"d", root)), "mkdir d");
    entry(try_call(v, 6, &mkdir(b"e", root)), "mkdir e");
    let rename = |old_parent, old: &[u8], new_parent, new: &[u8], flags| Request::Rename {
        old_parent,
        new_parent,
        flags,
        old_name: old.to_vec(),
        new_name: new.to_vec(),
    };
    // Flags 0 (glibc may use `renameat` for them), then NOREPLACE.
    ok(
        try_call(v, 7, &rename(root, b"f", dir, b"g", 0)),
        "rename file",
    );
    ok(
        try_call(v, 8, &rename(root, b"e", dir, b"e2", 0)),
        "rename dir",
    );
    let noreplace = tree_proto::RENAME_NOREPLACE;
    ok(
        try_call(v, 9, &rename(dir, b"g", dir, b"g2", noreplace)),
        "rename noreplace",
    );
    let exchange = tree_proto::RENAME_EXCHANGE;
    ok(
        try_call(v, 20, &rename(dir, b"g2", dir, b"e2", exchange)),
        "rename exchange",
    );
    ok(
        try_call(v, 21, &rename(dir, b"e2", dir, b"g2", exchange)),
        "rename exchange back",
    );
    let Reply::Handle(dh) = ok(try_call(v, 10, &Request::Opendir { node: dir }), "opendir") else {
        panic!()
    };
    let readdir = Request::Readdir {
        handle: dh,
        cookie: 0,
        max: tree_proto::MAX_DIR_PAGE as u32,
    };
    let Reply::Dir(listed) = ok(try_call(v, 11, &readdir), "readdir") else {
        panic!()
    };
    let mut names: Vec<_> = listed.into_iter().map(|e| e.name).collect();
    names.sort();
    assert_eq!(names, [b"e2".to_vec(), b"g2".to_vec()]);
    let unlink = Request::Unlink {
        parent: dir,
        name: b"g2".to_vec(),
    };
    ok(try_call(v, 12, &unlink), "unlink");
    let rmdir = |parent, name: &[u8]| Request::Rmdir {
        parent,
        name: name.to_vec(),
    };
    ok(try_call(v, 13, &rmdir(dir, b"e2")), "rmdir e2");
    ok(try_call(v, 14, &rmdir(root, b"d")), "rmdir d");
    assert_eq!(std::fs::read_dir(&rw).unwrap().count(), 0);
    manager.write_all(&[REVOKE]).unwrap();
    assert!(child.wait().unwrap().success(), "drained: exit 0");
}

/// The proxy raises its soft descriptor limit before it receives the
/// roots: with a soft limit below the root count, recvmsg would cut them.
#[test]
fn more_roots_than_the_soft_descriptor_limit_still_arrive() {
    let d = tempfile::tempdir().unwrap();
    let paths: Vec<_> = (0..300).map(|j| d.path().join(format!("f{j}"))).collect();
    for p in &paths {
        std::fs::create_dir(p).unwrap();
    }
    let dirs: Vec<&Path> = paths.iter().map(|p| p.as_path()).collect();
    let (mut manager, control) = UnixStream::pair().unwrap();
    let (mut view, stream) = UnixStream::pair().unwrap();
    let mut child = spawn_with("run", vec![control.into(), stream.into()], Some(64));
    manager.write_all(&start_frame(&dirs, |_| true)).unwrap();
    send_roots(&manager, &dirs);
    let mut ready = [0];
    assert_eq!(manager.read(&mut ready).unwrap_or(0), 1, "READY");
    assert_eq!(ready, [READY]);
    assert_eq!(
        call(&mut view, 1, &Request::Hello { version: VERSION }),
        Reply::Hello { folders: 300 }
    );
    manager.write_all(&[REVOKE]).unwrap();
    assert!(child.wait().unwrap().success());
}

/// Rev 3.5 exit codes of the process: 3 when the proxy ends the stream
/// itself (here a second HELLO, and the view's ABORT), 0 when the view
/// closes it or the manager revokes.
#[test]
fn the_proxy_exits_3_on_a_stream_fault_and_0_on_an_orderly_end() {
    let d = tempfile::tempdir().unwrap();
    let rw = d.path().join("rw");
    std::fs::create_dir(&rw).unwrap();
    let ends: [(&str, i32); 4] = [
        ("second HELLO", 3),
        ("ABORT", 3),
        ("view close", 0),
        ("revoke", 0),
    ];
    for (end, code) in ends {
        let (mut manager, mut view, mut child) = confined_rw(&[&rw]);
        match end {
            "second HELLO" => {
                let hello = Request::Hello { version: VERSION };
                tree_proto::write_request(&mut view, 1, &hello).unwrap();
            }
            "ABORT" => tree_proto::write_request(&mut view, 1, &Request::Abort).unwrap(),
            "view close" => view.shutdown(std::net::Shutdown::Both).unwrap(),
            _ => manager.write_all(&[REVOKE]).unwrap(),
        }
        let status = child.wait().unwrap();
        assert_eq!(status.code(), Some(code), "{end}");
        drop(manager);
    }
}

// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! The proxy lifecycle against a fake `__folder-proxy`: this test binary,
//! re-executed with one `fake_proxy_*` test. The fake knows it is the child
//! by its empty environment; in an ordinary run each fake passes at once.

use super::*;
use std::io::{Read, Write};
use std::os::unix::fs::MetadataExt;

const PATH: &str = "worker_vm::sealed_start::proxy::tests::";
const LONG: Duration = Duration::from_secs(10);

fn run() -> SealRun {
    SealRun {
        vm_id: "proxy".into(),
        instance: 1.try_into().unwrap(),
        seal_id: "a".repeat(32).try_into().unwrap(),
    }
}

pub(super) fn fake(mode: &str) -> std::process::Command {
    let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
    cmd.args([
        "--exact",
        &format!("{PATH}fake_proxy_{mode}"),
        "--test-threads=1",
        "-q",
    ]);
    cmd
}

/// `count` host folders, every other one read-only.
fn folders(dir: &Path, count: usize) -> Vec<AdmittedFolder> {
    (0..count)
        .map(|i| {
            let path = dir.join(i.to_string());
            std::fs::create_dir(&path).unwrap();
            let pin = File::open(&path).unwrap();
            let meta = pin.metadata().unwrap();
            AdmittedFolder {
                pin,
                identity: (meta.dev(), meta.ino()),
                read_only: i % 2 == 0,
            }
        })
        .collect()
}

async fn started(mode: &str, count: usize) -> (FolderProxy, UnixStream, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let (proxy, tree) = spawn_proxy(
        fake(mode),
        &run(),
        folders(dir.path(), count),
        vec![(7, 8)],
        LONG,
    )
    .await
    .unwrap();
    (proxy, tree, dir)
}

/// Everything the fake wrote on its TreeFs end (libtest's lines included).
fn report(mut tree: UnixStream) -> String {
    let mut text = String::new();
    tree.set_read_timeout(Some(LONG)).unwrap();
    tree.read_to_string(&mut text).unwrap();
    text
}

#[tokio::test]
async fn three_hundred_roots_travel_in_two_messages_and_drain() {
    let (mut proxy, tree, _dir) = started("ready", 300).await;
    proxy.revoke().unwrap();
    proxy.drain().await.unwrap();
    let text = report(tree);
    assert!(
        text.contains("roots=300 messages=2 read_only=150 reserved=1 nnp=1 group=1 fds=3"),
        "{text}"
    );
}

#[tokio::test]
async fn a_drain_without_revoke_ends_by_eof() {
    let (proxy, tree, _dir) = started("ready", 1).await;
    proxy.drain().await.unwrap();
    assert!(report(tree).contains("roots=1 messages=1"));
}

#[tokio::test]
async fn a_hung_proxy_is_killed_and_not_drained() {
    let (mut proxy, _tree, _dir) = started("hung", 2).await;
    let pid = proxy.child.as_ref().unwrap().id();
    proxy.revoke().unwrap();
    let error = proxy
        .drain_within(Duration::from_millis(300))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("not drained"), "{error}");
    // Killed, then reaped off the caller's thread.
    let proc = PathBuf::from(format!("/proc/{pid}"));
    let end = std::time::Instant::now() + LONG;
    while proc.exists() && std::time::Instant::now() < end {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(!proc.exists());
}

#[tokio::test]
async fn a_failing_exit_is_not_drained() {
    let (mut proxy, _tree, _dir) = started("fails", 1).await;
    proxy.revoke().unwrap();
    let error = proxy.drain().await.unwrap_err().to_string();
    assert!(
        error.contains("not drained") && error.contains("exit"),
        "{error}"
    );
}

#[tokio::test]
async fn no_ready_byte_in_time_refuses_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let error = spawn_proxy(
        fake("silent"),
        &run(),
        folders(dir.path(), 1),
        vec![],
        Duration::from_millis(300),
    )
    .await
    .err()
    .unwrap();
    assert!(
        matches!(&error, SandboxError::BoundaryUnavailable(m) if m.contains("did not start")),
        "{error}"
    );
}

#[tokio::test]
async fn health_is_lost_when_the_proxy_exits() {
    let (mut proxy, _tree, _dir) = started("exits", 1).await;
    let health = proxy.watch().unwrap();
    assert!(Arc::ptr_eq(&health, &proxy.watch().unwrap()));
    tokio::time::timeout(LONG, health.lost()).await.unwrap();
    assert!(!health.live());
    assert!(proxy.drain().await.is_ok());
}

#[tokio::test]
async fn admission_refuses_before_any_spawn() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    std::fs::create_dir(root.join(".iii")).unwrap();
    let vms = WorkerVms::new(root.join("base"), None, vec![root.clone()]);
    let mount = |host: PathBuf| SealMount {
        host_path: host.to_string_lossy().into_owned(),
        guest_path: "/data".into(),
        kind: crate::wire::SealMountKind::Directory,
        read_only: true,
    };
    for host in [root.join(".iii"), root.join("base"), root.join("absent")] {
        let m = mount(host);
        let error = vms.start_folder_proxy(&run(), &[&m]).await.err().unwrap();
        assert!(matches!(error, SandboxError::SourceRejected(_)), "{error}");
    }
    assert!(vms.start_folder_proxy(&run(), &[]).await.is_err());
}

/// One SCM_RIGHTS message on a stream: its data byte and its fds.
fn receive_fds(s: &UnixStream) -> io::Result<(u8, Vec<OwnedFd>)> {
    const ROOM: usize = 253;
    let mut byte = [0u8];
    // SAFETY: a constant size computation.
    let space = unsafe { libc::CMSG_SPACE((ROOM * size_of::<RawFd>()) as u32) } as usize;
    let mut control = vec![0usize; space.div_ceil(size_of::<usize>())];
    let mut iov = libc::iovec {
        iov_base: byte.as_mut_ptr().cast(),
        iov_len: 1,
    };
    let mut fds = Vec::new();
    // SAFETY: zeroed msghdr, live buffers for the call; only the kernel writes cmsgs.
    unsafe {
        let mut msg: libc::msghdr = std::mem::zeroed();
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = control.as_mut_ptr().cast();
        msg.msg_controllen = space;
        let n = libc::recvmsg(s.as_raw_fd(), &mut msg, libc::MSG_CMSG_CLOEXEC);
        if n != 1 {
            return Err(io::Error::other("no roots message"));
        }
        let mut hdr = libc::CMSG_FIRSTHDR(&msg);
        while !hdr.is_null() {
            let bytes = (*hdr).cmsg_len - libc::CMSG_LEN(0) as usize;
            let data = libc::CMSG_DATA(hdr).cast::<RawFd>();
            for i in 0..bytes / size_of::<RawFd>() {
                fds.push(OwnedFd::from_raw_fd(data.add(i).read()));
            }
            hdr = libc::CMSG_NXTHDR(&msg, hdr);
        }
        if msg.msg_flags & libc::MSG_CTRUNC != 0 {
            return Err(io::Error::other("truncated roots message"));
        }
    }
    Ok((byte[0], fds))
}

/// In the fake child: reads the start, checks the roots against it, reports
/// on fd 1, writes `READY` unless `silent`, then waits for a revoke.
fn fake_proxy(silent: bool) -> Option<UnixStream> {
    if std::env::vars_os().next().is_some() {
        return None;
    }
    // Before this test opens anything: only fds 0..2 came through the exec.
    // SAFETY: F_GETFD only reads the descriptor flags.
    let fds = (0..1024)
        .filter(|fd| unsafe { libc::fcntl(*fd, libc::F_GETFD) } >= 0)
        .count();
    // SAFETY: the fake owns fds 0 and 1: the control and the TreeFs ends.
    let (mut control, mut tree) =
        unsafe { (UnixStream::from_raw_fd(0), UnixStream::from_raw_fd(1)) };
    let mut len = [0; 4];
    control.read_exact(&mut len).unwrap();
    let mut body = vec![0; u32::from_le_bytes(len) as usize];
    control.read_exact(&mut body).unwrap();
    let start: ProxyStart = serde_json::from_slice(&body).unwrap();
    let (mut roots, mut messages) = (Vec::new(), 0);
    while roots.len() < start.folders.len() {
        let (byte, fds) = receive_fds(&control).unwrap();
        assert_eq!(byte, ROOTS_BYTE);
        assert_eq!(
            fds.len(),
            (start.folders.len() - roots.len()).min(FDS_PER_MESSAGE)
        );
        roots.extend(fds);
        messages += 1;
    }
    for (fd, root) in roots.into_iter().zip(&start.folders) {
        let meta = File::from(fd).metadata().unwrap();
        assert!(meta.is_dir() && (meta.dev(), meta.ino()) == (root.device, root.inode));
    }
    // SAFETY: plain queries with no pointer arguments.
    let (nnp, group) = unsafe {
        (
            libc::prctl(libc::PR_GET_NO_NEW_PRIVS, 0, 0, 0, 0),
            libc::getpgrp() == libc::getpid(),
        )
    };
    writeln!(
        tree,
        "roots={} messages={messages} read_only={} reserved={} nnp={nnp} group={} fds={fds}",
        start.folders.len(),
        start.folders.iter().filter(|f| f.read_only).count(),
        start.reserved.len(),
        u8::from(group),
    )
    .unwrap();
    if silent {
        loop {
            std::thread::sleep(LONG);
        }
    }
    control.write_all(&[READY]).unwrap();
    Some(control)
}

/// Blocks until `REVOKE` or EOF on the control end.
fn revoked(mut control: UnixStream) {
    let mut byte = [0];
    match control.read(&mut byte).unwrap() {
        0 => (),
        _ => assert_eq!(byte[0], REVOKE),
    }
}

#[test]
fn fake_proxy_ready() {
    if let Some(control) = fake_proxy(false) {
        revoked(control);
    }
}

#[test]
fn fake_proxy_hung() {
    if let Some(control) = fake_proxy(false) {
        revoked(control);
        loop {
            std::thread::sleep(LONG);
        }
    }
}

#[test]
fn fake_proxy_fails() {
    if let Some(control) = fake_proxy(false) {
        revoked(control);
        panic!("the fake proxy fails its drain");
    }
}

#[test]
fn fake_proxy_silent() {
    fake_proxy(true);
}

#[test]
fn fake_proxy_exits() {
    fake_proxy(false);
}

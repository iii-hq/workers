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
                guest_path: format!("/data/{i}"),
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
        |_| (),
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
        |_| (),
    )
    .await
    .err()
    .unwrap();
    assert!(
        matches!(&error, SandboxError::BoundaryUnavailable(m) if m.contains("did not start")),
        "{error}"
    );
}

/// A run that ends by itself (rev 3.3): the view (the VMM, or the jail's
/// view helper) closes the stream, the proxy exits 0, and the boot child
/// ends after it. The proxy's end is no provider loss.
#[tokio::test]
async fn a_run_that_ends_by_itself_is_no_provider_loss() {
    let (mut proxy, tree, _dir) = started("served", 2).await;
    let lease = proxy.watch().unwrap();
    assert!(Arc::ptr_eq(&lease, &proxy.watch().unwrap()));
    let (process, _waiter) = Process::new();
    process.watch_folders(std::slice::from_ref(&lease)).unwrap();
    // The boot child holds the view's end (fd 0), closes it, and ends only
    // when the test lets it (EOF on fd 2; libtest's lines go to fd 1).
    let (release, held) = UnixStream::pair().unwrap();
    let mut boot = tokio::process::Command::from(fake("view"))
        .env_clear()
        .stdin(Stdio::from(OwnedFd::from(tree)))
        .stdout(Stdio::null())
        .stderr(Stdio::from(OwnedFd::from(held)))
        .spawn()
        .unwrap();
    // The proxy ends first, with its proof.
    tokio::time::timeout(LONG, lease.exited.lost())
        .await
        .unwrap();
    assert!(lease.live() && process.provider_live() && process.check_start().is_ok());
    drop(release);
    // As the run's waiter: a provider loss would win this biased select.
    let ended = tokio::select! {
        biased;
        () = process.provider_lost() => None,
        status = boot.wait() => Some(status.unwrap()),
    };
    assert!(ended.is_some_and(|s| s.success()), "a provider loss");
    assert!(process.provider_live());
    proxy.drain().await.unwrap();
}

/// A crash of the proxy is the run's provider loss, and no drain.
#[tokio::test]
async fn a_proxy_that_ends_without_its_proof_is_a_provider_loss() {
    let (mut proxy, mut tree, _dir) = started("crashes", 1).await;
    let lease = proxy.watch().unwrap();
    let (process, _waiter) = Process::new();
    process.watch_folders(std::slice::from_ref(&lease)).unwrap();
    tree.write_all(&[0]).unwrap();
    tokio::time::timeout(LONG, process.provider_lost())
        .await
        .unwrap();
    assert!(!lease.live() && !process.provider_live() && process.check_start().is_err());
    // The reap keeps the answer.
    let error = proxy.drain().await.unwrap_err().to_string();
    assert!(error.contains("not drained"), "{error}");
    assert!(!lease.live());
}

/// Rev 3.5: a proxy that ends the stream itself while the run lives (a bad
/// frame, or the view's ABORT) exits 3. The run is lost; the proxy drained.
#[tokio::test]
async fn a_proxy_that_ends_the_stream_itself_is_lost_but_drained() {
    let (mut proxy, mut tree, _dir) = started("aborts", 1).await;
    let lease = proxy.watch().unwrap();
    let (process, _waiter) = Process::new();
    process.watch_folders(std::slice::from_ref(&lease)).unwrap();
    tree.write_all(&[0]).unwrap();
    tokio::time::timeout(LONG, process.provider_lost())
        .await
        .unwrap();
    assert!(!lease.live() && !process.provider_live() && process.check_start().is_err());
    proxy.drain().await.unwrap();
    assert!(!lease.live());
}

/// The drain reaps before anyone reads the lease: the proof stays.
#[tokio::test]
async fn the_end_proof_outlives_the_reap() {
    let (mut proxy, tree, _dir) = started("served", 1).await;
    let lease = proxy.watch().unwrap();
    // The view closes the stream: the proxy exits 0.
    drop(tree);
    proxy.drain().await.unwrap();
    assert!(lease.live());
    assert!(
        tokio::time::timeout(Duration::from_millis(100), lease.lost())
            .await
            .is_err()
    );
}

/// The proxy exits 0 by itself: the view closes the stream.
async fn exited_in_order() -> (FolderProxy, Arc<Lease>, tempfile::TempDir) {
    let (mut proxy, tree, dir) = started("served", 1).await;
    let lease = proxy.watch().unwrap();
    drop(tree);
    // Only the pidfd: the end proof is not read here.
    tokio::time::timeout(LONG, lease.exited.lost())
        .await
        .unwrap();
    (proxy, lease, dir)
}

/// An exit that the wait missed is still an exit: past the bound, the drain
/// reads it, keeps the proof and does not kill. This wait never ends.
#[tokio::test]
async fn an_exit_past_the_drain_bound_is_drained() {
    let (proxy, lease, _dir) = exited_in_order().await;
    proxy
        .drain_after(std::future::pending(), Duration::from_millis(50))
        .await
        .unwrap();
    assert!(lease.live());
}

/// The kill keeps an exit that came before its signal.
#[tokio::test]
async fn an_exit_before_the_kill_is_kept() {
    let (mut proxy, lease, _dir) = exited_in_order().await;
    let status = proxy.kill().unwrap();
    assert!(drained(status) && lease.live(), "{status}");
}

#[test]
fn the_descriptors_count_every_folder_and_two_per_file() {
    // (soft, hard, folders, files) -> the new soft limit
    for (soft, hard, k, n) in [
        (1024, 4096, 1000, 0),
        (1024, 4096, 40, 1500),
        (8192, 4096, 0, 0),
    ] {
        assert_eq!(raised(soft, hard, k, n), Ok(soft.max(hard)));
    }
    let refusal = raised(1024, 1279, 1000, 12).unwrap_err();
    assert_eq!(
        refusal,
        "sealed mounts need 1280 open descriptors (1 per folder + 2 per file + 256); \
         the host's hard RLIMIT_NOFILE is 1279"
    );
    assert!(raised(1024, 1280, 1000, 12).is_ok());
    assert!(raised(0, u64::MAX - 1, usize::MAX, 0).is_err());
}

#[test]
fn a_run_with_folders_raises_the_soft_descriptor_limit() {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: getrlimit writes one rlimit we own.
    assert_eq!(
        unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) },
        0
    );
    let hard = limit.rlim_max;
    reserve_descriptors(1, 1).unwrap();
    // SAFETY: as above.
    assert_eq!(
        unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) },
        0
    );
    assert_eq!(limit.rlim_cur, hard);
    let error = reserve_descriptors(usize::try_from(hard).unwrap_or(usize::MAX), 0).unwrap_err();
    assert!(
        matches!(&error, SandboxError::BoundaryUnavailable(m) if m.contains("RLIMIT_NOFILE")),
        "{error}"
    );
}

#[tokio::test]
async fn admission_refuses_before_any_spawn() {
    // The policy proves the state folder (review M2): a private parent
    // under any umask.
    let dir = crate::worker_vm::state_dir::private_tempdir();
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
        let error = vms.admit_run_folders(&[&m], 0).err().unwrap();
        assert!(matches!(error, SandboxError::SourceRejected(_)), "{error}");
    }
    let none = vms.admit_run_folders(&[], 0).unwrap();
    assert!(vms.start_folder_proxy(&run(), none, |_| ()).await.is_err());
}

/// Rev 3.3: the descriptor check comes before any folder is checked or
/// pinned. The folder here is one that admission refuses: only the order
/// decides which refusal the run gets.
#[test]
fn the_descriptor_refusal_comes_before_any_folder_pin() {
    // The policy proves the state folder (review M2): a private parent
    // under any umask.
    let dir = crate::worker_vm::state_dir::private_tempdir();
    let root = dir.path().canonicalize().unwrap();
    std::fs::create_dir(root.join(".iii")).unwrap();
    let vms = WorkerVms::new(root.join("base"), None, vec![root.clone()]);
    let m = SealMount {
        host_path: root.join(".iii").to_string_lossy().into_owned(),
        guest_path: "/data".into(),
        kind: crate::wire::SealMountKind::Directory,
        read_only: true,
    };
    // More files than any hard RLIMIT_NOFILE can hold: refused, unchanged.
    let error = vms.admit_run_folders(&[&m], usize::MAX / 2).err().unwrap();
    assert!(
        matches!(&error, SandboxError::BoundaryUnavailable(m) if m.contains("RLIMIT_NOFILE")),
        "{error}"
    );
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
/// on fd 1, and writes `READY` unless `silent`. Returns the control and the
/// TreeFs ends.
fn fake_proxy(silent: bool) -> Option<(UnixStream, UnixStream)> {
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
    Some((control, tree))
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
    if let Some((control, _)) = fake_proxy(false) {
        revoked(control);
    }
}

#[test]
fn fake_proxy_hung() {
    if let Some((control, _)) = fake_proxy(false) {
        revoked(control);
        loop {
            std::thread::sleep(LONG);
        }
    }
}

#[test]
fn fake_proxy_fails() {
    if let Some((control, _)) = fake_proxy(false) {
        revoked(control);
        panic!("the fake proxy fails its drain");
    }
}

#[test]
fn fake_proxy_silent() {
    fake_proxy(true);
}

/// Ends like the real proxy: exit 0 when the view closes the stream or at
/// the revoke, at once (no libtest lines on a closed stream).
#[test]
fn fake_proxy_served() {
    if let Some((control, mut tree)) = fake_proxy(false) {
        std::thread::spawn(move || {
            revoked(control);
            std::process::exit(0);
        });
        let _ = std::io::copy(&mut tree, &mut std::io::sink());
        std::process::exit(0);
    }
}

/// Crashes at the first byte on the stream, while the view still holds it.
#[test]
fn fake_proxy_crashes() {
    if let Some((_control, mut tree)) = fake_proxy(false) {
        let _ = tree.read(&mut [0]);
        std::process::exit(1);
    }
}

/// Ends the stream itself at the first byte on it (as at a bad frame or
/// the view's ABORT), while the view still holds it: exit 3.
#[test]
fn fake_proxy_aborts() {
    if let Some((_control, mut tree)) = fake_proxy(false) {
        let _ = tree.read(&mut [0]);
        let _ = tree.shutdown(Shutdown::Both);
        std::process::exit(ENDED_THE_STREAM);
    }
}

/// Not a proxy: the boot child of a run that ends by itself. It closes the
/// view's end (fd 0), then exits 0 at EOF on fd 2.
#[test]
fn fake_proxy_view() {
    if std::env::vars_os().next().is_some() {
        return;
    }
    // SAFETY: the fake owns fds 0 and 2; nothing else uses fd 0.
    let mut held = unsafe {
        libc::close(0);
        UnixStream::from_raw_fd(2)
    };
    let end = held.read(&mut [0]).unwrap();
    std::process::exit(i32::from(end != 0));
}

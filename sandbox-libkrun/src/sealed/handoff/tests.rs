// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use super::*;
use crate::sealed::mounts::{MountAuthority, ProjectMountRoot};
use crate::wire::SealMount;
use std::fs;
use std::io::{Read, Write};
use std::os::fd::{AsFd, FromRawFd, OwnedFd};
use std::os::unix::fs::FileExt;

#[test]
fn scoped_leaf_survives_rename_and_control_stays_separate() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().canonicalize().unwrap();
    let path = dir.join("leaf");
    let sibling = dir.join("sibling");
    fs::create_dir(&sibling).unwrap();
    fs::write(&path, b"original").unwrap();
    let ino = fs::metadata(&path).unwrap().ino();
    let root = ProjectMountRoot::open(&dir).unwrap();
    let set = PinnedMountSet::admit(
        &root,
        &[
            SealMount {
                host_path: path.to_str().unwrap().into(),
                guest_path: "/data/leaf".into(),
                read_only: true,
                kind: SealMountKind::File,
            },
            SealMount {
                host_path: sibling.to_str().unwrap().into(),
                guest_path: "/data/folder".into(),
                read_only: true,
                kind: SealMountKind::Directory,
            },
        ],
        MountAuthority::Scoped,
        &[],
    )
    .unwrap();
    fs::rename(&path, dir.join("moved")).unwrap();
    fs::write(&path, b"replacement").unwrap();
    let (mut p, BootEndpoints(mut c)) = private_pair().unwrap();
    p.control.write_all(b"C").unwrap();
    send_mounts(p.mounts, &set).unwrap();
    let mounts = receive_mounts(c.mounts).unwrap();
    let [m, folder] = &mounts[..] else {
        panic!("expected both ordered grants")
    };
    assert_eq!(folder.slot().guest_path, "/data/folder");
    assert!(folder.slot().read_only);
    assert!(folder.file().metadata().unwrap().is_dir());
    let mut bytes = [0; 8];
    m.file().read_exact_at(&mut bytes, 0).unwrap();
    assert_eq!(&bytes, b"original");
    assert_eq!(m.slot().guest_path, "/data/leaf");
    assert_eq!(m.slot().inode, ino);
    assert_eq!(m.file().metadata().unwrap().ino(), ino);
    assert!(m.file().write_at(b"x", 0).is_err());
    assert_ne!(
        fcntl(m.file(), FcntlArg::F_GETFD).unwrap() & libc::FD_CLOEXEC,
        0
    );
    c.control.read_exact(&mut bytes[..1]).unwrap();
    assert_eq!(bytes[0], b'C');
}

#[test]
fn empty_set_has_an_explicit_packet() {
    let temp = tempfile::tempdir().unwrap();
    let root = ProjectMountRoot::open(&temp.path().canonicalize().unwrap()).unwrap();
    let set = PinnedMountSet::admit(&root, &[], MountAuthority::Scoped, &[]).unwrap();
    let (p, c) = private_pair().unwrap();
    send_mounts(p.mounts, &set).unwrap();
    assert!(receive_mounts(c.0.mounts).unwrap().is_empty());
}

#[test]
fn bad_count_truncated_data_and_truncated_rights_release_every_writer() {
    for (count, size) in [
        (1, HEADER + 2),
        (1, MAX_BYTES + 1),
        (MAX_MOUNTS + 8, HEADER + 2),
    ] {
        let (p, c) = private_pair().unwrap();
        let (mut read, write) = UnixStream::pair().unwrap();
        read.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut data = b"MFD1\0[]".to_vec();
        data.resize(size, b' ');
        packet::send(&p.mounts, &data, &vec![write.as_raw_fd(); count]).unwrap();
        drop(write);
        assert!(receive_mounts(c.0.mounts).is_err());
        // A parallel fork can briefly hold CLOEXEC copies until exec. Wait for EOF:
        // a leaked received descriptor would keep the peer live through the deadline.
        assert_eq!(
            read.read(&mut [0])
                .unwrap_or_else(|e| panic!("count={count} size={size}: {e}")),
            0
        );
    }
}

#[test]
fn receiver_rejects_wrong_slot_details_and_missing_rights() {
    let file = tempfile::tempfile().unwrap(); // read-write regular file
    let meta = file.metadata().unwrap();
    for field in ["inode", "device", "kind", "read_only", "missing"] {
        let mut slot = MountSlot {
            guest_path: "/leaf".into(),
            kind: SealMountKind::File,
            read_only: false,
            device: meta.dev(),
            inode: meta.ino(),
        };
        match field {
            "inode" => slot.inode ^= 1,
            "device" => slot.device ^= 1,
            "kind" => slot.kind = SealMountKind::Directory,
            "read_only" => slot.read_only = true,
            _ => (),
        }
        let (p, c) = private_pair().unwrap();
        let mut data = b"MFD1\x01".to_vec();
        serde_json::to_writer(&mut data, &[slot]).unwrap();
        let fds = [file.as_raw_fd()];
        packet::send(
            &p.mounts,
            &data,
            if field == "missing" { &[] } else { &fds },
        )
        .unwrap();
        assert!(receive_mounts(c.0.mounts).is_err(), "field: {field}");
    }
}

#[test]
fn exec_inherits_only_child_ends_alongside_lifeline() {
    // Re-exec this exact inert test. No worker, VM, public socket, fd listing or shell.
    const KEY: &str = "III_TEST_PRIVATE_MOUNT_ENDPOINTS";
    if let Ok(s) = std::env::var(KEY) {
        let (a, b) = s.split_once(':').unwrap();
        let (a, b): (RawFd, RawFd) = (a.parse().unwrap(), b.parse().unwrap());
        assert!(a > 2 && b > 2 && a != b);
        // SAFETY: this test's trusted command supplies two distinct, live socket fds. No
        // other code in this child owns them. No worker-supplied boot environment is used.
        let mut c = unsafe {
            Endpoints::from_boot_fds(OwnedFd::from_raw_fd(a), OwnedFd::from_raw_fd(b)).unwrap()
        };
        let lifeline = crate::daemon_exit::lifeline_fd_from_env().expect("lifeline inherited");
        for fd in [lifeline.as_fd(), c.mounts.as_fd(), c.control.as_fd()] {
            assert_ne!(fcntl(fd, FcntlArg::F_GETFD).unwrap() & libc::FD_CLOEXEC, 0);
        }
        assert!(receive_mounts(c.mounts).unwrap().is_empty());
        // If child inherited the parent's stream, parent close would not yield EOF.
        c.control
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        assert_eq!(c.control.read(&mut [0]).unwrap(), 0);
        return;
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let (p, c) = private_pair().unwrap();
        let mut cmd = tokio::process::Command::new(std::env::current_exe().unwrap());
        cmd.env_clear().args([
            "--exact",
            "sealed::handoff::tests::exec_inherits_only_child_ends_alongside_lifeline",
        ]);
        let (a, b) = c.attach_to_boot(&mut cmd).unwrap();
        let _lifeline = crate::daemon_exit::attach_lifeline(&mut cmd).unwrap();
        cmd.env(KEY, format!("{a}:{b}"));
        let mut boot = cmd.spawn().unwrap();
        drop(cmd);
        packet::send(&p.mounts, b"MFD1\0[]", &[]).unwrap();
        drop(p);
        assert!(boot.wait().await.unwrap().success());
    });
}

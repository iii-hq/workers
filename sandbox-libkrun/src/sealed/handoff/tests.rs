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

mod receive_grants {
    use super::*;
    use crate::sealed::boot_plan::{ExactSlot, FolderSlot};
    use crate::wire::{SealBoundary, SealRun};
    use std::os::unix::net::UnixDatagram;

    fn run() -> SealRun {
        serde_json::from_value(
            serde_json::json!({"vm_id":"local", "instance":1,"seal_id":"b".repeat(32)}),
        )
        .unwrap()
    }
    fn files() -> Vec<ExactSlot> {
        vec![
            ExactSlot {
                guest_path: "/data/a".into(),
                read_only: true,
            },
            ExactSlot {
                guest_path: "/data/b".into(),
                read_only: false,
            },
        ]
    }
    fn folders() -> Vec<FolderSlot> {
        vec![
            FolderSlot {
                guest_path: "/notas/0".into(),
                read_only: true,
            },
            FolderSlot {
                guest_path: "/notas/1".into(),
                read_only: false,
            },
        ]
    }
    struct Issuer {
        tree: (UnixStream, UnixStream),
        lanes: exact::Channels,
        _peers: (UnixStream, UnixStream),
    }
    fn issuer() -> Issuer {
        let (control, peer_control) = UnixStream::pair().unwrap();
        let (bytes, peer_bytes) = UnixStream::pair().unwrap();
        Issuer {
            tree: UnixStream::pair().unwrap(),
            lanes: (control, bytes),
            _peers: (peer_control, peer_bytes),
        }
    }
    impl Issuer {
        fn frv3(&self, socket: &UnixDatagram) {
            filtered::send_tree(socket, &run(), &folders(), &self.tree.1).unwrap();
        }
        fn efm1(&self, socket: &UnixDatagram) {
            exact::send(socket, &run(), &files(), &self.lanes).unwrap();
        }
    }
    fn mfd1(socket: UnixDatagram) {
        let temp = tempfile::tempdir().unwrap();
        let root = ProjectMountRoot::open(temp.path()).unwrap();
        let set = PinnedMountSet::admit(&root, &[], MountAuthority::Scoped, &[]).unwrap();
        send_mounts(socket, &set).unwrap();
    }
    fn receive(
        rx: UnixDatagram,
        folders: &[FolderSlot],
        files: Vec<ExactSlot>,
    ) -> io::Result<ReceivedGrants> {
        receive_grants(rx, &run(), folders, files, SealBoundary::Vm)
    }

    /// R5: FRV3 then EFM1 on the one socket, read in that order.
    #[test]
    fn a_mixed_run_reads_the_folder_stream_then_files() {
        let issuer = issuer();
        let (tx, rx) = UnixDatagram::pair().unwrap();
        issuer.frv3(&tx);
        issuer.efm1(&tx);
        let Ok(ReceivedGrants::Mediated(grants)) = receive(rx, &folders(), files()) else {
            panic!("mixed grants");
        };
        (&issuer.tree.0).write_all(b"tree").unwrap();
        let mut b = [0; 4];
        (&grants.folders.unwrap()).read_exact(&mut b).unwrap();
        assert_eq!(&b, b"tree");
        assert!(grants.files.unwrap().slots == files());
    }
    /// The plan chooses the packets: another order, a packet the plan does
    /// not name, a missing one, or other folder modes fail the start.
    #[test]
    fn packets_out_of_the_plans_order_fail_closed() {
        let issuer = issuer();
        // EFM1 before FRV3.
        let (tx, rx) = UnixDatagram::pair().unwrap();
        issuer.efm1(&tx);
        issuer.frv3(&tx);
        assert!(receive(rx, &folders(), files()).is_err());
        // FRV3 where the plan has only files.
        let (tx, rx) = UnixDatagram::pair().unwrap();
        issuer.frv3(&tx);
        assert!(receive(rx, &[], files()).is_err());
        // EFM1 where the plan has only folders.
        let (tx, rx) = UnixDatagram::pair().unwrap();
        issuer.efm1(&tx);
        assert!(receive(rx, &folders(), vec![]).is_err());
        // A folder whose mode differs from the plan's.
        let mut writable = folders();
        writable[0].read_only = false;
        let (tx, rx) = UnixDatagram::pair().unwrap();
        issuer.frv3(&tx);
        assert!(receive(rx, &writable, vec![]).is_err());
        // The files packet is missing.
        let (tx, rx) = UnixDatagram::pair().unwrap();
        issuer.frv3(&tx);
        drop(tx);
        assert!(receive(rx, &folders(), files()).is_err());
        // MFD1 is never a mediated grant.
        let (tx, rx) = UnixDatagram::pair().unwrap();
        mfd1(tx);
        assert!(receive(rx, &folders(), vec![]).is_err());
        let (tx, rx) = UnixDatagram::pair().unwrap();
        mfd1(tx);
        assert!(receive(rx, &[], files()).is_err());
        // Nor is a mediated packet an empty MFD1.
        let (tx, rx) = UnixDatagram::pair().unwrap();
        issuer.efm1(&tx);
        assert!(receive(rx, &[], vec![]).is_err());
    }
    /// MFD1 alone when the plan has no folder and no exact file.
    #[test]
    fn a_plan_without_mediated_grants_reads_only_mfd1() {
        let (tx, rx) = UnixDatagram::pair().unwrap();
        mfd1(tx);
        let Ok(ReceivedGrants::Files(plain)) = receive(rx, &[], vec![]) else {
            panic!("plain grants");
        };
        assert!(plain.is_empty());
        // Each kind alone, as before.
        let issuer = issuer();
        let (tx, rx) = UnixDatagram::pair().unwrap();
        issuer.frv3(&tx);
        let Ok(ReceivedGrants::Mediated(g)) = receive(rx, &folders(), vec![]) else {
            panic!("folders");
        };
        assert!(g.folders.is_some() && g.files.is_none());
        let (tx, rx) = UnixDatagram::pair().unwrap();
        issuer.efm1(&tx);
        let Ok(ReceivedGrants::Mediated(g)) = receive(rx, &[], files()) else {
            panic!("files");
        };
        assert!(g.folders.is_none() && g.files.is_some());
    }
}

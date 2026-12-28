use super::*;
use crate::sealed::{
    boot_plan::{ExactSlot, FolderSlot},
    handoff,
    mounts::{MountAuthority, PinnedMountSet, ProjectMountRoot},
};
use crate::wire::{SealMount, SealMountKind, SealRun};
use iii_filesystem::Context;
use std::io::{Read, Write};
use std::os::unix::net::UnixDatagram;

fn run() -> SealRun {
    serde_json::from_value(
        serde_json::json!({"vm_id":"local", "instance":1,"seal_id":"a".repeat(32)}),
    )
    .unwrap()
}
/// FRV3 with the proxy's stream, then EFM1 if `exact`, as the boot child
/// gets them. Tests only the VM side of the seam, not the proxy.
fn receive_tree(
    tree: Option<(&[FolderSlot], &UnixStream)>,
    exact: Option<(&[ExactSlot], &handoff::exact::Channels)>,
) -> ReceivedGrants {
    let (tx, rx) = UnixDatagram::pair().unwrap();
    if let Some((folders, stream)) = tree {
        handoff::filtered::send_tree(&tx, &run(), folders, stream).unwrap();
    }
    if let Some((slots, channels)) = exact {
        handoff::exact::send(&tx, &run(), slots, channels).unwrap();
    }
    ReceivedGrants::Mediated(handoff::MediatedGrants {
        folders: tree
            .map(|(folders, _)| handoff::filtered::receive_tree(&rx, &run(), folders).unwrap()),
        files: exact
            .map(|(slots, _)| handoff::exact::receive(&rx, &run(), slots.to_vec()).unwrap()),
    })
}

fn folder(path: &str) -> [FolderSlot; 1] {
    [FolderSlot {
        guest_path: path.into(),
        read_only: true,
    }]
}
fn folder_slots(k: usize) -> Vec<FolderSlot> {
    (0..k)
        .map(|j| FolderSlot {
            guest_path: format!("/notas/{j}"),
            read_only: j % 2 == 0,
        })
        .collect()
}
fn exact_slots(n: usize) -> Vec<ExactSlot> {
    (0..n)
        .map(|i| ExactSlot {
            guest_path: format!("/data/f{i}"),
            read_only: i % 3 != 0,
        })
        .collect()
}
/// Two exact lanes whose owner ends stay open (a closed lane is no port).
fn lanes() -> (handoff::exact::Channels, [UnixStream; 2]) {
    let (control, owner_control) = UnixStream::pair().unwrap();
    let (bytes, owner_bytes) = UnixStream::pair().unwrap();
    ((control, bytes), [owner_control, owner_bytes])
}

const CTX: Context = Context {
    uid: 1000,
    gid: 1000,
    pid: 1,
};

/// K folders through the plan: K entries of the one `folders` device, each
/// in its own mode, served by the one stream the proxy sent.
#[test]
fn every_folder_is_an_entry_of_the_one_stream() {
    for k in [1, 3, 40] {
        let folders = folder_slots(k);
        let (proxy, stream) = UnixStream::pair().unwrap();
        let plan = GrantPlan::prepare(&folders, &[], receive_tree(Some((&folders, &stream)), None))
            .unwrap();
        drop(stream);
        assert!(plan.exact.is_none());
        let [kept] = <[_; 1]>::try_from(plan.keep).unwrap();
        assert_eq!(plan.folders, Some(kept.as_raw_fd()));
        let expected: Vec<MountSpec> = folders
            .iter()
            .enumerate()
            .map(|(j, f)| MountSpec {
                tag: "folders".into(),
                guest_path: f.guest_path.clone(),
                file: false,
                read_only: f.read_only,
                entry: Some(j as u32),
            })
            .collect();
        assert_eq!(plan.specs, expected);
        // The kept descriptor is the proxy's peer.
        (&proxy).write_all(b"tree").unwrap();
        let mut b = [0; 4];
        (&UnixStream::from(kept)).read_exact(&mut b).unwrap();
        assert_eq!(&b, b"tree");
    }
}

#[test]
fn missing_stale_or_unexpected_folder_grant_fails_closed() {
    let folders = folder("/notas");
    let (_proxy, stream) = UnixStream::pair().unwrap();
    let tree = || receive_tree(Some((&folders, &stream)), None);
    assert!(GrantPlan::prepare(&[], &[], tree()).is_err());
    assert!(GrantPlan::prepare(&folders, &[], ReceivedGrants::Files(vec![])).is_err());
    // A stream with no folder in the plan, or a plan folder with no stream.
    assert!(GrantPlan::prepare(&[], &exact_slots(1), tree()).is_err());
    let (channels, _owner) = lanes();
    let slots = exact_slots(1);
    let files_only = receive_tree(None, Some((&slots, &channels)));
    assert!(GrantPlan::prepare(&folders, &slots, files_only).is_err());
    // An empty mediated set is no plan's grant.
    let empty = ReceivedGrants::Mediated(handoff::MediatedGrants {
        folders: None,
        files: None,
    });
    assert!(GrantPlan::prepare(&[], &[], empty).is_err());
}

/// The export greets the proxy: a closed or silent proxy is no device.
#[test]
fn the_folders_export_needs_a_live_proxy() {
    let (proxy, stream) = UnixStream::pair().unwrap();
    drop(proxy);
    assert!(grants::folders_export(stream).is_err());
    let (_proxy, stream) = UnixStream::pair().unwrap();
    stream
        .set_read_timeout(Some(std::time::Duration::from_millis(50)))
        .unwrap();
    assert!(grants::folders_export(stream).is_err());
    // A served stream is the `folders` device; TOP has no entry `"0"` before
    // the proxy names it, which the proxy tests cover.
    let _ = CTX;
}

#[test]
fn raw_nonempty_file_handoff_is_never_a_vm_grant() {
    let dir = tempfile::tempdir().unwrap();
    let root = ProjectMountRoot::open(dir.path()).unwrap();
    let slots = [true, false].map(|ro| {
        let name = if ro { "read" } else { "write" };
        let path = dir.path().join(name);
        std::fs::write(&path, name).unwrap();
        SealMount {
            host_path: path.to_str().unwrap().into(),
            guest_path: format!("/data/{name}"),
            read_only: ro,
            kind: SealMountKind::File,
        }
    });
    let pins = PinnedMountSet::admit(&root, &slots, MountAuthority::Project, &[]).unwrap();
    let (tx, rx) = UnixDatagram::pair().unwrap();
    handoff::send_mounts(tx, &pins).unwrap();
    assert!(
        GrantPlan::prepare(
            &[],
            &[],
            ReceivedGrants::Files(handoff::receive_mounts(rx).unwrap())
        )
        .is_err()
    );
    let empty = GrantPlan::prepare(&[], &[], ReceivedGrants::Files(vec![])).unwrap();
    assert!(empty.specs.is_empty() && empty.keep.is_empty());
}

#[test]
fn exact_handoff_requires_ordered_destinations_and_modes() {
    use crate::sealed::boot_plan::ExactSlot;
    let run: SealRun = serde_json::from_value(
        serde_json::json!({"vm_id":"local", "instance":1,"seal_id":"a".repeat(32)}),
    )
    .unwrap();
    let slots = [true, false].map(|ro| ExactSlot {
        guest_path: format!("/data/{ro}"),
        read_only: ro,
    });
    let (c, _control) = UnixStream::pair().unwrap();
    let (d, bytes) = UnixStream::pair().unwrap();
    let channels = (c, d);
    let receive = || {
        let (tx, rx) = UnixDatagram::pair().unwrap();
        handoff::exact::send(&tx, &run, &slots, &channels).unwrap();
        ReceivedGrants::Mediated(handoff::MediatedGrants {
            folders: None,
            files: Some(handoff::exact::receive(&rx, &run, slots.to_vec()).unwrap()),
        })
    };
    let mut changed = slots.clone();
    changed[1].read_only = true;
    assert!(GrantPlan::prepare(&[], &changed, receive()).is_err());
    changed = slots.clone();
    changed.swap(0, 1);
    assert!(GrantPlan::prepare(&[], &changed, receive()).is_err());
    assert!(GrantPlan::prepare(&folder("/notes"), &slots, receive()).is_err());
    let plan = GrantPlan::prepare(&[], &slots, receive()).unwrap();
    assert_eq!(plan.keep.len(), 2);
    assert_eq!(plan.specs.len(), 2);
    for (i, s) in plan.specs.iter().enumerate() {
        assert!(s.file);
        assert_eq!(
            (s.tag.as_str(), &s.guest_path, s.read_only, s.entry),
            (
                "files",
                &slots[i].guest_path,
                slots[i].read_only,
                Some(i as u32)
            )
        );
    }
    assert_eq!(plan.exact.as_ref().unwrap().read_only, [true, false]);
    let mut cfg = super::tests::fixture();
    cfg.exact = plan.exact;
    let exact = cfg.exact.as_ref().unwrap();
    assert_eq!(
        exact.channels,
        [plan.keep[0].as_raw_fd(), plan.keep[1].as_raw_fd()]
    );
    assert!(cfg.fds().ends_with(&exact.channels));
    let ports = [(); 3].map(|_| UnixStream::pair().unwrap());
    [cfg.net, cfg.env, cfg.gate] = ports.each_ref().map(|p| p.0.as_raw_fd());
    let (_output, output) = crate::sealed::output::pipe().unwrap();
    cfg.output = output.as_raw_fd();
    confined::validate_ports(&cfg).unwrap();
    let alias = plan.keep[0].try_clone().unwrap();
    cfg.exact.as_mut().unwrap().channels[1] = alias.as_raw_fd();
    assert!(confined::validate_ports(&cfg).is_err());
    cfg.exact.as_mut().unwrap().channels[1] = plan.keep[1].as_raw_fd();
    // EOF from the mediator's end. Shut the socket down instead of dropping
    // it: a spawn in a parallel test holds a copy of every descriptor until
    // its exec, and that copy keeps a dropped peer open. `_copy` stands for it.
    let _copy = bytes.try_clone().unwrap();
    bytes.shutdown(Shutdown::Write).unwrap();
    assert!(confined::validate_ports(&cfg).is_err());
    cfg.exact.as_mut().unwrap().channels[1] = cfg.gate;
    assert!(cfg.validate().is_err());
}

#[test]
fn filtered_config_rejects_mixed_overlapping_or_nonstream_descriptors() {
    let mut cfg = super::tests::fixture();
    for fd in [
        2,
        cfg.net,
        cfg.gate,
        cfg.env,
        cfg.lower,
        cfg.workspace.unwrap(),
        2048,
    ] {
        cfg.folders = Some(fd);
        assert!(cfg.validate().is_err());
    }
    let pairs = [(); 4].map(|_| UnixStream::pair().unwrap());
    cfg.net = pairs[0].0.as_raw_fd();
    cfg.gate = pairs[1].0.as_raw_fd();
    cfg.env = pairs[2].0.as_raw_fd();
    cfg.folders = Some(pairs[3].0.as_raw_fd());
    let (_output, output) = crate::sealed::output::pipe().unwrap();
    cfg.output = output.as_raw_fd();
    confined::validate_ports(&cfg).unwrap();
    let duplicate = pairs[1].0.try_clone().unwrap();
    let file = tempfile::tempfile().unwrap();
    let (datagram, _other) = UnixDatagram::pair().unwrap();
    for fd in [
        duplicate.as_raw_fd(),
        file.as_raw_fd(),
        datagram.as_raw_fd(),
    ] {
        cfg.folders = Some(fd);
        assert!(confined::validate_ports(&cfg).is_err());
    }
}

/// R3/R8: one `folders` device and one `files` device for any mix; the
/// specs list every folder entry, then every file entry, each in its mode.
#[test]
fn a_mixed_plan_has_one_folders_and_one_files_device_in_order() {
    for (k, n) in [(1, 1), (2, 3), (40, 5000)] {
        let folders = folder_slots(k);
        let slots = exact_slots(n);
        let (proxy, stream) = UnixStream::pair().unwrap();
        let (channels, _owner) = lanes();
        let plan = GrantPlan::prepare(
            &folders,
            &slots,
            receive_tree(Some((&folders, &stream)), Some((&slots, &channels))),
        )
        .unwrap();
        let expected: Vec<MountSpec> = folders
            .iter()
            .enumerate()
            .map(|(j, f)| MountSpec {
                tag: "folders".into(),
                guest_path: f.guest_path.clone(),
                file: false,
                read_only: f.read_only,
                entry: Some(j as u32),
            })
            .chain(slots.iter().enumerate().map(|(i, s)| MountSpec {
                tag: "files".into(),
                guest_path: s.guest_path.clone(),
                file: true,
                read_only: s.read_only,
                entry: Some(i as u32),
            }))
            .collect();
        assert_eq!(plan.specs, expected);
        let exact = plan.exact.as_ref().unwrap();
        assert_eq!(
            exact.read_only,
            slots.iter().map(|s| s.read_only).collect::<Vec<_>>()
        );
        // Every descriptor the VMM gets is held, once: one stream, two lanes.
        let kept: Vec<RawFd> = plan.keep.iter().map(AsRawFd::as_raw_fd).collect();
        assert_eq!(kept.len(), 3);
        assert_eq!(plan.folders, Some(kept[0]));
        assert_eq!(&kept[1..], &exact.channels);
        (&proxy).write_all(&[7]).unwrap();
        let mut b = [0];
        (&UnixStream::from(plan.keep[0].try_clone().unwrap()))
            .read_exact(&mut b)
            .unwrap();
        assert_eq!(b, [7]);
        // The VMM config takes both devices, in a frame whose bound comes
        // from the file count.
        let mut cfg = super::tests::fixture();
        let ports = [(); 3].map(|_| UnixStream::pair().unwrap());
        [cfg.net, cfg.env, cfg.gate] = ports.each_ref().map(|p| p.0.as_raw_fd());
        let (_output, output) = crate::sealed::output::pipe().unwrap();
        cfg.output = output.as_raw_fd();
        // Real descriptors: the fixture's numbers could be any of the above.
        let (lower, workspace) = (tempfile::tempfile().unwrap(), tempfile::tempfile().unwrap());
        (cfg.lower, cfg.workspace) = (lower.as_raw_fd(), Some(workspace.as_raw_fd()));
        (cfg.exact, cfg.folders) = (plan.exact, plan.folders);
        cfg.validate().unwrap();
        confined::validate_ports(&cfg).unwrap();
        assert!(kept.iter().all(|fd| cfg.fds().contains(fd)));
        let frame = cfg.encode().unwrap();
        let back = Config::decode(frame.len(), &frame[..]).unwrap();
        assert_eq!(back.exact.unwrap().read_only.len(), n);
        assert_eq!(back.folders, cfg.folders);
    }
}

#[test]
fn a_mixed_grant_that_differs_from_the_plan_fails_closed() {
    let folders = folder_slots(2);
    let slots = exact_slots(2);
    let (_proxy, stream) = UnixStream::pair().unwrap();
    let (channels, _owner) = lanes();
    let both = || receive_tree(Some((&folders, &stream)), Some((&slots, &channels)));
    let mut flipped = slots.clone();
    flipped[1].read_only = !flipped[1].read_only;
    for (plan_folders, plan_slots, received) in [
        // Folders the stream was not sent for, or none at all.
        (&[][..], &slots[..], both()),
        (
            &folders[..],
            &slots[..],
            receive_tree(None, Some((&slots, &channels))),
        ),
        // Files the plan does not have, with other modes, or missing.
        (&folders[..], &[][..], both()),
        (&folders[..], &flipped[..], both()),
        (
            &folders[..],
            &slots[..],
            receive_tree(Some((&folders, &stream)), None),
        ),
        (&folders[..], &slots[..], ReceivedGrants::Files(vec![])),
    ] {
        assert!(GrantPlan::prepare(plan_folders, plan_slots, received).is_err());
    }
    // Both alone still work.
    assert!(
        GrantPlan::prepare(&folders, &[], receive_tree(Some((&folders, &stream)), None)).is_ok()
    );
    assert!(GrantPlan::prepare(&[], &slots, receive_tree(None, Some((&slots, &channels)))).is_ok());
}

/// R2: no count cap. The frame bound follows the file count it states, and
/// a frame that states another count, or exceeds its bound, is refused.
#[test]
fn the_vmm_frame_bound_comes_from_the_file_count() {
    let exact = |n| {
        Some(grants::ExactFds {
            channels: [20, 21],
            generation: [0; 32],
            read_only: vec![false; n],
        })
    };
    for (e, f, ok) in [
        (exact(1), None, true),
        (None, Some(100), true),
        (exact(50_000), Some(100), true),
        (exact(0), None, false),
    ] {
        let mut cfg = super::tests::fixture();
        (cfg.exact, cfg.folders) = (e, f);
        assert_eq!(cfg.validate().is_ok(), ok);
        if ok {
            let frame = cfg.encode().unwrap();
            assert!(Config::decode(frame.len(), &frame[..]).is_ok());
        }
    }
    // A folder stream cannot alias an exact lane.
    let mut cfg = super::tests::fixture();
    (cfg.exact, cfg.folders) = (exact(1), Some(20));
    assert!(cfg.validate().is_err());
    // The stated count must be the frame's, and the length within its bound.
    let mut cfg = super::tests::fixture();
    cfg.exact = exact(3);
    let frame = cfg.encode().unwrap();
    let mut lying = frame.clone();
    lying[..4].copy_from_slice(&2u32.to_be_bytes());
    assert!(Config::decode(lying.len(), &lying[..]).is_err());
    let bound = 4 + 64 * 1024 + 3 * "false,".len();
    let mut padded = frame.clone();
    padded.resize(bound + 1, b' ');
    assert!(Config::decode(padded.len(), &padded[..]).is_err());
    padded.truncate(bound);
    assert!(Config::decode(padded.len(), &padded[..]).is_ok());
    for len in [0, 4] {
        assert!(Config::decode(len, &frame[..]).is_err());
    }
}

/// The boot owner's own copy of the exact lanes, held with its end proof,
/// is close-on-exec and none of the VMM's descriptors: the VMM (and the
/// guest behind it) never holds it. A run without exact files has none.
#[test]
fn the_boot_owners_copy_of_the_lanes_is_never_the_vmms() {
    let slots = exact_slots(2);
    let (channels, owner) = lanes();
    let received = receive_tree(None, Some((&slots, &channels)));
    let (control, bytes) = super::grants::exact_lanes(&received).unwrap().unwrap();
    let plan = GrantPlan::prepare(&[], &slots, received).unwrap();
    let kept: Vec<RawFd> = plan.keep.iter().map(AsRawFd::as_raw_fd).collect();
    assert_eq!(&kept[..], &plan.exact.as_ref().unwrap().channels);
    for lane in [&control, &bytes] {
        // SAFETY: F_GETFD only inspects a live descriptor.
        let flags = unsafe { libc::fcntl(lane.as_raw_fd(), libc::F_GETFD) };
        assert!(flags >= 0 && flags & libc::FD_CLOEXEC != 0);
        assert!(!kept.contains(&lane.as_raw_fd()));
    }
    // The same lanes: the owner's byte arrives on the copy.
    (&owner[0]).write_all(&[9]).unwrap();
    let mut b = [0];
    (&control).read_exact(&mut b).unwrap();
    assert_eq!(b, [9]);
    let (_proxy, stream) = UnixStream::pair().unwrap();
    let folders = folder("/notas");
    let received = receive_tree(Some((&folders, &stream)), None);
    assert!(super::grants::exact_lanes(&received).unwrap().is_none());
}

/// The owner queues its hello on the control lane before the VMM starts.
/// The VMM's port check takes it (`Client::new` reads and checks it).
#[test]
fn the_vmm_accepts_the_owners_queued_hello() {
    use crate::sealed::exact_file::Owner;
    use iii_filesystem::GrantMode;
    let g = [9; 32];
    let file = tempfile::tempfile().unwrap();
    let (owner, (ctrl, bytes)) = Owner::new(g, vec![(file, GrantMode::ReadOnly)]).unwrap();
    let mut queued = libc::pollfd {
        fd: ctrl.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one pollfd on a descriptor this test holds.
    assert_eq!(unsafe { libc::poll(&mut queued, 1, 5000) }, 1, "no hello");
    let mut cfg = super::tests::fixture();
    let ports = [(); 3].map(|_| UnixStream::pair().unwrap());
    [cfg.net, cfg.env, cfg.gate] = ports.each_ref().map(|p| p.0.as_raw_fd());
    cfg.exact = Some(grants::ExactFds {
        channels: [ctrl.as_raw_fd(), bytes.as_raw_fd()],
        generation: g,
        read_only: vec![true],
    });
    let (_output, output) = crate::sealed::output::pipe().unwrap();
    cfg.output = output.as_raw_fd();
    confined::validate_ports(&cfg).unwrap();
    drop((ctrl, bytes));
    let _ = owner.drain();
}

/// The workload output lane is the write end of a pipe and nothing else: not
/// its read end, not a socket, not a copy of another lane.
#[test]
fn the_output_lane_is_only_a_write_only_pipe() {
    let mut cfg = super::tests::fixture();
    let ports = [(); 3].map(|_| UnixStream::pair().unwrap());
    [cfg.net, cfg.env, cfg.gate] = ports.each_ref().map(|p| p.0.as_raw_fd());
    let (read, write) = crate::sealed::output::pipe().unwrap();
    cfg.output = write.as_raw_fd();
    confined::validate_ports(&cfg).unwrap();
    for wrong in [read.as_raw_fd(), ports[0].1.as_raw_fd(), cfg.gate] {
        cfg.output = wrong;
        assert!(confined::validate_ports(&cfg).is_err(), "{wrong}");
    }
    let file = tempfile::tempfile().unwrap();
    cfg.output = file.as_raw_fd();
    assert!(confined::validate_ports(&cfg).is_err());
}

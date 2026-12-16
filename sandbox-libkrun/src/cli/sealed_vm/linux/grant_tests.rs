use super::*;
use crate::sealed::{
    boot_plan::FolderSlot,
    handoff,
    mounts::{MountAuthority, PinnedMountSet, ProjectMountRoot},
};
use crate::wire::{SealMount, SealMountKind, SealRun};
use iii_filesystem::{Context, DynFileSystem, FlatRead, ZeroCopyWriter};
use std::io::{Read, Write};
use std::os::unix::{fs::FileExt, net::UnixDatagram};
use std::sync::atomic::{AtomicBool, Ordering};

fn run() -> SealRun {
    serde_json::from_value(
        serde_json::json!({"vm_id":"local", "instance":1,"seal_id":"a".repeat(32)}),
    )
    .unwrap()
}
// Hand the production receiver the same private FRV2 frame as the issuer. This
// tests only the VM side of the seam, not publisher eligibility or kernel setup.
fn receive_view(endpoint: &UnixStream) -> ReceivedGrants {
    receive_views(&[("/notas", endpoint)], None)
}
/// FRV2 with every view, then EFM1 if `exact`, as the boot child gets them.
fn receive_views(
    views: &[(&str, &UnixStream)],
    exact: Option<(
        &[crate::sealed::boot_plan::ExactSlot],
        &handoff::exact::Channels,
    )>,
) -> ReceivedGrants {
    let (tx, rx) = UnixDatagram::pair().unwrap();
    let paths: Vec<String> = views.iter().map(|(p, _)| p.to_string()).collect();
    if !views.is_empty() {
        handoff::filtered::send_endpoints(&tx, &run(), views).unwrap();
    }
    if let Some((slots, channels)) = exact {
        handoff::exact::send(&tx, &run(), slots, channels).unwrap();
    }
    ReceivedGrants::Mediated(handoff::MediatedGrants {
        folders: if views.is_empty() {
            vec![]
        } else {
            handoff::filtered::receive(&rx, &run(), &paths).unwrap()
        },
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

// The real broker protocol, with a single in-memory note as its trusted source.
struct Notes(Arc<AtomicBool>);
impl FlatRead for Notes {
    fn list(&mut self) -> io::Result<Vec<(u64, Vec<u8>)>> {
        unreachable!()
    }
    fn lookup(&mut self, name: &[u8]) -> io::Result<(u64, u64)> {
        if name == b"new" && self.0.load(Ordering::Acquire) {
            Ok((2, 4))
        } else {
            Err(io::ErrorKind::NotFound.into())
        }
    }
    fn size(&mut self, n: u64) -> io::Result<u64> {
        match n {
            1 => Ok(0),
            2 => Ok(4),
            _ => Err(io::ErrorKind::NotFound.into()),
        }
    }
    fn bytes(&mut self, node: u64, offset: u64, count: u32) -> io::Result<Vec<u8>> {
        assert_eq!((node, offset, count), (2, 0, 4));
        Ok(b"note".to_vec())
    }
}
#[derive(Default)]
struct Sink(Vec<u8>);
impl ZeroCopyWriter for Sink {
    fn write_from(&mut self, f: &File, count: usize, offset: u64) -> io::Result<usize> {
        self.0.resize(count, 0);
        f.read_exact_at(&mut self.0, offset)?;
        Ok(count)
    }
}

const CTX: Context = Context {
    uid: 1000,
    gid: 1000,
    pid: 1,
};

/// One folder's lane through the plan: the `folders` device's entry 0 is
/// this endpoint's live view (`FolderSetFs` composes the views; C).
#[test]
fn exact_filtered_slot_reads_new_note_without_backing_directory() {
    let (host, endpoint) = UnixStream::pair().unwrap();
    let revoke = host.try_clone().unwrap();
    let published = Arc::new(AtomicBool::new(false));
    let notes = Notes(published.clone());
    let server = std::thread::spawn(move || iii_filesystem::serve_flat_read(host, notes));
    let plan = GrantPlan::prepare(&folder("/notas"), &[], receive_view(&endpoint)).unwrap();
    drop(endpoint);
    assert!(plan.exact.is_none());
    let [socket] = <[_; 1]>::try_from(plan.keep).unwrap();
    assert_eq!(plan.folders.unwrap().fds, [socket.as_raw_fd()]);
    let [mount] = <[_; 1]>::try_from(plan.specs).unwrap();
    assert_eq!(
        mount,
        MountSpec {
            tag: "folders".into(),
            guest_path: "/notas".into(),
            file: false,
            read_only: true,
            entry: Some(0),
        }
    );
    let fs = iii_filesystem::LiveViewFs::connect(socket.into()).unwrap();
    assert_eq!(
        fs.lookup(CTX, 1, c"new").err().unwrap().raw_os_error(),
        Some(libc::ENOENT)
    );
    published.store(true, Ordering::Release);
    let node = fs.lookup(CTX, 1, c"new").unwrap().inode;
    let (h, _) = fs.open(CTX, node, false, 0).unwrap();
    let mut sink = Sink::default();
    assert_eq!(
        fs.read(CTX, node, h.unwrap(), &mut sink, 4, 0, None, 0)
            .unwrap(),
        4
    );
    assert_eq!(sink.0, b"note");
    revoke.shutdown(Shutdown::Both).unwrap();
    server.join().unwrap().unwrap();
    assert!(
        fs.read(CTX, node, h.unwrap(), &mut sink, 4, 0, None, 0)
            .is_err()
    );
}

#[test]
fn missing_stale_or_unexpected_filtered_grant_fails_closed() {
    let (host, endpoint) = UnixStream::pair().unwrap();
    assert!(GrantPlan::prepare(&[], &[], receive_view(&endpoint)).is_err());
    assert!(GrantPlan::prepare(&folder("/other"), &[], receive_view(&endpoint)).is_err());
    assert!(GrantPlan::prepare(&folder("/notas"), &[], ReceivedGrants::Files(vec![])).is_err());
    // An empty mediated set is no plan's grant.
    let empty = ReceivedGrants::Mediated(handoff::MediatedGrants {
        folders: vec![],
        files: None,
    });
    assert!(GrantPlan::prepare(&[], &[], empty).is_err());
    // A queued stale reply or a closed service is no view, before any folder set.
    std::io::Write::write_all(&mut &host, &[0; 9]).unwrap();
    assert!(grants::folders_export(vec![endpoint]).is_err());
    let (host, endpoint) = UnixStream::pair().unwrap();
    drop(host);
    assert!(grants::folders_export(vec![endpoint]).is_err());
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
            folders: vec![],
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
        cfg.folders = Some(grants::FolderFds { fds: vec![fd] });
        assert!(cfg.validate().is_err());
    }
    let pairs = [(); 4].map(|_| UnixStream::pair().unwrap());
    cfg.net = pairs[0].0.as_raw_fd();
    cfg.gate = pairs[1].0.as_raw_fd();
    cfg.env = pairs[2].0.as_raw_fd();
    cfg.folders = Some(grants::FolderFds {
        fds: vec![pairs[3].0.as_raw_fd()],
    });
    confined::validate_ports(&cfg).unwrap();
    let duplicate = pairs[1].0.try_clone().unwrap();
    let file = tempfile::tempfile().unwrap();
    let (datagram, _other) = UnixDatagram::pair().unwrap();
    for fd in [
        duplicate.as_raw_fd(),
        file.as_raw_fd(),
        datagram.as_raw_fd(),
    ] {
        cfg.folders = Some(grants::FolderFds { fds: vec![fd] });
        assert!(confined::validate_ports(&cfg).is_err());
    }
}

fn exact_slots(n: usize) -> Vec<crate::sealed::boot_plan::ExactSlot> {
    (0..n)
        .map(|i| crate::sealed::boot_plan::ExactSlot {
            guest_path: format!("/data/f{i}"),
            read_only: i % 3 != 0,
        })
        .collect()
}
fn folder_slots(k: usize) -> Vec<FolderSlot> {
    (0..k)
        .map(|j| FolderSlot {
            guest_path: format!("/notas/{j}"),
            read_only: true,
        })
        .collect()
}

/// F2/F8: one `folders` device and one `files` device for any mix; the
/// specs list every folder entry, then every file entry, each in its mode.
#[test]
fn a_mixed_plan_has_one_folders_and_one_files_device_in_order() {
    use crate::sealed::caps::MAX_FOLDERS;
    for (k, n) in [(1, 1), (2, 3), (MAX_FOLDERS, 64)] {
        let folders = folder_slots(k);
        let slots = exact_slots(n);
        let pairs: Vec<_> = (0..k).map(|_| UnixStream::pair().unwrap()).collect();
        let views: Vec<_> = folders
            .iter()
            .zip(&pairs)
            .map(|(f, (_, v))| (f.guest_path.as_str(), v))
            .collect();
        // The owner's ends stay open: a closed lane is no live port.
        let (control, _owner_control) = UnixStream::pair().unwrap();
        let (bytes, _owner_bytes) = UnixStream::pair().unwrap();
        let channels = (control, bytes);
        let plan = GrantPlan::prepare(
            &folders,
            &slots,
            receive_views(&views, Some((&slots, &channels))),
        )
        .unwrap();
        let expected: Vec<MountSpec> = folders
            .iter()
            .enumerate()
            .map(|(j, f)| MountSpec {
                tag: "folders".into(),
                guest_path: f.guest_path.clone(),
                file: false,
                read_only: true,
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
        let folder_fds = &plan.folders.as_ref().unwrap().fds;
        assert_eq!(folder_fds.len(), k);
        let exact = plan.exact.as_ref().unwrap();
        assert_eq!(
            exact.read_only,
            slots.iter().map(|s| s.read_only).collect::<Vec<_>>()
        );
        // Every descriptor the VMM gets is held, once: K views, two lanes.
        let kept: Vec<RawFd> = plan.keep.iter().map(AsRawFd::as_raw_fd).collect();
        assert_eq!(kept.len(), k + 2);
        assert_eq!(&kept[..k], &folder_fds[..]);
        assert_eq!(&kept[k..], &exact.channels);
        // Each view is the endpoint the issuer sent, in folder order.
        for (j, fd) in folder_fds.iter().enumerate() {
            let view = UnixStream::from(plan.keep[j].try_clone().unwrap());
            (&pairs[j].0).write_all(&[j as u8]).unwrap();
            let mut b = [0];
            (&view).read_exact(&mut b).unwrap();
            assert_eq!(b[0], j as u8, "view {j} at fd {fd}");
        }
        // The VMM config takes both devices.
        let mut cfg = super::tests::fixture();
        let ports = [(); 3].map(|_| UnixStream::pair().unwrap());
        [cfg.net, cfg.env, cfg.gate] = ports.each_ref().map(|p| p.0.as_raw_fd());
        // Real descriptors: the fixture's numbers could be any of the above.
        let (lower, workspace) = (tempfile::tempfile().unwrap(), tempfile::tempfile().unwrap());
        (cfg.lower, cfg.workspace) = (lower.as_raw_fd(), Some(workspace.as_raw_fd()));
        (cfg.exact, cfg.folders) = (plan.exact, plan.folders);
        cfg.validate().unwrap();
        confined::validate_ports(&cfg).unwrap();
        assert!(kept.iter().all(|fd| cfg.fds().contains(fd)));
        assert!(serde_json::to_vec(&cfg).unwrap().len() <= CFG_MAX);
    }
}

#[test]
fn a_mixed_grant_that_differs_from_the_plan_fails_closed() {
    let folders = folder_slots(2);
    let slots = exact_slots(2);
    let pairs: Vec<_> = (0..2).map(|_| UnixStream::pair().unwrap()).collect();
    let views: Vec<_> = folders
        .iter()
        .zip(&pairs)
        .map(|(f, (_, v))| (f.guest_path.as_str(), v))
        .collect();
    let channels = (UnixStream::pair().unwrap().0, UnixStream::pair().unwrap().0);
    let both = || receive_views(&views, Some((&slots, &channels)));
    let reversed: Vec<_> = folders.iter().rev().cloned().collect();
    let mut flipped = slots.clone();
    flipped[1].read_only = !flipped[1].read_only;
    for (plan_folders, plan_slots, received) in [
        // Folders in another order, fewer or more, or none at all.
        (&reversed[..], &slots[..], both()),
        (&folders[..1], &slots[..], both()),
        (&[][..], &slots[..], both()),
        (
            &folders[..],
            &slots[..],
            receive_views(&views[..1], Some((&slots, &channels))),
        ),
        // Files the plan does not have, with other modes, or missing.
        (&folders[..], &[][..], both()),
        (&folders[..], &flipped[..], both()),
        (&folders[..], &slots[..], receive_views(&views, None)),
        (&folders[..], &slots[..], ReceivedGrants::Files(vec![])),
    ] {
        assert!(GrantPlan::prepare(plan_folders, plan_slots, received).is_err());
    }
    // Both alone still work.
    assert!(GrantPlan::prepare(&folders, &[], receive_views(&views, None)).is_ok());
    assert!(GrantPlan::prepare(&[], &slots, receive_views(&[], Some((&slots, &channels)))).is_ok());
}

#[test]
fn the_vmm_config_bounds_each_device() {
    use crate::sealed::caps::{MAX_EXACT_FILES, MAX_FOLDERS};
    let exact = |n| {
        Some(grants::ExactFds {
            channels: [20, 21],
            generation: [0; 32],
            read_only: vec![true; n],
        })
    };
    let folders = |k: usize| {
        Some(grants::FolderFds {
            fds: (0..k as RawFd).map(|i| 100 + i).collect(),
        })
    };
    for (e, f, ok) in [
        (exact(1), None, true),
        (None, folders(1), true),
        (exact(MAX_EXACT_FILES), folders(MAX_FOLDERS), true),
        (exact(0), None, false),
        (exact(MAX_EXACT_FILES + 1), None, false),
        (None, folders(0), false),
        (None, folders(MAX_FOLDERS + 1), false),
    ] {
        let mut cfg = super::tests::fixture();
        (cfg.exact, cfg.folders) = (e, f);
        assert_eq!(cfg.validate().is_ok(), ok);
        if ok {
            assert!(serde_json::to_vec(&cfg).unwrap().len() <= CFG_MAX);
        }
    }
    // A folder view cannot alias an exact lane.
    let mut cfg = super::tests::fixture();
    (cfg.exact, cfg.folders) = (exact(1), folders(1));
    cfg.folders.as_mut().unwrap().fds[0] = 20;
    assert!(cfg.validate().is_err());
}

/// Needs C's `FolderSetFs`: the `folders` export serves entry `"{j}"` as
/// folder j's live root. Un-ignore at integration.
#[test]
#[ignore = "integration: FolderSetFs (C)"]
fn the_folders_export_serves_each_view_as_one_entry() {
    let (host, endpoint) = UnixStream::pair().unwrap();
    let published = Arc::new(AtomicBool::new(true));
    let server =
        std::thread::spawn(move || iii_filesystem::serve_flat_read(host, Notes(published)));
    let (tag, fs) = grants::folders_export(vec![endpoint]).unwrap();
    assert_eq!(tag, "folders");
    let root = fs.lookup(CTX, 1, c"0").unwrap().inode;
    assert!(fs.lookup(CTX, 1, c"1").is_err());
    assert!(fs.lookup(CTX, root, c"new").is_ok());
    drop(fs);
    server.join().unwrap().unwrap();
}

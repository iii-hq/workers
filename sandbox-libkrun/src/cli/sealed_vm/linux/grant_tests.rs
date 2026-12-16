use super::*;
use crate::sealed::{
    boot_plan::FolderSlot,
    handoff,
    mounts::{MountAuthority, PinnedMountSet, ProjectMountRoot},
};
use crate::wire::{SealMount, SealMountKind, SealRun};
use iii_filesystem::{Context, FlatRead, ZeroCopyWriter};
use std::os::unix::{fs::FileExt, net::UnixDatagram};
use std::sync::atomic::{AtomicBool, Ordering};

// Hand the production receiver the same private FRV2 frame as the issuer. This
// tests only the VM side of the seam, not publisher eligibility or kernel setup.
fn receive_view(endpoint: &UnixStream) -> ReceivedGrants {
    let run: SealRun = serde_json::from_value(
        serde_json::json!({"vm_id":"local", "instance":1,"seal_id":"a".repeat(32)}),
    )
    .unwrap();
    let (tx, rx) = UnixDatagram::pair().unwrap();
    handoff::filtered::send_endpoints(&tx, &run, &[("/notas", endpoint)]).unwrap();
    ReceivedGrants::Mediated(handoff::MediatedGrants {
        folders: handoff::filtered::receive(&rx, &run, &["/notas".into()]).unwrap(),
        files: None,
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
    assert_eq!(plan.filtered.unwrap().fd, socket.as_raw_fd());
    let [mount] = <[_; 1]>::try_from(plan.specs).unwrap();
    assert!(!mount.file && mount.read_only);
    assert_eq!(mount.guest_path, "/notas");
    let (tag, fs) = grants::filtered_export(socket.into()).unwrap();
    assert_eq!(tag, "grant0");
    assert_eq!(tag, mount.tag);
    const CTX: Context = Context {
        uid: 1000,
        gid: 1000,
        pid: 1,
    };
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
    std::io::Write::write_all(&mut &host, &[0; 9]).unwrap();
    assert!(grants::filtered_export(endpoint).is_err());
    let (host, endpoint) = UnixStream::pair().unwrap();
    drop(host);
    assert!(grants::filtered_export(endpoint).is_err());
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
            (&s.tag, &s.guest_path, s.read_only),
            (
                &format!("grant{i}"),
                &slots[i].guest_path,
                slots[i].read_only
            )
        );
    }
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
        cfg.filtered = Some(FilteredFd { fd });
        assert!(cfg.validate().is_err());
    }
    let pairs = [(); 4].map(|_| UnixStream::pair().unwrap());
    cfg.net = pairs[0].0.as_raw_fd();
    cfg.gate = pairs[1].0.as_raw_fd();
    cfg.env = pairs[2].0.as_raw_fd();
    cfg.filtered = Some(FilteredFd {
        fd: pairs[3].0.as_raw_fd(),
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
        cfg.filtered = Some(FilteredFd { fd });
        assert!(confined::validate_ports(&cfg).is_err());
    }
}

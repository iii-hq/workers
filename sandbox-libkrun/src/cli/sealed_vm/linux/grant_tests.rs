use super::*;
use crate::sealed::{
    handoff,
    mounts::{MountAuthority, PinnedMountSet, ProjectMountRoot},
};
use crate::wire::{SealMount, SealRun};
use iii_filesystem::{Context, FlatRead, ZeroCopyWriter};
use std::os::unix::{fs::FileExt, net::UnixDatagram};
use std::sync::atomic::{AtomicBool, Ordering};

// Hand the production receiver the same private FRV1 frame as the issuer. This
// tests only the VM side of the seam, not publisher eligibility or kernel setup.
fn receive_view(endpoint: &UnixStream) -> ReceivedGrants {
    let run: SealRun = serde_json::from_value(
        serde_json::json!({"vm_id":"local", "instance":1,"seal_id":"a".repeat(32)}),
    )
    .unwrap();
    let (tx, rx) = UnixDatagram::pair().unwrap();
    let mut frame = b"FRV1".to_vec();
    serde_json::to_writer(
        &mut frame,
        &serde_json::json!({"run":run, "guest_path":"/notas"}),
    )
    .unwrap();
    handoff::packet::send(&tx, &frame, &[endpoint.as_raw_fd()]).unwrap();
    ReceivedGrants::Filtered(handoff::filtered::receive(rx, &run, "/notas").unwrap())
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
    let plan = GrantPlan::prepare(Some("/notas"), receive_view(&endpoint)).unwrap();
    drop(endpoint);
    assert!(plan.files.is_empty());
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
    assert!(GrantPlan::prepare(None, receive_view(&endpoint)).is_err());
    assert!(GrantPlan::prepare(Some("/other"), receive_view(&endpoint)).is_err());
    assert!(GrantPlan::prepare(Some("/notas"), ReceivedGrants::Files(vec![])).is_err());
    std::io::Write::write_all(&mut &host, &[0; 9]).unwrap();
    assert!(grants::filtered_export(endpoint).is_err());
    let (host, endpoint) = UnixStream::pair().unwrap();
    drop(host);
    assert!(grants::filtered_export(endpoint).is_err());
}

#[test]
fn ordinary_file_handoff_keeps_tags_modes_and_legacy_config() {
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
    let plan = GrantPlan::prepare(
        None,
        ReceivedGrants::Files(handoff::receive_mounts(rx).unwrap()),
    )
    .unwrap();
    assert!(plan.filtered.is_none());
    assert_eq!(plan.specs.len(), 2);
    for (i, slot) in slots.iter().enumerate() {
        let spec = &plan.specs[i];
        assert!(spec.file);
        assert_eq!(
            (&spec.tag, &spec.guest_path, spec.read_only),
            (&format!("grant{i}"), &slot.guest_path, slot.read_only)
        );
        assert_eq!(plan.files[i], (plan.keep[i].as_raw_fd(), slot.read_only));
    }
    let cfg = super::tests::fixture();
    let wire = serde_json::to_value(&cfg).unwrap();
    assert!(wire.get("filtered").is_none());
    serde_json::from_value::<Config>(wire)
        .unwrap()
        .validate()
        .unwrap();
}

#[test]
fn filtered_config_rejects_mixed_overlapping_or_nonstream_descriptors() {
    let mut cfg = super::tests::fixture();
    cfg.filtered = Some(FilteredFd { fd: 10 });
    assert!(cfg.validate().is_err());
    cfg.files.clear();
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

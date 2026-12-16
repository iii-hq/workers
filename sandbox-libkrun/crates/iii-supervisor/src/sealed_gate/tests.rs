use super::*;
use std::io::Cursor;

const ID: &str = "00000000000040008000000000000001";
const OTHER: &str = "00000000000040008000000000000002";

#[derive(Default)]
struct Duplex {
    incoming: Cursor<Vec<u8>>,
    sent: Vec<u8>,
}
impl Read for Duplex {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        self.incoming.read(b)
    }
}
impl Write for Duplex {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.sent.write(b)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl Duplex {
    fn new(input: Vec<u8>) -> Self {
        Self {
            incoming: Cursor::new(input),
            ..Self::default()
        }
    }
}
fn reply(phase: u8, id: &str) -> Vec<u8> {
    [&[phase][..], id.as_bytes()].concat()
}
fn slot(tag: &str, path: &str, file: bool) -> MountSpec {
    MountSpec {
        tag: tag.into(),
        guest_path: path.into(),
        file,
        read_only: file,
        entry: None,
    }
}

#[test]
fn two_typed_slots_round_trip_and_release_is_one_shot() {
    let slots = [
        slot("slot-1", "/data/dir", false),
        slot("slot-2", "/data/file", true),
    ];
    let receipts = [reply(b'I', ID), reply(b'A', ID)].concat();
    let mut host = Duplex::new(receipts.clone());
    let mut gate = HostGate::install(&mut host, ID, &slots).unwrap();
    gate.release().unwrap();
    assert!(gate.release().is_err());
    drop(gate);
    let mut guest = Duplex::new(host.sent);
    let gate = GuestGate::receive(&mut guest, ID).unwrap();
    assert_eq!(gate.mounts(), slots);
    gate.installed_and_wait().unwrap();
    assert_eq!(guest.sent, receipts);
}

#[test]
fn no_ack_for_absent_wrong_phase_or_other_boot_release() {
    for release in [vec![], reply(b'A', ID), reply(b'R', OTHER)] {
        let mut host = Duplex::new(reply(b'I', ID));
        drop(HostGate::install(&mut host, ID, &[]).unwrap());
        host.sent.extend(release);
        let mut guest = Duplex::new(host.sent);
        assert!(
            GuestGate::receive(&mut guest, ID)
                .unwrap()
                .installed_and_wait()
                .is_err()
        );
        assert_eq!(guest.sent, reply(b'I', ID));
    }
}

#[test]
fn guest_refusal_is_never_a_receipt_and_only_attributed_to_the_matching_boot() {
    use InstallRefusal::*;
    for stage in [Mount, Workspace, Network, Command, Resources] {
        for id in [ID, OTHER] {
            let mut host = Duplex::new(reply(stage as u8, id));
            let e = HostGate::install(&mut host, ID, &[]).err().unwrap();
            assert_eq!(
                e.get_ref().and_then(|e| e.downcast_ref::<InstallRefusal>()),
                (id == ID).then_some(&stage)
            );
            let mut guest = Duplex::new(host.sent);
            GuestGate::receive(&mut guest, ID)
                .unwrap()
                .refuse(stage)
                .unwrap();
            assert_eq!(guest.sent, reply(stage as u8, ID));
        }
    }
}

#[test]
fn host_requires_both_confirmations_and_never_retries() {
    assert!(HostGate::install(Duplex::new(reply(b'A', ID)), ID, &[]).is_err());
    for ack in [vec![], reply(b'I', ID), reply(b'A', OTHER)] {
        let mut gate =
            HostGate::install(Duplex::new([reply(b'I', ID), ack].concat()), ID, &[]).unwrap();
        assert!(gate.release().is_err());
        assert!(gate.release().is_err());
    }
}

#[test]
fn bounded_length_strict_tuple_shape_and_expected_id() {
    for raw in [
        vec![],
        vec![0; 4],
        u32::MAX.to_be_bytes().to_vec(),
        vec![0, 0, 0, 2, b'['],
    ] {
        assert!(GuestGate::receive(Duplex::new(raw), ID).is_err());
    }
    for rows in [
        serde_json::json!([["slot", "/data", 0, true]]),
        serde_json::json!([["slot", "/data", false, true, null, 1]]),
        serde_json::json!([["slot", "/data/../data", false, true]]),
    ] {
        let frame = serde_json::to_vec(&(VERSION, ID, rows)).unwrap();
        let wire = [(frame.len() as u32).to_be_bytes().as_slice(), &frame].concat();
        assert!(GuestGate::receive(Duplex::new(wire), ID).is_err());
    }
    let mut host = Duplex::new(reply(b'I', ID));
    drop(HostGate::install(&mut host, ID, &[]).unwrap());
    assert!(GuestGate::receive(Duplex::new(host.sent), OTHER).is_err());
}

#[test]
fn rejects_duplicate_overlapping_and_excess_slots_before_writing() {
    let one = slot("s0", "/data", false);
    for slots in [
        vec![one.clone(), slot("s0", "/other", true)],
        vec![one.clone(), slot("s1", "/data/file", true)],
        vec![one; MAX_SLOTS + 1],
    ] {
        let mut host = Duplex::default();
        assert!(HostGate::install(&mut host, ID, &slots).is_err());
        assert!(host.sent.is_empty());
    }
}

/// Entry `i`: a folder is read-only, a file here too.
fn entry(tag: &str, path: &str, file: bool, i: u32) -> MountSpec {
    MountSpec {
        entry: Some(i),
        read_only: true,
        ..slot(tag, path, file)
    }
}
/// The widest legal plan: every folder, every exact file and the snapshot,
/// each with a destination near the 4 KiB bound.
fn widest() -> Vec<MountSpec> {
    let long = |kind: &str, i: usize| {
        let mut path = format!("/{kind}{i}");
        while path.len() + 256 < 4096 {
            path.push('/');
            path.push_str(&"d".repeat(255));
        }
        path
    };
    let folders = (0..MAX_FOLDERS).map(|j| entry(FOLDERS_TAG, &long("f", j), false, j as u32));
    let files = (0..MAX_EXACT_FILES).map(|i| entry(FILES_TAG, &long("x", i), true, i as u32));
    folders
        .chain(files)
        .chain([MountSpec::source_snapshot()])
        .collect()
}

#[test]
fn the_widest_plan_round_trips_within_the_plan_bound() {
    let slots = widest();
    assert_eq!(slots.len(), MAX_SLOTS);
    assert_eq!(MAX_SLOTS, 1057);
    let mut host = Duplex::new(reply(b'I', ID));
    drop(HostGate::install(&mut host, ID, &slots).unwrap());
    let n = u32::from_be_bytes(host.sent[..4].try_into().unwrap()) as usize;
    assert!(n > 3 * 1024 * 1024 && n <= MAX_PLAN, "{n}");
    assert_eq!(MAX_PLAN, 8 * 1024 * 1024);
    let gate = GuestGate::receive(Duplex::new(host.sent), ID).unwrap();
    assert_eq!(gate.mounts(), slots);
    // One slot more, or a frame above the bound, is refused before writing.
    let mut more = slots.clone();
    more.push(entry(FILES_TAG, "/one-more", true, MAX_EXACT_FILES as u32));
    let mut host = Duplex::default();
    assert!(HostGate::install(&mut host, ID, &more).is_err());
    assert!(host.sent.is_empty());
    let header = ((MAX_PLAN + 1) as u32).to_be_bytes();
    assert!(GuestGate::receive(Duplex::new(header.to_vec()), ID).is_err());
}

#[test]
fn the_plan_is_version_two_with_an_entry_column() {
    let slots = [
        entry(FOLDERS_TAG, "/notas/0", false, 0),
        entry(FILES_TAG, "/data/a", true, 0),
        MountSpec::source_snapshot(),
    ];
    let mut host = Duplex::new(reply(b'I', ID));
    drop(HostGate::install(&mut host, ID, &slots).unwrap());
    let plan: serde_json::Value = serde_json::from_slice(&host.sent[4..]).unwrap();
    assert_eq!(
        plan,
        serde_json::json!([
            "iii.seal/2",
            ID,
            [
                ["folders", "/notas/0", false, true, 0],
                ["files", "/data/a", true, true, 0],
                ["workspace", "/mnt/host-src", false, true, null],
            ]
        ])
    );
    // A version 1 plan, or a row without its entry, is not this protocol.
    for (version, row) in [
        (
            "iii.seal/1",
            serde_json::json!(["files", "/data/a", true, true, 0]),
        ),
        (
            "iii.seal/2",
            serde_json::json!(["files", "/data/a", true, true]),
        ),
        (
            "iii.seal/2",
            serde_json::json!(["files", "/data/a", true, true, -1]),
        ),
        (
            "iii.seal/2",
            serde_json::json!(["files", "/data/a", true, true, "0"]),
        ),
    ] {
        let frame = serde_json::to_vec(&(version, ID, [row])).unwrap();
        let wire = [(frame.len() as u32).to_be_bytes().as_slice(), &frame].concat();
        assert!(GuestGate::receive(Duplex::new(wire), ID).is_err());
    }
}

#[test]
fn entries_of_one_tag_are_adjacent_and_count_from_zero() {
    let ok = |slots: &[MountSpec]| validate(slots).is_ok();
    let f = |i, path: &str| entry(FILES_TAG, path, true, i);
    let d = |i, path: &str| entry(FOLDERS_TAG, path, false, i);
    assert!(ok(&[d(0, "/n/0"), d(1, "/n/1"), f(0, "/a"), f(1, "/b")]));
    assert!(ok(&[f(0, "/a"), MountSpec::source_snapshot()]));
    assert!(ok(&[MountSpec::source_snapshot(), f(0, "/a")]));
    for slots in [
        // Not from 0, a gap, a repeat or out of order.
        vec![f(1, "/a")],
        vec![f(0, "/a"), f(2, "/b")],
        vec![f(0, "/a"), f(0, "/b")],
        vec![f(1, "/a"), f(0, "/b")],
        // A tag that returns after another one.
        vec![f(0, "/a"), d(0, "/n"), f(1, "/b")],
        // A device mount and an entry of the same tag, or two device mounts.
        vec![slot(FILES_TAG, "/a", true), f(0, "/b")],
        vec![f(0, "/a"), slot(FILES_TAG, "/b", true)],
        vec![
            slot("workspace", "/a", false),
            slot("workspace", "/b", false),
        ],
        // Overlapping destinations, near or far apart in sort order.
        vec![f(0, "/a"), f(1, "/a")],
        vec![d(0, "/a"), d(1, "/a-x"), f(0, "/a/b")],
        vec![d(0, "/a/b"), f(0, "/a-x"), f(1, "/a")],
    ] {
        assert!(!ok(&slots), "{slots:?}");
    }
}

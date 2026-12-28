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
/// A plan on the wire: the header record, then one record per row.
fn wire(version: &str, id: &str, rows: &[serde_json::Value]) -> Vec<u8> {
    let mut out = Vec::new();
    let header = serde_json::to_vec(&(version, id, rows.len() as u32)).unwrap();
    record(&mut out, header, HEADER_MAX).unwrap();
    for row in rows {
        out.extend((serde_json::to_vec(row).unwrap().len() as u32).to_be_bytes());
        out.extend(serde_json::to_vec(row).unwrap());
    }
    out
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
    let row = |r| wire(VERSION, ID, &[r]);
    let header_of = |json: &str| {
        [
            (json.len() as u32).to_be_bytes().as_slice(),
            json.as_bytes(),
        ]
        .concat()
    };
    for raw in [
        vec![],
        vec![0; 4],
        u32::MAX.to_be_bytes().to_vec(),
        vec![0, 0, 0, 2, b'['],
        // A header above its bound, or a row above its bound.
        ((HEADER_MAX + 1) as u32).to_be_bytes().to_vec(),
        [
            header_of(&format!(r#"["{VERSION}","{ID}",1]"#)),
            ((ROW_MAX + 1) as u32).to_be_bytes().to_vec(),
        ]
        .concat(),
        // Fewer rows than the header states, or an empty row record.
        header_of(&format!(r#"["{VERSION}","{ID}",1]"#)),
        [header_of(&format!(r#"["{VERSION}","{ID}",1]"#)), vec![0; 4]].concat(),
        // The row count is a number, the header a 3-tuple.
        header_of(&format!(r#"["{VERSION}","{ID}","1"]"#)),
        header_of(&format!(r#"["{VERSION}","{ID}",-1]"#)),
        header_of(&format!(r#"["{VERSION}","{ID}"]"#)),
        header_of(&format!(r#"["{VERSION}","{ID}",0,0]"#)),
        // Row shapes.
        row(serde_json::json!(["slot", "/data", 0, true, null])),
        row(serde_json::json!(["slot", "/data", false, true, null, 1])),
        row(serde_json::json!([
            "slot",
            "/data/../data",
            false,
            true,
            null
        ])),
    ] {
        assert!(
            GuestGate::receive(Duplex::new(raw.clone()), ID).is_err(),
            "{raw:?}"
        );
    }
    let mut host = Duplex::new(reply(b'I', ID));
    drop(HostGate::install(&mut host, ID, &[]).unwrap());
    assert!(GuestGate::receive(Duplex::new(host.sent), OTHER).is_err());
}

#[test]
fn rejects_duplicate_and_overlapping_slots_before_writing() {
    let one = slot("s0", "/data", false);
    for slots in [
        vec![one.clone(), slot("s0", "/other", true)],
        vec![one.clone(), slot("s1", "/data/file", true)],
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
/// A plan with no fixed cap: 50 000 exact files and 300 folders beside the
/// snapshot. The guest reads it row by row.
#[test]
fn a_plan_of_50k_rows_round_trips() {
    let folders = (0..300).map(|j| entry(FOLDERS_TAG, &format!("/n/{j}"), false, j));
    let files = (0..50_000).map(|i| entry(FILES_TAG, &format!("/f/{i}"), true, i));
    let slots: Vec<_> = folders
        .chain(files)
        .chain([MountSpec::source_snapshot()])
        .collect();
    let mut host = Duplex::new(reply(b'I', ID));
    drop(HostGate::install(&mut host, ID, &slots).unwrap());
    let gate = GuestGate::receive(Duplex::new(host.sent), ID).unwrap();
    assert_eq!(gate.mounts(), slots);
}

/// The widest row: a destination of PATH_MAX - 1 bytes that JSON escapes
/// to about twice its size still fits the derived row bound.
#[test]
fn the_widest_row_fits_its_derived_bound() {
    let mut path = String::new();
    while path.len() + 256 < PATH_MAX {
        path.push('/');
        path.push_str(&"\"".repeat(255));
    }
    path.push('/');
    path.push_str(&"\\".repeat(PATH_MAX - 1 - path.len()));
    assert_eq!(path.len(), PATH_MAX - 1);
    let slots = [entry(FILES_TAG, &path, true, u32::MAX - 1)];
    let row = serde_json::to_vec(&(FILES_TAG, &path, true, true, Some(u32::MAX))).unwrap();
    assert!(
        row.len() > 2 * (PATH_MAX - 1) && row.len() <= ROW_MAX,
        "{}",
        row.len()
    );
    // Entry u32::MAX - 1 is out of order here; the bound is what this tests.
    assert!(validate(&slots).is_err());
    let rows = [serde_json::json!([FILES_TAG, path, true, true, 0])];
    let gate = GuestGate::receive(Duplex::new(wire(VERSION, ID, &rows)), ID).unwrap();
    assert_eq!(gate.mounts()[0].guest_path, path);
    // One destination byte more is refused by the host before writing.
    let mut host = Duplex::default();
    let longer = entry(FILES_TAG, &format!("{path}x"), true, 0);
    assert!(HostGate::install(&mut host, ID, &[longer]).is_err());
    assert!(host.sent.is_empty());
}

#[test]
fn the_plan_is_version_three_a_header_then_one_record_per_row() {
    let slots = [
        entry(FOLDERS_TAG, "/notas/0", false, 0),
        entry(FILES_TAG, "/data/a", true, 0),
        MountSpec::source_snapshot(),
    ];
    let mut host = Duplex::new(reply(b'I', ID));
    drop(HostGate::install(&mut host, ID, &slots).unwrap());
    let rows = [
        serde_json::json!(["folders", "/notas/0", false, true, 0]),
        serde_json::json!(["files", "/data/a", true, true, 0]),
        serde_json::json!(["workspace", "/mnt/host-src", false, true, null]),
    ];
    assert_eq!(host.sent, wire("iii.seal/3", ID, &rows));
    // An older version, or a row without its entry, is not this protocol.
    for (version, row) in [
        (
            "iii.seal/2",
            serde_json::json!(["files", "/data/a", true, true, 0]),
        ),
        (
            "iii.seal/3",
            serde_json::json!(["files", "/data/a", true, true]),
        ),
        (
            "iii.seal/3",
            serde_json::json!(["files", "/data/a", true, true, -1]),
        ),
        (
            "iii.seal/3",
            serde_json::json!(["files", "/data/a", true, true, "0"]),
        ),
    ] {
        let plan = wire(version, ID, &[row]);
        assert!(GuestGate::receive(Duplex::new(plan), ID).is_err());
    }
    // The same plan as one JSON frame (version 2) is refused.
    let frame = serde_json::to_vec(&("iii.seal/2", ID, &rows)).unwrap();
    let old = [(frame.len() as u32).to_be_bytes().as_slice(), &frame].concat();
    assert!(GuestGate::receive(Duplex::new(old), ID).is_err());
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

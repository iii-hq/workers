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
        serde_json::json!([["slot", "/data", false, true, 1]]),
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

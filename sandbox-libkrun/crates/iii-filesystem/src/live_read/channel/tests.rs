use super::*;
use std::{
    fs::{self, File},
    thread,
};

struct Owner([File; 1]);
impl NamespaceAuthority for Owner {
    fn enter(&self, _: &File) -> io::Result<impl AsRef<[File]> + '_> {
        Ok(&self.0)
    }
}
fn fixture() -> (tempfile::TempDir, Service<Owner>, Client) {
    let tmp = tempfile::tempdir().unwrap();
    let notes = tmp.path().join("notas");
    fs::create_dir(&notes).unwrap();
    let owner = Owner([File::create(tmp.path().join("state")).unwrap()]);
    let (s, c) = pair(DirectReader::new(File::open(notes).unwrap(), owner).unwrap()).unwrap();
    (tmp, s, c)
}
#[test]
fn list_wire_has_only_synthetic_id_and_name() {
    let (tmp, s, c) = fixture();
    fs::write(tmp.path().join("notas/jan"), b"January").unwrap();
    let server = thread::spawn(move || s.serve());
    let mut frame = Frame::new(&c.0);
    frame.write_all(&[LIST]).unwrap();
    assert_eq!(
        &frame.field::<15>().unwrap(),
        b"\0\0\x01\0\0\0\0\0\0\0\x02\x03jan"
    );
    drop(c);
    server.join().unwrap().unwrap();
}
#[test]
fn incomplete_request_closes_without_a_reply() {
    let (_tmp, s, c) = fixture();
    let server = thread::spawn(move || s.serve());
    let mut frame = Frame::new(&c.0);
    frame.write_all(&[LOOKUP, 3, b'a']).unwrap();
    c.0.shutdown(Shutdown::Write).unwrap();
    assert_eq!(frame.read(&mut [0]).unwrap(), 0);
    assert_eq!(
        server.join().unwrap().unwrap_err().kind(),
        ErrorKind::UnexpectedEof
    );
}
#[test]
fn idle_and_many_completed_requests_do_not_retire_grant() {
    let (_tmp, s, mut c) = fixture();
    let server = thread::spawn(move || s.serve());
    for _ in 0..300 {
        assert_eq!(c.size(1).unwrap(), 0);
    }
    thread::sleep(DEADLINE + Duration::from_millis(500));
    assert_eq!(c.size(1).unwrap(), 0);
    drop(c);
    server.join().unwrap().unwrap();
}

#[test]
fn flat_read_result_limits() {
    struct Mock(usize);
    impl FlatRead for Mock {
        fn list(&mut self) -> io::Result<Vec<(u64, Vec<u8>)>> {
            self.0 += 1;
            Ok(match self.0 {
                1 => vec![],
                2 => vec![(2, vec![1; 255]); MAX_ENTRIES],
                3 => vec![(2, vec![1]); MAX_ENTRIES + 1],
                4 => vec![(2, vec![1]), (3, vec![])],
                _ => vec![(2, vec![1]), (3, vec![1; 256])],
            })
        }
        fn lookup(&mut self, _: &[u8]) -> io::Result<(u64, u64)> {
            unreachable!()
        }
        fn size(&mut self, _: u64) -> io::Result<u64> {
            Ok(42)
        }
        fn bytes(&mut self, node: u64, _: u64, _: u32) -> io::Result<Vec<u8>> {
            Ok(vec![0; node as usize])
        }
    }
    let (s, c) = UnixStream::pair().unwrap();
    let server = thread::spawn(move || serve_flat_read(s, Mock(0)));
    let mut c = Client(c);
    assert!(c.entries().unwrap().is_empty());
    let entries = c.entries().unwrap();
    assert_eq!(entries.len(), MAX_ENTRIES);
    assert_eq!(entries.last().unwrap().1.len(), 255);
    for _ in 0..3 {
        assert_eq!(c.entries().unwrap_err().kind(), ErrorKind::Other);
    }
    assert!(c.bytes(0, 0, 0).unwrap().is_empty());
    assert_eq!(
        c.bytes(MAX_BYTES as u64, 0, MAX_BYTES as u32)
            .unwrap()
            .len(),
        MAX_BYTES
    );
    for (len, count) in [(2, 1), (MAX_BYTES + 1, MAX_BYTES + 1)] {
        assert_eq!(
            c.bytes(len as u64, 0, count as u32).unwrap_err().kind(),
            ErrorKind::Other
        );
    }
    assert_eq!(c.size(2).unwrap(), 42);
    drop(c);
    server.join().unwrap().unwrap();
}

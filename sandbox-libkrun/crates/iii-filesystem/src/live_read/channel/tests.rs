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

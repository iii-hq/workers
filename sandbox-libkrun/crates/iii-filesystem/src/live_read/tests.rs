use super::*;
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

// Single-threaded, private fixture. Only the test changes its contents,
// strictly between calls. This is not an authority for a real host tree.
struct FixtureOwner {
    root: Identity,
    pins: Vec<File>,
    available: bool,
}

impl NamespaceAuthority for FixtureOwner {
    fn enter(&self, root: &File) -> io::Result<impl AsRef<[File]> + '_> {
        if !self.available || id(&root.metadata()?) != self.root {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(self.pins.as_slice())
    }
}

struct Fixture {
    tmp: TempDir,
    notes: PathBuf,
    reader: DirectReader<FixtureOwner>,
}

impl Fixture {
    fn new(initial: impl FnOnce(&Path)) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let notes = tmp.path().join("notas");
        fs::create_dir(&notes).unwrap();
        initial(&notes);
        let reserved = tmp.path().join("reserved");
        fs::write(&reserved, b"private").unwrap();
        let root = File::open(&notes).unwrap();
        let owner = FixtureOwner {
            root: id(&root.metadata().unwrap()),
            pins: vec![File::open(reserved).unwrap()],
            available: true,
        };
        Self {
            tmp,
            notes,
            reader: DirectReader::new(root, owner).unwrap(),
        }
    }
}

#[test]
fn retiring_a_grant_denies_current_and_future_names_on_the_same_connection() {
    use super::revoke::Revocable;
    let f = Fixture::new(|notes| fs::write(notes.join("jan.csv"), b"January").unwrap());
    let DirectReader { root, authority } = f.reader;
    let (authority, revoke) = Revocable::new(authority);
    let (service, mut peer) = channel::pair(DirectReader::new(root, authority).unwrap()).unwrap();
    let server = std::thread::spawn(move || service.serve());
    assert_eq!(peer.read(b"jan.csv").unwrap(), b"January");
    fs::write(f.notes.join("feb.csv"), b"February").unwrap();
    assert_eq!(peer.read(b"feb.csv").unwrap(), b"February");
    revoke.revoke();
    fs::rename(&f.notes, f.tmp.path().join("retired")).unwrap();
    assert_eq!(
        peer.read(b"jan.csv").unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(
        peer.list().unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    revoke.revoke(); // idempotent, never revives the original connection
    drop(peer);
    server.join().unwrap().unwrap();
}

#[test]
fn same_grant_reads_initial_new_edited_and_replaced_children() {
    let f = Fixture::new(|notes| fs::write(notes.join("jan.csv"), b"January").unwrap());
    assert_eq!(f.reader.list().unwrap(), [b"jan.csv"]);
    assert_eq!(f.reader.read(b"jan.csv").unwrap(), b"January");
    fs::write(f.notes.join("feb.csv"), b"February").unwrap();
    assert_eq!(f.reader.list().unwrap(), [b"feb.csv", b"jan.csv"]);
    assert_eq!(f.reader.read(b"feb.csv").unwrap(), b"February");
    fs::write(f.notes.join("jan.csv"), b"edit").unwrap();
    assert_eq!(f.reader.read(b"jan.csv").unwrap(), b"edit");
    let replacement = f.tmp.path().join("replacement");
    fs::write(&replacement, b"replacement").unwrap();
    fs::rename(replacement, f.notes.join("jan.csv")).unwrap();
    assert_eq!(f.reader.read(b"jan.csv").unwrap(), b"replacement");
}

#[test]
fn filters_late_reserved_name_identity_and_subdirectory() {
    let f = Fixture::new(|_| {});
    fs::write(f.notes.join("ordinary"), b"visible").unwrap();
    fs::write(f.notes.join(".IiI"), b"reserved name").unwrap();
    fs::rename(f.tmp.path().join("reserved"), f.notes.join("record")).unwrap();
    fs::create_dir(f.notes.join("folder")).unwrap();
    assert_eq!(f.reader.list().unwrap(), [b"ordinary"]);
    for name in [b".IiI".as_slice(), b"record", b"folder", b"missing"] {
        assert_eq!(
            f.reader.read(name).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
    }
}

#[test]
fn both_operations_refuse_without_current_authority_or_reserved_inputs() {
    let mut f = Fixture::new(|notes| fs::write(notes.join("entry"), b"data").unwrap());
    assert!(f.reader.read(b"entry").is_ok());
    let refused = |reader: &DirectReader<FixtureOwner>| {
        assert_eq!(
            reader.list().unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
        assert_eq!(
            reader.read(b"entry").unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
    };
    f.reader.authority.available = false;
    refused(&f.reader);
    f.reader.authority.available = true;
    f.reader.authority.pins.clear();
    refused(&f.reader);
    f.reader.authority.pins.push(File::open(&f.notes).unwrap());
    refused(&f.reader);
}

#[test]
fn over_budget_operations_do_not_return_partial_results() {
    let f = Fixture::new(|_| {});
    let large = File::create(f.notes.join("large")).unwrap();
    large.set_len(MAX_BYTES as u64 + 1).unwrap();
    assert_eq!(
        f.reader.read(b"large").unwrap_err().kind(),
        io::ErrorKind::FileTooLarge
    );
    for i in 0..MAX_ENTRIES {
        File::create(f.notes.join(i.to_string())).unwrap();
    }
    assert_eq!(
        f.reader.list().unwrap_err().kind(),
        io::ErrorKind::FileTooLarge
    );
}

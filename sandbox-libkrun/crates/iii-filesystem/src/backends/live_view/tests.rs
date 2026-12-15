use super::*;
use crate::live_read::{NamespaceAuthority, prepare};
use std::{
    fs,
    os::unix::fs::FileExt,
    sync::{Arc, Barrier},
    thread,
};

struct Owner([File; 1]);
impl NamespaceAuthority for Owner {
    fn enter(&self, _: &File) -> io::Result<impl AsRef<[File]> + '_> {
        Ok(&self.0)
    }
}
const CTX: Context = Context {
    uid: 1000,
    gid: 1000,
    pid: 1,
};
#[derive(Default)]
struct Sink(Vec<u8>);
impl ZeroCopyWriter for Sink {
    fn write_from(&mut self, f: &File, count: usize, offset: u64) -> io::Result<usize> {
        self.0.resize(count, 0);
        f.read_exact_at(&mut self.0, offset)?;
        Ok(count)
    }
}
impl ZeroCopyReader for Sink {
    fn read_to(&mut self, _: &File, _: usize, _: u64) -> io::Result<usize> {
        panic!("write must not consume input")
    }
}
fn read(fs: &dyn DynFileSystem, node: u64, h: u64, offset: u64, size: u32) -> io::Result<Vec<u8>> {
    let mut sink = Sink::default();
    let n = fs.read(CTX, node, h, &mut sink, size, offset, None, 0)?;
    assert_eq!(n, sink.0.len());
    Ok(sink.0)
}
fn open(fs: &dyn DynFileSystem, node: u64) -> u64 {
    let (h, opts) = fs.open(CTX, node, false, LARGEFILE).unwrap();
    assert_eq!(opts, OpenOptions::DIRECT_IO);
    h.unwrap()
}
fn list(fs: &dyn DynFileSystem, h: u64, cookie: u64) -> io::Result<Vec<(u64, Vec<u8>)>> {
    let mut entries = Vec::new();
    fs.readdir_for_each(CTX, ROOT, h, 4096, cookie, &mut |e| {
        assert_eq!(e.type_, u32::from(libc::DT_REG));
        assert_eq!(e.ino, e.offset);
        entries.push((e.ino, e.name.to_vec()));
        Ok(32)
    })?;
    Ok(entries)
}

#[test]
fn ordinary_callbacks_on_one_grant_see_edits_but_never_follow_a_replacement() {
    let tmp = tempfile::tempdir().unwrap();
    let notes = tmp.path().join("notas");
    fs::create_dir(&notes).unwrap();
    let jan = notes.join("jan");
    fs::write(&jan, b"January").unwrap();
    fs::write(notes.join(".IiI"), b"hidden").unwrap();
    let reserved = tmp.path().join("state");
    let owner = Owner([File::create(&reserved).unwrap()]);
    let (control, endpoint) = prepare(File::open(&notes).unwrap(), owner).unwrap();
    let view = LiveViewFs::from_endpoint(endpoint);
    let fs: &dyn DynFileSystem = &view;
    assert!(fs.init(crate::FsOptions::all()).unwrap().is_empty());
    let (root, ttl) = fs.getattr(CTX, ROOT, None).unwrap();
    assert_eq!(root.st_mode, libc::S_IFDIR | 0o555);
    assert_eq!(ttl, ZERO);
    let (dir, opts) = fs.opendir(CTX, ROOT, libc::O_DIRECTORY as u32).unwrap();
    let dir = dir.unwrap();
    assert!(opts.is_empty());
    let entry = fs.lookup(CTX, ROOT, c"jan").unwrap();
    let j = entry.inode;
    assert_eq!((entry.attr_timeout, entry.entry_timeout), (ZERO, ZERO));
    assert_eq!(entry.attr.st_mode, libc::S_IFREG | 0o444);
    assert_eq!(list(fs, dir, 0).unwrap(), [(j, b"jan".to_vec())]);
    let jh = open(fs, j);
    assert_eq!(read(fs, j, jh, 0, 100).unwrap(), b"January");
    let gate = Arc::new(Barrier::new(2));
    let creator = thread::spawn({
        let gate = gate.clone();
        let feb = notes.join("feb");
        move || {
            gate.wait();
            fs::write(feb, b"February").unwrap();
        }
    });
    assert_eq!(
        fs.lookup(CTX, ROOT, c"feb").err().unwrap().raw_os_error(),
        Some(libc::ENOENT)
    );
    gate.wait();
    creator.join().unwrap();
    let f = fs.lookup(CTX, ROOT, c"feb").unwrap().inode;
    let fh = open(fs, f);
    assert_eq!(list(fs, dir, j).unwrap(), [(f, b"feb".to_vec())]);
    assert_eq!(read(fs, f, fh, 0, 100).unwrap(), b"February");
    assert!(read(fs, j, fh, 0, 100).is_err());
    assert!(fs.open(CTX, j, false, libc::O_WRONLY as u32).is_err());
    assert!(fs.open(CTX, j, false, libc::O_TRUNC as u32).is_err());
    assert_eq!(
        fs.write(
            CTX,
            j,
            jh,
            &mut Sink::default(),
            1,
            0,
            None,
            false,
            false,
            0
        )
        .unwrap_err()
        .raw_os_error(),
        Some(libc::EROFS)
    );
    assert!(fs.unlink(CTX, ROOT, c"jan").is_err());
    assert!(fs.setupmapping(CTX, j, jh, 0, 1, 0, 0, 0, 0).is_err());
    assert_eq!(fs::read(&jan).unwrap(), b"January");
    fs::write(&jan, b"edited").unwrap();
    assert_eq!(fs.getattr(CTX, j, Some(jh)).unwrap().0.st_size, 6);
    assert_eq!(read(fs, j, jh, 1, 3).unwrap(), b"dit");
    assert!(read(fs, j, jh, u64::MAX, 8).unwrap().is_empty());
    let replacement = tmp.path().join("new");
    fs::write(&replacement, b"replacement").unwrap();
    fs::rename(replacement, &jan).unwrap();
    assert!(read(fs, j, jh, 0, 50).is_err());
    assert!(fs.getattr(CTX, j, None).is_err());
    assert!(fs.open(CTX, j, false, 0).is_err());
    let new = fs.lookup(CTX, ROOT, c"jan").unwrap().inode;
    assert_ne!(new, j);
    let fresh = open(fs, new);
    assert_eq!(read(fs, new, fresh, 0, 99).unwrap(), b"replacement");
    fs::rename(reserved, &jan).unwrap();
    assert!(read(fs, new, fresh, 0, 99).is_err());
    assert!(fs.lookup(CTX, ROOT, c"jan").is_err());
    assert_eq!(list(fs, dir, 0).unwrap(), [(f, b"feb".to_vec())]);
    fs.forget(CTX, j, 1);
    fs.release(CTX, j, 0, jh, false, false, None).unwrap();
    assert!(fs.release(CTX, j, 0, jh, false, false, None).is_err());
    fs.forget(CTX, f, 1);
    assert_eq!(read(fs, f, fh, 0, 8).unwrap(), b"February");
    control.shutdown().unwrap();
    assert!(read(fs, f, fh, 0, 8).is_err());
    assert!(list(fs, dir, 0).is_err());
    assert!(fs.getattr(CTX, ROOT, None).is_err());
    fs.release(CTX, f, 0, fh, false, false, None).unwrap();
    fs.release(CTX, new, 0, fresh, false, false, None).unwrap();
    fs.forget(CTX, new, 1);
    fs.releasedir(CTX, ROOT, 0, dir).unwrap();
}

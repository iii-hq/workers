use super::*;
use crate::{FlatRead, serve_flat_read};
use std::{fs::File, os::unix::fs::FileExt, os::unix::net::UnixStream, thread};

const CTX: Context = Context {
    uid: 1000,
    gid: 1000,
    pid: 1,
};
const RO: u32 = 0;

/// One issuer's flat namespace: `(node, name, bytes)`.
struct Notes(Vec<(u64, &'static [u8], &'static [u8])>);
impl FlatRead for Notes {
    fn list(&mut self) -> io::Result<Vec<(u64, Vec<u8>)>> {
        Ok(self
            .0
            .iter()
            .map(|(n, name, _)| (*n, name.to_vec()))
            .collect())
    }
    fn lookup(&mut self, name: &[u8]) -> io::Result<(u64, u64)> {
        let (n, _, b) = self
            .0
            .iter()
            .find(|e| e.1 == name)
            .ok_or(io::ErrorKind::NotFound)?;
        Ok((*n, b.len() as u64))
    }
    fn size(&mut self, node: u64) -> io::Result<u64> {
        if node == 1 {
            return Ok(0);
        }
        let (_, _, b) = self
            .0
            .iter()
            .find(|e| e.0 == node)
            .ok_or(io::ErrorKind::NotFound)?;
        Ok(b.len() as u64)
    }
    fn bytes(&mut self, node: u64, offset: u64, count: u32) -> io::Result<Vec<u8>> {
        let (_, _, b) = self
            .0
            .iter()
            .find(|e| e.0 == node)
            .ok_or(io::ErrorKind::NotFound)?;
        let start = (offset as usize).min(b.len());
        Ok(b[start..][..(count as usize).min(b.len() - start)].to_vec())
    }
}

/// K connected folders, each served by its own issuer thread.
fn set(folders: Vec<Notes>) -> FolderSetFs {
    let views = folders
        .into_iter()
        .map(|notes| {
            let (host, peer) = UnixStream::pair().unwrap();
            thread::spawn(move || serve_flat_read(host, notes));
            LiveViewFs::connect(peer).unwrap()
        })
        .collect();
    FolderSetFs::new(views).unwrap()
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
impl ZeroCopyReader for Sink {
    fn read_to(&mut self, _: &File, _: usize, _: u64) -> io::Result<usize> {
        panic!("a read-only set must not consume input")
    }
}
fn errno(r: io::Result<impl Sized>) -> i32 {
    r.err().and_then(|e| e.raw_os_error()).expect("an errno")
}
fn outer(j: u64, inner: u64) -> u64 {
    ((j + 1) << 48) | inner
}
fn read(fs: &FolderSetFs, node: u64, h: u64) -> io::Result<Vec<u8>> {
    let mut sink = Sink::default();
    fs.read(CTX, node, h, &mut sink, 4096, 0, None, 0)?;
    Ok(sink.0)
}
fn list(fs: &FolderSetFs, dir: u64, h: u64) -> io::Result<Vec<(u64, Vec<u8>)>> {
    let mut entries = Vec::new();
    fs.readdir_for_each(CTX, dir, h, 4096, 0, &mut |e| {
        entries.push((e.ino, e.name.to_vec()));
        Ok(32)
    })?;
    Ok(entries)
}

#[test]
fn entries_are_folder_roots_with_packed_inodes_and_handles() {
    let fs = set(vec![
        Notes(vec![(2, b"jan", b"January")]),
        Notes(vec![(2, b"feb", b"February")]),
        Notes(vec![]),
    ]);
    let (root, ttl) = fs.getattr(CTX, ROOT, None).unwrap();
    assert_eq!(
        (root.st_ino, root.st_mode, ttl),
        (ROOT, libc::S_IFDIR | 0o555, ZERO)
    );
    for j in 0..3u64 {
        let e = fs
            .lookup(CTX, ROOT, &CString::new(j.to_string()).unwrap())
            .unwrap();
        assert_eq!(e.inode, outer(j, 1));
        assert_eq!(e.attr.st_ino, e.inode);
        assert_eq!(e.attr.st_mode, libc::S_IFDIR | 0o555);
        assert_eq!((e.attr_timeout, e.entry_timeout), (ZERO, ZERO));
        assert_eq!(fs.getattr(CTX, e.inode, None).unwrap().0.st_ino, e.inode);
    }
    // Only the canonical decimal names of the K entries.
    for name in [
        c"3",
        c"00",
        c"01",
        c"+1",
        c"-0",
        c" 1",
        c"x",
        c"",
        c"18446744073709551616",
    ] {
        assert_eq!(errno(fs.lookup(CTX, ROOT, name)), libc::ENOENT, "{name:?}");
    }
    let jan = fs.lookup(CTX, outer(0, 1), c"jan").unwrap();
    assert_eq!((jan.inode, jan.attr.st_ino), (outer(0, 2), outer(0, 2)));
    assert_eq!(jan.attr.st_mode, libc::S_IFREG | 0o444);
    let feb = fs.lookup(CTX, outer(1, 1), c"feb").unwrap();
    assert_eq!(feb.inode, outer(1, 2));
    let (h, opts) = fs.open(CTX, jan.inode, false, RO).unwrap();
    let h = h.unwrap();
    assert_eq!(h >> INNER_BITS, 1);
    assert_eq!(opts, OpenOptions::DIRECT_IO);
    assert_eq!(read(&fs, jan.inode, h).unwrap(), b"January");
    assert_eq!(fs.getattr(CTX, jan.inode, Some(h)).unwrap().0.st_size, 7);
    let (g, _) = fs.open(CTX, feb.inode, false, RO).unwrap();
    assert_eq!(read(&fs, feb.inode, g.unwrap()).unwrap(), b"February");
    fs.release(CTX, jan.inode, 0, h, false, false, None)
        .unwrap();
    assert_eq!(errno(read(&fs, jan.inode, h)), libc::EBADF);
    // A folder's listing carries the same packed inodes as its lookups.
    let (d, _) = fs
        .opendir(CTX, outer(1, 1), libc::O_DIRECTORY as u32)
        .unwrap();
    let d = d.unwrap();
    assert_eq!(d >> INNER_BITS, 2);
    assert_eq!(
        list(&fs, outer(1, 1), d).unwrap(),
        [(outer(1, 2), b"feb".to_vec())]
    );
    fs.releasedir(CTX, outer(1, 1), 0, d).unwrap();
    fs.forget(CTX, feb.inode, 1);
    fs.forget(CTX, ROOT, 1);
}

#[test]
fn folder_j_never_sees_folder_k() {
    let fs = set(vec![
        Notes(vec![(2, b"jan", b"January")]),
        Notes(vec![(2, b"feb", b"February"), (3, b"mar", b"March")]),
    ]);
    // Names, listings, inodes and handles of one folder are not the other's.
    assert_eq!(errno(fs.lookup(CTX, outer(0, 1), c"feb")), libc::ENOENT);
    assert_eq!(errno(fs.lookup(CTX, outer(1, 1), c"jan")), libc::ENOENT);
    let (d, _) = fs
        .opendir(CTX, outer(0, 1), libc::O_DIRECTORY as u32)
        .unwrap();
    let d = d.unwrap();
    assert_eq!(
        list(&fs, outer(0, 1), d).unwrap(),
        [(outer(0, 2), b"jan".to_vec())]
    );
    assert_eq!(errno(list(&fs, outer(1, 1), d)), libc::EBADF);
    let jan = fs.lookup(CTX, outer(0, 1), c"jan").unwrap().inode;
    let mar = fs.lookup(CTX, outer(1, 1), c"mar").unwrap().inode;
    let (h, _) = fs.open(CTX, jan, false, RO).unwrap();
    let h = h.unwrap();
    // The same inner handle and node numbers, other folder: refused.
    assert_eq!(errno(read(&fs, outer(1, 2), h)), libc::EBADF);
    assert_eq!(errno(fs.getattr(CTX, outer(1, 2), Some(h))), libc::EBADF);
    assert_eq!(
        errno(fs.release(CTX, mar, 0, h, false, false, None)),
        libc::EBADF
    );
    // Inner node 3 exists only in folder 1; folder 0 has no such node.
    assert_eq!(errno(fs.getattr(CTX, outer(0, 3), None)), libc::ENOENT);
    // No folder index outside 0..K, and none of index 0 (the root's space).
    for bad in [outer(2, 1), outer(31, 1), 0, 2, 1 << 63] {
        assert_eq!(errno(fs.getattr(CTX, bad, None)), libc::ENOENT, "{bad:#x}");
        assert_eq!(errno(fs.lookup(CTX, bad, c"jan")), libc::ENOENT, "{bad:#x}");
    }
}

#[test]
fn an_inner_node_at_or_above_2_pow_48_is_eio_never_a_wrapped_id() {
    let big = 1u64 << INNER_BITS;
    let fs = set(vec![
        Notes(vec![(2, b"ok", b"x")]),
        Notes(vec![(big, b"big", b"y"), (big - 1, b"edge", b"z")]),
    ]);
    assert_eq!(errno(fs.lookup(CTX, outer(1, 1), c"big")), libc::EIO);
    let (d, _) = fs
        .opendir(CTX, outer(1, 1), libc::O_DIRECTORY as u32)
        .unwrap();
    assert_eq!(errno(list(&fs, outer(1, 1), d.unwrap())), libc::EIO);
    // The largest inner value still packs, into folder 1 only.
    let edge = fs.lookup(CTX, outer(1, 1), c"edge").unwrap();
    assert_eq!(edge.inode, outer(1, big - 1));
    assert_eq!(edge.inode >> INNER_BITS, 2);
    assert!(pack(31, big).is_err());
    assert_eq!(pack(31, big - 1).unwrap(), (32 << 48) | (big - 1));
}

#[test]
fn the_root_is_lookup_only_and_the_set_is_read_only() {
    let fs = set(vec![Notes(vec![(2, b"jan", b"January")])]);
    assert_eq!(
        errno(fs.opendir(CTX, ROOT, libc::O_DIRECTORY as u32)),
        libc::EACCES
    );
    assert_eq!(errno(fs.open(CTX, ROOT, false, RO)), libc::EISDIR);
    assert_eq!(errno(list(&fs, ROOT, 1)), libc::EBADF);
    assert_eq!(errno(fs.releasedir(CTX, ROOT, 0, 1)), libc::EBADF);
    fs.access(CTX, ROOT, (libc::R_OK | libc::X_OK) as u32)
        .unwrap();
    assert_eq!(errno(fs.access(CTX, ROOT, libc::W_OK as u32)), libc::EROFS);
    let dir = outer(0, 1);
    let jan = fs.lookup(CTX, dir, c"jan").unwrap().inode;
    assert_eq!(errno(fs.access(CTX, jan, libc::W_OK as u32)), libc::EROFS);
    for parent in [ROOT, dir] {
        let ext = Extensions::default();
        assert_eq!(
            errno(fs.create(CTX, parent, c"n", 0o644, false, 0, 0, ext)),
            libc::EROFS
        );
        assert_eq!(
            errno(fs.mkdir(CTX, parent, c"d", 0o755, 0, Extensions::default())),
            libc::EROFS
        );
        assert_eq!(
            errno(fs.mknod(CTX, parent, c"n", 0o644, 0, 0, Extensions::default())),
            libc::EROFS
        );
        assert_eq!(errno(fs.unlink(CTX, parent, c"0")), libc::EROFS);
        assert_eq!(errno(fs.rmdir(CTX, parent, c"0")), libc::EROFS);
        assert_eq!(
            errno(fs.rename(CTX, parent, c"0", parent, c"1", 0)),
            libc::EROFS
        );
        assert_eq!(
            errno(fs.symlink(CTX, c"t", parent, c"l", Extensions::default())),
            libc::EROFS
        );
        assert_eq!(errno(fs.link(CTX, jan, parent, c"l")), libc::EROFS);
    }
    let (h, _) = fs.open(CTX, jan, false, RO).unwrap();
    let h = h.unwrap();
    let mut input = Sink::default();
    assert_eq!(
        errno(fs.write(CTX, jan, h, &mut input, 1, 0, None, false, false, 0)),
        libc::EROFS
    );
    // SAFETY: stat64 consists of integer fields.
    let attr: stat64 = unsafe { std::mem::zeroed() };
    assert_eq!(
        errno(fs.setattr(CTX, jan, attr, Some(h), SetattrValid::SIZE)),
        libc::EROFS
    );
    assert_eq!(errno(fs.fallocate(CTX, jan, h, 0, 0, 1)), libc::EROFS);
    assert_eq!(
        errno(fs.setxattr(CTX, jan, c"user.a", b"v", 0)),
        libc::EROFS
    );
    assert_eq!(errno(fs.removexattr(CTX, jan, c"user.a")), libc::EROFS);
    assert_eq!(fs.statfs(CTX, ROOT).unwrap().f_namemax, 255);
}

#[test]
fn one_to_thirty_two_folders() {
    let view = || LiveViewFs::from_endpoint(UnixStream::pair().unwrap().0);
    assert!(FolderSetFs::<LiveViewFs>::new(vec![]).is_err());
    assert!(FolderSetFs::new((0..MAX_FOLDERS + 1).map(|_| view()).collect()).is_err());
    let fs = FolderSetFs::new((0..MAX_FOLDERS).map(|_| view()).collect()).unwrap();
    assert_eq!(fs.folders.len(), MAX_FOLDERS);
}

/// Another backend: a tree with a directory `d` (2), its file `f` (3) and a
/// link `l` (4). Handles name the node they open.
struct Tree;
impl Tree {
    fn attr(node: u64) -> stat64 {
        // SAFETY: stat64 consists of integer fields.
        let mut a: stat64 = unsafe { std::mem::zeroed() };
        a.st_ino = node;
        a.st_mode = match node {
            1 | 2 => libc::S_IFDIR | 0o555,
            3 => libc::S_IFREG | 0o444,
            _ => libc::S_IFLNK | 0o777,
        };
        a
    }
}
impl DynFileSystem for Tree {
    fn lookup(&self, _: Context, parent: u64, name: &CStr) -> io::Result<Entry> {
        let node = match (parent, name.to_bytes()) {
            (1, b"d") => 2,
            (2, b"f") => 3,
            (1, b"l") => 4,
            _ => return Err(err(libc::ENOENT)),
        };
        Ok(Entry {
            inode: node,
            generation: 0,
            attr: Self::attr(node),
            attr_flags: 0,
            attr_timeout: ZERO,
            entry_timeout: ZERO,
        })
    }
    fn getattr(&self, _: Context, node: u64, _: Option<u64>) -> io::Result<(stat64, Duration)> {
        Ok((Self::attr(node), ZERO))
    }
    fn open(
        &self,
        _: Context,
        node: u64,
        _: bool,
        _: u32,
    ) -> io::Result<(Option<u64>, OpenOptions)> {
        Ok((Some(node * 10), OpenOptions::DIRECT_IO))
    }
    fn readlink(&self, _: Context, node: u64) -> io::Result<Vec<u8>> {
        assert_eq!(node, 4);
        Ok(b"f".to_vec())
    }
    fn flush(&self, _: Context, node: u64, h: u64, _: u64) -> io::Result<()> {
        assert_eq!(h, node * 10);
        Ok(())
    }
    fn fsync(&self, _: Context, node: u64, _: bool, h: u64) -> io::Result<()> {
        assert_eq!(h, node * 10);
        Ok(())
    }
    fn lseek(&self, _: Context, node: u64, h: u64, offset: u64, _: u32) -> io::Result<u64> {
        assert_eq!(h, node * 10);
        Ok(offset)
    }
}

#[test]
fn the_set_composes_any_backend_with_a_fuse_root() {
    let fs = FolderSetFs::new(vec![Tree, Tree]).unwrap();
    let d = fs.lookup(CTX, ROOT, c"1").unwrap();
    assert_eq!(d.inode, outer(1, 1));
    let dir = fs.lookup(CTX, d.inode, c"d").unwrap();
    assert_eq!((dir.inode, dir.attr.st_ino), (outer(1, 2), outer(1, 2)));
    let f = fs.lookup(CTX, dir.inode, c"f").unwrap();
    assert_eq!(f.inode, outer(1, 3));
    let (h, _) = fs.open(CTX, f.inode, false, RO).unwrap();
    let h = h.unwrap();
    assert_eq!(h, outer(1, 30));
    fs.flush(CTX, f.inode, h, 0).unwrap();
    fs.fsync(CTX, f.inode, false, h).unwrap();
    assert_eq!(fs.lseek(CTX, f.inode, h, 9, 0).unwrap(), 9);
    // The same handle on folder 0's node of the same number: refused.
    assert_eq!(errno(fs.flush(CTX, outer(0, 3), h, 0)), libc::EBADF);
    assert_eq!(errno(fs.lseek(CTX, outer(0, 3), h, 9, 0)), libc::EBADF);
    let l = fs.lookup(CTX, d.inode, c"l").unwrap();
    assert_eq!(fs.readlink(CTX, l.inode).unwrap(), b"f");
    // Still read-only, whatever the backend.
    assert_eq!(
        errno(fs.mkdir(CTX, dir.inode, c"n", 0o755, 0, Extensions::default())),
        libc::EROFS
    );
    assert_eq!(errno(fs.getxattr(CTX, ROOT, c"user.a", 0)), libc::ENOSYS);
}

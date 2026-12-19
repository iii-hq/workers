// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Owner: agent B1. The workspace snapshot on macOS (the `workspace` tag,
//! read-only), with no Seatbelt file rule. The VMM's profile denies every
//! open by name, so the snapshot is read once, before `sandbox_init`: from
//! the held folder descriptor, each folder is listed and each regular file
//! opened (`openat(O_NOFOLLOW)`, identity checked). The tree lives in
//! memory; a file's bytes come from its held descriptor (`pread`), which
//! Seatbelt does not check again. Folders in `hidden` (Compose's state, by
//! identity) are left out, and so is any entry named like Compose's state
//! (`.iii`, at any depth), as on Linux (`vm_boot::sealed_snapshot`). The
//! walk stays on the root's file system: a mount inside is left out.
//!
//! The snapshot is the adapter's private staged copy: at most
//! [`MAX_ENTRIES`] entries (`staging::snapshot` stops there too), so at most
//! that many descriptors ([`confine::limits`](super::confine::limits)
//! leaves room for them). FIFOs, sockets and devices are left out.
//!
//! Errors to the guest are Linux errno values: the fs server passes them on.
use iii_filesystem::{Context, DirEntry, DynFileSystem, Entry, FsOptions, OpenOptions, stat64};
use std::ffi::{CStr, CString};
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::time::Duration;

const ENOENT: i32 = 2;
const ENOTDIR: i32 = 20;
const EISDIR: i32 = 21;
const EINVAL: i32 = 22;
const EROFS: i32 = 30;

/// Entries one snapshot may hold, its root not counted (the staging limit).
pub(in crate::cli::sealed_vm) const MAX_ENTRIES: usize =
    crate::sealed::staging::snapshot::MAX_ENTRIES;
const ROOT: u64 = 1;
/// The snapshot never changes while the VM runs.
const FOREVER: Duration = Duration::from_secs(3600);

fn error(errno: i32) -> io::Error {
    io::Error::from_raw_os_error(errno)
}

/// A folder's child: (name, inode).
type Child = (Box<[u8]>, u64);

enum Kind {
    /// Children sorted by name.
    Dir(Vec<Child>),
    /// `None`: an empty file (no descriptor held).
    File(Option<File>),
    Link(Box<[u8]>),
}

struct Node {
    st: stat64,
    kind: Kind,
}

/// The read-only snapshot tree; inode `n` is `nodes[n - 1]`.
pub(super) struct Snapshot {
    nodes: Vec<Node>,
    held: usize,
}

fn check(rc: libc::c_int) -> io::Result<libc::c_int> {
    if rc < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(rc)
    }
}

fn fstat(fd: RawFd) -> io::Result<stat64> {
    // SAFETY: stat is plain data.
    let mut st: stat64 = unsafe { std::mem::zeroed() };
    // SAFETY: a live descriptor and a writable stat.
    check(unsafe { libc::fstat(fd, &mut st) })?;
    Ok(st)
}

/// `name` in `dir`, opened without following a link, as the object
/// `expected` (`fstatat` saw it): a swap between the two calls is refused.
fn open_at(dir: RawFd, name: &CStr, flags: libc::c_int, expected: &stat64) -> io::Result<File> {
    let flags = flags
        | libc::O_RDONLY
        | libc::O_NOFOLLOW
        | libc::O_CLOEXEC
        | libc::O_NONBLOCK
        | libc::O_NOCTTY;
    // SAFETY: a live folder descriptor and a C string.
    let fd = check(unsafe { libc::openat(dir, name.as_ptr(), flags) })?;
    // SAFETY: openat returned a fresh descriptor.
    let file = unsafe { File::from_raw_fd(fd) };
    let st = fstat(fd)?;
    if (st.st_dev, st.st_ino) != (expected.st_dev, expected.st_ino) {
        return Err(io::Error::other("the snapshot changed while it was read"));
    }
    Ok(file)
}

/// The names in `dir`, without `.` and `..`.
fn names(dir: &File) -> io::Result<Vec<CString>> {
    // SAFETY: openat on a live folder; a fresh descriptor for the stream.
    let fd = check(unsafe {
        libc::openat(
            dir.as_raw_fd(),
            c".".as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
        )
    })?;
    // SAFETY: fdopendir owns `fd` from here (closedir closes it).
    let stream = unsafe { libc::fdopendir(fd) };
    if stream.is_null() {
        let e = io::Error::last_os_error();
        // SAFETY: fdopendir failed, so `fd` is still ours.
        unsafe { libc::close(fd) };
        return Err(e);
    }
    let mut out = Vec::new();
    let result = loop {
        // errno tells the end from an error.
        // SAFETY: the thread's errno.
        unsafe { *libc::__error() = 0 };
        // SAFETY: a live stream.
        let entry = unsafe { libc::readdir(stream) };
        if entry.is_null() {
            // SAFETY: the thread's errno.
            let errno = unsafe { *libc::__error() };
            break if errno == 0 {
                Ok(())
            } else {
                Err(io::Error::from_raw_os_error(errno))
            };
        }
        // SAFETY: readdir's entry holds a NUL-terminated name.
        let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
        if name != c"." && name != c".." {
            out.push(name.to_owned());
        }
    };
    // SAFETY: the stream is live and closed once.
    unsafe { libc::closedir(stream) };
    result.map(|()| out)
}

impl Snapshot {
    /// Reads the snapshot under `root` (a folder descriptor). Call it before
    /// Seatbelt: every open happens here.
    pub(super) fn read(root: File, hidden: &[(u64, u64)]) -> io::Result<Self> {
        let hides = |st: &stat64| hidden.contains(&(st.st_dev as u64, st.st_ino));
        let st = fstat(root.as_raw_fd())?;
        if st.st_mode & libc::S_IFMT != libc::S_IFDIR || hides(&st) {
            return Err(io::Error::other("invalid sealed snapshot root"));
        }
        let mut nodes = vec![Node {
            st,
            kind: Kind::Dir(Vec::new()),
        }];
        let device = st.st_dev;
        let mut held = 0;
        let mut folders = vec![(ROOT, root)];
        while let Some((inode, dir)) = folders.pop() {
            let mut children = Vec::new();
            for name in names(&dir)? {
                if crate::cli::source_watcher::is_compose_state(name.to_bytes()) {
                    continue;
                }
                // SAFETY: stat is plain data.
                let mut st: stat64 = unsafe { std::mem::zeroed() };
                // SAFETY: a live folder, a C string, a writable stat.
                check(unsafe {
                    libc::fstatat(
                        dir.as_raw_fd(),
                        name.as_ptr(),
                        &mut st,
                        libc::AT_SYMLINK_NOFOLLOW,
                    )
                })?;
                if st.st_dev != device {
                    continue;
                }
                let kind = match st.st_mode & libc::S_IFMT {
                    libc::S_IFDIR if hides(&st) => continue,
                    libc::S_IFDIR => {
                        let sub = open_at(dir.as_raw_fd(), &name, libc::O_DIRECTORY, &st)?;
                        folders.push((nodes.len() as u64 + 1, sub));
                        Kind::Dir(Vec::new())
                    }
                    libc::S_IFREG if st.st_size == 0 => Kind::File(None),
                    libc::S_IFREG => {
                        held += 1;
                        Kind::File(Some(open_at(dir.as_raw_fd(), &name, 0, &st)?))
                    }
                    libc::S_IFLNK => {
                        let mut buf = vec![0u8; libc::PATH_MAX as usize];
                        // SAFETY: a live folder, a C string, a writable buffer.
                        let n = unsafe {
                            libc::readlinkat(
                                dir.as_raw_fd(),
                                name.as_ptr(),
                                buf.as_mut_ptr().cast(),
                                buf.len(),
                            )
                        };
                        if n < 0 {
                            return Err(io::Error::last_os_error());
                        }
                        if n as usize == buf.len() {
                            return Err(io::Error::other("a snapshot link target is too long"));
                        }
                        buf.truncate(n as usize);
                        Kind::Link(buf.into())
                    }
                    // FIFOs, sockets, devices: not in a snapshot.
                    _ => continue,
                };
                // The root is not an entry.
                if nodes.len() > MAX_ENTRIES {
                    return Err(io::Error::other("the sealed snapshot has too many entries"));
                }
                nodes.push(Node { st, kind });
                children.push((name.into_bytes().into_boxed_slice(), nodes.len() as u64));
            }
            children.sort_unstable_by(|a, b| a.0.cmp(&b.0));
            nodes[inode as usize - 1].kind = Kind::Dir(children);
            // `dir` closes here: only files stay open.
        }
        for (i, node) in nodes.iter_mut().enumerate() {
            // The guest sees snapshot inodes, not the host's.
            node.st.st_ino = i as u64 + 1;
        }
        Ok(Self { nodes, held })
    }

    /// The file descriptors this snapshot holds.
    pub(super) fn held(&self) -> usize {
        self.held
    }

    fn node(&self, inode: u64) -> io::Result<&Node> {
        usize::try_from(inode)
            .ok()
            .and_then(|i| i.checked_sub(1))
            .and_then(|i| self.nodes.get(i))
            .ok_or_else(|| error(ENOENT))
    }

    fn entry(&self, inode: u64) -> io::Result<Entry> {
        Ok(Entry {
            inode,
            generation: 0,
            attr: self.node(inode)?.st,
            attr_flags: 0,
            attr_timeout: FOREVER,
            entry_timeout: FOREVER,
        })
    }

    fn children(&self, inode: u64) -> io::Result<&[Child]> {
        match &self.node(inode)?.kind {
            Kind::Dir(children) => Ok(children),
            _ => Err(error(ENOTDIR)),
        }
    }
}

impl DynFileSystem for Snapshot {
    fn init(&self, _: FsOptions) -> io::Result<FsOptions> {
        Ok(FsOptions::empty())
    }

    fn lookup(&self, _: Context, parent: u64, name: &CStr) -> io::Result<Entry> {
        let children = self.children(parent)?;
        match children.binary_search_by(|(n, _)| (**n).cmp(name.to_bytes())) {
            Ok(i) => self.entry(children[i].1),
            Err(_) => Err(error(ENOENT)),
        }
    }

    fn getattr(&self, _: Context, inode: u64, _: Option<u64>) -> io::Result<(stat64, Duration)> {
        Ok((self.node(inode)?.st, FOREVER))
    }

    fn readlink(&self, _: Context, inode: u64) -> io::Result<Vec<u8>> {
        match &self.node(inode)?.kind {
            Kind::Link(target) => Ok(target.to_vec()),
            _ => Err(error(EINVAL)),
        }
    }

    fn open(
        &self,
        _: Context,
        inode: u64,
        _: bool,
        flags: u32,
    ) -> io::Result<(Option<u64>, OpenOptions)> {
        match self.node(inode)?.kind {
            Kind::Dir(_) => return Err(error(EISDIR)),
            Kind::Link(_) => return Err(error(EINVAL)),
            Kind::File(_) => (),
        }
        // Linux open flags: any write access or truncation.
        if flags & 0o3 != 0 || flags & 0o1000 != 0 {
            return Err(error(EROFS));
        }
        Ok((Some(0), OpenOptions::KEEP_CACHE))
    }

    fn read(
        &self,
        _: Context,
        inode: u64,
        _: u64,
        w: &mut dyn iii_filesystem::ZeroCopyWriter,
        size: u32,
        offset: u64,
        _: Option<u64>,
        _: u32,
    ) -> io::Result<usize> {
        let node = self.node(inode)?;
        let file = match &node.kind {
            Kind::File(Some(file)) => file,
            Kind::File(None) => return Ok(0),
            Kind::Dir(_) => return Err(error(EISDIR)),
            Kind::Link(_) => return Err(error(EINVAL)),
        };
        // The staged copy does not change: its size at the read bounds it.
        let left = (node.st.st_size as u64).saturating_sub(offset);
        let count = left.min(u64::from(size)) as usize;
        if count == 0 {
            return Ok(0);
        }
        w.write_from(file, count, offset)
    }

    fn release(
        &self,
        _: Context,
        _: u64,
        _: u32,
        _: u64,
        _: bool,
        _: bool,
        _: Option<u64>,
    ) -> io::Result<()> {
        Ok(())
    }

    fn opendir(&self, _: Context, inode: u64, _: u32) -> io::Result<(Option<u64>, OpenOptions)> {
        self.children(inode)?;
        Ok((Some(0), OpenOptions::KEEP_CACHE))
    }

    fn readdir_for_each(
        &self,
        _: Context,
        inode: u64,
        _: u64,
        _: u32,
        offset: u64,
        add: &mut iii_filesystem::AddDirEntry<'_>,
    ) -> io::Result<()> {
        let children = self.children(inode)?;
        let skip = usize::try_from(offset).unwrap_or(usize::MAX);
        for (i, (name, ino)) in children.iter().enumerate().skip(skip) {
            let type_ = match self.node(*ino)?.kind {
                Kind::Dir(_) => libc::DT_DIR,
                Kind::File(_) => libc::DT_REG,
                Kind::Link(_) => libc::DT_LNK,
            };
            let added = add(DirEntry {
                ino: *ino,
                offset: i as u64 + 1,
                type_: type_.into(),
                name,
            })?;
            // A full buffer: the next READDIR starts at the last added offset.
            if added == 0 {
                break;
            }
        }
        Ok(())
    }

    fn releasedir(&self, _: Context, _: u64, _: u32, _: u64) -> io::Result<()> {
        Ok(())
    }

    fn access(&self, _: Context, inode: u64, mask: u32) -> io::Result<()> {
        self.node(inode)?;
        if mask & libc::W_OK as u32 != 0 {
            return Err(error(EROFS));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::unix::fs::{FileExt, MetadataExt};

    /// A READ reply that copies from the file, as the device does.
    struct Reply(Vec<u8>);
    impl iii_filesystem::ZeroCopyWriter for Reply {
        fn write_from(&mut self, f: &File, count: usize, off: u64) -> io::Result<usize> {
            let mut buf = vec![0; count];
            let n = f.read_at(&mut buf, off)?;
            self.0.extend_from_slice(&buf[..n]);
            Ok(n)
        }
    }
    impl Write for Reply {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn ctx() -> Context {
        // SAFETY: Context is plain integers.
        unsafe { std::mem::zeroed() }
    }

    fn names(fs: &Snapshot, inode: u64) -> Vec<String> {
        let mut out = Vec::new();
        fs.readdir_for_each(ctx(), inode, 0, 4096, 0, &mut |e: DirEntry<'_>| {
            out.push(String::from_utf8(e.name.to_vec()).unwrap());
            Ok(1)
        })
        .unwrap();
        out
    }

    fn errno<T>(r: io::Result<T>) -> Option<i32> {
        r.err().and_then(|e| e.raw_os_error())
    }

    /// `src/{a.txt, empty, link -> a.txt, sub/b.txt, state/secret, fifo}`,
    /// with `state` hidden by identity.
    fn tree() -> (tempfile::TempDir, Snapshot) {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::create_dir(src.join("state")).unwrap();
        std::fs::write(src.join("a.txt"), b"hello snapshot").unwrap();
        std::fs::write(src.join("empty"), b"").unwrap();
        std::fs::write(src.join("sub/b.txt"), b"bee").unwrap();
        std::fs::write(src.join("state/secret"), b"token").unwrap();
        std::fs::create_dir(src.join("sub/.iii")).unwrap();
        std::fs::write(src.join("sub/.iii/token"), b"t").unwrap();
        std::os::unix::fs::symlink("a.txt", src.join("link")).unwrap();
        let fifo =
            std::ffi::CString::new(src.join("fifo").into_os_string().into_encoded_bytes()).unwrap();
        // SAFETY: a C string.
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        let state = std::fs::metadata(src.join("state")).unwrap();
        let fs = Snapshot::read(
            File::open(&src).unwrap(),
            &[(state.dev() as u64, state.ino())],
        )
        .unwrap();
        (dir, fs)
    }

    #[test]
    fn the_snapshot_is_read_once_and_served_from_held_descriptors() {
        let (dir, fs) = tree();
        // Sorted; the hidden folder and the FIFO are not there.
        assert_eq!(names(&fs, ROOT), ["a.txt", "empty", "link", "sub"]);
        let a = fs.lookup(ctx(), ROOT, c"a.txt").unwrap();
        assert_eq!(a.attr.st_size, 14);
        // a.txt and sub/b.txt; the empty file holds none.
        assert_eq!(fs.held(), 2);
        assert_ne!(a.attr.st_ino, 0);
        // The host files can go: the snapshot holds what it read.
        std::fs::remove_dir_all(dir.path().join("src")).unwrap();
        let mut reply = Reply(Vec::new());
        let n = fs
            .read(ctx(), a.inode, 0, &mut reply, 5, 6, None, 0)
            .unwrap();
        assert_eq!((n, reply.0.as_slice()), (5, &b"snaps"[..]));
        let mut past = Reply(Vec::new());
        assert_eq!(
            fs.read(ctx(), a.inode, 0, &mut past, 5, 99, None, 0)
                .unwrap(),
            0
        );
        let empty = fs.lookup(ctx(), ROOT, c"empty").unwrap();
        let mut none = Reply(Vec::new());
        assert_eq!(
            fs.read(ctx(), empty.inode, 0, &mut none, 5, 0, None, 0)
                .unwrap(),
            0
        );
        let link = fs.lookup(ctx(), ROOT, c"link").unwrap();
        assert_eq!(fs.readlink(ctx(), link.inode).unwrap(), b"a.txt");
        let sub = fs.lookup(ctx(), ROOT, c"sub").unwrap();
        assert_eq!(names(&fs, sub.inode), ["b.txt"]);
        let b = fs.lookup(ctx(), sub.inode, c"b.txt").unwrap();
        let mut bee = Reply(Vec::new());
        fs.read(ctx(), b.inode, 0, &mut bee, 64, 0, None, 0)
            .unwrap();
        assert_eq!(bee.0, b"bee");
        assert_eq!(errno(fs.lookup(ctx(), ROOT, c"state")), Some(ENOENT));
        assert_eq!(errno(fs.lookup(ctx(), ROOT, c"fifo")), Some(ENOENT));
        assert_eq!(errno(fs.lookup(ctx(), a.inode, c"x")), Some(ENOTDIR));
        assert_eq!(errno(fs.getattr(ctx(), 999, None)), Some(ENOENT));
    }

    #[test]
    fn nothing_can_be_written() {
        let (_dir, fs) = tree();
        let a = fs.lookup(ctx(), ROOT, c"a.txt").unwrap();
        // O_WRONLY, O_RDWR, O_TRUNC (Linux values).
        for flags in [0o1, 0o2, 0o1000] {
            assert_eq!(errno(fs.open(ctx(), a.inode, false, flags)), Some(EROFS));
        }
        fs.open(ctx(), a.inode, false, 0).unwrap();
        assert_eq!(errno(fs.open(ctx(), ROOT, false, 0)), Some(EISDIR));
        assert_eq!(
            errno(fs.access(ctx(), a.inode, libc::W_OK as u32)),
            Some(EROFS)
        );
        assert!(
            fs.mkdir(ctx(), ROOT, c"x", 0o755, 0, Default::default())
                .is_err()
        );
        assert!(fs.unlink(ctx(), ROOT, c"a.txt").is_err());
    }

    #[test]
    fn a_hidden_or_wrong_root_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let st = std::fs::metadata(dir.path()).unwrap();
        assert!(
            Snapshot::read(
                File::open(dir.path()).unwrap(),
                &[(st.dev() as u64, st.ino())]
            )
            .is_err()
        );
        let file = dir.path().join("f");
        std::fs::write(&file, b"x").unwrap();
        assert!(Snapshot::read(File::open(&file).unwrap(), &[]).is_err());
    }
}

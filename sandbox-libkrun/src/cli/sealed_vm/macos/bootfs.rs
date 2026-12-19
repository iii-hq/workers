// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Owner: agent B1. The guest's `/dev/root` on macOS, from memory: the same
//! read-only bootstrap tree that Linux writes to the VMM's private tmpfs
//! (`linux/confined.rs`, `/boot`): the embedded init as `init.sealed.krun`
//! (0555) and the empty mount points the init pivots through. No host file
//! or descriptor backs it, so it needs no Seatbelt rule (P31, P38). It
//! also takes the guest init's exit-code ioctl: the VMM's exit code.
//!
//! Errors are Linux errno values: the fs server passes a backend's number to
//! the guest unchanged.
use iii_filesystem::{Context, DirEntry, DynFileSystem, Entry, FsOptions, OpenOptions, stat64};
use std::ffi::CStr;
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::Duration;

const ENOENT: i32 = 2;
const EIO: i32 = 5;
const ENOTDIR: i32 = 20;
const EISDIR: i32 = 21;
const EROFS: i32 = 30;
const ENOSYS: i32 = 38;
/// `VIRTIO_IOC_EXIT_CODE_REQ`: `_IO('v', 2)` in the Linux guest.
const EXIT_CODE_REQ: u32 = 0x7602;

const ROOT: u64 = 1;
const INIT: u64 = 6;
/// The entries of the root, in listing order: (inode, name). Inodes 2-5 are
/// empty folders, [`INIT`] the init.
const ENTRIES: [(u64, &str); 5] = [
    (2, "dev"),
    (3, "overlay-lower"),
    (4, "overlay-upperfs"),
    (5, "new-root"),
    (INIT, "init.sealed.krun"),
];
const DIR_MODE: u32 = libc::S_IFDIR as u32 | 0o755;
const INIT_MODE: u32 = libc::S_IFREG as u32 | 0o555;
/// The kernel may keep what it read: nothing here ever changes.
const FOREVER: Duration = Duration::from_secs(3600);

fn error(errno: i32) -> io::Error {
    io::Error::from_raw_os_error(errno)
}

/// The read-only bootstrap root that serves `init` as `init.sealed.krun`.
pub(super) struct BootRoot {
    init: &'static [u8],
}

impl BootRoot {
    pub(super) fn new(init: &'static [u8]) -> Self {
        Self { init }
    }

    fn stat(&self, inode: u64) -> io::Result<stat64> {
        let (mode, nlink, size) = match inode {
            ROOT => (DIR_MODE, 2 + ENTRIES.len() as u64 - 1, 0),
            INIT => (INIT_MODE, 1, self.init.len() as u64),
            2..=5 => (DIR_MODE, 2, 0),
            _ => return Err(error(ENOENT)),
        };
        // SAFETY: stat64 is plain integers.
        let mut st: stat64 = unsafe { std::mem::zeroed() };
        st.st_ino = inode;
        st.st_mode = mode as _;
        st.st_nlink = nlink as _;
        st.st_size = size as _;
        st.st_blocks = size.div_ceil(512) as _;
        st.st_blksize = 4096;
        Ok(st)
    }

    fn entry(&self, inode: u64) -> io::Result<Entry> {
        Ok(Entry {
            inode,
            generation: 0,
            attr: self.stat(inode)?,
            attr_flags: 0,
            attr_timeout: FOREVER,
            entry_timeout: FOREVER,
        })
    }
}

impl DynFileSystem for BootRoot {
    fn init(&self, _: FsOptions) -> io::Result<FsOptions> {
        Ok(FsOptions::empty())
    }

    fn lookup(&self, _: Context, parent: u64, name: &CStr) -> io::Result<Entry> {
        self.stat(parent)?;
        let found = (parent == ROOT)
            .then(|| {
                ENTRIES
                    .iter()
                    .find(|(_, n)| n.as_bytes() == name.to_bytes())
            })
            .flatten();
        match found {
            Some(&(inode, _)) => self.entry(inode),
            None => Err(error(ENOENT)),
        }
    }

    fn getattr(&self, _: Context, inode: u64, _: Option<u64>) -> io::Result<(stat64, Duration)> {
        Ok((self.stat(inode)?, FOREVER))
    }

    fn open(
        &self,
        _: Context,
        inode: u64,
        _: bool,
        flags: u32,
    ) -> io::Result<(Option<u64>, OpenOptions)> {
        self.stat(inode)?;
        if inode != INIT {
            return Err(error(EISDIR));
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
        if inode != INIT {
            self.stat(inode)?;
            return Err(error(EISDIR));
        }
        let start = usize::try_from(offset)
            .unwrap_or(usize::MAX)
            .min(self.init.len());
        let end = start.saturating_add(size as usize).min(self.init.len());
        let data = &self.init[start..end];
        if data.is_empty() {
            return Ok(0);
        }
        // Every request of the device has a sequential cursor; no file backs
        // these bytes.
        let w = w.as_sequential_writer().ok_or_else(|| error(EIO))?;
        w.write_all(data)?;
        Ok(data.len())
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
        self.stat(inode)?;
        if inode == INIT {
            return Err(error(ENOTDIR));
        }
        Ok((Some(0), OpenOptions::empty()))
    }

    fn readdir(
        &self,
        _: Context,
        inode: u64,
        _: u64,
        _: u32,
        offset: u64,
    ) -> io::Result<Vec<DirEntry<'static>>> {
        self.stat(inode)?;
        if inode == INIT {
            return Err(error(ENOTDIR));
        }
        if inode != ROOT {
            return Ok(Vec::new());
        }
        Ok(ENTRIES
            .iter()
            .enumerate()
            .skip(usize::try_from(offset).unwrap_or(usize::MAX))
            .map(|(i, &(ino, name))| DirEntry {
                ino,
                offset: i as u64 + 1,
                type_: if ino == INIT {
                    libc::DT_REG as u32
                } else {
                    libc::DT_DIR as u32
                },
                name: name.as_bytes(),
            })
            .collect())
    }

    fn releasedir(&self, _: Context, _: u64, _: u32, _: u64) -> io::Result<()> {
        Ok(())
    }

    fn access(&self, _: Context, inode: u64, mask: u32) -> io::Result<()> {
        self.stat(inode)?;
        if mask & libc::W_OK as u32 != 0 {
            return Err(error(EROFS));
        }
        Ok(())
    }

    /// The guest init reports the VM's exit code with this ioctl on the root
    /// it held (`iii-init` `sync_and_exit`), as Linux's `/boot` passthrough
    /// takes it. Without it the VMM exits 0 whatever the workload returned.
    /// Any other ioctl is ENOSYS.
    fn ioctl(
        &self,
        _: Context,
        _: u64,
        _: u64,
        _: u32,
        cmd: u32,
        arg: u64,
        _: u32,
        _: u32,
        exit_code: &Arc<AtomicI32>,
    ) -> io::Result<Vec<u8>> {
        if cmd != EXIT_CODE_REQ {
            return Err(error(ENOSYS));
        }
        exit_code.store(arg as i32, Ordering::SeqCst);
        Ok(Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// A READ reply with a sequential cursor, as the device gives.
    struct Reply(Vec<u8>);
    impl iii_filesystem::ZeroCopyWriter for Reply {
        fn as_sequential_writer(&mut self) -> Option<&mut dyn Write> {
            Some(&mut self.0)
        }
        fn write_from(&mut self, _: &std::fs::File, _: usize, _: u64) -> io::Result<usize> {
            unreachable!("no file backs the boot root")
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

    #[test]
    fn the_init_and_the_pivot_folders_are_all_there_is() {
        let fs = BootRoot::new(b"\x7fELF init bytes");
        let names: Vec<_> = fs
            .readdir(ctx(), ROOT, 0, 4096, 0)
            .unwrap()
            .iter()
            .map(|e| String::from_utf8(e.name.to_vec()).unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "dev",
                "overlay-lower",
                "overlay-upperfs",
                "new-root",
                "init.sealed.krun"
            ]
        );
        assert_eq!(fs.readdir(ctx(), ROOT, 0, 4096, 3).unwrap().len(), 2);
        let Ok(init) = fs.lookup(ctx(), ROOT, c"init.sealed.krun") else {
            panic!("no init");
        };
        assert_eq!(init.attr.st_mode as u32, INIT_MODE);
        assert_eq!(init.attr.st_size, 15);
        assert_eq!(
            fs.lookup(ctx(), ROOT, c"etc")
                .err()
                .and_then(|e| e.raw_os_error()),
            Some(ENOENT)
        );
        assert_eq!(
            fs.lookup(ctx(), 2, c"null")
                .err()
                .and_then(|e| e.raw_os_error()),
            Some(ENOENT)
        );
        assert!(fs.readdir(ctx(), 5, 0, 4096, 0).unwrap().is_empty());
        let mut reply = Reply(Vec::new());
        let n = fs.read(ctx(), INIT, 0, &mut reply, 4, 1, None, 0).unwrap();
        assert_eq!((n, reply.0.as_slice()), (4, &b"ELF "[..]));
        let mut past = Reply(Vec::new());
        assert_eq!(
            fs.read(ctx(), INIT, 0, &mut past, 4, 99, None, 0).unwrap(),
            0
        );
    }

    #[test]
    fn nothing_can_be_written() {
        let fs = BootRoot::new(b"init");
        // O_WRONLY, O_RDWR, O_TRUNC (Linux values).
        for flags in [0o1, 0o2, 0o1000] {
            assert_eq!(
                fs.open(ctx(), INIT, false, flags)
                    .unwrap_err()
                    .raw_os_error(),
                Some(EROFS)
            );
        }
        fs.open(ctx(), INIT, false, 0).unwrap();
        assert_eq!(
            fs.open(ctx(), ROOT, false, 0).unwrap_err().raw_os_error(),
            Some(EISDIR)
        );
        assert_eq!(
            fs.access(ctx(), INIT, libc::W_OK as u32)
                .unwrap_err()
                .raw_os_error(),
            Some(EROFS)
        );
        // Every changing op keeps the trait's refusal.
        assert!(
            fs.mkdir(ctx(), ROOT, c"x", 0o755, 0, Default::default())
                .is_err()
        );
        assert!(fs.unlink(ctx(), ROOT, c"init.sealed.krun").is_err());
    }

    /// The VMM's exit code is the workload's: the init's ioctl stores it.
    #[test]
    fn the_exit_code_ioctl_keeps_the_workload_code() {
        let fs = BootRoot::new(b"init");
        let code = Arc::new(AtomicI32::new(i32::MAX));
        let reply = fs.ioctl(ctx(), ROOT, 0, 0, EXIT_CODE_REQ, 3, 0, 0, &code);
        assert!(reply.unwrap().is_empty());
        assert_eq!(code.load(Ordering::SeqCst), 3);
        let other = fs.ioctl(ctx(), ROOT, 0, 0, 0x7603, 9, 0, 0, &code);
        assert_eq!(other.unwrap_err().raw_os_error(), Some(ENOSYS));
        assert_eq!(code.load(Ordering::SeqCst), 3);
    }
}

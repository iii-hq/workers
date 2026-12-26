//! A lookup-only directory with a single fixed child. No host directory handle,
//! pathname, staging tree, or per-open host descriptor is needed.

use std::{
    ffi::CStr,
    fs::File,
    io,
    os::fd::AsRawFd,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use std::{collections::HashMap, sync::Mutex};

const MAX_HANDLES: usize = 4096;

use super::shared::platform;
use crate::{
    Context, DynFileSystem, Entry, GrantMode, OpenOptions, ZeroCopyReader, ZeroCopyWriter, stat64,
};

const ROOT: u64 = 1;
const LEAF: u64 = 2;
const ACCESS: u32 = 3;
const WRONLY: u32 = 1;
const RDWR: u32 = 2;
// Linux guest ABI (not host open flags).
const TRUNC: u32 = 0x200;
const NONBLOCK: u32 = 0x800;
// Both bits, on x86_64 and on aarch64: the two flags only change places.
const NOFOLLOW_AND_LARGEFILE: u32 = 0x8000 | 0x2_0000;

/// The flags an exact file's FUSE_OPEN may carry beside the access mode.
/// None has an effect there: the request names the one regular file by inode,
/// after the path walk (`O_NOFOLLOW`), its I/O never waits for data
/// (`O_NONBLOCK`), and offsets are always 64-bit (`O_LARGEFILE`).
///
/// Every other flag is refused: nothing here implements what it asks.
/// `O_APPEND`, `O_TRUNC`, `O_SYNC`, `O_DSYNC` and `O_DIRECT` change what a
/// write means, and a read moves the host's atime (`O_NOATIME`). Some never
/// arrive: Linux keeps `O_CREAT`, `O_EXCL`, `O_NOCTTY` and `O_CLOEXEC` for
/// itself, and refuses `O_DIRECTORY` and an exec (`noexec` mount) first.
pub const EXACT_FILE_OPEN_FLAGS: u32 = NONBLOCK | NOFOLLOW_AND_LARGEFILE;

/// A private share with only `file` under its synthetic root. Trusted init must
/// mount the share privately and bind that child (not the root) at the file
/// destination. Only lookup, attributes and plain positional file I/O are
/// supported; no listing, truncation, append, namespace edits, or writeback.
/// Drop the backend after quiescing requests to close the owned grant.
pub struct ExactFileFs {
    file: File,
    mode: GrantMode,
    next: AtomicU64,
    // Guest open mode narrows the host grant; it can never widen it.
    handles: Mutex<HashMap<u64, u32>>,
}

impl ExactFileFs {
    pub const NAME: &'static CStr = c"file";

    /// Consume a data descriptor (not O_PATH). ReadWrite needs O_RDWR without
    /// O_APPEND, since writes must honor the offset supplied by the transport.
    pub fn new(file: File, mode: GrantMode) -> io::Result<Self> {
        if !file.metadata()?.is_file() {
            return Err(platform::einval());
        }
        // SAFETY: F_GETFL only inspects status flags on this live, owned fd.
        let flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
        if flags < 0 {
            return Err(io::Error::last_os_error());
        }
        #[cfg(target_os = "linux")]
        if flags & libc::O_PATH != 0 {
            return Err(platform::ebadf());
        }
        let access = flags & libc::O_ACCMODE;
        if !matches!(access, libc::O_RDONLY | libc::O_RDWR)
            || (mode == GrantMode::ReadWrite
                && (access != libc::O_RDWR || flags & libc::O_APPEND != 0))
        {
            return Err(platform::ebadf());
        }
        Ok(Self {
            file,
            mode,
            next: AtomicU64::new(1),
            handles: Mutex::default(),
        })
    }

    fn attr(&self, ino: u64) -> io::Result<stat64> {
        match ino {
            ROOT => {
                // SAFETY: stat64 is a C aggregate of integer fields; zero is valid.
                let mut st: stat64 = unsafe { std::mem::zeroed() };
                st.st_ino = ROOT;
                st.st_mode = libc::S_IFDIR | 0o555;
                st.st_nlink = 2;
                Ok(st)
            }
            LEAF => {
                let mut st = platform::fstat(self.file.as_raw_fd())?;
                st.st_ino = LEAF;
                st.st_nlink = 1;
                let perms = if self.mode == GrantMode::ReadOnly {
                    0o555
                } else {
                    0o777
                };
                st.st_mode = libc::S_IFREG | (st.st_mode & perms);
                Ok(st)
            }
            _ => Err(platform::enoent()),
        }
    }

    fn access_mode(&self, ino: u64, handle: u64) -> io::Result<u32> {
        if ino != LEAF {
            return Err(platform::ebadf());
        }
        self.handles
            .lock()
            .unwrap()
            .get(&handle)
            .copied()
            .ok_or_else(platform::ebadf)
    }
}

impl DynFileSystem for ExactFileFs {
    fn getattr(&self, _: Context, ino: u64, _: Option<u64>) -> io::Result<(stat64, Duration)> {
        Ok((self.attr(ino)?, Duration::ZERO))
    }

    fn lookup(&self, _: Context, parent: u64, name: &CStr) -> io::Result<Entry> {
        if parent != ROOT || name != Self::NAME {
            return Err(platform::enoent());
        }
        Ok(Entry {
            inode: LEAF,
            generation: 0,
            attr: self.attr(LEAF)?,
            attr_flags: 0,
            attr_timeout: Duration::ZERO,
            entry_timeout: Duration::ZERO,
        })
    }

    fn open(
        &self,
        _: Context,
        ino: u64,
        kill_priv: bool,
        flags: u32,
    ) -> io::Result<(Option<u64>, OpenOptions)> {
        if ino != LEAF {
            return Err(platform::enoent());
        }
        let access = flags & ACCESS;
        if self.mode == GrantMode::ReadOnly && (access != 0 || flags & TRUNC != 0) {
            return Err(platform::erofs());
        }
        if kill_priv || flags & !(ACCESS | EXACT_FILE_OPEN_FLAGS) != 0 || access > RDWR {
            return Err(platform::eopnotsupp());
        }
        let mut handles = self.handles.lock().unwrap();
        if handles.len() >= MAX_HANDLES {
            return Err(io::Error::from_raw_os_error(libc::EMFILE));
        }
        let handle = self
            .next
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| io::Error::from_raw_os_error(libc::EOVERFLOW))?;
        handles.insert(handle, access);
        Ok((Some(handle), OpenOptions::DIRECT_IO))
    }

    fn read(
        &self,
        _: Context,
        ino: u64,
        handle: u64,
        w: &mut dyn ZeroCopyWriter,
        size: u32,
        offset: u64,
        _: Option<u64>,
        _: u32,
    ) -> io::Result<usize> {
        if self.access_mode(ino, handle)? == WRONLY {
            return Err(platform::ebadf());
        }
        w.write_from(&self.file, size as usize, offset)
    }

    fn write(
        &self,
        _: Context,
        ino: u64,
        handle: u64,
        r: &mut dyn ZeroCopyReader,
        size: u32,
        offset: u64,
        _: Option<u64>,
        delayed: bool,
        kill_priv: bool,
        _: u32,
    ) -> io::Result<usize> {
        if self.mode == GrantMode::ReadOnly {
            return Err(platform::erofs());
        }
        if self.access_mode(ino, handle)? == 0 {
            return Err(platform::ebadf());
        }
        // Tests only; for guest KILL_SUIDGID writes see src/sealed/exact_file/export.rs.
        if kill_priv || delayed {
            return Err(platform::eopnotsupp());
        }
        r.read_to(&self.file, size as usize, offset)
    }

    fn release(
        &self,
        _: Context,
        ino: u64,
        _: u32,
        handle: u64,
        _: bool,
        _: bool,
        _: Option<u64>,
    ) -> io::Result<()> {
        if ino != LEAF || self.handles.lock().unwrap().remove(&handle).is_none() {
            return Err(platform::ebadf());
        }
        Ok(())
    }

    fn opendir(&self, _: Context, _: u64, _: u32) -> io::Result<(Option<u64>, OpenOptions)> {
        Err(platform::eopnotsupp())
    }

    fn destroy(&self) {
        self.handles.lock().unwrap().clear();
    }
}

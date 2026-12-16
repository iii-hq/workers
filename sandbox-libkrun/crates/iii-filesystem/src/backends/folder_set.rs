//! The one `folders` device of a sealed run: root inode 1 (0555, lookup
//! only); entry `"{j}"` is the live root of folder `j`. Outer inodes and
//! handles are `((j + 1) << 48) | inner`; an inner value of 2^48 or more is
//! `EIO`, never a wrapped id. Always read-only; folder `j` never sees `k`.
//!
//! ```text
//! outer 1 (root) --lookup "j"--> ((j+1)<<48)|1 = root of folder j
//! ((j+1)<<48)|n  <--pack/unpack-->  folder j, inner node or handle n
//! ```
//!
//! The set does not know its folders' backend: any inner filesystem whose
//! root is inode 1 (the FUSE root) serves one folder. Today that is
//! [`LiveViewFs`], the client of the issuer's read protocol.
#![allow(dead_code)] // R7 rev 3: replaced by `TreeViewFs`; removed at integration.

use super::live_view::{LiveViewFs, synthetic_statfs};
use crate::{
    AddDirEntry, Context, DirEntry, DynFileSystem, Entry, Extensions, GetxattrReply,
    ListxattrReply, OpenOptions, SetattrValid, ZeroCopyReader, ZeroCopyWriter, stat64, statvfs64,
};
use std::{ffi::CStr, io, time::Duration};

#[cfg(test)]
use std::ffi::CString;
#[cfg(test)]
mod tests;

/// Bits of an outer inode or handle that carry the inner value.
pub const INNER_BITS: u32 = 48;
const INNER: u64 = (1 << INNER_BITS) - 1;
const ROOT: u64 = 1;
const ZERO: Duration = Duration::ZERO;
/// The folders of one run (`MAX_FOLDERS` of the sealed gate).
pub const MAX_FOLDERS: usize = 32;

fn err(code: i32) -> io::Error {
    io::Error::from_raw_os_error(code)
}

/// Folder `j`'s inner node or handle as the set's own number.
fn pack(j: usize, inner: u64) -> io::Result<u64> {
    if inner > INNER {
        return Err(err(libc::EIO));
    }
    Ok(((j as u64 + 1) << INNER_BITS) | inner)
}

fn root_attr() -> stat64 {
    // SAFETY: stat64 consists of integer fields.
    let mut a: stat64 = unsafe { std::mem::zeroed() };
    a.st_ino = ROOT;
    a.st_mode = libc::S_IFDIR | 0o555;
    a.st_nlink = 2;
    a
}

pub struct FolderSetFs<F = LiveViewFs> {
    folders: Vec<F>,
}

impl<F: DynFileSystem> FolderSetFs<F> {
    /// 1 to 32 folders, in plan order.
    pub fn new(folders: Vec<F>) -> io::Result<Self> {
        if !(1..=MAX_FOLDERS).contains(&folders.len()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a folder set has 1 to 32 folders",
            ));
        }
        Ok(Self { folders })
    }

    /// The folder of a non-root outer inode and its inner node.
    fn folder(&self, outer: u64) -> io::Result<(usize, &F, u64)> {
        (outer >> INNER_BITS)
            .checked_sub(1)
            .and_then(|j| usize::try_from(j).ok())
            .and_then(|j| Some((j, self.folders.get(j)?, outer & INNER)))
            .ok_or_else(|| err(libc::ENOENT))
    }

    /// Folder `j`'s inner handle; a handle of another folder is `EBADF`.
    fn handle(j: usize, outer: u64) -> io::Result<u64> {
        if outer >> INNER_BITS != j as u64 + 1 {
            return Err(err(libc::EBADF));
        }
        Ok(outer & INNER)
    }

    /// Only the canonical decimal names `"0"` to `"{K-1}"`.
    fn entry(&self, name: &CStr) -> Option<usize> {
        let name = name.to_str().ok()?;
        let j: usize = name.parse().ok()?;
        (j < self.folders.len() && j.to_string() == name).then_some(j)
    }
}

impl<F: DynFileSystem> DynFileSystem for FolderSetFs<F> {
    fn lookup(&self, ctx: Context, parent: u64, name: &CStr) -> io::Result<Entry> {
        if parent == ROOT {
            let j = self.entry(name).ok_or_else(|| err(libc::ENOENT))?;
            let (mut attr, _) = self.folders[j].getattr(ctx, ROOT, None)?;
            attr.st_ino = pack(j, ROOT)?;
            return Ok(Entry {
                inode: attr.st_ino,
                generation: ROOT,
                attr,
                attr_flags: 0,
                attr_timeout: ZERO,
                entry_timeout: ZERO,
            });
        }
        let (j, folder, inner) = self.folder(parent)?;
        let mut entry = folder.lookup(ctx, inner, name)?;
        let outer = match pack(j, entry.inode) {
            Ok(outer) => outer,
            Err(e) => {
                // The kernel never sees this node, so it never forgets it.
                folder.forget(ctx, entry.inode, 1);
                return Err(e);
            }
        };
        entry.inode = outer;
        entry.attr.st_ino = outer;
        Ok(entry)
    }

    fn forget(&self, ctx: Context, node: u64, count: u64) {
        if let Ok((_, folder, inner)) = self.folder(node) {
            folder.forget(ctx, inner, count);
        }
    }

    fn getattr(&self, ctx: Context, node: u64, h: Option<u64>) -> io::Result<(stat64, Duration)> {
        if node == ROOT {
            if h.is_some() {
                return Err(err(libc::EBADF));
            }
            return Ok((root_attr(), ZERO));
        }
        let (j, folder, inner) = self.folder(node)?;
        let h = h.map(|h| Self::handle(j, h)).transpose()?;
        let (mut attr, ttl) = folder.getattr(ctx, inner, h)?;
        attr.st_ino = node;
        Ok((attr, ttl))
    }

    fn open(
        &self,
        ctx: Context,
        node: u64,
        kill: bool,
        flags: u32,
    ) -> io::Result<(Option<u64>, OpenOptions)> {
        if node == ROOT {
            return Err(err(libc::EISDIR));
        }
        let (j, folder, inner) = self.folder(node)?;
        let (h, opts) = folder.open(ctx, inner, kill, flags)?;
        let h = h
            .map(|h| {
                pack(j, h).inspect_err(|_| {
                    let _ = folder.release(ctx, inner, flags, h, false, false, None);
                })
            })
            .transpose()?;
        Ok((h, opts))
    }

    fn read(
        &self,
        ctx: Context,
        node: u64,
        h: u64,
        w: &mut dyn ZeroCopyWriter,
        size: u32,
        offset: u64,
        lock_owner: Option<u64>,
        flags: u32,
    ) -> io::Result<usize> {
        if node == ROOT {
            return Err(err(libc::EISDIR));
        }
        let (j, folder, inner) = self.folder(node)?;
        let h = Self::handle(j, h)?;
        folder.read(ctx, inner, h, w, size, offset, lock_owner, flags)
    }

    fn release(
        &self,
        ctx: Context,
        node: u64,
        flags: u32,
        h: u64,
        flush: bool,
        flock_release: bool,
        lock_owner: Option<u64>,
    ) -> io::Result<()> {
        if node == ROOT {
            return Err(err(libc::EBADF));
        }
        let (j, folder, inner) = self.folder(node)?;
        let h = Self::handle(j, h)?;
        folder.release(ctx, inner, flags, h, flush, flock_release, lock_owner)
    }

    /// The root is lookup only: no listing of the folders.
    fn opendir(
        &self,
        ctx: Context,
        node: u64,
        flags: u32,
    ) -> io::Result<(Option<u64>, OpenOptions)> {
        if node == ROOT {
            return Err(err(libc::EACCES));
        }
        let (j, folder, inner) = self.folder(node)?;
        let (h, opts) = folder.opendir(ctx, inner, flags)?;
        let h = h
            .map(|h| {
                pack(j, h).inspect_err(|_| {
                    let _ = folder.releasedir(ctx, inner, flags, h);
                })
            })
            .transpose()?;
        Ok((h, opts))
    }

    fn readdir_for_each(
        &self,
        ctx: Context,
        node: u64,
        h: u64,
        size: u32,
        offset: u64,
        add: &mut AddDirEntry<'_>,
    ) -> io::Result<()> {
        if node == ROOT {
            return Err(err(libc::EBADF));
        }
        let (j, folder, inner) = self.folder(node)?;
        let h = Self::handle(j, h)?;
        // Offsets are per directory handle: only the inode is the set's.
        folder.readdir_for_each(ctx, inner, h, size, offset, &mut |e: DirEntry<'_>| {
            add(DirEntry {
                ino: pack(j, e.ino)?,
                ..e
            })
        })
    }

    fn releasedir(&self, ctx: Context, node: u64, flags: u32, h: u64) -> io::Result<()> {
        if node == ROOT {
            return Err(err(libc::EBADF));
        }
        let (j, folder, inner) = self.folder(node)?;
        folder.releasedir(ctx, inner, flags, Self::handle(j, h)?)
    }

    fn access(&self, ctx: Context, node: u64, mask: u32) -> io::Result<()> {
        if node != ROOT {
            let (_, folder, inner) = self.folder(node)?;
            return folder.access(ctx, inner, mask);
        }
        if mask & libc::W_OK as u32 != 0 {
            return Err(err(libc::EROFS));
        }
        if mask & !((libc::R_OK | libc::X_OK) as u32) != 0 {
            return Err(err(libc::EACCES));
        }
        Ok(())
    }

    fn statfs(&self, _: Context, _: u64) -> io::Result<statvfs64> {
        Ok(synthetic_statfs())
    }

    fn destroy(&self) {
        for folder in &self.folders {
            folder.destroy();
        }
    }

    // Read-only calls of one folder go to that folder, handle checked.
    fn readlink(&self, ctx: Context, node: u64) -> io::Result<Vec<u8>> {
        let (_, folder, inner) = self.folder(node)?;
        folder.readlink(ctx, inner)
    }
    fn getxattr(
        &self,
        ctx: Context,
        node: u64,
        name: &CStr,
        size: u32,
    ) -> io::Result<GetxattrReply> {
        if node == ROOT {
            return Err(err(libc::ENOSYS));
        }
        let (_, folder, inner) = self.folder(node)?;
        folder.getxattr(ctx, inner, name, size)
    }
    fn listxattr(&self, ctx: Context, node: u64, size: u32) -> io::Result<ListxattrReply> {
        if node == ROOT {
            return Err(err(libc::ENOSYS));
        }
        let (_, folder, inner) = self.folder(node)?;
        folder.listxattr(ctx, inner, size)
    }
    fn flush(&self, ctx: Context, node: u64, h: u64, lock_owner: u64) -> io::Result<()> {
        let (j, folder, inner) = self.folder(node)?;
        folder.flush(ctx, inner, Self::handle(j, h)?, lock_owner)
    }
    fn fsync(&self, ctx: Context, node: u64, datasync: bool, h: u64) -> io::Result<()> {
        let (j, folder, inner) = self.folder(node)?;
        folder.fsync(ctx, inner, datasync, Self::handle(j, h)?)
    }
    fn fsyncdir(&self, ctx: Context, node: u64, datasync: bool, h: u64) -> io::Result<()> {
        let (j, folder, inner) = self.folder(node)?;
        folder.fsyncdir(ctx, inner, datasync, Self::handle(j, h)?)
    }
    fn lseek(&self, ctx: Context, node: u64, h: u64, offset: u64, whence: u32) -> io::Result<u64> {
        let (j, folder, inner) = self.folder(node)?;
        folder.lseek(ctx, inner, Self::handle(j, h)?, offset, whence)
    }

    // Always read-only, whatever a folder would answer.
    fn setattr(
        &self,
        _: Context,
        _: u64,
        _: stat64,
        _: Option<u64>,
        _: SetattrValid,
    ) -> io::Result<(stat64, Duration)> {
        Err(err(libc::EROFS))
    }
    fn symlink(&self, _: Context, _: &CStr, _: u64, _: &CStr, _: Extensions) -> io::Result<Entry> {
        Err(err(libc::EROFS))
    }
    fn mknod(
        &self,
        _: Context,
        _: u64,
        _: &CStr,
        _: u32,
        _: u32,
        _: u32,
        _: Extensions,
    ) -> io::Result<Entry> {
        Err(err(libc::EROFS))
    }
    fn mkdir(
        &self,
        _: Context,
        _: u64,
        _: &CStr,
        _: u32,
        _: u32,
        _: Extensions,
    ) -> io::Result<Entry> {
        Err(err(libc::EROFS))
    }
    fn unlink(&self, _: Context, _: u64, _: &CStr) -> io::Result<()> {
        Err(err(libc::EROFS))
    }
    fn rmdir(&self, _: Context, _: u64, _: &CStr) -> io::Result<()> {
        Err(err(libc::EROFS))
    }
    fn rename(&self, _: Context, _: u64, _: &CStr, _: u64, _: &CStr, _: u32) -> io::Result<()> {
        Err(err(libc::EROFS))
    }
    fn link(&self, _: Context, _: u64, _: u64, _: &CStr) -> io::Result<Entry> {
        Err(err(libc::EROFS))
    }
    fn create(
        &self,
        _: Context,
        _: u64,
        _: &CStr,
        _: u32,
        _: bool,
        _: u32,
        _: u32,
        _: Extensions,
    ) -> io::Result<(Entry, Option<u64>, OpenOptions)> {
        Err(err(libc::EROFS))
    }
    fn write(
        &self,
        _: Context,
        _: u64,
        _: u64,
        _: &mut dyn ZeroCopyReader,
        _: u32,
        _: u64,
        _: Option<u64>,
        _: bool,
        _: bool,
        _: u32,
    ) -> io::Result<usize> {
        Err(err(libc::EROFS))
    }
    fn fallocate(&self, _: Context, _: u64, _: u64, _: u32, _: u64, _: u64) -> io::Result<()> {
        Err(err(libc::EROFS))
    }
    fn setxattr(&self, _: Context, _: u64, _: &CStr, _: &[u8], _: u32) -> io::Result<()> {
        Err(err(libc::EROFS))
    }
    fn removexattr(&self, _: Context, _: u64, _: &CStr) -> io::Result<()> {
        Err(err(libc::EROFS))
    }
}

// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! The real virtio-fs server lends the current request cursor, never the
//! guest memory mapping. File descriptors for grants stay on the host.
use super::{Client, client::Slot};
use iii_filesystem::{
    Context, DynFileSystem, Entry, OpenOptions, ZeroCopyReader, ZeroCopyWriter, stat64,
};
use std::{ffi::CStr, io, sync::Arc, time::Duration};

const ROOT: u64 = 1;
const LEAF: u64 = 2;

impl Client {
    pub(crate) fn export(self: &Arc<Self>, index: usize) -> io::Result<Box<dyn DynFileSystem>> {
        let slot = self.slot(index)?;
        slot.size()?; // Round trip for this generation, slot and immutable mode.
        Ok(Box::new(Export(slot)))
    }
    /// The one `files` device: root inode 1 (0555, lookup only), entry
    /// `"{i}"` is slot `i` at inode `i + 2`, in its own mode. Confirms every
    /// slot before it returns.
    #[allow(dead_code)] // TODO(A): replaces `export`.
    pub(crate) fn export_set(self: &Arc<Self>) -> io::Result<Box<dyn DynFileSystem>> {
        todo!("A: one DynFileSystem for every slot")
    }
}

struct Export(Slot);
impl Export {
    fn attr(&self, ino: u64) -> io::Result<stat64> {
        // SAFETY: stat64 is a plain C aggregate; no host metadata is forwarded.
        let mut stat: stat64 = unsafe { std::mem::zeroed() };
        match ino {
            ROOT => {
                self.0.size()?;
                stat.st_mode = libc::S_IFDIR | 0o555;
                stat.st_nlink = 2;
            }
            LEAF => {
                stat.st_size = self
                    .0
                    .size()?
                    .try_into()
                    .map_err(|_| io::Error::from_raw_os_error(libc::EOVERFLOW))?;
                stat.st_mode = libc::S_IFREG | if self.0.read_only() { 0o444 } else { 0o666 };
                stat.st_nlink = 1;
            }
            _ => return Err(io::Error::from_raw_os_error(libc::ENOENT)),
        }
        stat.st_ino = ino;
        Ok(stat)
    }
}

impl DynFileSystem for Export {
    fn getattr(&self, _: Context, ino: u64, _: Option<u64>) -> io::Result<(stat64, Duration)> {
        Ok((self.attr(ino)?, Duration::ZERO))
    }
    fn lookup(&self, _: Context, parent: u64, name: &CStr) -> io::Result<Entry> {
        if parent != ROOT || name != c"file" {
            return Err(io::Error::from_raw_os_error(libc::ENOENT));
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
            return Err(io::Error::from_raw_os_error(libc::ENOENT));
        }
        if kill_priv {
            return Err(io::Error::from_raw_os_error(libc::EOPNOTSUPP));
        }
        Ok((Some(self.0.open(flags)?), OpenOptions::DIRECT_IO))
    }
    fn read(
        &self,
        _: Context,
        ino: u64,
        handle: u64,
        out: &mut dyn ZeroCopyWriter,
        size: u32,
        offset: u64,
        _: Option<u64>,
        _: u32,
    ) -> io::Result<usize> {
        if ino != LEAF {
            return Err(io::Error::from_raw_os_error(libc::EBADF));
        }
        let sink = out
            .as_sequential_writer()
            .ok_or_else(|| io::Error::from_raw_os_error(libc::EOPNOTSUPP))?;
        // The slot validates the terminal count against the u32 request.
        Ok(self.0.read_into(handle, offset, size.into(), sink)? as usize)
    }
    fn write(
        &self,
        _: Context,
        ino: u64,
        handle: u64,
        input: &mut dyn ZeroCopyReader,
        size: u32,
        offset: u64,
        _: Option<u64>,
        delayed: bool,
        _kill_priv: bool,
        _: u32,
    ) -> io::Result<usize> {
        if ino != LEAF {
            return Err(io::Error::from_raw_os_error(libc::EBADF));
        }
        if self.0.read_only() {
            return Err(io::Error::from_raw_os_error(libc::EROFS));
        }
        // Linux sets kill_priv on every direct write by a caller without
        // CAP_FSETID, so it is the normal case. The host applies the rule.
        if delayed {
            return Err(io::Error::from_raw_os_error(libc::EOPNOTSUPP));
        }
        let source = input
            .as_sequential_reader()
            .ok_or_else(|| io::Error::from_raw_os_error(libc::EOPNOTSUPP))?;
        Ok(self.0.write_from(handle, offset, size.into(), source)? as usize)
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
        if ino != LEAF {
            return Err(io::Error::from_raw_os_error(libc::EBADF));
        }
        self.0.release(handle)
    }
    fn opendir(&self, _: Context, _: u64, _: u32) -> io::Result<(Option<u64>, OpenOptions)> {
        Err(io::Error::from_raw_os_error(libc::EOPNOTSUPP))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sealed::exact_file::Owner;
    use iii_filesystem::GrantMode;
    use std::{fs::File, os::unix::fs::FileExt};

    // Interface test only. The vendored dependency separately exercises its
    // concrete descriptor chain, including the ends of the readable/writable regions.
    struct In<'a>(&'a [u8]);
    impl ZeroCopyReader for In<'_> {
        fn as_sequential_reader(&mut self) -> Option<&mut dyn io::Read> {
            Some(&mut self.0)
        }
        fn read_to(&mut self, _: &File, _: usize, _: u64) -> io::Result<usize> {
            panic!("no file path")
        }
    }
    struct Out(Vec<u8>);
    impl ZeroCopyWriter for Out {
        fn as_sequential_writer(&mut self) -> Option<&mut dyn io::Write> {
            Some(&mut self.0)
        }
        fn write_from(&mut self, _: &File, _: usize, _: u64) -> io::Result<usize> {
            panic!("no file path")
        }
    }
    #[test]
    fn mediated_export_confirms_mode_and_moves_only_the_requested_file_bytes() -> io::Result<()> {
        let file = tempfile::tempfile()?;
        let g = [42; 32];
        let (owner, ends) = Owner::new(g, vec![(file.try_clone()?, GrantMode::ReadWrite)])?;
        let client = Client::new(g, ends, vec![GrantMode::ReadWrite])?;
        let fs = client.export(0)?;
        let ctx = Context {
            uid: 1000,
            gid: 1000,
            pid: 1,
        };
        let h = fs.open(ctx, LEAF, false, 2)?.0.unwrap();
        assert_eq!(
            fs.write(
                ctx,
                LEAF,
                h,
                &mut In(b"abcdef"),
                3,
                5,
                None,
                false,
                false,
                0
            )?,
            3
        );
        let mut out = Out(Vec::new());
        assert_eq!(fs.read(ctx, LEAF, h, &mut out, 8, 5, None, 0)?, 3);
        assert_eq!(out.0, b"abc");
        let mut original = [0; 3];
        file.read_exact_at(&mut original, 5)?;
        assert_eq!(&original, b"abc");
        fs.release(ctx, LEAF, 2, h, false, false, None)?;
        owner.revoke()?;
        owner.drain()?;
        let (owner, ends) = Owner::new(g, vec![(file, GrantMode::ReadOnly)])?;
        assert!(
            Client::new(g, ends, vec![GrantMode::ReadWrite])?
                .export(0)
                .is_err()
        );
        owner.revoke()?;
        owner.drain()
    }

    /// The R7 exact-files order: the host renames `b` and creates a new `b`,
    /// then the unprivileged guest writes 2 MiB + 37 at offset 7 through its
    /// held handle and reads it back. Its kernel sends the virtio-fs chunks
    /// (at most 1 MiB each) with lock owner and KILL_SUIDGID set.
    #[test]
    fn guest_write_to_a_renamed_held_file_goes_to_its_inode_and_kills_set_id() -> io::Result<()> {
        use std::fs::{OpenOptions, Permissions};
        use std::os::unix::fs::PermissionsExt;
        const CHUNK: usize = 1 << 20;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("b");
        std::fs::write(&path, [9; 16])?;
        let held = OpenOptions::new().read(true).write(true).open(&path)?;
        let g = [7; 32];
        let (owner, ends) = Owner::new(g, vec![(held.try_clone()?, GrantMode::ReadWrite)])?;
        let fs = Client::new(g, ends, vec![GrantMode::ReadWrite])?.export(0)?;
        let ctx = Context {
            uid: 1000,
            gid: 1000,
            pid: 1,
        };
        let flags = (libc::O_RDWR | libc::O_LARGEFILE) as u32;
        let h = fs.open(ctx, LEAF, false, flags)?.0.unwrap();
        std::fs::rename(&path, dir.path().join("held-b"))?;
        std::fs::write(&path, [5; 16])?;
        // A held file with set-ID bits: the write must not keep them.
        held.set_permissions(Permissions::from_mode(0o6770))?;
        let payload: Vec<u8> = (0..2 * CHUNK + 37).map(|i| (i % 251) as u8).collect();
        for (i, chunk) in payload.chunks(CHUNK).enumerate() {
            let at = 7 + (i * CHUNK) as u64;
            let n = fs.write(
                ctx,
                LEAF,
                h,
                &mut In(chunk),
                chunk.len() as u32,
                at,
                Some(1),
                false,
                true,
                flags,
            )?;
            assert_eq!(n, chunk.len());
        }
        let mut back = Out(Vec::new());
        while back.0.len() < payload.len() {
            let left = (payload.len() - back.0.len()).min(CHUNK) as u32;
            let at = 7 + back.0.len() as u64;
            assert!(fs.read(ctx, LEAF, h, &mut back, left, at, Some(1), flags)? > 0);
        }
        assert_eq!(back.0, payload);
        fs.release(ctx, LEAF, flags, h, false, false, Some(1))?;
        let mut expected = vec![9; 7];
        expected.extend_from_slice(&payload);
        assert_eq!(std::fs::read(dir.path().join("held-b"))?, expected);
        assert_eq!(std::fs::read(&path)?, [5; 16]);
        assert_eq!(held.metadata()?.permissions().mode() & 0o7777, 0o770);
        owner.revoke()?;
        owner.drain()
    }

    #[test]
    fn a_write_keeps_set_group_id_without_group_execute() -> io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let file = tempfile::tempfile()?;
        file.set_permissions(std::fs::Permissions::from_mode(0o2660))?;
        let g = [8; 32];
        let (owner, ends) = Owner::new(g, vec![(file.try_clone()?, GrantMode::ReadWrite)])?;
        let fs = Client::new(g, ends, vec![GrantMode::ReadWrite])?.export(0)?;
        let ctx = Context {
            uid: 1000,
            gid: 1000,
            pid: 1,
        };
        let h = fs.open(ctx, LEAF, false, 2)?.0.unwrap();
        assert_eq!(
            fs.write(ctx, LEAF, h, &mut In(b"x"), 1, 0, None, false, true, 2)?,
            1
        );
        assert_eq!(file.metadata()?.permissions().mode() & 0o7777, 0o2660);
        owner.revoke()?;
        owner.drain()
    }
}

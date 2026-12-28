// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! The real virtio-fs server lends the current request cursor, never the
//! guest memory mapping. File descriptors for grants stay on the host.
//! Every error reaches the guest as its Linux errno (macOS, R8: the host's
//! and the owner's errnos are mapped; `iii_filesystem::linux_errno`).
use super::{Client, client::Slot};
use iii_filesystem::{
    Context, DynFileSystem, Entry, OpenOptions, SetattrValid, ZeroCopyReader, ZeroCopyWriter,
    stat64,
};
use std::{ffi::CStr, io, sync::Arc, time::Duration};

const ROOT: u64 = 1;
/// The inode of entry 0 of the set.
const LEAF: u64 = 2;

/// The FUSE error for the host errno `code`.
fn errno(code: i32) -> io::Error {
    io::Error::from_raw_os_error(iii_filesystem::linux_errno(code))
}

/// A slot's host error (its own, or the owner's errno) as a FUSE error.
fn linux(e: io::Error) -> io::Error {
    errno(e.raw_os_error().unwrap_or(libc::EIO))
}

impl Client {
    /// The one `files` device: root inode 1 (0555, lookup only), entry
    /// `"{i}"` is slot `i` at inode `i + 2`, in its own mode. Confirms every
    /// slot before it returns.
    pub(crate) fn export_set(self: &Arc<Self>) -> io::Result<Box<dyn DynFileSystem>> {
        if self.len() == 0 {
            return Err(errno(libc::EINVAL));
        }
        let slots = (0..self.len())
            .map(|i| {
                let slot = self.slot(i)?;
                slot.size()?; // This generation, slot and immutable mode.
                Ok(slot)
            })
            .collect::<io::Result<Vec<_>>>()?;
        Ok(Box::new(ExportSet(slots)))
    }
}

/// Every slot of one generation under one root. No listing: a name is
/// found only by lookup, as the canonical decimal of its index.
struct ExportSet(Vec<Slot>);
impl ExportSet {
    fn entry(&self, ino: u64) -> Option<&Slot> {
        let i = usize::try_from(ino.checked_sub(LEAF)?).ok()?;
        self.0.get(i)
    }
    fn index(&self, name: &CStr) -> Option<usize> {
        let name = name.to_str().ok()?;
        let canonical = name == "0" || !name.starts_with('0');
        let digits = !name.is_empty() && name.bytes().all(|b| b.is_ascii_digit());
        let i: usize = (canonical && digits).then(|| name.parse().ok())??;
        (i < self.0.len()).then_some(i)
    }
    fn attr(&self, ino: u64) -> io::Result<stat64> {
        // SAFETY: stat64 is a plain C aggregate; no host metadata is forwarded.
        let mut stat: stat64 = unsafe { std::mem::zeroed() };
        if ino == ROOT {
            self.0[0].size().map_err(linux)?; // The lane is still live for this generation.
            stat.st_mode = libc::S_IFDIR | 0o555;
            stat.st_nlink = 2;
        } else {
            let slot = self.entry(ino).ok_or_else(|| errno(libc::ENOENT))?;
            stat.st_size = slot
                .size()
                .map_err(linux)?
                .try_into()
                .map_err(|_| errno(libc::EOVERFLOW))?;
            stat.st_mode = libc::S_IFREG | if slot.read_only() { 0o444 } else { 0o666 };
            stat.st_nlink = 1;
        }
        stat.st_ino = ino;
        Ok(stat)
    }
}

impl DynFileSystem for ExportSet {
    fn getattr(&self, _: Context, ino: u64, _: Option<u64>) -> io::Result<(stat64, Duration)> {
        Ok((self.attr(ino)?, Duration::ZERO))
    }
    fn lookup(&self, _: Context, parent: u64, name: &CStr) -> io::Result<Entry> {
        let i = (parent == ROOT)
            .then(|| self.index(name))
            .flatten()
            .ok_or_else(|| errno(libc::ENOENT))?;
        let inode = LEAF + i as u64;
        Ok(Entry {
            inode,
            generation: 0,
            attr: self.attr(inode)?,
            attr_flags: 0,
            attr_timeout: Duration::ZERO,
            entry_timeout: Duration::ZERO,
        })
    }
    /// The size alone is a truncate, which the owner decides; no other
    /// attribute changes. A read-only slot is EROFS first. Rev 3.5e: a mode
    /// that grants a set-ID privilege (`grants_set_id`) is EPERM, decided
    /// here with no owner query; any other change is ENOSYS (a write's
    /// killpriv SETATTR among them). The export answers the same on both
    /// boundaries. In the jail, the guest filter refuses a set-ID chmod
    /// before it. In the VM, the export shows uid 0 to worker 65534, so the
    /// guest kernel (`default_permissions`) refuses every chmod first: there
    /// only the unit tests prove this rule.
    fn setattr(
        &self,
        _: Context,
        ino: u64,
        attr: stat64,
        handle: Option<u64>,
        valid: SetattrValid,
    ) -> io::Result<(stat64, Duration)> {
        if self.entry(ino).is_some_and(Slot::read_only) {
            return Err(errno(libc::EROFS));
        }
        // Linux adds KILL_SUIDGID as on a write; the owner applies the rule.
        if let Some(slot) = self.entry(ino)
            && valid - SetattrValid::KILL_SUIDGID == SetattrValid::SIZE
        {
            slot.truncate(handle, attr.st_size as u64).map_err(linux)?;
            return Ok((self.attr(ino)?, Duration::ZERO));
        }
        // `mode_t` is u16 on macOS.
        #[allow(clippy::useless_conversion)]
        let mode = u32::from(attr.st_mode);
        if valid.contains(SetattrValid::MODE) && iii_filesystem::grants_set_id(mode) {
            return Err(errno(libc::EPERM));
        }
        Err(errno(libc::ENOSYS))
    }
    fn open(
        &self,
        _: Context,
        ino: u64,
        kill_priv: bool,
        flags: u32,
    ) -> io::Result<(Option<u64>, OpenOptions)> {
        let slot = self.entry(ino).ok_or_else(|| errno(libc::ENOENT))?;
        if kill_priv {
            return Err(errno(libc::EOPNOTSUPP));
        }
        Ok((
            Some(slot.open(flags).map_err(linux)?),
            OpenOptions::DIRECT_IO,
        ))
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
        let slot = self.entry(ino).ok_or_else(|| errno(libc::EBADF))?;
        let sink = out
            .as_sequential_writer()
            .ok_or_else(|| errno(libc::EOPNOTSUPP))?;
        // The slot validates the terminal count against the u32 request.
        Ok(slot
            .read_into(handle, offset, size.into(), sink)
            .map_err(linux)? as usize)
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
        let slot = self.entry(ino).ok_or_else(|| errno(libc::EBADF))?;
        if slot.read_only() {
            return Err(errno(libc::EROFS));
        }
        // Linux sets kill_priv on every direct write by a caller without
        // CAP_FSETID, so it is the normal case. The host applies the rule.
        if delayed {
            return Err(errno(libc::EOPNOTSUPP));
        }
        let source = input
            .as_sequential_reader()
            .ok_or_else(|| errno(libc::EOPNOTSUPP))?;
        Ok(slot
            .write_from(handle, offset, size.into(), source)
            .map_err(linux)? as usize)
    }
    fn fsync(&self, _: Context, ino: u64, data_only: bool, handle: u64) -> io::Result<()> {
        self.entry(ino)
            .ok_or_else(|| errno(libc::EBADF))?
            .sync(handle, data_only)
            .map_err(linux)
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
        self.entry(ino)
            .ok_or_else(|| errno(libc::EBADF))?
            .release(handle)
            .map_err(linux)
    }
    fn opendir(&self, _: Context, _: u64, _: u32) -> io::Result<(Option<u64>, OpenOptions)> {
        Err(errno(libc::EOPNOTSUPP))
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
        let fs = client.export_set()?;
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
        // The owner's hello states read-only: a read-write claim never
        // becomes a client.
        let (owner, ends) = Owner::new(g, vec![(file, GrantMode::ReadOnly)])?;
        let claimed = Client::new(g, ends, vec![GrantMode::ReadWrite]);
        assert_eq!(
            claimed.err().and_then(|e| e.raw_os_error()),
            Some(libc::EACCES)
        );
        owner.revoke()?;
        owner.drain()
    }

    fn ctx() -> Context {
        Context {
            uid: 1000,
            gid: 1000,
            pid: 1,
        }
    }
    /// The host errno a FUSE error stands for (macOS: from its Linux value).
    fn code<T>(r: io::Result<T>) -> Option<i32> {
        let got = r.err().and_then(|e| e.raw_os_error())?;
        // macOS: ENOTSUP and EOPNOTSUPP both reach the guest as one value.
        if got == iii_filesystem::linux_errno(libc::EOPNOTSUPP) {
            return Some(libc::EOPNOTSUPP);
        }
        (1..200)
            .find(|&host| iii_filesystem::linux_errno(host) == got)
            .or(Some(got))
    }

    /// One SETATTR of `mode` (and size 0) on `ino`: its errno.
    fn setattr(fs: &dyn DynFileSystem, ino: u64, mode: u32, valid: SetattrValid) -> Option<i32> {
        // SAFETY: stat64 is a plain C aggregate.
        let mut attr: stat64 = unsafe { std::mem::zeroed() };
        // `mode_t` is u16 on macOS; these modes fit.
        #[allow(clippy::unnecessary_cast)]
        let host = (libc::S_IFREG as u32 | mode) as libc::mode_t;
        attr.st_mode = host;
        code(fs.setattr(ctx(), ino, attr, None, valid))
    }

    /// Rev 3.5e: on any host mode, a chmod of a read-write exact file that
    /// grants a set-ID privilege is EPERM, also with SIZE in the same
    /// request. Any other mode, as the killpriv 02745 of a write to a 06745
    /// file, is ENOSYS. The host file never changes.
    #[test]
    fn a_chmod_that_grants_set_id_is_eperm_on_any_host_mode() -> io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let file = tempfile::tempfile()?;
        file.write_all_at(b"kept", 0)?;
        let g = [5; 32];
        let (owner, ends) = Owner::new(g, vec![(file.try_clone()?, GrantMode::ReadWrite)])?;
        let fs = Client::new(g, ends, vec![GrantMode::ReadWrite])?.export_set()?;
        let both = SetattrValid::MODE | SetattrValid::SIZE;
        for host in [0o644, 0o2755, 0o4755, 0o6755, 0o6745] {
            file.set_permissions(std::fs::Permissions::from_mode(host))?;
            assert_eq!(file.metadata()?.permissions().mode() & 0o7777, host);
            for (mode, answer) in [
                (0o4755, libc::EPERM),
                (0o4644, libc::EPERM),
                (0o2755, libc::EPERM),
                (0o6755, libc::EPERM),
                (0o2775, libc::EPERM),
                (0o2745, libc::ENOSYS),
                (0o2644, libc::ENOSYS),
                (0o755, libc::ENOSYS),
                (0o644, libc::ENOSYS),
            ] {
                for valid in [SetattrValid::MODE, both] {
                    let got = setattr(&*fs, LEAF, mode, valid);
                    assert_eq!(got, Some(answer), "{host:o} to {mode:o}, {valid:?}");
                    let meta = file.metadata()?;
                    assert_eq!(meta.permissions().mode() & 0o7777, host);
                    assert_eq!(meta.len(), 4);
                }
            }
        }
        owner.revoke()?;
        owner.drain()
    }

    /// A SETATTR of the size alone is a truncate of a read-write exact file,
    /// by name or by a handle that may write; the answer has the new size.
    /// With an owner, a mode or a time in the same request it is ENOSYS.
    #[test]
    fn a_setattr_of_the_size_alone_truncates() -> io::Result<()> {
        let file = tempfile::tempfile()?;
        file.write_all_at(b"0123456789", 0)?;
        let g = [9; 32];
        let (owner, ends) = Owner::new(g, vec![(file.try_clone()?, GrantMode::ReadWrite)])?;
        let fs = Client::new(g, ends, vec![GrantMode::ReadWrite])?.export_set()?;
        let truncate = |size, handle, valid| {
            // SAFETY: stat64 is a plain C aggregate.
            let mut attr: stat64 = unsafe { std::mem::zeroed() };
            attr.st_size = size;
            fs.setattr(ctx(), LEAF, attr, handle, valid)
        };
        let size = SetattrValid::SIZE;
        for with in [
            SetattrValid::MODE,
            SetattrValid::UID,
            SetattrValid::GID,
            SetattrValid::ATIME,
            SetattrValid::MTIME,
            SetattrValid::ATIME_NOW,
            SetattrValid::MTIME_NOW,
            SetattrValid::CTIME,
        ] {
            let got = code(truncate(0, None, size | with));
            assert_eq!(got, Some(libc::ENOSYS), "{with:?}");
        }
        let reader = fs.open(ctx(), LEAF, false, 0)?.0;
        let writer = fs.open(ctx(), LEAF, false, 2)?.0;
        assert_eq!(code(truncate(0, reader, size)), Some(libc::EBADF));
        assert_eq!(code(truncate(-1, None, size)), Some(libc::EOVERFLOW));
        assert_eq!(file.metadata()?.len(), 10);
        // Linux adds KILL_SUIDGID for a caller without CAP_FSETID.
        for (len, handle) in [(3, writer), (7, None), (0, writer)] {
            for valid in [size, size | SetattrValid::KILL_SUIDGID] {
                assert_eq!(truncate(len, handle, valid)?.0.st_size, len);
                assert_eq!(file.metadata()?.len(), len as u64);
            }
        }
        owner.revoke()?;
        owner.drain()
    }

    /// A read-only exact slot refuses every SETATTR with EROFS before any
    /// other rule, as a read-only folder does. The host file never changes.
    #[test]
    fn a_read_only_slot_refuses_every_setattr_with_erofs() -> io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let file = tempfile::tempfile()?;
        file.write_all_at(b"kept", 0)?;
        file.set_permissions(std::fs::Permissions::from_mode(0o644))?;
        let g = [6; 32];
        let (owner, ends) = Owner::new(g, vec![(file.try_clone()?, GrantMode::ReadOnly)])?;
        let fs = Client::new(g, ends, vec![GrantMode::ReadOnly])?.export_set()?;
        for valid in [
            SetattrValid::MODE,
            SetattrValid::SIZE,
            SetattrValid::MODE | SetattrValid::SIZE,
        ] {
            for mode in [0o4755, 0o755] {
                let got = setattr(&*fs, LEAF, mode, valid);
                assert_eq!(got, Some(libc::EROFS), "{mode:o}, {valid:?}");
            }
        }
        let meta = file.metadata()?;
        assert_eq!(meta.permissions().mode() & 0o7777, 0o644);
        assert_eq!(meta.len(), 4);
        owner.revoke()?;
        owner.drain()
    }

    /// The many-files lane: 1024 slots, read-write iff `i % 64 == 0`. Each
    /// entry is found by its decimal name only, at inode `i + 2`, in its
    /// own mode, and reads its own file.
    #[test]
    fn one_export_serves_every_slot_by_its_decimal_name() -> io::Result<()> {
        use iii_supervisor::sealed_gate::entry_name;
        const MANY: usize = 1024;
        crate::sealed::exact_file::reserve_descriptors(MANY)?;
        let mode = |i: usize| {
            if i.is_multiple_of(64) {
                GrantMode::ReadWrite
            } else {
                GrantMode::ReadOnly
            }
        };
        let files = (0..MANY)
            .map(|i| {
                let file = tempfile::tempfile()?;
                file.write_all_at(format!("file {i}").as_bytes(), 0)?;
                Ok((file, mode(i)))
            })
            .collect::<io::Result<Vec<_>>>()?;
        let g = [3; 32];
        let (owner, ends) = Owner::new(g, files)?;
        let fs = Client::new(g, ends, (0..MANY).map(mode).collect())?.export_set()?;
        let root = fs.getattr(ctx(), ROOT, None)?.0;
        assert_eq!(root.st_mode, libc::S_IFDIR | 0o555);
        assert_eq!(code(fs.opendir(ctx(), ROOT, 0)), Some(libc::EOPNOTSUPP));
        for i in 0..MANY {
            let name = std::ffi::CString::new(entry_name(i as u32)).unwrap();
            let entry = fs.lookup(ctx(), ROOT, &name)?;
            let ino = i as u64 + 2;
            assert_eq!(entry.inode, ino);
            let perm = if i % 64 == 0 { 0o666 } else { 0o444 };
            assert_eq!(entry.attr.st_mode, libc::S_IFREG | perm, "{i}");
            assert_eq!(entry.attr_timeout, Duration::ZERO);
            assert_eq!(entry.entry_timeout, Duration::ZERO);
            let h = fs.open(ctx(), ino, false, 0)?.0.unwrap();
            let mut out = Out(Vec::new());
            fs.read(ctx(), ino, h, &mut out, 64, 0, None, 0)?;
            assert_eq!(out.0, format!("file {i}").as_bytes());
            fs.release(ctx(), ino, 0, h, false, false, None)?;
        }
        // Only canonical names of existing slots, only under the root.
        for name in [
            c"1024",
            c"01",
            c"00",
            c"+1",
            c"-1",
            c" 1",
            c"1 ",
            c"",
            c"file",
            c"0x1",
            c"99999999999999999999",
        ] {
            assert_eq!(
                code(fs.lookup(ctx(), ROOT, name)),
                Some(libc::ENOENT),
                "{name:?}"
            );
        }
        assert_eq!(code(fs.lookup(ctx(), 2, c"0")), Some(libc::ENOENT));
        for ino in [0, 1026, u64::MAX] {
            assert_eq!(code(fs.getattr(ctx(), ino, None)), Some(libc::ENOENT));
            assert_eq!(code(fs.open(ctx(), ino, false, 0)), Some(libc::ENOENT));
        }
        // A read-only entry refuses a write open and a write.
        assert_eq!(code(fs.open(ctx(), 3, false, 2)), Some(libc::EROFS));
        let h = fs.open(ctx(), 3, false, 0)?.0.unwrap();
        let write = fs.write(ctx(), 3, h, &mut In(b"x"), 1, 0, None, false, true, 0);
        assert_eq!(code(write), Some(libc::EROFS));
        // A handle of one entry is no handle of another.
        let mut out = Out(Vec::new());
        assert!(fs.read(ctx(), 4, h, &mut out, 1, 0, None, 0).is_err());
        fs.release(ctx(), 3, 0, h, false, false, None)?;
        // A read-write entry writes its own file.
        let h = fs.open(ctx(), 2 + 64, false, 2)?.0.unwrap();
        assert_eq!(
            fs.write(ctx(), 66, h, &mut In(b"F"), 1, 0, None, false, true, 2)?,
            1
        );
        let mut out = Out(Vec::new());
        fs.read(ctx(), 66, h, &mut out, 64, 0, None, 0)?;
        assert_eq!(out.0, b"File 64");
        fs.release(ctx(), 66, 2, h, false, false, None)?;
        owner.revoke()?;
        assert!(fs.getattr(ctx(), ROOT, None).is_err());
        owner.drain()
    }

    /// The set confirms every slot: one wrong mode or a slot the owner does
    /// not hold refuses the whole export.
    #[test]
    fn the_export_set_confirms_every_slot_before_it_serves() -> io::Result<()> {
        use GrantMode::{ReadOnly, ReadWrite};
        let g = [4; 32];
        for (granted, claimed) in [
            (vec![ReadOnly, ReadOnly], vec![ReadOnly, ReadWrite]),
            (vec![ReadOnly], vec![ReadOnly, ReadOnly]),
            (vec![], vec![]),
        ] {
            let files = granted
                .iter()
                .map(|&m| Ok((tempfile::tempfile()?, m)))
                .collect::<io::Result<Vec<_>>>()?;
            let (owner, ends) = Owner::new(g, files)?;
            let served = Client::new(g, ends, claimed.clone()).and_then(|c| c.export_set());
            assert!(served.is_err(), "{granted:?} {claimed:?}");
            owner.revoke()?;
            owner.drain()?;
        }
        Ok(())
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
        let fs = Client::new(g, ends, vec![GrantMode::ReadWrite])?.export_set()?;
        let ctx = Context {
            uid: 1000,
            gid: 1000,
            pid: 1,
        };
        // The guest's Linux flags (macOS hosts run aarch64 guests).
        #[cfg(target_os = "linux")]
        let flags = (libc::O_RDWR | libc::O_LARGEFILE) as u32;
        #[cfg(target_os = "macos")]
        let flags = 2 | 0x20000;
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
        let fs = Client::new(g, ends, vec![GrantMode::ReadWrite])?.export_set()?;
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
        // The host's own rule: Linux keeps a set-group-ID without group
        // execute; macOS clears it on a write too.
        #[cfg(target_os = "linux")]
        let kept = 0o2660;
        #[cfg(target_os = "macos")]
        let kept = 0o660;
        assert_eq!(file.metadata()?.permissions().mode() & 0o7777, kept);
        owner.revoke()?;
        owner.drain()
    }
}

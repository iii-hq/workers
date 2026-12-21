// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! SQLite's lock on the host file, held for the life of a grant. File locks
//! do not cross into the guest, so without it a host program and the guest
//! write one database at the same time and corrupt it. Only a file that is an
//! SQLite database is locked: a program that locks any other file is never
//! in the way of a grant.

use iii_filesystem::GrantMode;
use std::{
    collections::HashSet,
    fs::File,
    io,
    os::{fd::AsRawFd, unix::fs::FileExt},
};

const HEADER: &[u8; 16] = b"SQLite format 3\0";
/// SQLite's lock bytes (`os.h`): pending, reserved, then the shared range.
const PENDING: libc::off_t = 0x4000_0000;
const SHARED: (libc::off_t, libc::off_t) = (PENDING + 2, 510);
const ALL: (libc::off_t, libc::off_t) = (PENDING, 512);

/// One database's lock; unlocks on drop. The lock belongs to the open file
/// description, which the pin of the grant shares: a close is not enough.
pub(crate) struct HostLock(File);
impl Drop for HostLock {
    fn drop(&mut self) {
        let _ = set(&self.0, libc::F_UNLCK as libc::c_short, ALL);
    }
}

/// An OFD lock, so no other close of the file by this process drops it (a
/// POSIX lock would go). It conflicts with SQLite's POSIX locks.
fn set(
    file: &File,
    kind: libc::c_short,
    (start, len): (libc::off_t, libc::off_t),
) -> io::Result<()> {
    // SAFETY: an all-zero flock is valid (`l_pid` must be 0).
    let mut lock: libc::flock = unsafe { std::mem::zeroed() };
    lock.l_type = kind;
    lock.l_whence = libc::SEEK_SET as libc::c_short;
    lock.l_start = start;
    lock.l_len = len;
    // SAFETY: a live descriptor and lock.
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_OFD_SETLK, &lock) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Locks each database of `files`; `guests` are their guest paths. Read-write:
/// every lock byte, so no other SQLite reads or writes it. Read-only: SQLite's
/// shared lock, which writes nothing; the others can read it, but only a WAL
/// writer can commit. The first one that cannot be locked is an error with
/// its index, and no lock stays.
pub(crate) fn lock_databases(
    files: &[(File, GrantMode)],
    guests: &[String],
) -> Result<Vec<HostLock>, (usize, io::Error)> {
    let writable: HashSet<&str> = files
        .iter()
        .zip(guests)
        .filter(|((_, mode), _)| *mode == GrantMode::ReadWrite)
        .map(|(_, guest)| guest.as_str())
        .collect();
    let mut locks = Vec::new();
    for (i, ((file, mode), guest)) in files.iter().zip(guests).enumerate() {
        let new = || {
            *mode == GrantMode::ReadWrite && writable.contains(format!("{guest}-journal").as_str())
        };
        let lock = || {
            if !is_database(file, new)? {
                return Ok(None);
            }
            let held = HostLock(file.try_clone()?);
            match mode {
                GrantMode::ReadWrite => set(file, libc::F_WRLCK as libc::c_short, ALL)?,
                GrantMode::ReadOnly => set(file, libc::F_RDLCK as libc::c_short, SHARED)?,
            }
            Ok(Some(held))
        };
        locks.extend(lock().map_err(|e| (i, e))?);
    }
    Ok(locks)
}

/// SQLite's header, or an empty file that is a `new` database.
fn is_database(file: &File, new: impl Fn() -> bool) -> io::Result<bool> {
    let mut head = [0; HEADER.len()];
    let mut n = 0;
    while n < head.len() {
        match file.read_at(&mut head[n..], n as u64) {
            Ok(0) => break,
            Ok(read) => n += read,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(match n {
        0 => new(),
        n => n == head.len() && head == *HEADER,
    })
}

/// Another program or another grant has the lock.
pub(crate) fn in_use(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(libc::EAGAIN | libc::EACCES))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sealed::exact_file::{Client, Owner};
    use GrantMode::{ReadOnly, ReadWrite};

    /// What a host program's SQLite does: a POSIX lock, on its own open file.
    #[derive(Clone, Copy, Debug)]
    enum Sqlite {
        /// A shared lock: every read, and every WAL connection.
        Read,
        /// The reserved byte: a write transaction starts.
        Begin,
        /// The exclusive lock: the transaction writes the database.
        Commit,
    }
    fn free(path: &std::path::Path, want: Sqlite) -> bool {
        let (kind, start, len) = match want {
            Sqlite::Read => (libc::F_RDLCK, 0x4000_0002, 510),
            Sqlite::Begin => (libc::F_WRLCK, 0x4000_0001, 1),
            Sqlite::Commit => (libc::F_WRLCK, 0x4000_0002, 510),
        };
        posix(path, kind as libc::c_short, start, len)
    }
    /// Takes the lock and drops it again (the file closes).
    fn posix(path: &std::path::Path, kind: libc::c_short, start: i64, len: i64) -> bool {
        let file = File::options().read(true).write(true).open(path).unwrap();
        // SAFETY: an all-zero flock is valid.
        let mut lock: libc::flock = unsafe { std::mem::zeroed() };
        (lock.l_type, lock.l_start, lock.l_len) = (kind, start, len);
        // SAFETY: a live descriptor and lock.
        let got = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETLK, &lock) };
        if got != 0 {
            let e = io::Error::last_os_error().raw_os_error();
            assert!(matches!(e, Some(libc::EAGAIN | libc::EACCES)), "{e:?}");
        }
        got == 0
    }
    const DATABASE: &[u8] = b"SQLite format 3\0 and pages";
    struct Files(tempfile::TempDir);
    impl Files {
        fn new(files: &[(&str, &[u8])]) -> Self {
            let dir = tempfile::tempdir().unwrap();
            for (name, bytes) in files {
                std::fs::write(dir.path().join(name), bytes).unwrap();
            }
            Self(dir)
        }
        fn path(&self, name: &str) -> std::path::PathBuf {
            self.0.path().join(name)
        }
        fn lock(&self, slots: &[(&str, GrantMode)]) -> Result<Vec<HostLock>, (usize, io::Error)> {
            let (files, guests) = self.slots(slots);
            lock_databases(&files, &guests)
        }
        fn slots(&self, slots: &[(&str, GrantMode)]) -> (Vec<(File, GrantMode)>, Vec<String>) {
            slots
                .iter()
                .map(|&(name, mode)| {
                    let mut opts = File::options();
                    let file = opts.read(true).write(mode == ReadWrite);
                    let file = file.open(self.path(name)).unwrap();
                    ((file, mode), format!("/data/{name}"))
                })
                .unzip()
        }
    }

    #[test]
    fn a_host_program_cannot_use_a_database_while_its_read_write_grant_lives() -> io::Result<()> {
        let files = Files::new(&[("a.db", DATABASE)]);
        let db = files.path("a.db");
        assert!(free(&db, Sqlite::Commit));
        let (slots, guests) = files.slots(&[("a.db", ReadWrite)]);
        let locks = lock_databases(&slots, &guests).unwrap();
        let g = [1; 32];
        let (owner, lanes) = Owner::new(g, slots)?;
        owner.hold(locks);
        let slot = Client::new(g, lanes, vec![ReadWrite])?.slot(0)?;
        for want in [Sqlite::Read, Sqlite::Begin, Sqlite::Commit] {
            assert!(!free(&db, want), "{want:?}");
        }
        // The guest still writes; another open and close of the file by this
        // process does not drop the lock, as it drops a POSIX one.
        let h = slot.open(2)?;
        assert_eq!(slot.write_from(h, 0, 4, &mut &b"SQLi"[..])?, 4);
        drop(File::open(&db)?);
        assert!(!free(&db, Sqlite::Read));
        // The grant ends: nothing stays locked, also while its pin lives.
        owner.revoke()?;
        owner.drain()?;
        assert!(free(&db, Sqlite::Commit));
        Ok(())
    }

    #[test]
    fn a_read_only_grant_shares_a_database_with_readers_only() {
        let files = Files::new(&[("a.db", DATABASE)]);
        let db = files.path("a.db");
        let before = std::fs::metadata(&db).unwrap();
        let first = files.lock(&[("a.db", ReadOnly)]).unwrap();
        let second = files.lock(&[("a.db", ReadOnly)]).unwrap();
        for locks in [first, second] {
            assert!(free(&db, Sqlite::Read));
            // A WAL connection writes under a shared lock; without WAL, a
            // transaction starts but cannot reach the database.
            assert!(free(&db, Sqlite::Begin));
            assert!(!free(&db, Sqlite::Commit));
            let (_, e) = files.lock(&[("a.db", ReadWrite)]).err().unwrap();
            assert!(in_use(&e), "{e}");
            drop(locks);
        }
        assert!(free(&db, Sqlite::Commit));
        assert_eq!(std::fs::read(&db).unwrap(), DATABASE);
        let after = std::fs::metadata(&db).unwrap();
        assert_eq!(after.modified().unwrap(), before.modified().unwrap());
    }

    /// A database in use refuses the start, and the locks before it go.
    #[test]
    fn a_database_in_use_is_named_and_leaves_no_lock() {
        let files = Files::new(&[("a.db", DATABASE), ("b.db", DATABASE)]);
        let writer = files.lock(&[("b.db", ReadWrite)]).unwrap();
        for mode in [ReadWrite, ReadOnly] {
            let (index, e) = files
                .lock(&[("a.db", ReadWrite), ("b.db", mode)])
                .err()
                .unwrap();
            assert_eq!(index, 1);
            assert!(in_use(&e), "{e}");
            assert!(free(&files.path("a.db"), Sqlite::Commit));
        }
        drop(writer);
        files
            .lock(&[("a.db", ReadWrite), ("b.db", ReadWrite)])
            .unwrap();
    }

    /// An empty file is a database only with a writable `-journal` beside it.
    /// A program may lock any other file whole, whatever its grant.
    #[test]
    fn only_a_database_is_locked() {
        let files = Files::new(&[
            ("new.db", b""),
            ("new.db-journal", b""),
            ("empty", b""),
            ("ro.db", b""),
            ("ro.db-journal", b""),
            ("notes.txt", b"SQLite format 3 is a file format"),
            ("later", b"\nSQLite format 3\0"),
            ("short", b"SQLite format 3"),
        ]);
        let locks = files
            .lock(&[
                ("new.db", ReadWrite),
                ("new.db-journal", ReadWrite),
                ("empty", ReadWrite),
                ("ro.db", ReadWrite),
                ("ro.db-journal", ReadOnly),
                ("notes.txt", ReadWrite),
                ("later", ReadWrite),
                ("short", ReadOnly),
            ])
            .unwrap();
        assert_eq!(locks.len(), 1);
        assert!(!free(&files.path("new.db"), Sqlite::Read));
        for name in [
            "new.db-journal",
            "empty",
            "ro.db",
            "notes.txt",
            "later",
            "short",
        ] {
            let whole = posix(&files.path(name), libc::F_WRLCK as libc::c_short, 0, 0);
            assert!(whole, "{name}");
        }
    }
}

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
    os::{
        fd::AsRawFd,
        unix::fs::{FileExt, MetadataExt, OpenOptionsExt},
    },
    path::Path,
};

const HEADER: &[u8; 16] = b"SQLite format 3\0";
/// SQLite's lock bytes (`os.h`): pending, reserved, then the shared range.
const PENDING: libc::off_t = 0x4000_0000;
const SHARED: (libc::off_t, libc::off_t) = (PENDING + 2, 510);
const RESERVED: (libc::off_t, libc::off_t) = (PENDING + 1, 1);
const ALL: (libc::off_t, libc::off_t) = (PENDING, 512);
/// The start of each header of a journal, and the end of a super-journal's
/// record (`pager.c`).
pub(super) const MAGIC: [u8; 8] = [0xd9, 0xd5, 0x05, 0xf9, 0x20, 0xa1, 0x63, 0xd7];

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
fn set(file: &File, kind: libc::c_short, range: (libc::off_t, libc::off_t)) -> io::Result<()> {
    let lock = flock(kind, range);
    // SAFETY: a live descriptor and lock.
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_OFD_SETLK, &lock) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn flock(kind: libc::c_short, (start, len): (libc::off_t, libc::off_t)) -> libc::flock {
    // SAFETY: an all-zero flock is valid (`l_pid` must be 0).
    let mut lock: libc::flock = unsafe { std::mem::zeroed() };
    lock.l_type = kind;
    lock.l_whence = libc::SEEK_SET as libc::c_short;
    lock.l_start = start;
    lock.l_len = len;
    lock
}

/// What a start holds and knows of its exact files.
pub(crate) struct Admitted {
    pub(crate) locks: Vec<HostLock>,
    /// The writable rollback journals, by slot.
    pub(crate) journals: HashSet<usize>,
}

/// The last checks of a start on its pinned files; `hosts` are their host
/// paths. The error names the file.
pub(crate) fn admit(files: &[(File, GrantMode)], hosts: &[String]) -> Result<Admitted, String> {
    let locks = lock_databases(files, hosts).map_err(|(i, e)| {
        let path = &hosts[i];
        if in_use(&e) {
            format!(
                "exact file {path} is an SQLite database in use on the host, by another program \
                 or another sealed worker: close it there, then start this worker again"
            )
        } else {
            format!("exact file {path}: cannot read it or take SQLite's lock on it: {e}")
        }
    })?;
    // After the locks: from here on, no host SQLite commits.
    let writable = writable(files, hosts);
    let mut journals = HashSet::new();
    for (i, ((file, mode), path)) in files.iter().zip(hosts).enumerate() {
        let failed = |e| format!("exact file {path}: cannot check it: {e}");
        if *mode == GrantMode::ReadWrite {
            // SQLite deletes its journal at a commit, and the guest would
            // undo that commit from the pinned one.
            if !names(Path::new(path), file).map_err(failed)? {
                return Err(format!(
                    "exact file {path} was deleted or replaced on the host during this start: \
                     close the program that uses it, make sure that the file exists, then start \
                     this worker again"
                ));
            }
            if let Some(database) = database_of(path) {
                if ends_with_magic(file, u64::MAX).map_err(failed)? {
                    return Err(format!(
                        "exact file {path} is the journal of a transaction of more than one \
                         database that did not end: open the database with SQLite on the host, \
                         then start this worker again"
                    ));
                }
                if !writable.contains(database)
                    && head_at(Path::new(database)).map_err(failed)? == HEADER
                {
                    return Err(format!(
                        "exact file {path} is the journal of the SQLite database {database}, and \
                         SQLite on the host writes it into that database: grant the database \
                         read-write too"
                    ));
                }
                journals.insert(i);
            }
        }
        if needs_recovery(file, *mode, path, &writable).map_err(failed)? {
            return Err(format!(
                "exact file {path} has a transaction that did not end in {path}-journal (a \
                 program crashed, or uses it now): open the database with SQLite on the host, \
                 then start this worker again"
            ));
        }
    }
    Ok(Admitted { locks, journals })
}

fn writable<'a>(files: &[(File, GrantMode)], hosts: &'a [String]) -> HashSet<&'a str> {
    let modes = files.iter().map(|(_, mode)| *mode);
    hosts
        .iter()
        .zip(modes)
        .filter(|(_, mode)| *mode == GrantMode::ReadWrite)
        .map(|(host, _)| host.as_str())
        .collect()
}

/// The database of a file with the name of a rollback journal, in any case
/// of the letters: macOS finds it so.
fn database_of(path: &str) -> Option<&str> {
    let (database, end) = path.split_at_checked(path.len().checked_sub(8)?)?;
    end.eq_ignore_ascii_case("-journal").then_some(database)
}

/// Whether a transaction did not end and this grant cannot roll it back: the
/// guest would read rows that nobody committed, or write between them.
fn needs_recovery(
    file: &File,
    mode: GrantMode,
    path: &str,
    writable: &HashSet<&str>,
) -> io::Result<bool> {
    let journal = format!("{path}-journal");
    if mode == GrantMode::ReadWrite && writable.contains(journal.as_str()) {
        return Ok(false);
    }
    // A live host transaction has such a journal too, and holds the reserved
    // byte. It can begin or roll back between the two questions: ask again.
    for _ in 0..3 {
        if !head_at(Path::new(&journal))?.starts_with(&MAGIC)
            || (mode == GrantMode::ReadOnly && reserved(file)?)
        {
            return Ok(false);
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    Ok(true)
}

/// Another program has the reserved byte: its transaction is live.
fn reserved(file: &File) -> io::Result<bool> {
    let mut lock = flock(libc::F_WRLCK as libc::c_short, RESERVED);
    // SAFETY: a live descriptor and lock; the call only writes the lock.
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETLK, &mut lock) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(lock.l_type != libc::F_UNLCK as libc::c_short)
}

/// The first bytes of a file beside a grant; none when it is no file.
fn head_at(path: &Path) -> io::Result<Vec<u8>> {
    match std::fs::metadata(path) {
        Ok(m) if m.is_file() => {}
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => return Ok(Vec::new()),
    }
    let mut opts = File::options();
    head(&opts.read(true).custom_flags(libc::O_NONBLOCK).open(path)?)
}

fn head(file: &File) -> io::Result<Vec<u8>> {
    let mut head = vec![0; HEADER.len()];
    let n = read_at_most(file, &mut head, 0)?;
    head.truncate(n);
    Ok(head)
}

/// Fills `out` from `offset`, up to the end of the file.
fn read_at_most(file: &File, out: &mut [u8], offset: u64) -> io::Result<usize> {
    let mut n = 0;
    while n < out.len() {
        match file.read_at(&mut out[n..], offset + n as u64) {
            Ok(0) => break,
            Ok(read) => n += read,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

/// Whether the file, cut to `size`, ends with the magic: SQLite then reads
/// the name of a super-journal before it (`readSuperJournal`), and deletes
/// the file of that name after it played the journal.
pub(super) fn ends_with_magic(file: &File, size: u64) -> io::Result<bool> {
    let mut tail = MAGIC.map(|_| 0);
    let size = size.min(file.metadata()?.len());
    let Some(at) = size.checked_sub(tail.len() as u64) else {
        return Ok(false);
    };
    read_at_most(file, &mut tail, at)?;
    Ok(tail == MAGIC)
}

/// Whether a write to a journal puts the magic where no header can start, or
/// at the end of the file. Not only at the end: that can move without a write
/// of the guest, to a place inside (the `journal_size_limit` of the host's
/// SQLite, a write cut by a full disk, a power cut). A header starts on a
/// sector, 512 bytes or more.
pub(super) fn misplaces_magic(file: &File, offset: u64, new: &[u8]) -> io::Result<bool> {
    const SIDE: usize = MAGIC.len() - 1;
    let before = offset.min(SIDE as u64) as usize;
    let first = offset - before as u64;
    let end = offset + new.len() as u64;
    let mut bytes = vec![0; before + new.len() + SIDE];
    read_at_most(file, &mut bytes[..before], first)?;
    bytes[before..before + new.len()].copy_from_slice(new);
    let after = read_at_most(file, &mut bytes[before + new.len()..], end)?;
    bytes.truncate(before + new.len() + after);
    let size = file.metadata()?.len().max(end);
    Ok(bytes
        .windows(MAGIC.len())
        .zip(first..)
        .any(|(found, at)| found == MAGIC && (at % 512 != 0 || at + MAGIC.len() as u64 == size)))
}

/// Whether `path` is still a name of the pinned file. The pin keeps its
/// identity from a second use, also when the file has no name left.
fn names(path: &Path, pin: &File) -> io::Result<bool> {
    let pin = pin.metadata()?;
    match std::fs::symlink_metadata(path) {
        Ok(m) => Ok((m.dev(), m.ino()) == (pin.dev(), pin.ino())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Locks each database of `files`; `hosts` are their host paths. Read-write:
/// every lock byte, so no other SQLite reads or writes it. Read-only: SQLite's
/// shared lock, which writes nothing; the others can read it, but only a WAL
/// writer can commit. The first one that cannot be locked is an error with
/// its index, and no lock stays.
fn lock_databases(
    files: &[(File, GrantMode)],
    hosts: &[String],
) -> Result<Vec<HostLock>, (usize, io::Error)> {
    let writable = writable(files, hosts);
    let mut locks = Vec::new();
    for (i, ((file, mode), host)) in files.iter().zip(hosts).enumerate() {
        let has_journal = || {
            *mode == GrantMode::ReadWrite && writable.contains(format!("{host}-journal").as_str())
        };
        let lock = || {
            if !is_database(file, has_journal)? {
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

/// SQLite's header; or a file without it (empty, or encrypted) that has its
/// journal.
fn is_database(file: &File, has_journal: impl Fn() -> bool) -> io::Result<bool> {
    Ok(head(file)? == HEADER || has_journal())
}

/// Another program or another grant has the lock.
fn in_use(e: &io::Error) -> bool {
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

    /// A file without SQLite's header (empty, or encrypted) is a database only
    /// with a writable `-journal` beside it.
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
            ("encrypted.db", b"no header that SQLite knows"),
            ("encrypted.db-journal", b""),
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
                ("encrypted.db", ReadWrite),
                ("encrypted.db-journal", ReadWrite),
            ])
            .unwrap();
        assert_eq!(locks.len(), 2);
        for name in ["new.db", "encrypted.db"] {
            assert!(!free(&files.path(name), Sqlite::Read), "{name}");
        }
        for name in [
            "new.db-journal",
            "encrypted.db-journal",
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

    /// A journal with one header, as after a crash.
    fn hot() -> Vec<u8> {
        [&MAGIC[..], &[0; 504], b"pages"].concat()
    }
    fn admitted(files: &Files, slots: &[(&str, GrantMode)]) -> Result<Admitted, String> {
        let (pins, _) = files.slots(slots);
        let path = |(name, _): &(&str, _)| files.path(name).to_str().unwrap().to_owned();
        let hosts: Vec<_> = slots.iter().map(path).collect();
        admit(&pins, &hosts)
    }

    /// The writable files with the name of a journal are the owner's to
    /// check, in any case of the letters: macOS finds them so.
    #[test]
    fn the_writable_journals_are_known_by_name() {
        let files = Files::new(&[
            ("a.db", DATABASE),
            ("a.db-journal", b""),
            ("B-JOURNAL", b""),
            ("c-journal", b""),
            ("journal", b""),
        ]);
        let slots = [
            ("a.db", ReadWrite),
            ("a.db-journal", ReadWrite),
            ("B-JOURNAL", ReadWrite),
            ("c-journal", ReadOnly),
            ("journal", ReadWrite),
        ];
        let journals = admitted(&files, &slots).unwrap().journals;
        assert_eq!(journals, HashSet::from([1, 2]));
    }

    /// A journal of a transaction that did not end: only a guest that may
    /// write the database and the journal can roll it back.
    #[test]
    fn a_database_that_needs_a_recovery_is_refused_and_named() {
        let files = Files::new(&[("a.db", DATABASE), ("a.db-journal", &hot()), ("b", b"b")]);
        let (db, journal) = ("a.db", "a.db-journal");
        for (slots, starts) in [
            (vec![(db, ReadWrite), (journal, ReadWrite)], true),
            (vec![(db, ReadWrite)], false),
            (vec![(db, ReadWrite), (journal, ReadOnly)], false),
            (vec![(db, ReadOnly)], false),
            (vec![(db, ReadOnly), (journal, ReadOnly)], false),
        ] {
            let slots = [&[("b", ReadWrite)][..], &slots].concat();
            let got = admitted(&files, &slots).map(drop);
            assert_eq!(got.is_ok(), starts, "{slots:?} {got:?}");
            if let Err(e) = got {
                let named = format!("exact file {} has", files.path(db).display());
                assert!(e.contains(&named) && e.contains("did not end"), "{e}");
            }
            // A refused start keeps no lock.
            assert!(free(&files.path(db), Sqlite::Commit));
        }
        // An empty database too: SQLite would play the journal into the new one.
        std::fs::write(files.path(db), b"").unwrap();
        assert!(admitted(&files, &[(db, ReadWrite)]).is_err());
        // Ended: SQLite zeroes the header, empties the journal or deletes it.
        std::fs::write(files.path(db), DATABASE).unwrap();
        for ended in [&[0; 600][..], b""] {
            std::fs::write(files.path(journal), ended).unwrap();
            for mode in [ReadOnly, ReadWrite] {
                admitted(&files, &[(db, mode)]).unwrap();
            }
        }
    }

    /// A live host transaction has the reserved lock: its journal is not left
    /// over, and it cannot commit while the grant holds the shared lock.
    #[test]
    fn a_live_host_transaction_does_not_refuse_a_reader() {
        let files = Files::new(&[("a.db", DATABASE), ("a.db-journal", &hot())]);
        let slots = [("a.db", ReadOnly)];
        assert!(admitted(&files, &slots).is_err());
        let writer = File::options()
            .read(true)
            .write(true)
            .open(files.path("a.db"))
            .unwrap();
        set(&writer, libc::F_WRLCK as libc::c_short, RESERVED).unwrap();
        admitted(&files, &slots).unwrap();
        drop(writer);
        assert!(admitted(&files, &slots).is_err());
    }

    /// A journal that already ends as the owner never lets it end: a cut
    /// transaction of several databases. The guest cannot recover it.
    #[test]
    fn a_journal_that_names_a_super_journal_is_refused_and_named() {
        let bad = [&hot()[..], &MAGIC].concat();
        let files = Files::new(&[("a.db", DATABASE), ("a.db-journal", &bad)]);
        let slots = [("a.db", ReadWrite), ("a.db-journal", ReadWrite)];
        let e = admitted(&files, &slots).map(drop).unwrap_err();
        let named = format!("exact file {}", files.path("a.db-journal").display());
        assert!(
            e.contains(&named) && e.contains("more than one database"),
            "{e}"
        );
    }

    /// The host plays a journal into its database, so a journal grant alone
    /// would write a database that the worker may only read.
    #[test]
    fn a_writable_journal_needs_its_database_writable() {
        let files = Files::new(&[("a.db", DATABASE), ("a.db-journal", b"")]);
        for slots in [
            vec![("a.db-journal", ReadWrite)],
            vec![("a.db", ReadOnly), ("a.db-journal", ReadWrite)],
        ] {
            let e = admitted(&files, &slots).map(drop).unwrap_err();
            assert!(e.contains("a.db-journal is the journal of"), "{e}");
        }
        admitted(&files, &[("a.db-journal", ReadOnly)]).unwrap();
    }

    /// Files that only look like a pair, and a neighbour that is no file.
    #[test]
    fn other_files_with_such_names_start() {
        let files = Files::new(&[
            ("trip", b"notes"),
            ("trip-journal", b"day one"),
            ("work", b"notes"),
            ("pipe", b"notes"),
        ]);
        std::fs::create_dir(files.path("work-journal")).unwrap();
        let mode = nix::sys::stat::Mode::S_IRWXU;
        nix::unistd::mkfifo(&files.path("pipe-journal"), mode).unwrap();
        for mode in [ReadOnly, ReadWrite] {
            for name in ["trip", "trip-journal", "work", "pipe"] {
                admitted(&files, &[(name, mode)]).unwrap();
            }
        }
    }
}

// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! SQLite's lock on the host file, held for the life of a grant. File locks
//! do not cross into the guest, so without it a host program and the guest
//! write one database at the same time and corrupt it. Only a file that is an
//! SQLite database is locked: a program that locks any other file is never
//! in the way of a grant.

use iii_filesystem::GrantMode;
use std::{
    collections::{HashMap, HashSet},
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
const MAGIC: [u8; 8] = [0xd9, 0xd5, 0x05, 0xf9, 0x20, 0xa1, 0x63, 0xd7];
/// The longest name in a super-journal's record: `PATH_MAX`. SQLite reads
/// less (512 on Unix).
const MAX_NAME: usize = 4096;
/// The bytes of a record that can stand on one side of a write: all but one.
const REACH: usize = MAX_NAME + 8 + MAGIC.len() - 1;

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

/// The paths of one exact file.
pub(crate) struct Paths {
    pub(crate) host: String,
    pub(crate) guest: String,
}

/// What a start holds and knows of its exact files.
pub(crate) struct Admitted {
    pub(crate) locks: Vec<HostLock>,
    /// The writable rollback journals, by slot.
    pub(crate) journals: HashSet<usize>,
}

/// The files of a start, and how SQLite finds one by its path.
struct Grants<'a> {
    files: &'a [(File, GrantMode)],
    paths: &'a [Paths],
    hosts: HashMap<&'a str, usize>,
    guests: HashMap<&'a str, usize>,
    ids: HashMap<(u64, u64), usize>,
}
impl<'a> Grants<'a> {
    fn new(files: &'a [(File, GrantMode)], paths: &'a [Paths]) -> io::Result<Self> {
        let ids = files.iter().enumerate().map(|(i, (file, _))| {
            let m = file.metadata()?;
            Ok(((m.dev(), m.ino()), i))
        });
        let by = |path: fn(&Paths) -> &str| paths.iter().map(path).zip(0..).collect();
        Ok(Self {
            files,
            paths,
            hosts: by(|p| &p.host),
            guests: by(|p| &p.guest),
            ids: ids.collect::<io::Result<_>>()?,
        })
    }
    fn writable(&self, i: usize) -> bool {
        self.files[i].1 == GrantMode::ReadWrite
    }
    /// The file that SQLite on the host finds at `path`: also with another
    /// spelling (macOS finds a name in any case of the letters).
    fn at(&self, path: &str) -> io::Result<Option<usize>> {
        if let Some(&i) = self.hosts.get(path) {
            return Ok(Some(i));
        }
        match std::fs::metadata(path) {
            Ok(m) => Ok(self.ids.get(&(m.dev(), m.ino())).copied()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }
    /// The journal of the database `i`, for SQLite on the host.
    fn journal(&self, i: usize) -> io::Result<Option<usize>> {
        self.at(&format!("{}-journal", self.paths[i].host))
    }
    /// The same, for SQLite in the worker.
    fn guest_journal(&self, i: usize) -> Option<usize> {
        let path = format!("{}-journal", self.paths[i].guest);
        self.guests.get(path.as_str()).copied()
    }
    /// The database `i` has a writable journal on one side only, or two
    /// different ones: a rollback of the worker or of the host then misses it.
    fn split_pair(&self, i: usize) -> io::Result<Option<usize>> {
        let writable = |j: &usize| self.writable(*j);
        let host = self.journal(i)?.filter(writable);
        let guest = self.guest_journal(i).filter(writable);
        let Some(j) = host.or(guest).filter(|_| host != guest) else {
            return Ok(None);
        };
        let database = is_database(&self.files[i].0, || Ok(host.is_some()))?;
        Ok((database || hot(&head(&self.files[j].0)?)).then_some(j))
    }
}

/// The last checks of a start on its pinned files. The error names the file.
pub(crate) fn admit(files: &[(File, GrantMode)], paths: &[Paths]) -> Result<Admitted, String> {
    let grants = Grants::new(files, paths).map_err(|e| format!("cannot check exact files: {e}"))?;
    let locks = lock_databases(&grants).map_err(|(i, e)| {
        let path = &paths[i].host;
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
    let mut journals = HashSet::new();
    for (i, (file, _)) in files.iter().enumerate() {
        let Paths { host: path, guest } = &paths[i];
        let failed = |e| format!("exact file {path}: cannot check it: {e}");
        if grants.writable(i) {
            // SQLite deletes its journal at a commit, and the guest would
            // undo that commit from the pinned one.
            if !names(Path::new(path), file).map_err(failed)? {
                return Err(format!(
                    "exact file {path} was deleted or replaced on the host during this start: \
                     close the program that uses it, make sure that the file exists, then start \
                     this worker again"
                ));
            }
            if let Some((database, journal)) = database_of(path) {
                let size = file.metadata().map_err(failed)?.len();
                if journal && ends_with_super_journal(file, size).map_err(failed)? {
                    return Err(format!(
                        "exact file {path} is the journal of a transaction of more than one \
                         database that did not end: open the database on the host with SQLite \
                         3.54 or later (an older version deletes any file that a journal \
                         names), then start this worker again"
                    ));
                }
                let granted = grants.at(database).map_err(failed)?;
                if !granted.is_some_and(|i| grants.writable(i))
                    && head_at(Path::new(database)).map_err(failed)? == HEADER
                {
                    return Err(format!(
                        "exact file {path} belongs to the SQLite database {database}, and SQLite \
                         on the host writes from it into that database: grant the database \
                         read-write too"
                    ));
                }
                if journal {
                    journals.insert(i);
                }
            }
            if let Some(j) = grants.split_pair(i).map_err(failed)? {
                let Paths { host, guest: name } = &paths[j];
                return Err(format!(
                    "exact file {path} is {guest} in the worker, and exact file {host} is {name}: \
                     SQLite finds a journal only by the path of its database and -journal, so \
                     give the two files such paths on the host and in the worker"
                ));
            }
        }
        if needs_recovery(&grants, i).map_err(failed)? {
            return Err(format!(
                "exact file {path} has a transaction that did not end in {path}-journal (a \
                 program crashed, or uses it now): open the database with SQLite on the host, \
                 then start this worker again"
            ));
        }
    }
    Ok(Admitted { locks, journals })
}

/// The database of a file that SQLite puts beside it, and whether the file is
/// a rollback journal. In any case of the letters: macOS finds it so.
fn database_of(path: &str) -> Option<(&str, bool)> {
    ["-journal", "-wal", "-shm"].iter().find_map(|end| {
        let (database, found) = path.split_at_checked(path.len().checked_sub(end.len())?)?;
        let same = found.eq_ignore_ascii_case(end);
        same.then_some((database, *end == "-journal"))
    })
}

/// Whether a transaction did not end and this grant cannot roll it back: the
/// guest would read rows that nobody committed, or write between them.
fn needs_recovery(grants: &Grants, i: usize) -> io::Result<bool> {
    let journal = grants.journal(i)?;
    if grants.writable(i) && journal.is_some_and(|j| grants.writable(j)) {
        return Ok(false);
    }
    let path = format!("{}-journal", grants.paths[i].host);
    // The database is in the state that the journal at the path says. The
    // guest has the pinned one, and a host program can replace that name.
    let is_hot = || {
        let pinned = journal.map(|j| head(&grants.files[j].0)).transpose()?;
        Ok::<_, io::Error>(hot(&head_at(Path::new(&path))?) || pinned.is_some_and(|h| hot(&h)))
    };
    // A live host transaction has such a journal too, and holds the reserved
    // byte. It can begin or roll back between the two questions: ask again.
    for _ in 0..3 {
        if !is_hot()? || (!grants.writable(i) && reserved(&grants.files[i].0)?) {
            return Ok(false);
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    Ok(true)
}

/// A journal that starts so has a transaction that did not end.
fn hot(head: &[u8]) -> bool {
    head.starts_with(&MAGIC)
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

/// Whether `bytes`, at `start` in a journal of `size` bytes, hold a record of
/// a super-journal: a name, its length, its sum and the magic. SQLite reads the
/// one at the end of a journal (`readSuperJournal`), and deletes the file of
/// that name after it played the journal.
///
/// The name and the sum need not match: a later transaction of the host writes
/// over the first bytes of an old journal, and the random sum after its last
/// page can complete a record: a part of the name, or the first byte of the
/// length. Only the magic of a header, on a sector (512 bytes or more), stands
/// after any bytes. SQLite writes the whole sector, so it never ends the file.
fn names_super_journal(bytes: &[u8], start: u64, size: u64) -> bool {
    let number = |at: usize| {
        bytes[at..at + 4]
            .iter()
            .fold(0, |n, &b| n << 8 | u32::from(b))
    };
    let possible = |len: u32, end: usize| len != 0 && len as usize <= end.min(MAX_NAME);
    let mut found = bytes.windows(MAGIC.len()).enumerate();
    found.any(|(magic, found)| {
        let Some(end) = magic.checked_sub(8).filter(|_| found == MAGIC) else {
            return false;
        };
        let len = number(end);
        let place = start + magic as u64;
        if !place.is_multiple_of(512) || place + MAGIC.len() as u64 == size {
            return possible(len & 0xff_ffff, end);
        }
        if !possible(len, end) {
            return false;
        }
        let name = &bytes[end - len as usize..end];
        // SQLite sums signed or unsigned bytes, as its version and the CPU say.
        let sum = |byte: fn(u8) -> u32| name.iter().fold(0, |n: u32, &b| n.wrapping_add(byte(b)));
        name[0] != 0 && [sum(u32::from), sum(|b| b as i8 as u32)].contains(&number(end + 4))
    })
}

/// Whether the file, cut to `size`, has such a record at its end or near it.
pub(super) fn ends_with_super_journal(file: &File, size: u64) -> io::Result<bool> {
    let end = size.min(file.metadata()?.len());
    let start = end.saturating_sub(REACH as u64 + 1);
    let mut tail = vec![0; (end - start) as usize];
    read_at_most(file, &mut tail, start)?;
    Ok(names_super_journal(&tail, start, size))
}

/// Whether a write of `new` at `offset` makes such a record, with the bytes
/// around it. At any place, not only at the end of the file: the end can move
/// without a write of the guest (the `journal_size_limit` of the host's
/// SQLite). Also when the write stops after one of its blocks (a full disk, a
/// kill): old bytes then follow the new ones.
pub(super) fn makes_super_journal(file: &File, offset: u64, new: &[u8]) -> io::Result<bool> {
    const BLOCK: u64 = 512;
    let before = offset.min(REACH as u64) as usize;
    let start = offset - before as u64;
    let last = before + new.len();
    let mut old = vec![0; last + REACH];
    let n = read_at_most(file, &mut old, start)?;
    old.truncate(n);
    let mut bytes = old.clone();
    bytes.resize(n.max(last), 0);
    bytes[before..last].copy_from_slice(new);
    let there = file.metadata()?.len();
    let bad = |bytes: &[u8], at: usize, end: usize| {
        names_super_journal(bytes, start + at as u64, there.max(start + end as u64))
    };
    if bad(&bytes, 0, last) {
        return Ok(true);
    }
    // The old bytes have at least the end of the magic.
    let whole = old.windows(MAGIC.len()).any(|w| w == MAGIC);
    let first = ((offset / BLOCK + 1) * BLOCK - start) as usize;
    let mut cuts = (first..last.min(old.len())).step_by(BLOCK as usize);
    Ok(cuts.any(|cut| {
        let rest = &old[cut..old.len().min(cut + REACH)];
        let from = cut.saturating_sub(REACH);
        (whole || (1..MAGIC.len()).any(|k| rest.starts_with(&MAGIC[k..])))
            && bad(&[&bytes[from..cut], rest].concat(), from, cut)
    }))
}

/// After a write of `len` bytes that stopped at any other place: when old and
/// new bytes make such a record, no transaction needs this journal. It is
/// emptied, or without the new bytes when it cannot shrink.
pub(super) fn settle_cut_write(file: &File, offset: u64, len: usize) -> io::Result<()> {
    let refused = || io::Error::from_raw_os_error(libc::EIO);
    let mut there = vec![0; len];
    let n = read_at_most(file, &mut there, offset).map_err(|_| refused())?;
    if !makes_super_journal(file, offset, &there[..n]).map_err(|_| refused())? {
        return Ok(());
    }
    if file.set_len(0).is_err() {
        there.fill(0);
        let _ = file.write_all_at(&there[..n], offset);
    }
    Err(refused())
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

/// Locks each database of a start. Read-write: every lock byte, so no other
/// SQLite reads or writes it. Read-only: SQLite's shared lock, which writes
/// nothing; the others can read it, but only a WAL writer can commit. The
/// first one that cannot be locked is an error with its index, and no lock
/// stays.
fn lock_databases(grants: &Grants) -> Result<Vec<HostLock>, (usize, io::Error)> {
    let mut locks = Vec::new();
    for (i, (file, mode)) in grants.files.iter().enumerate() {
        let has_journal = || {
            let journal = || Ok(grants.journal(i)?.is_some_and(|j| grants.writable(j)));
            if grants.writable(i) {
                journal()
            } else {
                Ok(false)
            }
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
fn is_database(file: &File, has_journal: impl Fn() -> io::Result<bool>) -> io::Result<bool> {
    Ok(head(file)? == HEADER || has_journal()?)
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
            let (files, paths) = self.slots(slots);
            lock(&files, &paths)
        }
        fn slots(&self, slots: &[(&str, GrantMode)]) -> (Vec<(File, GrantMode)>, Vec<Paths>) {
            let same = |&(name, mode)| (name, name, mode);
            self.mapped(&slots.iter().map(same).collect::<Vec<_>>())
        }
        /// Each file by its name on the host, and in the worker.
        fn mapped(
            &self,
            slots: &[(&str, &str, GrantMode)],
        ) -> (Vec<(File, GrantMode)>, Vec<Paths>) {
            slots
                .iter()
                .map(|&(name, guest, mode)| {
                    let mut opts = File::options();
                    let file = opts.read(true).write(mode == ReadWrite);
                    let file = file.open(self.path(name)).unwrap();
                    let host = self.path(name).to_str().unwrap().to_owned();
                    let guest = format!("/data/{guest}");
                    ((file, mode), Paths { host, guest })
                })
                .unzip()
        }
    }

    fn lock(
        files: &[(File, GrantMode)],
        paths: &[Paths],
    ) -> Result<Vec<HostLock>, (usize, io::Error)> {
        lock_databases(&Grants::new(files, paths).unwrap())
    }

    #[test]
    fn a_host_program_cannot_use_a_database_while_its_read_write_grant_lives() -> io::Result<()> {
        let files = Files::new(&[("a.db", DATABASE)]);
        let db = files.path("a.db");
        assert!(free(&db, Sqlite::Commit));
        let (slots, paths) = files.slots(&[("a.db", ReadWrite)]);
        let locks = lock(&slots, &paths).unwrap();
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
        let (pins, paths) = files.slots(slots);
        admit(&pins, &paths)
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

    /// A version of SQLite sums signed or unsigned bytes: both make a record,
    /// also before the magic of a header.
    #[test]
    fn both_sums_of_a_name_make_a_super_journal() {
        let name = "/srv/a\u{e7}\u{e3}o".as_bytes();
        let unsigned: u32 = name.iter().map(|&b| u32::from(b)).sum();
        let signed: i32 = name.iter().map(|&b| i32::from(b as i8)).sum();
        for sum in [unsigned, signed as u32] {
            for (sum, found) in [(sum, true), (sum + 1, false)] {
                let len = [0, 0, 0, name.len() as u8];
                let record = [name, &len, &sum.to_be_bytes(), &MAGIC].concat();
                let start = 512 - (record.len() - 8) as u64;
                assert_eq!(names_super_journal(&record, start, 1024), found, "{sum}");
                assert!(names_super_journal(&record, start, 520));
                assert!(names_super_journal(&record, start + 1, 1024));
            }
        }
    }

    /// Any block of a write can be the last one on the disk. The bytes after
    /// it are the old ones, so no cut may make a record.
    #[test]
    fn a_write_whose_cut_makes_a_super_journal_is_refused() -> io::Result<()> {
        let name = b"/etc/victim";
        let sum: u32 = name.iter().map(|&b| u32::from(b)).sum();
        let len = [0, 0, 0, name.len() as u8];
        let record = [&name[..], &len, &sum.to_be_bytes(), &MAGIC].concat();
        for cut in [512, 1536, 4096] {
            for part in 1..record.len() {
                let (new, old) = record.split_at(part);
                let file = tempfile::tempfile()?;
                file.write_all_at(&[&vec![7; cut][..], old, &[7; 5000]].concat(), 0)?;
                let write = [&vec![0; cut - part][..], new, &[7; 600]].concat();
                assert!(makes_super_journal(&file, 0, &write)?, "{cut} {part}");
                // Without the length in the new bytes, there is no record.
                if part >= name.len() + len.len() {
                    assert!(!makes_super_journal(&file, 1, &write)?, "{cut} {part}");
                    assert!(!makes_super_journal(&file, 0, &write[..cut - part])?);
                }
            }
        }
        Ok(())
    }

    /// The last way out of a cut write also fails: the journal cannot shrink.
    #[test]
    #[cfg(target_os = "linux")]
    fn a_cut_write_that_cannot_be_undone_keeps_no_super_journal() -> io::Result<()> {
        use nix::{
            fcntl::{FcntlArg, SealFlag, fcntl},
            sys::memfd::{MFdFlags, memfd_create},
        };
        let name = b"/etc/victim";
        let sum: u32 = name.iter().map(|&b| u32::from(b)).sum();
        let len = [0, 0, 0, name.len() as u8];
        let record = [&name[..], &len, &sum.to_be_bytes(), &MAGIC].concat();
        let file = File::from(memfd_create(c"journal", MFdFlags::MFD_ALLOW_SEALING)?);
        file.write_all_at(&[&[7; 700][..], &record].concat(), 0)?;
        fcntl(&file, FcntlArg::F_ADD_SEALS(SealFlag::F_SEAL_SHRINK))?;
        let size = file.metadata()?.len();
        // The last new byte is the end of the length.
        let new = 700 + name.len() + len.len();
        let e = settle_cut_write(&file, 0, new).unwrap_err();
        assert_eq!(e.raw_os_error(), Some(libc::EIO));
        assert_eq!(file.metadata()?.len(), size);
        assert!(!ends_with_super_journal(&file, size)?);
        // A cut that makes no record is a short write, as on any file.
        settle_cut_write(&file, 0, 20)
    }

    /// A journal that already ends as the owner never lets it end: a cut
    /// transaction of several databases. The guest cannot recover it.
    #[test]
    fn a_journal_that_names_a_super_journal_is_refused_and_named() {
        let name = b"a.db-mj012345678";
        let sum: u32 = name.iter().map(|&b| u32::from(b)).sum();
        let sum = sum.to_be_bytes();
        let record = [&name[..], &[0, 0, 0, name.len() as u8], &sum, &MAGIC].concat();
        let bad = [&hot()[..], &record].concat();
        let files = Files::new(&[("a.db", DATABASE), ("a.db-journal", &bad)]);
        let slots = [("a.db", ReadWrite), ("a.db-journal", ReadWrite)];
        let e = admitted(&files, &slots).map(drop).unwrap_err();
        let named = format!("exact file {}", files.path("a.db-journal").display());
        assert!(
            e.contains(&named)
                && e.contains("more than one database")
                && e.contains("SQLite 3.54 or later"),
            "{e}"
        );
        // The magic alone is a header, or a row that holds these bytes.
        let magic = [&hot()[..], b"of a row", &MAGIC].concat();
        std::fs::write(files.path("a.db-journal"), magic).unwrap();
        admitted(&files, &slots).unwrap();
    }

    /// The host writes these files into their database, so a grant of one of
    /// them alone would write a database that the worker may only read.
    #[test]
    fn a_writable_file_of_a_database_needs_it_writable() {
        for side in ["a.db-journal", "a.db-wal", "a.db-shm", "a.db-WAL"] {
            let files = Files::new(&[("a.db", DATABASE), (side, b""), ("b", b"b")]);
            for other in [("b", ReadOnly), ("a.db", ReadOnly)] {
                let e = admitted(&files, &[other, (side, ReadWrite)]);
                let e = e.map(drop).unwrap_err();
                let (side, db) = (files.path(side), files.path("a.db"));
                let named = format!("exact file {} belongs to", side.display());
                let database = format!("database {},", db.display());
                assert!(e.contains(&named) && e.contains(&database), "{e}");
            }
            admitted(&files, &[("a.db", ReadWrite), (side, ReadWrite)]).unwrap();
            admitted(&files, &[("a.db", ReadOnly), (side, ReadOnly)]).unwrap();
            // Not a database that SQLite opens without a key.
            std::fs::write(files.path("a.db"), b"encrypted").unwrap();
            admitted(&files, &[(side, ReadWrite)]).unwrap();
        }
    }

    /// SQLite finds a journal by its name only. With another name on one side,
    /// the guest reads rows that nobody committed, or the host does after it.
    #[test]
    fn a_pair_has_its_names_on_the_host_and_in_the_worker() {
        let files = Files::new(&[
            ("a.db", DATABASE),
            ("a.db-journal", b""),
            ("other", b""),
            ("notes", b"notes"),
        ]);
        let pair = |journal: &str, guest: &str| {
            let slots = [("a.db", "x.db", ReadWrite), (journal, guest, ReadWrite)];
            let (pins, paths) = files.mapped(&slots);
            admit(&pins, &paths).map(drop)
        };
        for start in [&b""[..], &hot()] {
            for journal in ["a.db-journal", "other"] {
                std::fs::write(files.path(journal), start).unwrap();
            }
            pair("a.db-journal", "x.db-journal").unwrap();
            for (journal, guest) in [
                ("a.db-journal", "a.db-journal"),
                ("a.db-journal", "sub/x.db-journal"),
                ("a.db-journal", "x.db-Journal"),
                ("other", "x.db-journal"),
            ] {
                let e = pair(journal, guest).unwrap_err();
                let host = |name| files.path(name).display().to_string();
                let texts = [&host("a.db"), "/data/x.db", &host(journal), guest];
                assert!(texts.iter().all(|t| e.contains(t)), "{e}");
            }
        }
        // No pair on any side, and no database.
        std::fs::write(files.path("a.db-journal"), b"").unwrap();
        pair("other", "other").unwrap();
        let (pins, paths) = files.mapped(&[("notes", "n", ReadWrite), ("other", "o", ReadWrite)]);
        admit(&pins, &paths).unwrap();
    }

    /// The guest has the journal that the start pinned, and the database is
    /// in the state that the journal at the path says: neither may be hot.
    #[test]
    fn a_read_only_pair_is_judged_by_the_pinned_journal_and_by_the_path() {
        for (pinned, at_path) in [(hot(), vec![]), (vec![], hot())] {
            let files = Files::new(&[("a.db", DATABASE), ("a.db-journal", &pinned)]);
            let (pins, paths) = files.slots(&[("a.db", ReadOnly), ("a.db-journal", ReadOnly)]);
            let journal = files.path("a.db-journal");
            std::fs::remove_file(&journal).unwrap();
            std::fs::write(&journal, at_path).unwrap();
            let e = admit(&pins, &paths).map(drop).unwrap_err();
            assert!(e.contains("did not end"), "{e}");
            std::fs::write(&journal, b"").unwrap();
            admitted(&files, &[("a.db", ReadOnly), ("a.db-journal", ReadOnly)]).unwrap();
        }
    }

    /// macOS finds a file in any case of the letters. A hard link shows it on
    /// each system: one file, with two names.
    #[test]
    fn a_journal_with_another_spelling_is_the_same_journal() {
        let files = Files::new(&[("enc.db", b"encrypted"), ("enc.db-journal", &hot())]);
        let other = files.path("enc.db-JOURNAL");
        if !other.exists() {
            std::fs::hard_link(files.path("enc.db-journal"), other).unwrap();
        }
        let slots = [
            ("enc.db", "enc.db", ReadWrite),
            ("enc.db-JOURNAL", "enc.db-journal", ReadWrite),
        ];
        let (pins, paths) = files.mapped(&slots);
        let admitted = admit(&pins, &paths).unwrap();
        assert_eq!(admitted.locks.len(), 1);
        assert_eq!(admitted.journals, HashSet::from([1]));
        assert!(!free(&files.path("enc.db"), Sqlite::Read));
    }

    /// Files that only look like a pair, and a neighbour that is no file.
    #[test]
    fn other_files_with_such_names_start() {
        let files = Files::new(&[
            ("trip", b"notes"),
            ("trip-journal", b"day one"),
            ("trip-wal", b"day two"),
            ("work", b"notes"),
            ("pipe", b"notes"),
        ]);
        std::fs::create_dir(files.path("work-journal")).unwrap();
        let mode = nix::sys::stat::Mode::S_IRWXU;
        nix::unistd::mkfifo(&files.path("pipe-journal"), mode).unwrap();
        for mode in [ReadOnly, ReadWrite] {
            for name in ["trip", "trip-journal", "trip-wal", "work", "pipe"] {
                admitted(&files, &[(name, mode)]).unwrap();
            }
        }
    }
}

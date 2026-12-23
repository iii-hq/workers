// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use super::ended::{Identity, Life};
use super::*;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use uuid::Uuid;

pub(in crate::worker_vm) const SEALS: &str = ".sealed-write-claims-v1";
pub(in crate::worker_vm) const OLD_SEAL: &str = ".sealed-write-reservation";
const WRITER: &str = ".active-build-writer-";
/// R7 soak S1: beside a writer's record, the record of its adapter (written
/// before it), and of the process its build spawned. Their own files, so an
/// adapter of an earlier release still reads the writer's record.
const OWNER: &str = ".active-build-owner-";
const CHILD: &str = ".active-build-child-";
const RECORD_LIMIT: usize = 128;
/// Every field of a record but its scopes, with room to spare (the v1 limit).
const FIXED: usize = 128 * 1024;
/// One witness at most: its keys, a label of `PATH_MAX` bytes at up to 6
/// bytes per JSON escape, and `LEVELS` identities of three 20-digit numbers.
pub(super) const WITNESS_ROW: usize = 64 + 6 * libc::PATH_MAX as usize + index::LEVELS * 96;

/// The largest record this manager writes: `scope_limit()` witnesses plus
/// the fixed part. It scales with the hard `RLIMIT_NOFILE`; no fixed count.
/// A record is read by its own count (`fits`): a manager with a lower limit
/// reads one from a manager with a higher one.
fn ceiling() -> usize {
    ceiling_for(scope_limit())
}
pub(super) fn ceiling_for(scopes: usize) -> usize {
    scopes.saturating_mul(WITNESS_ROW).saturating_add(FIXED)
}

#[cfg(test)]
#[test]
fn the_record_ceiling_scales_with_the_scope_limit() {
    assert_eq!(ceiling_for(0), FIXED);
    assert_eq!(ceiling_for(10_000), 10_000 * WITNESS_ROW + FIXED);
    assert_eq!(ceiling_for(usize::MAX), usize::MAX);
    assert!(ceiling() >= ceiling_for(scope_limit()));
}

#[cfg(test)]
#[test]
fn folder_roots_are_kept_only_when_present() {
    let plain = Record::new("0".repeat(32), Some(1), Some(vec![]));
    assert!(!serde_json::to_string(&plain).unwrap().contains("roots"));
    let text = r#"{"version":1,"vm":"x","generation":"00000000-0000-0000-0000-000000000000",
        "start":1,"scopes":[],"roots":[{"chain":[{"dev":1,"ino":2,"mount":3}]}]}"#;
    let record: Record = serde_json::from_str(text).unwrap();
    assert_eq!(record.roots().unwrap().len(), 1);
    // A writer never holds roots; an unknown key is refused.
    let writer = text.replace(r#""start":1"#, r#""start":null"#);
    let writer: Record = serde_json::from_str(&writer).unwrap();
    assert!(writer.roots().is_err());
    let extra = text.replace(r#"}]}]"#, r#"}],"label":"/x"}]"#);
    assert!(serde_json::from_str::<Record>(&extra).is_err());
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    version: u8,
    pub(super) vm: String,
    generation: Uuid,
    start: Option<u64>,
    // An ordinary writer must keep its preexisting authorization on hosts where overlap
    // cannot be proved. Unknown is an exclusion for seals, never an empty set of writes.
    scopes: Option<Vec<Witness>>,
    /// Rev 3.6: a live run's writable folder roots. Never on a writer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    roots: Vec<index::FolderRoot>,
}

impl Record {
    pub(super) fn new(vm: String, start: Option<u64>, scopes: Option<Vec<Witness>>) -> Self {
        Self {
            version: 1,
            vm,
            generation: Uuid::new_v4(),
            start,
            scopes,
            roots: vec![],
        }
    }
    /// A sealed generation's writable folder roots (Rev 3.6).
    pub(super) fn with_roots(mut self, roots: Vec<index::FolderRoot>) -> Self {
        self.roots = roots;
        self
    }
    pub(super) fn is_seal(&self) -> bool {
        self.start.is_some()
    }
    /// The claim's generation, which names its run's staging folder.
    pub(super) fn generation(&self) -> Uuid {
        self.generation
    }
    /// The proved scopes; none for a writer with an unproved footprint.
    pub(super) fn proved(&self) -> &[Witness] {
        self.scopes.as_deref().unwrap_or(&[])
    }
    /// The stored size is within the ceiling of the stored count.
    fn fits(&self, size: usize) -> bool {
        let count = self.scopes.as_ref().map_or(0, Vec::len) + self.roots.len();
        size <= ceiling_for(count)
    }
    pub(super) fn roots(&self) -> Result<&[index::FolderRoot], SandboxError> {
        if (self.roots.is_empty() || self.is_seal())
            && self.roots.iter().all(index::FolderRoot::valid)
        {
            Ok(&self.roots)
        } else {
            Err(refused("invalid writable folder roots"))
        }
    }
    fn path(&self, base: &Path) -> PathBuf {
        if self.start.is_some() {
            base.join(SEALS).join(&self.vm)
        } else {
            base.join(format!("{WRITER}{}", self.generation))
        }
    }
    pub(super) fn scopes(self) -> Result<Vec<Witness>, SandboxError> {
        self.scopes
            .filter(|s| self.start.is_some() || !s.is_empty())
            .ok_or_else(|| refused("unproved writer footprint"))
    }
}

fn exists(path: &Path) -> Result<bool, SandboxError> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(state_io(e)),
    }
}

fn bytes(path: &Path) -> Result<(std::fs::Metadata, Vec<u8>), SandboxError> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(state_io)?;
    let m = f.metadata().map_err(state_io)?;
    if !m.is_file()
        || m.nlink() != 1
        || m.uid() != unsafe { libc::geteuid() }
        || m.mode() & 0o077 != 0
    {
        return Err(damaged("untrusted mount claim record"));
    }
    // Never past the checked length: a file that grew is refused below.
    let mut data = Vec::new();
    f.take(m.len().saturating_add(1))
        .read_to_end(&mut data)
        .map_err(state_io)?;
    if data.len() as u64 != m.len() {
        return Err(damaged("changed mount claim record"));
    }
    Ok((m, data))
}

/// `read_record`, with an error that names the entry (review L3).
fn read(base: &Path, path: &Path) -> Result<Record, SandboxError> {
    read_record(base, path).map_err(|e| match e {
        SandboxError::FsIo(m) => SandboxError::FsIo(match path.strip_prefix(base) {
            Ok(name) => format!("{m}: `{}` in the adapter state folder", name.display()),
            // Review L7: never a host path.
            Err(_) => format!("{m}: an entry of the adapter state folder"),
        }),
        e => e,
    })
}

fn read_record(base: &Path, path: &Path) -> Result<Record, SandboxError> {
    let (_, b) = bytes(path)?;
    let r: Record = serde_json::from_slice(&b)
        .map_err(|_| damaged("unrecognized or incomplete mount claim"))?;
    if !r.fits(b.len()) {
        return Err(damaged("mount claim record larger than its count"));
    }
    if r.version != 1
        || r.vm.len() != 32
        || !r.vm.bytes().all(|c| c.is_ascii_hexdigit())
        || r.path(base) != path
    {
        return Err(damaged(
            "mount claim does not match its generation or location",
        ));
    }
    Ok(r)
}

pub(super) fn seals(base: &Path) -> Result<Vec<Record>, SandboxError> {
    if exists(&base.join(OLD_SEAL))? {
        return Err(state_fault(
            "legacy sealed reservation requires reconciliation",
        ));
    }
    let dir = base.join(SEALS);
    if !exists(&dir)? {
        return Ok(vec![]);
    }
    let m = std::fs::symlink_metadata(&dir).map_err(state_io)?;
    if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 {
        return Err(damaged("untrusted mount ledger directory"));
    }
    let mut records = vec![];
    for item in std::fs::read_dir(dir).map_err(state_io)? {
        if records.len() >= RECORD_LIMIT {
            return Err(full("sealed generations with a write claim"));
        }
        records.push(read(base, &item.map_err(state_io)?.path())?);
    }
    Ok(records)
}

pub(super) fn writers(base: &Path) -> Result<Vec<Record>, SandboxError> {
    let mut records = vec![];
    for (i, entry) in std::fs::read_dir(base).map_err(state_io)?.enumerate() {
        if i >= STATE_ENTRY_LIMIT {
            return Err(state_limit(
                "entries in the adapter state directory",
                "STATE_ENTRY_LIMIT",
                STATE_ENTRY_LIMIT,
            ));
        }
        let entry = entry.map_err(state_io)?;
        if entry
            .file_name()
            .as_encoded_bytes()
            .starts_with(WRITER.as_bytes())
        {
            if records.len() >= RECORD_LIMIT {
                return Err(full("build writer generations"));
            }
            records.push(read(base, &entry.path())?);
        }
    }
    Ok(records)
}

/// The record of the adapter of a build writer (R7 soak S1).
fn owner_name(generation: Uuid) -> String {
    format!("{OWNER}{generation}")
}

/// The record of the process a build writer spawned (R7 soak S1).
fn child_name(generation: Uuid) -> String {
    format!("{CHILD}{generation}")
}

/// Why the record of a build writer is kept (R7 soak S1).
enum Why {
    /// The adapter that holds it runs.
    Owner(u32),
    /// The process its build spawned (its build VM or jail) runs.
    Child(u32),
    /// The adapter cannot prove that its build ended.
    Unproved(&'static str),
}

/// A build writer's record that a sealed start keeps, and why.
pub(super) struct Kept {
    generation: Uuid,
    why: Why,
}

impl Kept {
    /// `held`, then why the record is kept and what to do; it names the record.
    pub(super) fn refusal(&self, held: &str) -> String {
        let generation = self.generation;
        let name = format!("~/.iii/sandbox/workers/{WRITER}{generation}");
        match self.why {
            Why::Owner(pid) => format!(
                "{held}: the adapter process {pid} that holds `{name}` for a build still runs; \
                 start again when that build has ended, or restart that adapter"
            ),
            Why::Child(pid) => format!(
                "{held}: a process of the build that holds `{name}` (pid {pid}) still runs; \
                 start again when it has ended"
            ),
            Why::Unproved(why) => format!(
                "{held}: the adapter cannot prove that the build that holds `{name}` ended \
                 ({why}); when no build of that worker runs, delete `{name}`, then start again"
            ),
        }
    }
}

/// Whether the process that the build of `generation` spawned is gone: it
/// was not spawned (no record), or its record shows it gone.
fn child_over(base: &File, generation: Uuid) -> Result<(), Why> {
    const UNREAD: &str = "its build process cannot be checked";
    match ended::recorded(base, &child_name(generation)) {
        Ok(None) => Ok(()),
        Ok(Some(None)) => Err(Why::Unproved("its build process was not recorded")),
        Ok(Some(Some(child))) => match child.life() {
            Life::Gone | Life::Rebooted => Ok(()),
            Life::Alive => Err(Why::Child(child.pid())),
            Life::Unknown => Err(Why::Unproved(UNREAD)),
        },
        Err(_) => Err(Why::Unproved(UNREAD)),
    }
}

/// Why the writer record of `generation` is kept; `None` when its build is
/// over: its machine booted again since, or its adapter is gone and so is
/// the process its build spawned. The image writer is a thread of the
/// adapter.
fn kept(base: &Path, generation: Uuid) -> Option<Why> {
    const UNREAD: &str = "its adapter process cannot be checked";
    let Ok(dir) = File::open(base) else {
        return Some(Why::Unproved(UNREAD));
    };
    let owner = match ended::recorded(&dir, &owner_name(generation)) {
        Ok(Some(Some(owner))) => owner,
        Ok(None) => {
            return Some(Why::Unproved(
                "no adapter is recorded for it: a record of an earlier release, \
                 or of an adapter that could not read its own identity",
            ));
        }
        Ok(Some(None)) => return Some(Why::Unproved("the record of its adapter is incomplete")),
        Err(_) => return Some(Why::Unproved(UNREAD)),
    };
    match owner.life() {
        Life::Alive => Some(Why::Owner(owner.pid())),
        Life::Unknown => Some(Why::Unproved(UNREAD)),
        // A new boot ends every process of the last one.
        Life::Rebooted => None,
        Life::Gone => child_over(&dir, generation).err(),
    }
}

/// `path` is removed, or was gone.
fn remove(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Under the base lock (R7 soak S1): removes the record of each build writer
/// whose build is over (`kept`). Only the writer's `Marker` removed one, so a
/// `kill -9` of its adapter left it. Then removes each adapter or process
/// record (`OWNER`, `CHILD`) whose writer's record is gone. A record of a
/// build that runs, or that cannot be checked, is kept. Returns each record
/// kept, and why. `RECORD_LIMIT` counts the records kept only.
pub(super) fn reclaim_writers(base: &Path) -> Result<Vec<(Record, Kept)>, SandboxError> {
    let mut kept_records = Vec::new();
    let mut live = HashSet::new();
    let mut beside = Vec::new();
    let mut released = false;
    for (i, entry) in std::fs::read_dir(base).map_err(state_io)?.enumerate() {
        if i >= STATE_ENTRY_LIMIT {
            return Err(state_limit(
                "entries in the adapter state directory",
                "STATE_ENTRY_LIMIT",
                STATE_ENTRY_LIMIT,
            ));
        }
        let entry = entry.map_err(state_io)?;
        let name = entry.file_name();
        let name = name.as_encoded_bytes();
        if let Some(generation) = [OWNER, CHILD]
            .iter()
            .find_map(|prefix| name.strip_prefix(prefix.as_bytes()))
        {
            beside.push((generation.to_vec(), entry.path()));
            continue;
        }
        if !name.starts_with(WRITER.as_bytes()) {
            continue;
        }
        let record = read(base, &entry.path())?;
        let why = match kept(base, record.generation) {
            Some(why) => why,
            None => {
                released = true;
                match remove(&record.path(base)) {
                    Ok(()) => {
                        tracing::warn!(
                            vm_id = %record.vm,
                            generation = %record.generation,
                            "released the record of a build whose adapter is gone"
                        );
                        continue;
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, vm_id = %record.vm, "cannot release the record of a build whose adapter is gone");
                        Why::Unproved("its record cannot be removed")
                    }
                }
            }
        };
        if kept_records.len() >= RECORD_LIMIT {
            return Err(full("build writer generations"));
        }
        live.insert(record.generation.to_string().into_bytes());
        let generation = record.generation;
        kept_records.push((record, Kept { generation, why }));
    }
    // A writer's record is made under this lock, after its adapter's; its
    // process's only while it exists. So a record beside one that is gone
    // holds nothing: removed, once the removals above are durable (else a
    // writer's record could come back after a crash without its adapter's).
    // A lost sync only risks a record coming back.
    if released && let Err(e) = sync_dir(base) {
        tracing::warn!(error = %e, "cannot sync the adapter state folder");
        return Ok(kept_records);
    }
    let mut swept = false;
    for (generation, path) in beside {
        if !live.contains(&generation) && remove(&path).is_ok() {
            swept = true;
        }
    }
    if swept && let Err(e) = sync_dir(base) {
        tracing::warn!(error = %e, "cannot sync the adapter state folder");
    }
    Ok(kept_records)
}

/// Spawns the process of the build that `marker` writes for (its build VM or
/// jail), recorded beside the writer's record (R7 soak S1): an empty record
/// before the spawn, its identity after it (`ended::Helper`). A later adapter
/// releases the writer's record only once that process is gone too. The
/// record goes when the process is reaped (`wait_build_child`).
pub(in crate::worker_vm) fn spawn_build_child(
    cmd: &mut Command,
    marker: &Marker,
) -> io::Result<Child> {
    // No adapter recorded beside the writer's record (its identity
    // unread): no later adapter releases it, so its process is not
    // recorded either.
    let mut spawn = || {
        // P40 (macOS): no daemon spawn between a sealed descriptor's
        // creation and its FD_CLOEXEC.
        #[cfg(target_os = "macos")]
        let _fds = crate::sealed::platform::fd_lock();
        cmd.spawn()
    };
    if !marker.owned {
        return spawn();
    }
    let name = child_name(marker.generation);
    let record = ended::Helper::expect(&marker.base, &name)?;
    match spawn() {
        Ok(child) => {
            if let Some(pid) = child.id()
                && let Err(e) = record.record(pid)
            {
                tracing::warn!(error = %e, pid, "cannot record a build's process; a later adapter cannot release its build writer record");
            }
            Ok(child)
        }
        Err(e) => {
            drop(record);
            let _ = remove(&marker.base.join(&name));
            Err(e)
        }
    }
}

/// This adapter, for the record beside a writer's (R7 soak S1). `None`
/// where it cannot be read: no later adapter can release that writer's
/// record.
fn owner() -> Option<Identity> {
    Identity::of(std::process::id())
        .inspect_err(|e| {
            tracing::warn!(error = %e, "cannot record the adapter of a build writer; a later adapter cannot release its record");
        })
        .ok()
}

/// Writes `data` to a new file at `path` (it must not exist) that appears
/// whole (R7 soak S1): on Linux an unnamed file (`O_TMPFILE`) in its folder,
/// written and synced, then linked at `path`. A kill before the link leaves
/// no file. Where no unnamed file can be made or linked (another OS, a file
/// system without them, no `/proc`), the file is made at `path`, then
/// written, as before: a kill between the two leaves an empty record.
fn publish(path: &Path, data: &[u8]) -> io::Result<File> {
    #[cfg(target_os = "linux")]
    if let Some(file) = publish_unnamed(path, data)? {
        return Ok(file);
    }
    publish_named(path, data)
}

/// Makes the file at `path`, then writes it. When that fails (a full disk),
/// the file made here goes again: a partial record would refuse every later
/// sealed start.
pub(super) fn publish_named(path: &Path, data: &[u8]) -> io::Result<File> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    if let Err(e) = file.write_all(data).and_then(|()| file.sync_all()) {
        if let (Ok(made), Ok(there)) = (file.metadata(), std::fs::symlink_metadata(path))
            && (made.dev(), made.ino()) == (there.dev(), there.ino())
            && let Err(e) = std::fs::remove_file(path)
        {
            tracing::warn!(error = %e, "cannot remove a partial claim record; sealed starts are refused until it is deleted");
        }
        return Err(e);
    }
    Ok(file)
}

/// `None` when the file system or the kernel has no unnamed files, or one
/// cannot be linked; an error when `path` exists.
#[cfg(target_os = "linux")]
fn publish_unnamed(path: &Path, data: &[u8]) -> io::Result<Option<File>> {
    use std::ffi::CString;
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    let mut file = match OpenOptions::new()
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_TMPFILE)
        .open(dir)
    {
        Ok(file) => file,
        Err(e)
            if matches!(
                e.raw_os_error(),
                Some(libc::EOPNOTSUPP | libc::EISDIR | libc::EINVAL)
            ) =>
        {
            return Ok(None);
        }
        Err(e) => return Err(e),
    };
    file.write_all(data).and_then(|()| file.sync_all())?;
    let from = CString::new(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
    let to = CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: two NUL-terminated paths that outlive the call. Linking the
    // open file by its `/proc` name needs no capability (open(2), O_TMPFILE).
    let linked = unsafe {
        libc::linkat(
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::AT_SYMLINK_FOLLOW,
        )
    };
    if linked == 0 {
        return Ok(Some(file));
    }
    // EEXIST as `create_new`; any other (no `/proc`, a file system or a
    // security module that refuses the link) takes the plain file.
    let e = io::Error::last_os_error();
    match e.kind() {
        io::ErrorKind::AlreadyExists => Err(e),
        _ => Ok(None),
    }
}

#[derive(Debug)]
pub(in crate::worker_vm) struct Marker {
    base: PathBuf,
    /// Its own open of the state folder `lock_build_dirs` proved, for the
    /// release lock (review L4, L7): no path walk, so no host rule and no
    /// link. `None` where the folder cannot be locked.
    dir: Option<File>,
    path: PathBuf,
    file: File,
    data: Vec<u8>,
    generation: Uuid,
    /// R7 soak S1: a writer whose adapter is recorded beside it.
    owned: bool,
    unlink: AtomicBool,
    // Prevent inode reuse while preparing or waiting for the exact spawned child.
    _pins: Vec<std::os::fd::OwnedFd>,
}

impl Marker {
    // Called with the base lock, before any actual writer can start. A kill during it
    // may leave a partial record where no unnamed file can be made (`publish`); no other
    // generation is allowed to discard that evidence.
    pub(super) fn create(
        base: &Path,
        lock: Option<&File>,
        mut record: Record,
        pins: Vec<std::os::fd::OwnedFd>,
        allow_unknown: bool,
    ) -> Result<Self, SandboxError> {
        let path = record.path(base);
        let dir = lock
            .map(crate::worker_vm::state_dir::reopen)
            .transpose()
            .map_err(state_io)?;
        let sealed = record.start.is_some();
        if sealed {
            match std::fs::DirBuilder::new()
                .mode(0o700)
                .create(base.join(SEALS))
            {
                Ok(()) => File::open(base)
                    .and_then(|d| d.sync_all())
                    .map_err(state_io)?,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
                Err(e) => return Err(state_io(e)),
            }
        }
        let mut data =
            serde_json::to_vec(&record).map_err(|_| state_fault("invalid mount ledger entry"))?;
        if data.len() > ceiling() {
            if !allow_unknown {
                return Err(refused("mount ledger entry exceeds limit"));
            }
            record.scopes = None;
            data = serde_json::to_vec(&record)
                .map_err(|_| state_fault("invalid writer generation"))?;
        }
        // R7 soak S1: a writer's adapter is recorded before its record
        // appears, beside it. One left by a failure here is removed by a
        // later sealed start.
        let owned = match (!sealed).then(owner).flatten() {
            None => None,
            Some(who) => {
                let at = base.join(owner_name(record.generation));
                let who = serde_json::to_vec(&who).map_err(|_| state_fault("invalid adapter"))?;
                publish(&at, &who)
                    .and_then(|_| sync_dir(base))
                    .map_err(state_io)?;
                Some(at)
            }
        };
        let file = publish(&path, &data).map_err(state_io)?;
        if sealed {
            File::open(base.join(SEALS))
                .and_then(|d| d.sync_all())
                .map_err(state_io)?;
        } else {
            sync_dir(base).map_err(state_io)?;
        }
        Ok(Self {
            base: base.into(),
            dir,
            path,
            file,
            data,
            generation: record.generation,
            owned: owned.is_some(),
            unlink: AtomicBool::new(true),
            _pins: pins,
        })
    }

    fn matches(&self) -> Result<(), SandboxError> {
        let (current, data) = bytes(&self.path)?;
        let ours = self.file.metadata().map_err(state_io)?;
        if (current.dev(), current.ino()) != (ours.dev(), ours.ino()) || data != self.data {
            return Err(refused("refusing to release a different mount generation"));
        }
        Ok(())
    }

    /// The generation of the claim, which names its run's staging folder.
    pub(in crate::worker_vm) fn generation(&self) -> Uuid {
        self.generation
    }

    pub(in crate::worker_vm) fn retain(&self) {
        self.unlink.store(false, Ordering::Release);
    }
    pub(in crate::worker_vm) fn release(&self) -> Result<(), SandboxError> {
        // Review L6: the flock wait leaves the runtime worker (`blocking`), in
        // async callers and in `Drop` alike.
        let lock = crate::worker_vm::blocking(|| match &self.dir {
            Some(dir) => lock_dir(crate::worker_vm::state_dir::reopen(dir).map_err(state_io)?),
            None => Ok(None),
        })?;
        if self.path.parent() != Some(self.base.as_path()) && lock.is_none() {
            return Err(refused("cannot lock sealed generation for release"));
        }
        self.matches()?;
        // Unlink is the commit. A lost unlink after storage failure leaves an exclusion;
        // it is never safe to retry removal by name after returning from this transaction.
        std::fs::remove_file(&self.path).map_err(state_io)?;
        // R7 soak S1: the records beside a writer's, once its removal is
        // durable (a later sealed start removes one left here).
        if self.path.parent() == Some(self.base.as_path()) && sync_dir(&self.base).is_ok() {
            for name in [child_name(self.generation), owner_name(self.generation)] {
                let _ = remove(&self.base.join(name));
            }
        }
        Ok(())
    }
    pub(in crate::worker_vm) fn spawned(self) -> AwaitingReap {
        self.unlink.store(false, Ordering::Release);
        AwaitingReap(self)
    }
}

impl Drop for Marker {
    fn drop(&mut self) {
        if self.unlink.load(Ordering::Acquire)
            && let Err(e) = self.release()
        {
            tracing::error!(error = %e, "mount claim release failed; reconciliation required");
        }
    }
}

/// The request may disappear before a build guest using writable mounts has exited.
/// Closing the returned sender requests a kill; it is the independent positive wait,
/// not that request (or death of the waiter), which permits the last Arc to unlink.
/// Construct the guard outside the task so even cancellation before its first poll is safe.
struct ChildWrite {
    marker: Arc<Marker>,
    reaped: bool,
}
impl Drop for ChildWrite {
    fn drop(&mut self) {
        if !self.reaped {
            self.marker.unlink.store(false, Ordering::Release);
            return;
        }
        // R7 soak S1: reaped, so its record (`spawn_build_child`) goes; the
        // writer's record stays for the rest of the build. One left here
        // names a process that is gone.
        let child = self.marker.base.join(child_name(self.marker.generation));
        if let Err(e) = remove(&child) {
            tracing::warn!(error = %e, "cannot remove the record of a reaped build process");
        }
    }
}

pub(in crate::worker_vm) fn wait_build_child(
    mut child: Child,
    marker: &Arc<Marker>,
) -> (
    tokio::sync::oneshot::Sender<()>,
    tokio::task::JoinHandle<io::Result<std::process::ExitStatus>>,
) {
    let mut guard = ChildWrite {
        marker: marker.clone(),
        reaped: false,
    };
    let (stop, cancelled) = tokio::sync::oneshot::channel();
    let waiter = tokio::spawn(async move {
        let status = tokio::select! {
            result = child.wait() => result,
            _ = cancelled => { let _ = child.start_kill(); child.wait().await }
        };
        guard.reaped = status.is_ok();
        drop(guard);
        status
    });
    (stop, waiter)
}

pub(in crate::worker_vm) struct AwaitingReap(Marker);
impl AwaitingReap {
    pub(in crate::worker_vm) fn finish(self, status: Option<std::process::ExitStatus>) -> bool {
        status.is_some() && self.0.release().is_ok()
    }
}

/// Under the base lock, an ordinary launch cannot reuse an unresolved sealed key. A
/// reserved launch must still possess the original generation file, not just its name.
pub(in crate::worker_vm) fn launch_key(
    base: &Path,
    id: &str,
    marker: Option<&Marker>,
) -> Result<(), SandboxError> {
    let path = base.join(SEALS).join(id);
    match marker {
        Some(m) if m.path == path => m.matches(),
        None if !exists(&path)? => Ok(()),
        _ => Err(refused(
            "sealed state key is reserved for another generation",
        )),
    }
}

/// Under the base lock: removes the claim of a sealed run that `ended`
/// proved over. Unlink is the commit, as in `Marker::release`.
pub(super) fn forget(base: &Path, record: &Record) -> Result<(), SandboxError> {
    let path = record.path(base);
    if !record.is_seal() || read(base, &path)?.generation != record.generation {
        return Err(refused("refusing to release a different mount generation"));
    }
    std::fs::remove_file(&path).map_err(state_io)?;
    // Released: a lost sync only risks the record coming back after a crash.
    if let Err(e) = File::open(base.join(SEALS)).and_then(|d| d.sync_all()) {
        tracing::warn!(error = %e, "cannot sync the folder of the sealed write claims");
    }
    Ok(())
}

pub(super) fn has_room(records: &[Record]) -> bool {
    records.len() < RECORD_LIMIT
}

/// A damaged or foreign ledger file: the adapter's state, not a grant (S216).
fn damaged(reason: &str) -> SandboxError {
    SandboxError::FsIo(reason.to_owned())
}

/// `RECORD_LIMIT` reached, for `what`.
pub(super) fn full(what: &str) -> SandboxError {
    state_limit(what, "RECORD_LIMIT", RECORD_LIMIT)
}

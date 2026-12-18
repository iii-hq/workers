// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use super::*;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use uuid::Uuid;

pub(in crate::worker_vm) const SEALS: &str = ".sealed-write-claims-v1";
pub(in crate::worker_vm) const OLD_SEAL: &str = ".sealed-write-reservation";
const WRITER: &str = ".active-build-writer-";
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
    unlink: AtomicBool,
    // Prevent inode reuse while preparing or waiting for the exact spawned child.
    _pins: Vec<std::os::fd::OwnedFd>,
}

impl Marker {
    // Called with the base lock, before any actual writer can start. A failed publication
    // may leave a partial record; no other generation is allowed to discard that evidence.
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
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .map_err(state_io)?;
        file.write_all(&data)
            .and_then(|()| file.sync_all())
            .map_err(state_io)?;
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
        std::fs::remove_file(&self.path).map_err(state_io)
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

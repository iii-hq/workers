// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! A per-generation write ledger for managers sharing a trusted state base and host mount
//! view. Transactions take the existing directory flock; live grants do not hold it. This
//! indexes *writes*, not read permissions. It never authorizes a backend to open a label.
//! Unsupported topology may coexist with ordinary builds, but never with a sealed write.

use super::*;
use crate::sealed::mounts::{PinnedMount, PinnedMountSet};
use iii_filesystem::GrantMode;
use std::os::fd::AsFd;

pub(super) mod ended;
#[cfg(all(test, target_os = "linux"))]
pub(super) mod fixture;
mod index;
mod ledger;
pub(super) use ledger::{OLD_SEAL, SEALS};

/// The sealed instance counter's folder in the state folder: its
/// `state.json` holds the last sealed instance.
pub(super) const SEALED_INSTANCES: &str = ".sealed-instances-v1";
#[cfg(all(test, target_os = "linux"))]
pub(super) use index::FOREIGN_FS;
pub(super) use index::FolderRoot;
use index::{RootSet, Witness};
use ledger::Record;
pub(super) use ledger::{Marker, launch_key, spawn_build_child, wait_build_child};

pub(super) enum ReservationPins<'a> {
    Direct(&'a PinnedMountSet),
    #[cfg(target_os = "linux")]
    Eligible(&'a crate::sealed::mounts::mediated::EligibleFiles),
    /// Rev 3.4: exact files admitted by the host folder rules.
    #[cfg(any(target_os = "linux", sealed_hvf))]
    Host(&'a crate::sealed::mounts::mediated::EligibleFiles),
}
impl ReservationPins<'_> {
    fn mounts(&self) -> &[PinnedMount] {
        match self {
            Self::Direct(p) => p.mounts(),
            #[cfg(target_os = "linux")]
            Self::Eligible(e) => e.pins().mounts(),
            #[cfg(any(target_os = "linux", sealed_hvf))]
            Self::Host(e) => e.pins().mounts(),
        }
    }
}
pub(super) const STATE_ENTRY_LIMIT: usize = 4096;

/// The hard `RLIMIT_NOFILE`, the most writable scopes one record may hold
/// (R7 rev 3: no count cap; the host is the limit). A sealed scope is a
/// pinned mount and holds a descriptor. 0 when the limit cannot be read.
fn scope_limit() -> usize {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: getrlimit writes one rlimit we own.
    match unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) } {
        0 => usize::try_from(limit.rlim_max).unwrap_or(usize::MAX),
        _ => 0,
    }
}
/// An adapter-state limit (not a grant limit) was reached: the typed
/// `ResourceLimit` with the limit's name and value.
pub(super) fn state_limit(what: &str, name: &str, value: usize) -> SandboxError {
    SandboxError::ResourceLimit(format!(
        "{what}: at most {value} ({name}, an adapter state limit)"
    ))
}
fn refused(reason: &str) -> SandboxError {
    SandboxError::BuildDirRefused(reason.to_owned())
}
/// A fault of the adapter's own state, never of a run's grants: S300, so a
/// sealed start does not report it as S501.
pub(super) fn state_fault(reason: &str) -> SandboxError {
    SandboxError::BootFailed(reason.to_owned())
}
/// Rev 3.6: the object at the end of `chain` (named by `named`) is in, at or
/// above one of `roots`; not in one through a `.iii` name.
fn holds_or_within(roots: &[FolderRoot], chain: &[index::Id], named: &Path) -> bool {
    let visible = &chain[index::hidden_depth(chain, named, Path::new(""))..];
    roots.iter().any(|r| r.holds(visible) || r.within(chain))
}
/// Rev 3.6: the first run wins. Never names the other run's path or worker;
/// the host log has the VM id of the live run or build (`other`).
fn live_overlap(other: &str) -> SandboxError {
    tracing::warn!(
        live_vm = %other,
        "refused a writable grant or build that overlaps a live sealed run or build"
    );
    SandboxError::SourceRejected(
        "a writable grant overlaps a live sealed run's writable grant".into(),
    )
}
/// Rev 3.6: the ledger holds each live writable folder by its root chain.
/// A folder whose chain cannot be read is refused, with no path.
#[cfg(any(target_os = "linux", sealed_hvf))]
pub(super) fn writable_root(pin: &File) -> Result<FolderRoot, SandboxError> {
    FolderRoot::of(pin).map_err(|_| {
        SandboxError::SourceRejected(
            "a writable folder's identity chain cannot be read (writable folder \
             grants need Linux 5.8 or newer: statx STATX_MNT_ID)"
                .into(),
        )
    })
}
/// Review C14: a part of a path is missing, or one above it is now a file.
fn missing(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    )
}

/// Whether no entry is at `path` now: a part of it is missing, or one above
/// it is a file.
pub(super) fn gone(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_err_and(|e| missing(&e))
}

/// Review C14: which grant of the run a build that makes `path` again (it
/// does not exist) would write in or over: one of `mine`, the run's writable
/// folder roots, at or above `path`, by the identity chain of its nearest
/// folder that exists and the parts below it; or (round 2) one of `files`,
/// the run's writable exact files, as a part of `path` that is now a file.
/// A chain that cannot be read counts as a folder when `closed` (fail
/// closed), else as none.
#[cfg(target_os = "linux")]
fn under_a_grant(
    mine: &index::RootSet,
    files: &index::Held,
    path: &Path,
    closed: bool,
) -> Option<&'static str> {
    use std::os::unix::fs::MetadataExt;
    let unread = closed.then_some(IN_A_FOLDER);
    // The nearest folder that exists: past missing parts and a part that is
    // now a file.
    let mut existing = path;
    loop {
        match std::fs::metadata(existing) {
            Ok(m) if m.is_dir() => break,
            Ok(m) if files.leaf(m.dev(), m.ino()) => return Some("over a writable file"),
            Ok(_) => (),
            Err(e) if missing(&e) => (),
            Err(_) => return unread,
        }
        existing = existing.parent()?;
    }
    let rest = path.strip_prefix(existing).unwrap_or(Path::new(""));
    let Some((existing, lineage)) = existing
        .canonicalize()
        .ok()
        .and_then(|e| FolderRoot::at(&e).map(|l| (e, l)))
    else {
        return unread;
    };
    let chain = lineage.chain();
    mine.holds(&chain[index::hidden_depth(chain, &existing, rest)..])
        .then_some(IN_A_FOLDER)
}

#[cfg(target_os = "linux")]
const IN_A_FOLDER: &str = "in a writable folder";

#[cfg(not(target_os = "linux"))]
fn under_a_grant(
    _mine: &index::RootSet,
    _files: &index::Held,
    _path: &Path,
    _closed: bool,
) -> Option<&'static str> {
    Some("in a writable folder")
}

/// Review C14 round 2: the folder an unproven record names, by its identity
/// chain only: no owner, mode or mount rule, as it is a hint and no proof.
/// Links above the name are followed, not one at the name. `None` when no
/// folder is at the name (a link, a FIFO, a file: ENOTDIR, ELOOP), or its
/// chain cannot be read.
#[cfg(target_os = "linux")]
fn hinted_folder(path: &Path) -> Option<FolderRoot> {
    use nix::fcntl::{OFlag, open};
    let flags = OFlag::O_PATH | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
    let dir = open(path, flags, nix::sys::stat::Mode::empty()).ok()?;
    FolderRoot::of(&File::from(dir)).ok()
}

#[cfg(not(target_os = "linux"))]
fn hinted_folder(_path: &Path) -> Option<FolderRoot> {
    None
}

/// Review C14: a recorded build directory that does not exist, named in a
/// host root or in `~`, and `what` of the run it would be made in or over.
/// The host path goes to the log only (review L7).
fn missing_build_dir(vm: &str, dir: &Path, roots: &[PathBuf], what: &str) -> SandboxError {
    let named = roots
        .iter()
        .find_map(|root| dir.strip_prefix(root).ok())
        .map(|rel| format!("`<host root>/{}`", rel.display()))
        .or_else(|| {
            let home = dirs::home_dir()?;
            Some(format!("`~/{}`", dir.strip_prefix(home).ok()?.display()))
        })
        .unwrap_or_else(|| "outside the host roots".into());
    let text = format!(
        "the build directory {named} of VM {vm}, recorded in \
         `~/.iii/sandbox/workers/{vm}/{BUILD_DIR_RECORD}`, does not exist and is {what} of \
         this run; destroy VM {vm}, or delete that record, to grant it"
    );
    tracing::warn!(dir = %dir.display(), "{text}");
    refused(&text)
}

/// Review C14: a refusal for the build directory that VM `vm` recorded: it
/// names the VM.
pub(super) fn of_record(vm: &str, e: SandboxError) -> SandboxError {
    let named = |m: String| format!("{m} (the build directory that VM {vm} recorded)");
    match e {
        SandboxError::BuildDirRefused(m) => SandboxError::BuildDirRefused(named(m)),
        SandboxError::SourceRejected(m) => SandboxError::SourceRejected(named(m)),
        SandboxError::BootFailed(m) => SandboxError::BootFailed(named(m)),
        SandboxError::FsIo(m) => SandboxError::FsIo(named(m)),
        e => e,
    }
}

fn state_io(e: io::Error) -> SandboxError {
    SandboxError::FsIo(format!("cannot verify mount reservation state: {e}"))
}

pub(super) struct Exclusions {
    held: Vec<Witness>,
    index: index::Held,
    /// Rev 3.6: the live runs' writable folder roots, with each run's VM id.
    roots: Vec<(String, FolderRoot)>,
}

impl Exclusions {
    fn new() -> Self {
        Self {
            held: vec![],
            index: index::Held::default(),
            roots: vec![],
        }
    }
    /// Rev 3.6: a build writes neither in nor above a live run's writable
    /// folder, by the chain of `named`, the existing part of the build path.
    /// The rest is made below the chain's end, never above a root. In a
    /// folder through a `.iii` name is no overlap (`hidden_depth`).
    fn check_roots(
        &self,
        chain: &[index::Id],
        named: &Path,
        rest: &Path,
    ) -> Result<(), SandboxError> {
        let missing = !rest.as_os_str().is_empty();
        let visible = &chain[index::hidden_depth(chain, named, rest)..];
        match self
            .roots
            .iter()
            .find(|(_, r)| r.holds(visible) || (!missing && r.within(chain)))
        {
            Some((vm, _)) => Err(live_overlap(vm)),
            None => Ok(()),
        }
    }
    /// Rev 3.6 for a build that takes the proof (an exact-file seal is
    /// live): also the host rule against each live writable folder root.
    fn check_roots_proved(
        &self,
        chain: &[index::Id],
        named: &Path,
        rest: &Path,
    ) -> Result<(), SandboxError> {
        self.check_roots(chain, named, rest)?;
        for (vm, r) in &self.roots {
            r.host_rule(chain).inspect_err(|_| {
                tracing::warn!(live_vm = %vm, "a build on a live writable folder's device through another mount");
            })?;
        }
        Ok(())
    }
    /// Rev 3.6 when only folder runs are live: a proved containment is the
    /// one refusal. No proof runs; a path whose chain cannot be read is no
    /// overlap.
    #[cfg(target_os = "linux")]
    fn check_roots_only(&self, path: &Path, may_create: bool) -> Result<(), SandboxError> {
        let mut existing = path;
        while may_create && std::fs::symlink_metadata(existing).is_err() {
            let Some(parent) = existing.parent() else {
                return Ok(());
            };
            existing = parent;
        }
        let rest = path.strip_prefix(existing).unwrap_or(Path::new(""));
        let Ok(existing) = existing.canonicalize() else {
            return Ok(());
        };
        if let Some(lineage) = FolderRoot::at(&existing) {
            return self.check_roots(lineage.chain(), &existing, rest);
        }
        // A file: in a folder when its directory is.
        if let (Some(dir), Some(name)) = (existing.parent(), existing.file_name())
            && let Some(lineage) = FolderRoot::at(dir)
        {
            return self.check_roots(lineage.chain(), dir, &Path::new(name).join(rest));
        }
        Ok(())
    }
    fn hold(&mut self, w: Witness) {
        self.index.insert(&w);
        self.held.push(w);
    }
    /// No count bound on what one audit walks (R7 rev 3).
    fn audit(&self, vms: &WorkerVms, w: &Witness) -> Result<(), SandboxError> {
        w.validate(vms)
    }
    /// The index proves most candidates clear in O(depth); only a possible
    /// conflict scans every held scope, for the exact first refusal.
    fn compare(&self, w: &Witness, missing: bool) -> Result<(), SandboxError> {
        if !self.index.may_conflict(w, missing) {
            return Ok(());
        }
        for held in &self.held {
            held.exclude(w, missing)?;
        }
        Ok(())
    }
    pub(super) fn check(
        &self,
        vms: &WorkerVms,
        path: &Path,
        may_create: bool,
    ) -> Result<(), SandboxError> {
        if self.held.is_empty() {
            // Live folder runs only: their roots by lineage, no proof. A
            // root chain is read on Linux only.
            #[cfg(target_os = "linux")]
            if !self.roots.is_empty() {
                return self.check_roots_only(path, may_create);
            }
            return Ok(());
        }
        let mut existing = path;
        if may_create {
            loop {
                match std::fs::symlink_metadata(existing) {
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {
                        existing = existing
                            .parent()
                            .ok_or_else(|| refused("cannot index planned output"))?
                    }
                    Err(e) => return Err(state_io(e)),
                    Ok(_) => break,
                }
            }
        }
        if vms.admit(existing)? != existing {
            return Err(refused("noncanonical build label"));
        }
        let (w, _) = Witness::locate(existing)?;
        self.compare(&w, existing != path)?;
        let rest = path.strip_prefix(existing).unwrap_or(Path::new(""));
        self.check_roots_proved(w.chain(), existing, rest)?;
        if path == existing {
            self.audit(vms, &w)?;
        }
        Ok(())
    }
}

/// The key's slot while a reservation runs: on an error it is put back as
/// it was (an ended run keeps its final page). `prev: None` once reserved.
pub(super) struct Placeholder<'a> {
    pub(super) owner: &'a WorkerVms,
    pub(super) vm: String,
    pub(super) start: u64,
    pub(super) prev: Option<Option<Slot>>,
}
impl Drop for Placeholder<'_> {
    fn drop(&mut self) {
        let Some(prev) = self.prev.take() else {
            return;
        };
        let mut slots = self.owner.slots();
        if matches!(slots.get(&self.vm), Some(Slot::Preparing(_, s, _)) if *s == self.start) {
            match prev {
                Some(prev) => slots.insert(self.vm.clone(), prev),
                None => slots.remove(&self.vm),
            };
        }
        drop(slots);
        self.owner.unreserved.notify_waiters();
    }
}

struct Pending<'a> {
    owner: &'a WorkerVms,
    key: String,
    vm: String,
    start: u64,
    instance: std::num::NonZeroU64,
}
impl Drop for Pending<'_> {
    fn drop(&mut self) {
        drop(Unreserve(self.owner, &self.vm, self.start));
    }
}

#[must_use]
pub(crate) struct SealedWriteReservation<'a> {
    // Release ledger evidence before waking a stop that waited on Preparing.
    marker: Marker,
    pending: Pending<'a>,
}
impl SealedWriteReservation<'_> {
    pub(super) fn instance(&self) -> std::num::NonZeroU64 {
        self.pending.instance
    }

    pub(super) fn marker(&self) -> &Marker {
        &self.marker
    }

    /// Consume, rather than look up, the slot and its write-generation evidence.
    pub(super) fn spawn_sealed(
        &self,
        cmd: impl Into<Launch>,
        process: Arc<sealed_start::Process>,
    ) -> Result<SpawnedVm, SandboxError> {
        let Self { pending, marker } = self;
        pending.owner.spawn_instance(
            &pending.key,
            cmd.into(),
            Some(pending.start),
            Some(marker),
            Some(process),
            false,
        )
    }
    pub(super) fn into_marker(self) -> Marker {
        self.marker
    }

    /// Consume the *same* state's attempt; callers cannot substitute a key or generation.
    /// Only use a command constructed by trusted boot code from the original mount FDs.
    /// The response means spawn, NOT sealed readiness. The independent waiter owns release.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn launch(
        self,
        cmd: Command,
        env_stdin: Vec<u8>,
    ) -> Result<WorkerStartResponse, SandboxError> {
        let Self { pending, marker } = self;
        pending.owner.launch_inner(
            &pending.key,
            cmd,
            env_stdin,
            Some(pending.start),
            Some(marker),
            false,
        )
    }
}

impl WorkerVms {
    pub(super) fn build_exclusions(
        &self,
        lock: Option<&File>,
        key: &str,
    ) -> Result<Exclusions, SandboxError> {
        self.build_exclusions_for(lock, key, None)
    }

    pub(super) fn build_exclusions_for(
        &self,
        lock: Option<&File>,
        key: &str,
        own: Option<&Marker>,
    ) -> Result<Exclusions, SandboxError> {
        if let Some(m) = own {
            launch_key(&self.base, &vm_id(key), Some(m))?;
        }
        let mut seals = Exclusions::new();
        for record in ledger::seals(&self.base)? {
            if lock.is_none() {
                return Err(state_fault("cross-process exclusion unavailable"));
            }
            let mine = record.vm == vm_id(key);
            if mine && own.is_none() {
                return Err(refused("state key is reserved by a sealed generation"));
            }
            // A run's build may write in its own writable folders.
            if !mine {
                let vm = &record.vm;
                seals
                    .roots
                    .extend(record.roots()?.iter().map(|r| (vm.clone(), r.clone())));
            }
            for w in record.scopes()? {
                seals.audit(self, &w)?;
                seals.hold(w);
            }
        }
        Ok(seals)
    }

    /// One transaction covers checking a planned output, creating it, the normal scoped
    /// build-dir rule, and publishing this writer before a sweep, spawn or detached write.
    pub(super) fn claim_build_output(
        &self,
        auth: &str,
        key: &str,
        planned: &Path,
        create: &str,
        mounts: &[WorkerMount],
    ) -> Result<(PathBuf, Arc<Marker>), SandboxError> {
        self.authorize(auth, Some(key))?;
        let _guard = self.claims.lock().unwrap_or_else(PoisonError::into_inner);
        let lock = self.lock_build_dirs()?;
        let seals = self.build_exclusions(lock.as_ref(), key)?;
        if !seals.held.is_empty() && !ledger::has_room(&ledger::writers(&self.base)?) {
            return Err(ledger::full(
                "build writer generations next to a sealed write",
            ));
        }
        let writes = || {
            mounts
                .iter()
                .filter(|m| !m.read_only)
                .map(|m| Path::new(&m.host_path))
        };
        seals.check(self, planned, true)?;
        for path in writes() {
            seals.check(self, path, false)?;
        }
        let dir =
            self.claim_build_dir_locked(auth, key, planned, "output_dir", Some(create), &seals)?;
        // On hosts without any seals, an exotic or unindexable but otherwise authorized
        // build keeps its old rights. A later seal must refuse that particular unknown.
        let scopes = (|| {
            let mut scopes = vec![];
            for path in std::iter::once(dir.as_path()).chain(writes()) {
                if scopes.len() == scope_limit() {
                    return Err(refused("too many writable scopes"));
                }
                scopes.push(Witness::directory(path)?);
            }
            Ok(scopes)
        })();
        let scopes = if seals.held.is_empty() {
            scopes.ok()
        } else {
            Some(scopes?)
        };
        let marker = Marker::create(
            &self.base,
            lock.as_ref(),
            Record::new(vm_id(key), None, scopes),
            vec![],
            seals.held.is_empty(),
        )?;
        Ok((dir, Arc::new(marker)))
    }

    /// Host-only handoff after authentication and mount admission. Supply the complete
    /// `PinnedMountSet` and one absolute canonical label per mount, in the admission order.
    /// Labels are metadata-index hints; every writable label must match its already-proved
    /// FD, including mount view. The key is the authenticated request's state key, not a
    /// vm_id or PID. Read-only batches reserve the key, not a write footprint.
    #[allow(dead_code)]
    pub(crate) fn reserve_sealed_writes(
        &self,
        auth: &str,
        state_key: &str,
        mounts: &PinnedMountSet,
        labels: &[PathBuf],
    ) -> Result<SealedWriteReservation<'_>, SandboxError> {
        self.reserve_sealed_generation(
            auth,
            state_key,
            ReservationPins::Direct(mounts),
            labels,
            &[],
            None,
        )
    }
    /// `roots`: the run's writable folder roots (Rev 3.6), held in its
    /// record until the generation ends.
    pub(super) fn reserve_sealed_generation(
        &self,
        auth: &str,
        state_key: &str,
        mounts: ReservationPins<'_>,
        labels: &[PathBuf],
        roots: &[FolderRoot],
        process: Option<Arc<sealed_start::Process>>,
    ) -> Result<SealedWriteReservation<'_>, SandboxError> {
        self.authorize(auth, Some(state_key))?;
        let writes = mounts
            .mounts()
            .iter()
            .any(|p| p.mode != GrantMode::ReadOnly);
        if writes || !roots.is_empty() {
            self.authorize(auth, None)?;
        }
        // `/a//b/` and `/a/b` are one label: `locate` proves the plain form.
        let labels: Vec<PathBuf> = labels.iter().map(|l| l.components().collect()).collect();
        if mounts.mounts().len() != labels.len()
            || labels.len().saturating_add(roots.len()) > scope_limit()
            || !roots.iter().all(FolderRoot::valid)
        {
            return Err(refused("missing or excessive sealed mount evidence"));
        }
        let vm = vm_id(state_key);
        // The key is reserved first, with `slots` held only for that: the
        // audits below walk whole trees.
        let stored = self.stored_instance(&vm)?;
        let (start, floor, mut placeholder) = {
            let mut slots = self.slots();
            if self.shutting_down.load(Ordering::Acquire) {
                return Err(state_fault("manager is shutting down"));
            }
            refuse_busy(&vm, slots.get(&vm))?;
            let start = self.starts.fetch_add(1, Ordering::SeqCst);
            let floor = self.next_instance(&vm, stored, slots.get(&vm))?;
            let prev = slots.insert(vm.clone(), Slot::Preparing(floor, start, false));
            (
                start,
                floor,
                Placeholder {
                    owner: self,
                    vm: vm.clone(),
                    start,
                    prev: Some(prev),
                },
            )
        };
        // Smoke case 47: the staging folders of released claims, removed
        // after the flock and `claims`, which drop first.
        let mut released = ended::Released::default();
        // No path waits for the flock while it holds `slots` (review M3: a
        // spawn waits for `slots` while it holds the flock). `slots` is let
        // go above and taken again after the flock is released.
        let _guard = self.claims.lock().unwrap_or_else(PoisonError::into_inner);
        let lock = self
            .lock_build_dirs()?
            .ok_or_else(|| state_fault("sealed writes require cross-process directory locks"))?;
        if self.builds().contains(&vm) {
            return Err(SandboxError::BuildInProgress(vm.clone()));
        }
        // Smoke case 47: a claim whose run ended with its adapter is released.
        let kept = ended::reclaim(&self.base, &mut released)?;
        // R7 soak S1: so is the record of a build whose adapter is gone.
        let writers = ledger::reclaim_writers(&self.base)?;
        let records = ledger::seals(&self.base)?;
        if !ledger::has_room(&records) {
            return Err(ledger::full("sealed generations with a write claim"));
        }
        let mut batch = Exclusions::new();
        let mut pins = Vec::new();
        let control = if writes {
            Some(Witness::state(
                &self.base.canonicalize().map_err(state_io)?,
                &lock,
            )?)
        } else {
            None
        };
        for (pin, path) in mounts.mounts().iter().zip(&labels) {
            if pin.mode == GrantMode::ReadOnly {
                continue;
            }
            // Each label by its own admission. A placement is outside the
            // host roots: its label is the canonical path of a file
            // directly in the placement the pin came from.
            let canonical = match &mounts {
                #[cfg(target_os = "linux")]
                ReservationPins::Eligible(e) => {
                    e.placement_dir()
                        .is_some_and(|dir| path.parent() == Some(dir))
                        && path.canonicalize().is_ok_and(|c| c == *path)
                }
                _ => self.admit(path)? == *path,
            };
            if !canonical {
                return Err(refused("noncanonical writable label"));
            }
            let scope = match &mounts {
                #[cfg(any(target_os = "linux", sealed_hvf))]
                ReservationPins::Host(_) => Witness::host_leaf(path, pin)?,
                #[cfg(target_os = "linux")]
                ReservationPins::Eligible(_) => Witness::placement_leaf(path, pin)?,
                ReservationPins::Direct(_) => Witness::pinned(path, pin)?,
            };
            if let Some(control) = &control {
                match &mounts {
                    #[cfg(target_os = "linux")]
                    ReservationPins::Eligible(_) => control.exclude_eligible_leaf(&scope)?,
                    #[cfg(any(target_os = "linux", sealed_hvf))]
                    ReservationPins::Host(_) => control.exclude_host_leaf(&scope)?,
                    ReservationPins::Direct(_) => control.exclude(&scope, false)?,
                }
            }
            batch.compare(&scope, false)?;
            batch.audit(self, &scope)?;
            pins.push(pin.as_fd().try_clone_to_owned().map_err(state_io)?);
            batch.hold(scope);
        }
        let mine = RootSet::of(roots);
        let writers = writers.into_iter().map(|(record, why)| (record, Some(why)));
        for (record, writer) in records.into_iter().map(|r| (r, None)).chain(writers) {
            if record.vm == vm {
                // A writer's refusal names its record; a seal's, its claim.
                const HELD: &str = "state key already has a write generation";
                return Err(refused(&match &writer {
                    Some(writer) => writer.refusal(HELD),
                    None => match kept.iter().find(|(_, id)| *id == vm) {
                        Some((refusal, _)) => refusal.clone(),
                        None => HELD.into(),
                    },
                }));
            }
            if !writes && roots.is_empty() {
                continue;
            }
            // Rev 3.6, the first run wins, on a proved containment only: no
            // writable exact file of one live run in another's writable
            // folder; nor a live build's proved writable directory in, at or
            // above this run's folders. An unproved footprint is no overlap.
            let seal = record.is_seal();
            let theirs = RootSet::of(record.roots()?);
            let proved = record.proved();
            // A writable exact file takes the proof: also the host rule
            // against their roots.
            for w in &batch.held {
                theirs.host_rule(w.chain()).inspect_err(|_| {
                    tracing::warn!(live_vm = %record.vm, "a writable exact file on a live writable folder's device through another mount");
                })?;
            }
            if batch.held.iter().any(|w| theirs.holds(w.visible()))
                || (seal && proved.iter().any(|w| mine.holds(w.visible())))
                || (!seal
                    && proved
                        .iter()
                        .any(|w| holds_or_within(roots, w.chain(), w.label())))
            {
                return Err(live_overlap(&record.vm));
            }
            if !writes {
                continue;
            }
            // R7 soak S1: a writer's refusal names its record.
            let scopes = record.scopes().map_err(|e| match &writer {
                Some(writer) => refused(&writer.refusal("unproved writer footprint")),
                None => e,
            })?;
            for w in scopes {
                batch.compare(&w, false)?;
                batch.audit(self, &w)?;
            }
        }
        // Rev 3.6: another VM's recorded build directory in, at or above
        // this run's folders, by its chain; one that cannot be read is no
        // overlap. The run's own build directory may be in them.
        #[cfg(target_os = "linux")]
        if !roots.is_empty() {
            let dirs = recorded_build_dirs(&lock, auth).unwrap_or_default();
            for (id, dir) in dirs.into_iter().filter(|(id, _)| *id != vm) {
                let Ok(dir) = dir.canonicalize() else {
                    continue;
                };
                if FolderRoot::at(&dir).is_some_and(|l| holds_or_within(roots, l.chain(), &dir)) {
                    return Err(live_overlap(&id));
                }
            }
        }
        // Review C14: the recorded build directories, of this session or not.
        // With writable exact files, every readable record (an unreadable one
        // is S216); with writable folders only, the folders that are gone.
        let records = if writes {
            reserved_build_dirs(&lock, auth)?
        } else if !roots.is_empty() {
            build_dir_records(&lock, auth, false).unwrap_or_default()
        } else {
            Vec::new()
        };
        for (id, dir, proven) in records {
            // Round 2: a name that is not absolute names no folder.
            if !dir.is_absolute() {
                continue;
            }
            if !gone(&dir) {
                if !writes {
                    continue;
                }
                // Round 3: the name is one of the run's writable files (by
                // lstat: a link at the name is none). A build that makes the
                // folder again replaces it.
                use std::os::unix::fs::MetadataExt;
                if std::fs::symlink_metadata(&dir).is_ok_and(|m| batch.index.leaf(m.dev(), m.ino()))
                {
                    let what = "over a writable file";
                    return Err(missing_build_dir(&id, &dir, &self.roots, what));
                }
                let named = |e| of_record(&id, e);
                let removed = if proven {
                    #[cfg(test)]
                    if let Some(hook) = tests::BEFORE_WITNESS.with(|h| h.borrow_mut().take()) {
                        hook();
                    }
                    match Witness::directory(&dir) {
                        Ok(w) => {
                            batch.compare(&w, false).map_err(named)?;
                            batch.audit(self, &w).map_err(named)?;
                            false
                        }
                        Err(_) if gone(&dir) => true,
                        Err(e) => return Err(named(e)),
                    }
                } else {
                    // Round 2: maybe another project's, so a hint only: by
                    // identity, the run's writable files and its folder may
                    // not hold each other. No owner, mode, device, mount or
                    // tree rule; no folder at the name holds none.
                    match hinted_folder(&dir) {
                        Some(folder) => {
                            let meets =
                                |w: &Witness| folder.holds(w.chain()) || folder.within(w.chain());
                            if batch.held.iter().any(meets) {
                                return Err(named(refused(
                                    "writable scopes refer to the same object or overlapping subtrees",
                                )));
                            }
                            false
                        }
                        None => gone(&dir),
                    }
                };
                if !removed {
                    continue;
                }
            }
            // A folder that is gone holds nothing now, but a build makes it
            // again by its path: a writable folder of this run at or above
            // that path, or a writable file of it that is now a part of that
            // path, is refused. The run's own build directory may be in its
            // folders. An unproven record refuses only by identity.
            let own = id == vm;
            let mine = if own { &RootSet::of(&[]) } else { &mine };
            if let Some(what) = under_a_grant(mine, &batch.index, &dir, proven && !own) {
                return Err(missing_build_dir(&id, &dir, &self.roots, what));
            }
        }
        // One durable high-water mark outside prunable VM state: even a destroy plus
        // daemon restart cannot re-bind a replayed seal_id to an earlier run tuple.
        // Rev 3.6h: by descriptor from the state folder `lock` holds, which
        // `ensure` proved with the counter's entries.
        let counter = match at::folder(&lock, SEALED_INSTANCES.as_ref()) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                match nix::sys::stat::mkdirat(
                    &lock,
                    SEALED_INSTANCES,
                    nix::sys::stat::Mode::S_IRWXU,
                ) {
                    Ok(()) | Err(nix::errno::Errno::EEXIST) => {}
                    Err(e) => return Err(state_io(e.into())),
                }
                at::folder(&lock, SEALED_INSTANCES.as_ref())
            }
            counter => counter,
        }
        .map_err(state_io)?;
        // Review M1: `stored` was read before the flock. An ordinary start in
        // another adapter process on this state folder may have booted the key
        // since; under the flock its `state.json` shows it.
        let dir = super::state_dir::vm_dir_proven(&lock, &self.base, &vm)?;
        let booted = read_instance(&dir).map_err(|e| {
            state_fault(&format!(
                "the VM state file `~/.iii/sandbox/workers/<vm_id>/{STATE_FILE}` cannot be read ({e})"
            ))
        })?;
        let next = read_instance(&counter)
            .map_err(|e| state_fault(&format!("the sealed instance counter cannot be read ({e})")))?
            .max(booted)
            .checked_add(1)
            .ok_or_else(|| state_fault("sealed instance exhausted"))?
            .max(floor);
        let instance = std::num::NonZeroU64::new(next)
            .ok_or_else(|| state_fault("invalid sealed instance"))?;
        store_instance(&counter, next)
            .and_then(|()| lock.sync_all())
            .map_err(state_io)?;
        // A scoped stop must authorize the Preparing slot before spawn writes its
        // control files. No write generation exists yet on these fallible operations.
        store_state_key(&dir, state_key).map_err(state_io)?;
        let marker = Marker::create(
            &self.base,
            Some(&lock),
            Record::new(vm.clone(), Some(start), Some(batch.held)).with_roots(roots.to_vec()),
            pins,
            false,
        )?;
        drop(lock);
        let mut slots = self.slots();
        // `WorkerVms::drop` may have run since the key was reserved: it
        // stops only the preparations it finds under `slots`.
        if self.shutting_down.load(Ordering::Acquire) {
            drop(slots);
            return Err(state_fault("manager is shutting down"));
        }
        if let Some(process) = process {
            self.preparations
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(vm.clone(), (instance.get(), process));
        }
        // The busy key kept every other start, stop's cancel aside.
        let cancelled = matches!(slots.get(&vm), Some(Slot::Preparing(_, s, true)) if *s == start);
        slots.insert(
            vm.clone(),
            Slot::Preparing(instance.get(), start, cancelled),
        );
        drop(slots);
        placeholder.prev = None;
        Ok(SealedWriteReservation {
            pending: Pending {
                owner: self,
                key: state_key.into(),
                vm,
                start,
                instance,
            },
            marker,
        })
    }
}

#[cfg(test)]
mod tests;

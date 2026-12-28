// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! A host-only overlap index, not a mount opener. The leaf used for I/O must still be the
//! admission FD. At coexistence we also check directory contents: unrelated root inodes
//! alone say nothing about a nested mount or a hard link between the two trees. The host
//! controls the directory topology; a peer with adapter uid/root could change it at will.

use super::*;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::os::unix::fs::MetadataExt;

/// The most identities in a chain: a path below `PATH_MAX` bytes has at most
/// `PATH_MAX / 2` parts, plus `/`. The only depth bound (R7 rev 3).
pub(super) const LEVELS: usize = libc::PATH_MAX as usize / 2 + 1;

/// Opens a folder for its identity only: no read access, no blocking FIFO
/// open. macOS has no `O_PATH`.
#[cfg(target_os = "linux")]
pub(super) const SEARCH: nix::fcntl::OFlag = nix::fcntl::OFlag::O_PATH;
#[cfg(target_os = "macos")]
pub(super) const SEARCH: nix::fcntl::OFlag = nix::fcntl::OFlag::from_bits_retain(libc::O_SEARCH);

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(super) struct Id {
    dev: u64,
    ino: u64,
    mount: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Witness {
    label: PathBuf,
    chain: Vec<Id>,
    /// A host-admitted exact file (rev 3.4): it is compared by the host rule
    /// and audited against the host file system list, also when a later
    /// generation or build reads it from the ledger.
    #[serde(default, skip_serializing_if = "is_false")]
    host: bool,
    /// A file directly in a provisioned exact-file placement in /dev/shm,
    /// outside the host roots: admitted by its placement, not by the roots,
    /// and compared by the host rule (one regular file, as a host leaf).
    #[serde(default, skip_serializing_if = "is_false")]
    placement: bool,
}

/// Whether `label` names a file directly in a placement, a folder directly
/// in /dev/shm (`EligibleFiles::admit`).
fn in_placement(label: &Path) -> bool {
    label.parent().and_then(Path::parent) == Some(Path::new("/dev/shm"))
}

fn is_false(flag: &bool) -> bool {
    !flag
}

/// A summary of held scopes. `may_conflict` is false only when `exclude`
/// passes for every held scope, so most candidates need no scan of all of
/// them: a 5000-file run is O(n * depth), not O(n^2). Matches by
/// (device, inode) cover the exact identity matches.
#[derive(Default)]
pub(super) struct Held {
    /// (dev, ino) of each held leaf.
    leaves: std::collections::HashSet<(u64, u64)>,
    /// (dev, ino) of each part of each held chain.
    parts: std::collections::HashSet<(u64, u64)>,
    /// (dev, mount) of each leaf that is not compared by the host rule.
    plain: std::collections::HashSet<(u64, u64)>,
    /// The mounts of each device: of all held leaves, and of host-rule leaves.
    mounts: std::collections::HashMap<u64, std::collections::HashSet<u64>>,
    host_mounts: std::collections::HashMap<u64, std::collections::HashSet<u64>>,
    /// A held scope with no chain: every compare scans.
    empty: bool,
}

impl Held {
    pub(super) fn insert(&mut self, w: &Witness) {
        let Some(a) = w.chain.last() else {
            self.empty = true;
            return;
        };
        self.leaves.insert((a.dev, a.ino));
        self.parts.extend(w.chain.iter().map(|x| (x.dev, x.ino)));
        if !w.by_host_rule() {
            self.plain.insert((a.dev, a.mount));
        }
        self.mounts.entry(a.dev).or_default().insert(a.mount);
        if w.by_host_rule() {
            self.host_mounts.entry(a.dev).or_default().insert(a.mount);
        }
    }

    /// Whether the object (`dev`, `ino`) is a held leaf.
    pub(super) fn leaf(&self, dev: u64, ino: u64) -> bool {
        self.leaves.contains(&(dev, ino))
    }

    /// False only if `held.exclude(c, missing)` is `Ok` for every held scope.
    pub(super) fn may_conflict(&self, c: &Witness, missing: bool) -> bool {
        let Some(b) = c.chain.last() else {
            return true;
        };
        let other_mount = |m: &std::collections::HashMap<u64, std::collections::HashSet<u64>>| {
            m.get(&b.dev)
                .is_some_and(|s| s.iter().any(|&x| x != b.mount))
        };
        self.empty
            // A held scope at or above the candidate.
            || c.chain.iter().any(|x| self.leaves.contains(&(x.dev, x.ino)))
            // The candidate at or above a held scope.
            || (!missing && self.parts.contains(&(b.dev, b.ino)))
            // Two plain scopes on different devices or mounts.
            || (!c.by_host_rule() && self.plain.iter().any(|&k| k != (b.dev, b.mount)))
            // A host-rule pair on the same device and another mount.
            || other_mount(if c.by_host_rule() {
                &self.mounts
            } else {
                &self.host_mounts
            })
    }
}

#[cfg(all(test, target_os = "linux"))]
thread_local! {
    /// Tests only: on this thread no file system is on the allow list.
    pub(in crate::worker_vm) static FOREIGN_FS: std::cell::Cell<bool> =
        const { std::cell::Cell::new(false) };
}

#[cfg(target_os = "linux")]
fn foreign_filesystem() -> bool {
    #[cfg(test)]
    return FOREIGN_FS.get();
    #[cfg(not(test))]
    false
}

fn unknown() -> SandboxError {
    refused("cannot prove a controlled, alias-free directory topology")
}

/// Rev 3.6: a live run's writable folder root, by its identity chain (`/`
/// first, the root last). No label and no tree audit: it is matched only by
/// (device, inode) containment, so a bind view of the root matches too.
/// `of` also gives the chain of a build directory, with no proof.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(in crate::worker_vm) struct FolderRoot {
    chain: Vec<Id>,
}

fn same(x: &Id, y: &Id) -> bool {
    (x.dev, x.ino) == (y.dev, y.ino)
}

impl FolderRoot {
    /// The chain of the folder `pin`, walking up with `..` (mounts are
    /// crossed) until `..` is the directory itself.
    #[cfg(target_os = "linux")]
    pub(in crate::worker_vm) fn of(pin: &File) -> Result<Self, SandboxError> {
        use nix::fcntl::{OFlag, openat};
        let flags = OFlag::O_PATH | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
        let up = |dir: &File, name: &str| {
            openat(dir, name, flags, nix::sys::stat::Mode::empty())
                .map(File::from)
                .map_err(|_| unknown())
        };
        let mut here = up(pin, ".")?;
        let mut chain = vec![identity(here.as_fd())?];
        while chain.len() <= LEVELS {
            let parent = up(&here, "..")?;
            let id = identity(parent.as_fd())?;
            if chain.last() == Some(&id) {
                chain.reverse();
                return Ok(Self { chain });
            }
            chain.push(id);
            here = parent;
        }
        Err(unknown())
    }

    /// macOS (R8, C2): [`Self::of`] with `O_SEARCH` (no `O_PATH` there),
    /// else a plain directory open; every step `O_NOFOLLOW`.
    #[cfg(target_os = "macos")]
    pub(in crate::worker_vm) fn of(pin: &File) -> Result<Self, SandboxError> {
        use std::os::fd::{AsRawFd, FromRawFd};
        let up = |dir: &File, name: &std::ffi::CStr| {
            let open = |flags| {
                // SAFETY: a live directory fd and a C string.
                let fd = unsafe {
                    libc::openat(
                        dir.as_raw_fd(),
                        name.as_ptr(),
                        flags | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                    )
                };
                // SAFETY: openat gave us this fresh descriptor.
                (fd >= 0).then(|| unsafe { File::from_raw_fd(fd) })
            };
            open(libc::O_SEARCH)
                .or_else(|| open(libc::O_RDONLY))
                .ok_or_else(unknown)
        };
        let mut here = up(pin, c".")?;
        let mut chain = vec![identity(here.as_fd())?];
        while chain.len() <= LEVELS {
            let parent = up(&here, c"..")?;
            let id = identity(parent.as_fd())?;
            if chain.last() == Some(&id) {
                chain.reverse();
                return Ok(Self { chain });
            }
            chain.push(id);
            here = parent;
        }
        Err(unknown())
    }

    /// The chain of the directory at `path`, opened with no read access
    /// (never a blocking FIFO open); `None` if it cannot be read.
    pub(in crate::worker_vm) fn at(path: &Path) -> Option<Self> {
        use nix::fcntl::{OFlag, open};
        let flags = SEARCH | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC;
        let dir = open(path, flags, nix::sys::stat::Mode::empty()).ok()?;
        Self::of(&File::from(dir)).ok()
    }

    /// A chain as `of` makes it; a stored one is refused otherwise.
    pub(super) fn valid(&self) -> bool {
        (1..=LEVELS).contains(&self.chain.len())
    }

    pub(super) fn chain(&self) -> &[Id] {
        &self.chain
    }

    /// The object at the end of `chain` is this root or below it.
    pub(super) fn holds(&self, chain: &[Id]) -> bool {
        let root = self.chain.last();
        root.is_some_and(|r| chain.iter().any(|x| same(x, r)))
    }

    /// This root is the object at the end of `chain` or below it.
    pub(super) fn within(&self, chain: &[Id]) -> bool {
        let leaf = chain.last();
        leaf.is_some_and(|l| self.chain.iter().any(|x| same(x, l)))
    }

    /// The Rev 3.4 host rule for a candidate that takes the proof: the end of
    /// `chain` on this root's device through another mount (a bind view)
    /// cannot be proved apart. `unknown` then.
    pub(super) fn host_rule(&self, chain: &[Id]) -> Result<(), SandboxError> {
        match (self.chain.last(), chain.last()) {
            (Some(r), Some(c)) if r.dev == c.dev && r.mount != c.mount => Err(unknown()),
            _ => Ok(()),
        }
    }
}

/// Rev 3.6: how many entries of `chain`, from `/`, are above the deepest
/// `.iii` name of `named` and `rest`. A root among them holds the candidate
/// only through Compose state, which the folder proxy hides and never
/// creates, renames or links at any depth: no overlap. `named` names `chain`
/// one part per entry and `rest` (a part not made yet) is plain names, or
/// this is 0.
pub(super) fn hidden_depth(chain: &[Id], named: &Path, rest: &Path) -> usize {
    use std::os::unix::ffi::OsStrExt;
    use std::path::Component;
    let parts: Vec<_> = named.components().chain(rest.components()).collect();
    let aligned = named.components().count() == chain.len()
        && parts.first() == Some(&Component::RootDir)
        && parts[1..].iter().all(|c| matches!(c, Component::Normal(_)));
    let hidden = |c: &Component| {
        matches!(c, Component::Normal(n)
            if crate::cli::source_watcher::is_compose_state(n.as_bytes()))
    };
    match parts.iter().rposition(hidden) {
        Some(deepest) if aligned => deepest.min(chain.len()),
        _ => 0,
    }
}

/// The (device, inode) and the (device, mount) of each root of a set:
/// `holds` in O(depth), `host_rule` in O(1).
pub(super) struct RootSet {
    roots: std::collections::HashSet<(u64, u64)>,
    mounts: std::collections::HashMap<u64, std::collections::HashSet<u64>>,
}

impl RootSet {
    pub(super) fn of<'a>(roots: impl IntoIterator<Item = &'a FolderRoot>) -> Self {
        let mut set = Self {
            roots: Default::default(),
            mounts: Default::default(),
        };
        for r in roots.into_iter().filter_map(|r| r.chain.last()) {
            set.roots.insert((r.dev, r.ino));
            set.mounts.entry(r.dev).or_default().insert(r.mount);
        }
        set
    }

    /// The object at the end of `chain` is one of the roots or below one.
    pub(super) fn holds(&self, chain: &[Id]) -> bool {
        chain.iter().any(|x| self.roots.contains(&(x.dev, x.ino)))
    }

    /// `FolderRoot::host_rule` against every root.
    pub(super) fn host_rule(&self, chain: &[Id]) -> Result<(), SandboxError> {
        let Some(c) = chain.last() else {
            return Ok(());
        };
        match self.mounts.get(&c.dev) {
            Some(m) if m.iter().any(|&x| x != c.mount) => Err(unknown()),
            _ => Ok(()),
        }
    }
}

#[cfg(target_os = "linux")]
fn identity(fd: BorrowedFd<'_>) -> Result<Id, SandboxError> {
    let mut st = std::mem::MaybeUninit::<libc::statx>::uninit();
    let mask = libc::STATX_INO | libc::STATX_MNT_ID;
    // SAFETY: borrowed live fd, empty C string and writable statx buffer. Read only on success.
    if unsafe {
        libc::statx(
            fd.as_raw_fd(),
            c"".as_ptr(),
            libc::AT_EMPTY_PATH,
            mask,
            st.as_mut_ptr(),
        )
    } != 0
    {
        return Err(unknown());
    }
    let st = unsafe { st.assume_init() };
    if st.stx_mask & mask != mask {
        return Err(unknown());
    }
    Ok(Id {
        dev: libc::makedev(st.stx_dev_major, st.stx_dev_minor),
        ino: st.stx_ino,
        mount: st.stx_mnt_id,
    })
}

/// macOS: `fstat` and the volume's `f_fsid` (`platform::mount_id`); a user
/// cannot make a bind view there. `dev` as std's `MetadataExt::dev` gives it.
#[cfg(target_os = "macos")]
fn identity(fd: BorrowedFd<'_>) -> Result<Id, SandboxError> {
    let st = nix::sys::stat::fstat(fd).map_err(|_| unknown())?;
    Ok(Id {
        dev: st.st_dev as u64,
        ino: st.st_ino,
        mount: crate::sealed::platform::mount_id(fd).map_err(|_| unknown())?,
    })
}

// Device numbers alone do not distinguish bind views. Keep ordinary build authorization on
// these hosts, but do not turn missing mount-view evidence into a positive reservation.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn identity(_: BorrowedFd<'_>) -> Result<Id, SandboxError> {
    Err(refused(
        "sealed write overlap proof requires Linux mount-view identity",
    ))
}

fn index_child(parent: &File, name: &std::ffi::OsStr) -> Result<File, SandboxError> {
    open_child(parent, name).map_err(|_| unknown())
}

fn open_child(parent: &File, name: &std::ffi::OsStr) -> nix::Result<File> {
    use nix::fcntl::{OFlag, openat};
    #[cfg(target_os = "linux")]
    let walk = OFlag::O_PATH;
    #[cfg(not(target_os = "linux"))]
    let walk = OFlag::O_RDONLY | OFlag::O_NONBLOCK;
    openat(
        parent,
        name,
        walk | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
        nix::sys::stat::Mode::empty(),
    )
    .map(File::from)
}

fn trusted(file: &File, ancestor: bool) -> Result<(), SandboxError> {
    trusted_metadata(&file.metadata().map_err(state_io)?, ancestor)
}

fn trusted_metadata(m: &std::fs::Metadata, ancestor: bool) -> Result<(), SandboxError> {
    let uid = unsafe { libc::geteuid() };
    if fault(m.uid(), m.mode(), uid, ancestor && m.is_dir())
        || (!m.is_dir() && !(m.is_file() && m.nlink() == 1))
    {
        return Err(refused(
            "a writable scope or a folder above it is owned by another user, \
             is writable by others, or is a link or special file",
        ));
    }
    Ok(())
}

/// Rev 3.6e: group write is allowed. The boundary is what the worker can
/// reach, and a run pins by identity: a replaced file gives ESTALE, and a
/// folder op walks with openat2 and checks (dev, ino). A group member who can
/// write the content does not widen that reach. Another owner than this user
/// or root, or write by others, is refused. A sticky folder above the scope
/// keeps others' entries out of it; a scope itself is never a shared sticky
/// folder.
fn fault(owner: u32, mode: u32, uid: u32, folder_above: bool) -> bool {
    (owner != uid && owner != 0) || (mode & 0o002 != 0 && !(folder_above && mode & 0o1000 != 0))
}

impl Witness {
    pub(super) fn chain(&self) -> &[Id] {
        &self.chain
    }

    pub(super) fn label(&self) -> &Path {
        &self.label
    }

    /// Rev 3.6: the part of the chain a live writable folder can hold: below
    /// the deepest `.iii` name of the label (`hidden_depth`).
    pub(super) fn visible(&self) -> &[Id] {
        &self.chain[hidden_depth(&self.chain, &self.label, Path::new(""))..]
    }

    /// One regular file, a host or a placement leaf: compared by `host_rule`.
    fn by_host_rule(&self) -> bool {
        self.host || self.placement
    }

    pub(super) fn locate(path: &Path) -> Result<(Self, File), SandboxError> {
        Self::walk(path, true)
    }

    /// `trust`: each folder above the leaf by `trusted`. The adapter state
    /// folder has its own rule (`state_dir::ensure`).
    fn walk(path: &Path, trust: bool) -> Result<(Self, File), SandboxError> {
        if !path.is_absolute() || path.as_os_str().len() >= libc::PATH_MAX as usize {
            return Err(unknown());
        }
        let mut file = File::open("/").map_err(state_io)?;
        let mut label = PathBuf::from("/");
        let mut chain = vec![identity(file.as_fd())?];
        for c in path.components().skip(1) {
            let std::path::Component::Normal(name) = c else {
                return Err(unknown());
            };
            if chain.len() >= LEVELS {
                return Err(unknown());
            }
            if trust {
                trusted(&file, true)?;
            }
            file = index_child(&file, name)?;
            label.push(name);
            chain.push(identity(file.as_fd())?);
        }
        if label.as_os_str() != path.as_os_str() {
            return Err(unknown());
        }
        Ok((
            Self {
                label,
                chain,
                host: false,
                placement: false,
            },
            file,
        ))
    }

    pub(super) fn directory(path: &Path) -> Result<Self, SandboxError> {
        let (w, fd) = Self::locate(path)?;
        trusted(&fd, false)?;
        if !fd.metadata().map_err(state_io)?.is_dir() {
            return Err(unknown());
        }
        Ok(w)
    }

    /// Rev 3.6d: the adapter state folder, which `lock_build_dirs` proved
    /// private (`state_dir`) and holds open as `proven`. The walk must end
    /// at that folder (review L4): a link on `path` names another one.
    pub(super) fn state(path: &Path, proven: &File) -> Result<Self, SandboxError> {
        let (w, fd) = Self::walk(path, false)?;
        if !fd.metadata().map_err(state_io)?.is_dir()
            || w.chain.last() != Some(&identity(proven.as_fd())?)
        {
            // Review L4: the state folder, not an unknown topology.
            tracing::warn!(path = %path.display(), "the state folder path names another folder");
            return Err(SandboxError::StateFolderRefused(
                "adapter state folder `~/.iii/sandbox/workers` is not the folder its path names; check for a link on its path".into(),
            ));
        }
        Ok(w)
    }

    pub(super) fn pinned(path: &Path, pin: &PinnedMount) -> Result<Self, SandboxError> {
        let (w, index) = Self::locate(path)?;
        trusted(&index, false)?;
        let id = identity(pin.as_fd())?;
        if w.chain.last() != Some(&id) || pin.identity != (id.dev, id.ino) {
            return Err(unknown());
        }
        Ok(w)
    }

    /// Rev 3.4: a host-admitted exact file, compared and audited by the host
    /// rules.
    #[cfg(any(target_os = "linux", sealed_hvf))]
    pub(super) fn host_leaf(path: &Path, pin: &PinnedMount) -> Result<Self, SandboxError> {
        let mut w = Self::pinned(path, pin)?;
        w.host = true;
        Ok(w)
    }

    /// A file of a provisioned placement (`ReservationPins::Eligible`).
    #[cfg(target_os = "linux")]
    pub(super) fn placement_leaf(path: &Path, pin: &PinnedMount) -> Result<Self, SandboxError> {
        let mut w = Self::pinned(path, pin)?;
        w.placement = true;
        Ok(w)
    }

    pub(super) fn validate(&self, vms: &WorkerVms) -> Result<(), SandboxError> {
        // Each label by its own admission; `locate` proves the canonical form.
        let admitted = if self.placement {
            in_placement(&self.label)
        } else {
            // Another run's label: its admission error would name its path.
            vms.admit(&self.label).map_err(|_| {
                refused("a recorded writable scope is not under this adapter's host roots")
            })? == self.label
        };
        if !admitted {
            return Err(unknown());
        }
        let (mut now, fd) = Self::locate(&self.label)?;
        now.host = self.host;
        now.placement = self.placement;
        if &now != self {
            return Err(unknown());
        }
        #[cfg(target_os = "linux")]
        if self.host {
            let kind = nix::sys::statfs::fstatfs(&fd)
                .map_err(|_| unknown())?
                .filesystem_type();
            if let Some(refusal) = host_filesystem_refusal(kind) {
                return Err(refusal);
            }
        }
        #[cfg(target_os = "linux")]
        if !self.host {
            // These local filesystems do not allow ordinary directory hard links. Do not
            // assume the same semantics from inode numbers supplied by FUSE or a server.
            let mut fs = std::mem::MaybeUninit::<libc::statfs>::uninit();
            // SAFETY: live fd and writable statfs buffer. Read only on success.
            if unsafe { libc::fstatfs(fd.as_raw_fd(), fs.as_mut_ptr()) } != 0
                || foreign_filesystem()
                || !matches!(
                    unsafe { fs.assume_init() }.f_type,
                    libc::TMPFS_MAGIC
                        | libc::EXT4_SUPER_MAGIC
                        | libc::XFS_SUPER_MAGIC
                        | libc::BTRFS_SUPER_MAGIC
                )
            {
                return Err(refused(
                    "writable overlap index requires a supported local filesystem",
                ));
            }
        }
        // macOS: a local APFS volume only (no folder hard links there).
        #[cfg(target_os = "macos")]
        if !matches!(crate::sealed::platform::fs_refusal(fd.as_fd()), Ok(None)) {
            return Err(refused(
                "writable overlap index requires a supported local filesystem",
            ));
        }
        audit(
            &fd,
            *self.chain.last().ok_or_else(unknown)?,
            self.chain.len(),
        )
    }

    /// For a provisioner-locked direct regular leaf only. EligibleFiles has
    /// excluded manager state (and all configured state roots) by live FD.
    /// Recheck that the indexed leaf and state still occupy distinct devices
    /// and neither chain contains the other; never generalize to directories.
    #[cfg(target_os = "linux")]
    pub(super) fn exclude_eligible_leaf(&self, leaf: &Self) -> Result<(), SandboxError> {
        let a = self.chain.last().ok_or_else(unknown)?;
        let b = leaf.chain.last().ok_or_else(unknown)?;
        let same = |x: &Id, y: &Id| (x.dev, x.ino) == (y.dev, y.ino);
        if a.dev == b.dev
            || self.chain.iter().any(|x| same(x, b))
            || leaf.chain.iter().any(|x| same(x, a))
        {
            return Err(unknown());
        }
        Ok(())
    }

    /// Rev 3.4: the control (the adapter base) against a host-admitted leaf.
    #[cfg(any(target_os = "linux", sealed_hvf))]
    pub(super) fn exclude_host_leaf(&self, leaf: &Self) -> Result<(), SandboxError> {
        self.host_rule(leaf, false)
    }

    /// Rev 3.4: the rule when either scope is a host-admitted or a placement
    /// leaf, one regular file with one link.
    /// - Another device: disjoint, unless one chain holds the other (a mount
    ///   of that file system inside it), which is refused. Identities match
    ///   by (device, inode), so a bind view of the same directory matches.
    /// - The same device and mount: the `exclude` rule.
    /// - The same device on another mount (a bind alias): unknown.
    fn host_rule(&self, other: &Self, missing_suffix: bool) -> Result<(), SandboxError> {
        let a = self.chain.last().ok_or_else(unknown)?;
        let b = other.chain.last().ok_or_else(unknown)?;
        let overlap =
            || refused("writable scopes refer to the same object or overlapping subtrees");
        if a.dev != b.dev {
            let same = |x: &Id, y: &Id| (x.dev, x.ino) == (y.dev, y.ino);
            if other.chain.iter().any(|x| same(x, a))
                || (!missing_suffix && self.chain.iter().any(|x| same(x, b)))
            {
                return Err(overlap());
            }
            return Ok(());
        }
        if a.mount != b.mount {
            return Err(unknown());
        }
        if other.chain.contains(a) || (!missing_suffix && self.chain.contains(b)) {
            return Err(overlap());
        }
        Ok(())
    }

    /// A missing suffix can be made in an ancestor *of* a seal, but never below the seal.
    pub(super) fn exclude(
        &self,
        candidate: &Self,
        missing_suffix: bool,
    ) -> Result<(), SandboxError> {
        if self.by_host_rule() || candidate.by_host_rule() {
            return self.host_rule(candidate, missing_suffix);
        }
        let a = self.chain.last().ok_or_else(unknown)?;
        let b = candidate.chain.last().ok_or_else(unknown)?;
        if a.mount != b.mount || a.dev != b.dev {
            return Err(unknown());
        }
        if candidate.chain.contains(a) || (!missing_suffix && self.chain.contains(b)) {
            return Err(refused(
                "writable scopes refer to the same object or overlapping subtrees",
            ));
        }
        Ok(())
    }
}

/// Rev 3.4: a host-admitted leaf may be on any local file system except
/// those whose names or identities are not stable, and overlayfs.
#[cfg(target_os = "linux")]
fn host_filesystem_refusal(kind: nix::sys::statfs::FsType) -> Option<SandboxError> {
    let name = crate::sealed::mounts::unstable_filesystem(kind)
        .or((kind == nix::sys::statfs::OVERLAYFS_SUPER_MAGIC).then_some("overlayfs"))?;
    Some(SandboxError::UnsupportedFilesystem(format!(
        "a writable exact file: filesystem {name} is not supported \
         (names and identities are not stable)"
    )))
}

/// Every object at or under `fd` is trusted and on the root's device and
/// mount. Depth-first with an explicit stack, one descriptor per level and
/// no recursion. No count bound (R7 rev 3: the host is the limit); `depth`
/// (the parts above `fd`) plus the levels below stay within `LEVELS`, as for
/// any path.
fn audit(fd: &File, root: Id, depth: usize) -> Result<(), SandboxError> {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    if depth > LEVELS {
        return Err(unknown());
    }
    let Some(names) = visit(fd, root)? else {
        return Ok(());
    };
    let mut stack = vec![(fd.try_clone().map_err(state_io)?, names)];
    while let Some((dir, names)) = stack.last_mut() {
        let Some(name) = names.pop() else {
            stack.pop();
            continue;
        };
        // Removed since the listing: nothing of it is left to check.
        let child = match open_child(dir, OsStr::from_bytes(&name)) {
            Ok(child) => child,
            Err(nix::errno::Errno::ENOENT) => continue,
            Err(_) => return Err(unknown()),
        };
        if depth + stack.len() > LEVELS {
            return Err(unknown());
        }
        if let Some(names) = visit(&child, root)? {
            stack.push((child, names));
        }
    }
    Ok(())
}

/// Checks one object of an audit; for a directory, also its entry names.
fn visit(fd: &File, root: Id) -> Result<Option<Vec<Vec<u8>>>, SandboxError> {
    use nix::errno::Errno;
    use nix::fcntl::{OFlag, openat};
    use std::ffi::CStr;
    use std::os::fd::IntoRawFd;
    let m = fd.metadata().map_err(state_io)?;
    // A file unlinked since it was opened is gone from the tree.
    if m.is_file() && m.nlink() == 0 {
        return Ok(None);
    }
    trusted_metadata(&m, false)?;
    let here = identity(fd.as_fd())?;
    if here.dev != root.dev || here.mount != root.mount {
        return Err(unknown());
    }
    if !m.is_dir() {
        return Ok(None);
    }
    // Independent stream for metadata enumeration, relative to the verified directory FD;
    // no regular file is opened for access and no stream changes a mount's file offset.
    let stream_fd = openat(
        fd,
        ".",
        OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC,
        nix::sys::stat::Mode::empty(),
    )
    .map_err(|_| unknown())?;
    struct Stream(std::ptr::NonNull<libc::DIR>);
    impl Drop for Stream {
        fn drop(&mut self) {
            unsafe {
                libc::closedir(self.0.as_ptr());
            }
        }
    }
    // SAFETY: fdopendir consumes this independent fd on success only.
    let stream = Stream(
        std::ptr::NonNull::new(unsafe { libc::fdopendir(stream_fd.as_raw_fd()) })
            .ok_or_else(unknown)?,
    );
    let _ = stream_fd.into_raw_fd();
    let mut names = Vec::new();
    loop {
        Errno::clear();
        // SAFETY: exclusive access to live stream, consume each name before the next read.
        let ent = unsafe { libc::readdir(stream.0.as_ptr()) };
        if ent.is_null() {
            return if Errno::last_raw() == 0 {
                Ok(Some(names))
            } else {
                Err(unknown())
            };
        }
        let name = unsafe { CStr::from_ptr((*ent).d_name.as_ptr()) }.to_bytes();
        if name != b"." && name != b".." {
            names.push(name.to_vec());
        }
    }
}

/// Rev 3.6e, by owner and mode alone (synthetic stat values: a test cannot
/// chown).
#[cfg(test)]
mod trust_tests {
    use super::fault;

    #[test]
    fn group_write_is_allowed_another_owner_and_other_write_are_not() {
        let me = 1000;
        for (owner, mode, above) in [
            (me, 0o100664, false),
            (me, 0o40775, false),
            (me, 0o40775, true),
            (0, 0o40775, true),
            (0, 0o41777, true),
            (me, 0o100600, false),
        ] {
            assert!(!fault(owner, mode, me, above), "{owner} {mode:o} {above}");
        }
        for (owner, mode, above) in [
            (1001, 0o100600, false),
            (1001, 0o40755, true),
            (me, 0o100666, false),
            (me, 0o40777, true),
            (0, 0o40777, true),
            // A scope itself is never a shared sticky folder.
            (me, 0o41777, false),
        ] {
            assert!(fault(owner, mode, me, above), "{owner} {mode:o} {above}");
        }
    }

    /// Review L4: the control witness names the folder that was proven and
    /// locked, not one a path resolves to later.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn the_state_witness_must_end_at_the_proven_folder() {
        use super::Witness;
        let t = crate::worker_vm::state_dir::private_tempdir();
        let (a, b) = (t.path().join("a"), t.path().join("b"));
        std::fs::create_dir(&a).unwrap();
        std::fs::create_dir(&b).unwrap();
        let a = a.canonicalize().unwrap();
        let proven = std::fs::File::open(&a).unwrap();
        assert!(Witness::state(&a, &proven).is_ok());
        assert!(matches!(
            Witness::state(&b.canonicalize().unwrap(), &proven),
            Err(crate::sandbox_daemon::SandboxError::StateFolderRefused(_))
        ));
    }
}

#[cfg(all(test, target_os = "linux"))]
mod host_tests {
    use super::*;

    fn at(dev: u64, ino: u64, mount: u64) -> Id {
        Id { dev, ino, mount }
    }
    fn witness(chain: Vec<Id>, host: bool) -> Witness {
        Witness {
            label: PathBuf::from("/synthetic"),
            chain,
            host,
            placement: false,
        }
    }
    /// The adapter state: `/` (dev 1) > home > base, all on mount 1.
    fn state() -> Witness {
        witness(vec![at(1, 2, 1), at(1, 10, 1), at(1, 20, 1)], false)
    }
    fn leaf(chain: Vec<Id>) -> Witness {
        witness(chain, true)
    }
    fn overlap(e: SandboxError) -> bool {
        e.to_string().contains("overlapping subtrees")
    }
    fn unknown_topology(e: SandboxError) -> bool {
        e.to_string().contains("alias-free directory topology")
    }

    #[test]
    fn another_device_is_disjoint_unless_one_chain_holds_the_other() {
        // `/data` is its own file system (dev 2): disjoint.
        let data = leaf(vec![at(1, 2, 1), at(2, 2, 2), at(2, 5, 2)]);
        state().exclude_host_leaf(&data).unwrap();
        // A file system mounted inside the state (dev 3 at base/mnt).
        let inside = leaf(vec![
            at(1, 2, 1),
            at(1, 10, 1),
            at(1, 20, 1),
            at(3, 2, 3),
            at(3, 7, 3),
        ]);
        assert!(overlap(state().exclude_host_leaf(&inside).unwrap_err()));
        // A bind view of the state on another mount still matches by
        // (device, inode).
        let view = leaf(vec![at(4, 2, 4), at(1, 20, 5), at(4, 9, 4)]);
        assert!(overlap(state().exclude_host_leaf(&view).unwrap_err()));
    }

    #[test]
    fn the_same_device_and_mount_keeps_the_exclude_rule() {
        let project = leaf(vec![at(1, 2, 1), at(1, 10, 1), at(1, 30, 1), at(1, 31, 1)]);
        state().exclude_host_leaf(&project).unwrap();
        let in_state = leaf(vec![at(1, 2, 1), at(1, 10, 1), at(1, 20, 1), at(1, 21, 1)]);
        assert!(overlap(state().exclude_host_leaf(&in_state).unwrap_err()));
        // Two writable scopes of one run: the same file, or two files.
        assert!(overlap(project.exclude(&project, false).unwrap_err()));
        let other = leaf(vec![at(1, 2, 1), at(1, 10, 1), at(1, 30, 1), at(1, 32, 1)]);
        project.exclude(&other, false).unwrap();
    }

    #[test]
    fn the_same_device_on_another_mount_is_unknown() {
        let alias = leaf(vec![at(1, 2, 1), at(1, 40, 5), at(1, 41, 5)]);
        assert!(unknown_topology(
            state().exclude_host_leaf(&alias).unwrap_err()
        ));
        // Also between scopes, in either order.
        let project = leaf(vec![at(1, 2, 1), at(1, 30, 1), at(1, 31, 1)]);
        assert!(unknown_topology(
            project.exclude(&alias, false).unwrap_err()
        ));
        assert!(unknown_topology(
            alias.exclude(&project, false).unwrap_err()
        ));
    }

    #[test]
    fn a_host_leaf_takes_the_host_rule_against_any_scope() {
        // A held host leaf on dev 2 against a build output on dev 1 (a
        // missing suffix): disjoint.
        let held = leaf(vec![at(1, 2, 1), at(2, 2, 2), at(2, 5, 2)]);
        let build = witness(vec![at(1, 2, 1), at(1, 10, 1), at(1, 50, 1)], false);
        held.exclude(&build, true).unwrap();
        // A build output above the held leaf: only a missing suffix passes.
        let above = witness(vec![at(1, 2, 1), at(2, 2, 2)], false);
        held.exclude(&above, true).unwrap();
        assert!(overlap(held.exclude(&above, false).unwrap_err()));
        // Two scopes that are not host leaves keep today's rule.
        let direct = witness(vec![at(1, 2, 1), at(2, 2, 2), at(2, 5, 2)], false);
        assert!(unknown_topology(direct.exclude(&build, true).unwrap_err()));
    }

    /// R7 code 97: a placement file (one regular file in /dev/shm) next to a
    /// build directory on another device is disjoint, in either order; the
    /// same device on another mount stays unknown.
    #[test]
    fn a_placement_leaf_takes_the_host_rule() {
        let placement = |chain| Witness {
            placement: true,
            ..witness(chain, false)
        };
        let b = placement(vec![at(1, 2, 1), at(3, 2, 3), at(3, 8, 3), at(3, 9, 3)]);
        let build = witness(vec![at(1, 2, 1), at(1, 60, 1), at(1, 61, 1)], false);
        b.exclude(&build, false).unwrap();
        b.exclude(&build, true).unwrap();
        build.exclude(&b, false).unwrap();
        // A build directory above the placement.
        let above = witness(vec![at(1, 2, 1), at(3, 2, 3)], false);
        assert!(overlap(b.exclude(&above, false).unwrap_err()));
        assert!(overlap(above.exclude(&b, false).unwrap_err()));
        let alias = witness(vec![at(1, 2, 1), at(3, 8, 7), at(3, 10, 7)], false);
        assert!(unknown_topology(b.exclude(&alias, false).unwrap_err()));
    }

    /// Rev 3.6: a candidate that takes the proof is compared with each live
    /// writable folder root by the host rule: on the root's device through
    /// another mount (a bind view of a part of it) is unknown; the same
    /// mount or another device is decided by containment alone.
    #[test]
    fn a_proved_candidate_takes_the_host_rule_against_live_roots() {
        let root = FolderRoot {
            chain: vec![at(1, 2, 1), at(1, 10, 1), at(1, 20, 1)],
        };
        let set = RootSet::of([&root]);
        let bind = [at(1, 2, 1), at(1, 30, 5), at(1, 21, 5)];
        let apart = [at(1, 2, 1), at(1, 10, 1), at(1, 22, 1)];
        let other = [at(1, 2, 1), at(4, 2, 4), at(4, 9, 4)];
        assert!(unknown_topology(root.host_rule(&bind).unwrap_err()));
        assert!(unknown_topology(set.host_rule(&bind).unwrap_err()));
        for ok in [&apart[..], &other[..], &[]] {
            root.host_rule(ok).unwrap();
            set.host_rule(ok).unwrap();
        }
    }

    #[test]
    fn a_host_leaf_is_kept_in_the_ledger_with_its_kind() {
        let plain = serde_json::to_string(&state()).unwrap();
        assert!(!plain.contains("host"), "{plain}");
        let back: Witness = serde_json::from_str(&plain).unwrap();
        assert_eq!(back, state());
        let host = leaf(vec![at(1, 2, 1), at(1, 31, 1)]);
        let back: Witness = serde_json::from_str(&serde_json::to_string(&host).unwrap()).unwrap();
        assert_eq!(back, host);
    }

    /// Every pair of a small universe: when the index clears a candidate,
    /// `exclude` passes for the held scope. Each index clause only grows
    /// with the held set, so pairs prove it for any set.
    #[test]
    fn the_held_index_never_clears_a_refused_pair() {
        let ids: Vec<Id> = (1..=2)
            .flat_map(|dev| (1..=3).flat_map(move |ino| (1..=2).map(move |m| at(dev, ino, m))))
            .collect();
        let mut chains: Vec<Vec<Id>> = ids.iter().map(|&a| vec![a]).collect();
        for &a in &ids {
            for &b in &ids {
                chains.push(vec![a, b]);
            }
        }
        let witnesses: Vec<Witness> = chains
            .iter()
            .flat_map(|c| {
                let placement = Witness {
                    placement: true,
                    ..witness(c.clone(), false)
                };
                [
                    witness(c.clone(), false),
                    witness(c.clone(), true),
                    placement,
                ]
            })
            .collect();
        let mut cleared = 0;
        for h in &witnesses {
            let mut index = Held::default();
            index.insert(h);
            for c in &witnesses {
                for missing in [false, true] {
                    if !index.may_conflict(c, missing) {
                        cleared += 1;
                        assert!(h.exclude(c, missing).is_ok(), "{h:?} {c:?} {missing}");
                    }
                }
            }
        }
        assert!(cleared > 0);
    }

    /// Synthetic leaves in one folder: each is cleared by the index, so the
    /// batch is linear (5000 against 500); the same leaf again is refused by
    /// the scan.
    #[test]
    fn five_thousand_leaves_compare_in_linear_time() {
        let file = |i: u64| {
            leaf(vec![
                at(1, 2, 1),
                at(1, 10, 1),
                at(1, 30, 1),
                at(1, 1000 + i, 1),
            ])
        };
        super::super::tests::linear(|n| {
            let start = std::time::Instant::now();
            let mut batch = super::super::Exclusions::new();
            for i in 0..n as u64 {
                let w = file(i);
                assert!(!batch.index.may_conflict(&w, false));
                batch.compare(&w, false).unwrap();
                batch.hold(w);
            }
            assert!(overlap(batch.compare(&file(17), false).unwrap_err()));
            start.elapsed()
        });
    }

    /// The largest witness fits the ledger's row: a `PATH_MAX` label of
    /// 6-byte escapes and `LEVELS` maximal identities.
    #[test]
    fn the_largest_witness_fits_one_ledger_row() {
        let w = Witness {
            label: PathBuf::from("\u{1}".repeat(libc::PATH_MAX as usize - 1)),
            chain: vec![at(u64::MAX, u64::MAX, u64::MAX); LEVELS],
            host: true,
            placement: true,
        };
        let row = serde_json::to_vec(&w).unwrap().len() + 1;
        assert!(row <= super::super::ledger::WITNESS_ROW, "{row}");
    }

    #[test]
    fn a_host_leaf_refuses_unstable_file_systems_and_overlayfs() {
        use nix::sys::statfs::FsType;
        let refused = [
            (0x4d44, "vfat/msdos"),
            (0x2011_BAB0, "exfat"),
            (0xFF53_4D42, "cifs"),
            (0x517B, "smb"),
            (0xFE53_4D42, "smb2"),
            (0x5346_544E, "ntfs"),
            (0x7366_746E, "ntfs3"),
            (0x6573_5546, "fuse"),
            (0x794c_7630, "overlayfs"),
        ];
        for (magic, name) in refused {
            let error = host_filesystem_refusal(FsType(magic)).unwrap();
            assert!(matches!(error, SandboxError::UnsupportedFilesystem(_)));
            assert!(
                error.to_string().contains(&format!(
                    "filesystem {name} is not supported (names and identities are not stable)"
                )),
                "{error}"
            );
        }
        // ext4, xfs, btrfs, tmpfs, zfs, f2fs and nfs are allowed.
        for magic in [
            0xEF53,
            0x5846_5342,
            0x9123_683E,
            0x0102_1994,
            0x2FC1_2FC1,
            0xF2F5_2010,
            0x6969,
        ] {
            assert!(
                host_filesystem_refusal(FsType(magic)).is_none(),
                "{magic:#x}"
            );
        }
    }

    /// F18 (smoke case 82): S305 with the same text, and the file system's
    /// own remedy, not the boundary one.
    #[test]
    fn a_host_leaf_on_an_unstable_file_system_names_its_own_remedy() {
        use nix::sys::statfs::FsType;
        let p = host_filesystem_refusal(FsType(0x794c_7630))
            .unwrap()
            .to_payload();
        assert_eq!(p["code"], "S305", "{p}");
        assert_eq!(
            p["message"],
            "boundary unavailable: a writable exact file: filesystem overlayfs is not \
             supported (names and identities are not stable)"
        );
        let note = p["fix_note"].as_str().unwrap();
        assert!(
            note.contains("overlayfs for a writable exact file"),
            "{note}"
        );
        assert!(!note.contains("pick a boundary"), "{note}");
    }
}

#[cfg(all(test, target_os = "linux"))]
mod audit_tests {
    use super::*;
    use std::os::unix::fs::OpenOptionsExt;
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

    /// An entry removed between the listing and its open is skipped, not
    /// refused: the audit of a folder whose files come and go passes.
    #[test]
    fn an_entry_removed_during_the_audit_is_skipped() {
        let area = super::super::fixture::area();
        let dir = area.path().canonicalize().unwrap().join("busy");
        super::super::fixture::directory(&dir);
        let stop = AtomicBool::new(false);
        std::thread::scope(|s| {
            s.spawn(|| {
                let mut i = 0u64;
                while !stop.load(Relaxed) {
                    let path = dir.join(format!("f{}", i % 64));
                    let _ = std::fs::OpenOptions::new()
                        .write(true)
                        .create(true)
                        .truncate(true)
                        .mode(0o600)
                        .open(&path);
                    let _ = std::fs::remove_file(&path);
                    i += 1;
                }
            });
            let result = (0..2000).try_for_each(|_| {
                let (w, fd) = Witness::locate(&dir)?;
                audit(&fd, *w.chain.last().ok_or_else(unknown)?, w.chain.len())
            });
            stop.store(true, Relaxed);
            result.unwrap();
        });
    }
}

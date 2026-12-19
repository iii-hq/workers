// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Manager-only authority: the admission of host folders (R10), the folder
//! proxy's loss signal, the exact project's placement and the private manager
//! sessions. No pin enters the boot descriptor manifest.
// R8: on macOS the callers (`proxy.rs` `admit_run_folders`, the managed
// exact files) land with agent C2; the integration (gate G3 in
// r8-interfaces.md) removes this line.
#![cfg_attr(sealed_hvf, allow(dead_code))]

use super::*;
#[cfg(any(target_os = "linux", sealed_hvf))]
use crate::sealed::mounts::mediated::EligibleFiles;
use crate::sealed::mounts::{HostFile, ObjectIdentity};
use crate::wire::{SealMount, SealMountKind};
use nix::fcntl::{OFlag, openat};
#[cfg(target_os = "linux")]
use nix::fcntl::{OpenHow, ResolveFlag, openat2};
use nix::sys::stat::Mode;
#[cfg(target_os = "linux")]
use nix::sys::statfs::FsType;
use std::collections::{HashMap, HashSet};
#[cfg(target_os = "linux")]
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd};
use std::os::unix::fs::MetadataExt;
use std::path::Component;
#[cfg(target_os = "linux")]
use tokio::io::unix::AsyncFd;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub(super) use macos::admit_folder_scope;

#[cfg(target_os = "linux")]
fn ordinary(c: Component<'_>) -> bool {
    matches!(c, Component::Normal(n) if !is_compose_state(n.as_encoded_bytes()))
}

/// The exact project `path`, opened `O_PATH` from `/` without symlinks.
#[cfg(target_os = "linux")]
fn open_project(path: &Path) -> io::Result<File> {
    let relative = path
        .strip_prefix("/")
        .map_err(|_| io::ErrorKind::InvalidInput)?;
    if relative.as_os_str().is_empty() || !relative.components().all(ordinary) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let how = OpenHow::new()
        .flags(OFlag::O_PATH | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC)
        .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS);
    Ok(openat2(File::open("/")?, relative, how)?.into())
}

/// A directory's device, inode and unique mount ID: the same directory
/// reached through another mount is not the same placement.
#[cfg(target_os = "linux")]
fn project_id(file: &File) -> io::Result<(ObjectIdentity, u64)> {
    if !file.metadata()?.is_dir() {
        return Err(io::ErrorKind::NotADirectory.into());
    }
    let mask = libc::STATX_INO | libc::STATX_MNT_ID_UNIQUE;
    let mut out = std::mem::MaybeUninit::uninit();
    // SAFETY: the fd and the output live through statx; AT_EMPTY_PATH queries the fd itself.
    if unsafe {
        libc::statx(
            file.as_raw_fd(),
            c"".as_ptr(),
            libc::AT_EMPTY_PATH,
            mask,
            out.as_mut_ptr(),
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: statx succeeded; every field is checked before use.
    let stat = unsafe { out.assume_init() };
    if stat.stx_mask & mask != mask || stat.stx_mnt_id == 0 {
        return Err(io::ErrorKind::Unsupported.into());
    }
    Ok((
        (
            libc::makedev(stat.stx_dev_major, stat.stx_dev_minor),
            stat.stx_ino,
        ),
        stat.stx_mnt_id,
    ))
}

fn identity(file: &File) -> io::Result<ObjectIdentity> {
    let meta = file.metadata()?;
    Ok((meta.dev(), meta.ino()))
}

/// Why a host folder is not admitted (R10).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Refusal {
    NotPlain,
    Root,
    ComposeName,
    Reserved,
    Symlink,
    Missing,
    NotADirectory,
    NotAFile,
    Linked,
    OutsideRoots,
    Unavailable,
    /// macOS (P17): an access control list lets another user write it.
    #[cfg(target_os = "macos")]
    SharedAcl,
}
impl Refusal {
    fn text(self) -> &'static str {
        match self {
            Self::NotPlain => "is not an absolute path of plain names",
            Self::Root => "is `/`, the whole host",
            Self::ComposeName => "has a `.iii` part (iii state)",
            Self::Reserved => {
                "is or is inside iii state (the adapter's or Compose's state, or the exact files' project)"
            }
            Self::Symlink => "has a symlink part: name the real directory",
            Self::Missing => "does not exist",
            Self::NotADirectory => "is not a directory",
            Self::NotAFile => "is not a regular file",
            Self::Linked => "has more than one name (a hard link)",
            Self::OutsideRoots => {
                "is outside the host roots (III_SANDBOX_HOST_ROOTS), or outside \
                 III_SANDBOX_PROJECT_ROOT when it is set"
            }
            Self::Unavailable => "cannot be opened",
            #[cfg(target_os = "macos")]
            Self::SharedAcl => {
                "has an access control list (ACL) that lets another user write it, or a folder \
                 above it: remove that allow entry (`ls -led` shows it, `chmod -a` removes it)"
            }
        }
    }
    fn of(errno: nix::errno::Errno) -> Self {
        use nix::errno::Errno;
        match errno {
            Errno::ENOENT => Self::Missing,
            Errno::ENOTDIR => Self::NotADirectory,
            Errno::ELOOP => Self::Symlink,
            _ => Self::Unavailable,
        }
    }
    /// [`Self::of`] for an `io::Error` (one without an errno is `Unavailable`).
    #[cfg(target_os = "macos")]
    fn of_io(e: io::Error) -> Self {
        e.raw_os_error().map_or(Self::Unavailable, |n| {
            Self::of(nix::errno::Errno::from_raw(n))
        })
    }
    pub(super) fn error(self, path: &str) -> SandboxError {
        SandboxError::SourceRejected(format!("folder grant at host path {path} {}", self.text()))
    }
    fn file_error(self, path: &str) -> SandboxError {
        SandboxError::SourceRejected(format!("exact file {path} {}", self.text()))
    }
}

/// What folder admission checks against: the host roots, and the objects
/// that no folder may be or be inside. The proxy hides the same `reserved`
/// objects at any depth. `reserved_paths` are their canonical paths.
pub(super) struct FolderPolicy {
    pub(super) roots: Vec<ObjectIdentity>,
    pub(super) reserved: Vec<ObjectIdentity>,
    pub(super) reserved_paths: Vec<PathBuf>,
}

/// `workers` (a host root's `.iii/workers`) and each folder in it, by
/// identity and canonical path. None when `workers` is missing; any other
/// failure refuses.
fn package_dirs(workers: &Path) -> Result<Vec<(ObjectIdentity, PathBuf)>, SandboxError> {
    let gone = |e: &io::Error| {
        matches!(
            e.kind(),
            io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
        )
    };
    // A link is no package: a sealed source never follows one, and reserving
    // its target would refuse unrelated folders.
    let folder = |path: &Path| -> Result<Option<(ObjectIdentity, PathBuf)>, SandboxError> {
        match std::fs::symlink_metadata(path) {
            Ok(m) if m.is_dir() => match path.canonicalize() {
                Ok(real) => Ok(Some(((m.dev(), m.ino()), real))),
                Err(e) if gone(&e) => Ok(None),
                Err(e) => Err(boot_error(e)),
            },
            Ok(_) => Ok(None),
            Err(e) if gone(&e) => Ok(None),
            Err(e) => Err(boot_error(e)),
        }
    };
    let Some(top) = folder(workers)? else {
        return Ok(Vec::new());
    };
    let entries = match std::fs::read_dir(workers) {
        Ok(entries) => entries,
        Err(e) if gone(&e) => return Ok(Vec::new()),
        Err(e) => return Err(boot_error(e)),
    };
    let mut dirs = vec![top];
    for entry in entries {
        dirs.extend(folder(&entry.map_err(boot_error)?.path())?);
    }
    Ok(dirs)
}

/// R10 rev 3.1: whether the folder root `root` holds a reserved object with
/// no `.iii` part from `root` to the object, the object's own name included.
/// In a writable folder the worker could rename such an ancestor away (an
/// rmdir fails, a rename does not) and fill its old path. Under `.iii` the
/// name rule protects the object. Each ancestor is matched by identity, so
/// a bind-mount alias of `root` is caught too.
pub(super) fn holds_open_reserved(root: ObjectIdentity, reserved_paths: &[PathBuf]) -> bool {
    reserved_paths.iter().any(|object| {
        object.ancestors().skip(1).any(|dir| {
            std::fs::metadata(dir).is_ok_and(|m| (m.dev(), m.ino()) == root)
                && object.strip_prefix(dir).is_ok_and(|rest| {
                    !rest
                        .components()
                        .any(|part| is_compose_state(part.as_os_str().as_encoded_bytes()))
                })
        })
    })
}

/// Refuses a grant on a file system whose names or identities are not
/// stable (`unstable_filesystem`). The text names the guest path and the
/// file system, never the host path.
#[cfg(target_os = "linux")]
pub(super) fn check_filesystem(guest_path: &str, kind: FsType) -> Result<(), SandboxError> {
    refuse_unstable(&format!("folder grant at guest path {guest_path}"), kind)
}

#[cfg(target_os = "linux")]
fn refuse_unstable(grant: &str, kind: FsType) -> Result<(), SandboxError> {
    match crate::sealed::mounts::unstable_filesystem(kind) {
        None => Ok(()),
        Some(name) => Err(SandboxError::UnsupportedFilesystem(format!(
            "{grant}: filesystem {name} is not supported \
             (names and identities are not stable)"
        ))),
    }
}

/// The identity of `dir` and of each directory above it, walking up with
/// `..` (mounts are crossed) until `..` is the directory itself.
pub(super) fn lineage(dir: &File) -> io::Result<Vec<ObjectIdentity>> {
    #[cfg(target_os = "linux")]
    let open = |dir: &File, name: &str| {
        let flags = OFlag::O_PATH | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC | OFlag::O_NOFOLLOW;
        openat(dir, name, flags, Mode::empty()).map(File::from)
    };
    #[cfg(target_os = "macos")]
    let open = |dir: &File, name: &str| macos::search(dir, name.as_ref());
    let mut chain = vec![identity(dir)?];
    let mut here = open(dir, ".")?;
    // A path holds at most PATH_MAX / 2 parts.
    for _ in 0..libc::PATH_MAX / 2 {
        let up = open(&here, "..")?;
        let id = identity(&up)?;
        if chain.last() == Some(&id) {
            return Ok(chain);
        }
        chain.push(id);
        here = up;
    }
    Err(io::Error::other("no top directory above the folder"))
}

/// Rev 3.2: the first pair `(outer, inner)` where a writable folder is
/// equal to or holds another folder of the run. Read-only folders may
/// overlap.
pub(super) fn writable_overlap(
    lineages: &[Vec<ObjectIdentity>],
    writable: &[bool],
) -> Option<(usize, usize)> {
    let outer: HashMap<_, _> = lineages
        .iter()
        .zip(writable)
        .enumerate()
        .filter(|(_, (_, rw))| **rw)
        .map(|(i, (line, _))| (line[0], i))
        .collect();
    let holder = |line: &[ObjectIdentity], inner: Option<usize>| {
        line.iter()
            .find_map(|id| outer.get(id).copied().filter(|&o| Some(o) != inner))
    };
    lineages
        .iter()
        .enumerate()
        .find_map(|(i, line)| Some((holder(line, Some(i))?, i)))
}

/// Rev 3.2 between kinds: the first writable folder of `folders` that is,
/// or holds, a directory of an exact file's `chain` (its parent and every
/// directory above it).
pub(super) trait ExactOverlap {
    fn check_exact_overlap(&self, exact: &[Vec<ObjectIdentity>]) -> Result<(), SandboxError>;
}
impl ExactOverlap for [AdmittedFolder] {
    /// One set of every chain's identities: O(files x depth + folders).
    fn check_exact_overlap(&self, exact: &[Vec<ObjectIdentity>]) -> Result<(), SandboxError> {
        let held: HashSet<_> = exact.iter().flatten().collect();
        match self
            .iter()
            .find(|f| !f.read_only && held.contains(&f.identity))
        {
            None => Ok(()),
            // The guest path: the text names no host path.
            Some(f) => Err(SandboxError::BoundaryUnavailable(format!(
                "folder grant at guest path {}: a writable folder must not contain another grant \
                 (the exact files)",
                f.guest_path
            ))),
        }
    }
}

/// Rev 3.2 between the folders of a run, by the chain of each folder's pin.
fn refuse_writable_overlap(
    mounts: &[&SealMount],
    folders: &[AdmittedFolder],
) -> Result<(), SandboxError> {
    let lineages = folders
        .iter()
        .map(|f| lineage(&f.pin))
        .collect::<io::Result<Vec<_>>>()
        .map_err(boot_error)?;
    let writable: Vec<_> = folders.iter().map(|f| !f.read_only).collect();
    match writable_overlap(&lineages, &writable) {
        None => Ok(()),
        Some((outer, inner)) => Err(SandboxError::BoundaryUnavailable(format!(
            "folder grant at host path {}: a writable folder must not contain another grant \
             (the folder grant at host path {})",
            mounts[outer].host_path, mounts[inner].host_path
        ))),
    }
}

/// One admitted host folder: its pin (`O_PATH | O_DIRECTORY`) and identity.
pub(super) struct AdmittedFolder {
    pub(super) pin: File,
    pub(super) identity: ObjectIdentity,
    pub(super) read_only: bool,
    pub(super) guest_path: String,
}

/// R10: `path` names an existing host directory at or under a host root,
/// with no symlink, `.iii` or `..` part, that is not `/` and is not inside a
/// reserved object. One walk from `/`, each part opened from the last with
/// `openat2` (`RESOLVE_NO_SYMLINKS | RESOLVE_NO_MAGICLINKS`), is both the
/// check and the pin. Inner mounts may be crossed on the way.
pub(super) fn admit_folder(
    path: &str,
    policy: &FolderPolicy,
) -> Result<(File, ObjectIdentity), Refusal> {
    let names = plain_names(path)?;
    let walk = walk(&names, policy)?;
    if !walk.under {
        return Err(Refusal::OutsideRoots);
    }
    Ok((walk.dir, walk.id))
}

/// Rev 3.4: `path` names a regular host file with one name, in a directory
/// at or under a host root, by the same walk as a folder. It is opened for
/// reading, or reading and writing, and returned with the identities of its
/// parent and every directory above it.
pub(super) fn admit_host_file(
    path: &str,
    policy: &FolderPolicy,
    read_only: bool,
) -> Result<HostFile, Refusal> {
    let names = plain_names(path)?;
    let (leaf, parents) = names.split_last().ok_or(Refusal::Root)?;
    let walk = walk(parents, policy)?;
    // A file is never a root: its directory must be under one.
    if !walk.under {
        return Err(Refusal::OutsideRoots);
    }
    // Look before the open, so a special file is never opened.
    let seen = nix::sys::stat::fstatat(&walk.dir, *leaf, nix::fcntl::AtFlags::AT_SYMLINK_NOFOLLOW)
        .map_err(Refusal::of)?;
    match nix::sys::stat::SFlag::from_bits_truncate(seen.st_mode) & nix::sys::stat::SFlag::S_IFMT {
        nix::sys::stat::SFlag::S_IFREG => (),
        nix::sys::stat::SFlag::S_IFLNK => return Err(Refusal::Symlink),
        _ => return Err(Refusal::NotAFile),
    }
    let access = if read_only {
        OFlag::O_RDONLY
    } else {
        OFlag::O_RDWR
    };
    #[cfg(target_os = "linux")]
    let pin: File = {
        let how = OpenHow::new()
            .flags(
                access | OFlag::O_CLOEXEC | OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK | OFlag::O_NOCTTY,
            )
            .resolve(
                ResolveFlag::RESOLVE_BENEATH
                    | ResolveFlag::RESOLVE_NO_SYMLINKS
                    | ResolveFlag::RESOLVE_NO_MAGICLINKS,
            );
        openat2(&walk.dir, *leaf, how).map_err(Refusal::of)?.into()
    };
    #[cfg(target_os = "macos")]
    let pin = macos::open_leaf(&walk.dir, leaf, access).map_err(Refusal::of_io)?;
    let meta = pin.metadata().map_err(|_| Refusal::Unavailable)?;
    let identity = (meta.dev(), meta.ino());
    // `dev_t` is an `i32` on macOS: the widening of `MetadataExt::dev`.
    #[allow(clippy::unnecessary_cast)]
    let seen_id = (seen.st_dev as u64, seen.st_ino);
    if identity != seen_id || !meta.is_file() {
        return Err(Refusal::Unavailable);
    }
    if meta.nlink() != 1 {
        return Err(Refusal::Linked);
    }
    if policy.reserved.contains(&identity) {
        return Err(Refusal::Reserved);
    }
    // P17: no ACL lets another user write the file or a folder above it.
    #[cfg(target_os = "macos")]
    if macos::shared_file(&walk.dir, &pin) {
        return Err(Refusal::SharedAcl);
    }
    let mut chain = walk.chain;
    chain.reverse();
    Ok(HostFile {
        pin,
        identity,
        chain,
    })
}

/// The plain names of an absolute host path: no `.`, `..` or `.iii` part,
/// and not `/` itself.
fn plain_names(path: &str) -> Result<Vec<&std::ffi::OsStr>, Refusal> {
    let mut parts = Path::new(path).components();
    if parts.next() != Some(Component::RootDir) {
        return Err(Refusal::NotPlain);
    }
    let names = parts
        .map(|c| match c {
            Component::Normal(name) => Ok(name),
            _ => Err(Refusal::NotPlain),
        })
        .collect::<Result<Vec<_>, _>>()?;
    if names.is_empty() {
        return Err(Refusal::Root);
    }
    if names.iter().any(|n| is_compose_state(n.as_encoded_bytes())) {
        return Err(Refusal::ComposeName);
    }
    Ok(names)
}

/// Where one walk from `/` ends: the last directory, its identity, whether
/// it is at or under a host root, and every directory's identity on the way.
struct Walk {
    dir: File,
    id: ObjectIdentity,
    under: bool,
    chain: Vec<ObjectIdentity>,
}

/// Opens each of `names` as a directory from the last, from `/`.
fn walk(names: &[&std::ffi::OsStr], policy: &FolderPolicy) -> Result<Walk, Refusal> {
    // No O_NOFOLLOW: with O_PATH it would open a final symlink itself;
    // RESOLVE_NO_SYMLINKS refuses it (ELOOP) instead.
    #[cfg(target_os = "linux")]
    let how = OpenHow::new()
        .flags(OFlag::O_PATH | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC)
        .resolve(
            ResolveFlag::RESOLVE_BENEATH
                | ResolveFlag::RESOLVE_NO_SYMLINKS
                | ResolveFlag::RESOLVE_NO_MAGICLINKS,
        );
    #[cfg(target_os = "linux")]
    let mut dir: File = nix::fcntl::open(
        "/",
        OFlag::O_PATH | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC,
        nix::sys::stat::Mode::empty(),
    )
    .map_err(Refusal::of)?
    .into();
    // macOS has no O_PATH: each folder is opened for search (`O_SEARCH`),
    // one plain name at a time, never through a link (`open_beneath`).
    #[cfg(target_os = "macos")]
    let mut dir = macos::search_root().map_err(Refusal::of_io)?;
    let mut id = identity(&dir).map_err(|_| Refusal::Unavailable)?;
    let mut under = policy.roots.contains(&id);
    let mut chain = vec![id];
    for name in names {
        // Rev 3.3: no existence oracle. Until the walk is under a host root,
        // every failure is `OutsideRoots`.
        let inside = under;
        let outside = move |r| if inside { r } else { Refusal::OutsideRoots };
        #[cfg(target_os = "linux")]
        {
            dir = openat2(&dir, *name, how)
                .map_err(|e| outside(Refusal::of(e)))?
                .into();
        }
        #[cfg(target_os = "macos")]
        {
            dir = macos::search(&dir, name).map_err(|e| outside(Refusal::of_io(e)))?;
        }
        id = identity(&dir).map_err(|_| outside(Refusal::Unavailable))?;
        chain.push(id);
        under |= policy.roots.contains(&id);
        if policy.reserved.contains(&id) {
            return Err(if under {
                Refusal::Reserved
            } else {
                Refusal::OutsideRoots
            });
        }
    }
    Ok(Walk {
        dir,
        id,
        under,
        chain,
    })
}

/// Non-consuming liveness evidence, not ownership or authority: an epoll set
/// that becomes readable on input or a hang-up of what it watches (the
/// proxy's control end and its pidfd), never on TreeFs traffic.
#[cfg(target_os = "linux")]
pub(super) struct Health(AsyncFd<File>);
#[cfg(target_os = "linux")]
impl Health {
    /// Watches each `(fd, epoll events)`; HUP and ERR are always reported.
    /// Call in a Tokio runtime. A closed fd leaves the set.
    pub(super) fn watching(fds: &[(BorrowedFd<'_>, i32)]) -> io::Result<Self> {
        // SAFETY: no pointer arguments; a fresh fd on success.
        let raw = unsafe { libc::epoll_create1(libc::EPOLL_CLOEXEC) };
        if raw < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `raw` is a fresh descriptor owned only here.
        let set = unsafe { File::from_raw_fd(raw) };
        for (fd, events) in fds {
            let mut event = libc::epoll_event {
                events: *events as u32,
                u64: 0,
            };
            // SAFETY: both fds and the event are live for the call.
            if unsafe { libc::epoll_ctl(raw, libc::EPOLL_CTL_ADD, fd.as_raw_fd(), &mut event) } < 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        // SAFETY: the owned epoll descriptor stays open as long as the AsyncFd.
        unsafe { AsyncFd::register(set) }
            .map(Self)
            .map_err(|e| io::Error::other(e.to_string()))
    }
    pub(super) fn live(&self) -> bool {
        let mut event = libc::pollfd {
            fd: self.0.get_ref().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one initialized descriptor; zero timeout cannot block.
        unsafe { libc::poll(&mut event, 1, 0) == 0 }
    }
    pub(super) async fn lost(&self) {
        let _ = self.0.readable().await;
    }
}

impl WorkerVms {
    /// The exact project `root`, held as `project`: their identities must match.
    #[cfg(target_os = "linux")]
    fn place_exact(mut self, project: File, root: &Path) -> io::Result<Self> {
        let expected = open_project(root)?;
        if project_id(&expected)? != project_id(&project)? {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        self.project_placement = Some(project);
        Ok(self)
    }

    /// The exact project is `III_SANDBOX_PROJECT_ROOT` when it is set, else
    /// the one host root.
    #[cfg(target_os = "linux")]
    pub(crate) fn with_exact_project(self, project: File) -> io::Result<Self> {
        let root = match (&self.project_root, self.roots.as_slice()) {
            (Some(root), _) | (None, [root]) => root.clone(),
            _ => return Err(io::ErrorKind::InvalidInput.into()),
        };
        self.place_exact(project, &root)
    }

    /// F10b: the exact project `root`, held as `project`, apart from the
    /// source root (a mixed run). Requires the identity of `project` to
    /// equal that of `root`.
    #[cfg(target_os = "linux")]
    pub(crate) fn with_exact_placement(self, project: File, root: PathBuf) -> io::Result<Self> {
        let mut vms = self.place_exact(project, &root)?;
        vms.exact_root = Some(root);
        Ok(vms)
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn has_exact_project(&self) -> bool {
        self.project_placement.is_some()
    }

    /// The folder policy now. The adapter base holds every run's scratch
    /// (`.sealed-stage-*`), so its identity hides the scratch too.
    pub(super) fn folder_policy(&self) -> Result<FolderPolicy, SandboxError> {
        let dir = |path: &Path| {
            std::fs::metadata(path)
                .ok()
                .filter(|m| m.is_dir())
                .map(|m| (m.dev(), m.ino()))
        };
        // Review M2: proven before its path is read; the identity is the
        // proven folder's.
        let state = super::super::state_dir::ensure(&self.state_root, &self.base)?;
        let id = state.metadata().map_err(boot_error)?;
        let base = self.base.canonicalize().map_err(boot_error)?;
        let mut reserved = vec![((id.dev(), id.ino()), base)];
        // `None` only in test constructors: `from_env` always sets it.
        let home = self.home.as_ref().map(|home| home.join(".iii"));
        reserved.extend(
            home.and_then(|iii| iii.canonicalize().ok())
                .and_then(|iii| Some((dir(&iii)?, iii))),
        );
        // Canonical, so a `.iii` that is a symlink is matched where it lands.
        reserved.extend(
            self.compose_states()
                .into_iter()
                .map(|(path, id)| (id, path.canonicalize().unwrap_or(path))),
        );
        // Compose's packages (a sealed source may be one): no folder or
        // managed file may be or alias `.iii/workers` or a package in it.
        for root in &self.roots {
            reserved.extend(package_dirs(&root.join(".iii/workers"))?);
        }
        #[cfg(target_os = "linux")]
        if let Some(project) = &self.project_placement {
            let path = std::fs::read_link(format!("/proc/self/fd/{}", project.as_raw_fd()))
                .map_err(boot_error)?;
            reserved.push((identity(project).map_err(boot_error)?, path));
        }
        let (reserved, reserved_paths) = reserved.into_iter().unzip();
        let mut roots: Vec<_> = self.roots.iter().filter_map(|root| dir(root)).collect();
        // Only the project root takes mounts when it is set; it must be a
        // host root (by identity).
        if let Some(project) = &self.project_root {
            let project = dir(project)
                .filter(|id| roots.contains(id))
                .ok_or_else(|| {
                    SandboxError::SourceRejected(MountError::ProjectRootNotHostRoot.to_string())
                })?;
            roots = vec![project];
        }
        Ok(FolderPolicy {
            roots,
            reserved,
            reserved_paths,
        })
    }

    /// R10 for every folder of a run, in order, all or none; and the
    /// reserved identities the proxy hides.
    pub(super) fn admit_folders(
        &self,
        mounts: &[&SealMount],
    ) -> Result<(Vec<AdmittedFolder>, Vec<ObjectIdentity>), SandboxError> {
        let policy = self.folder_policy()?;
        let folders = mounts
            .iter()
            .map(|m| {
                if m.kind != SealMountKind::Directory {
                    return Err(SandboxError::InvalidRequest(format!(
                        "{} is not a folder grant",
                        m.host_path
                    )));
                }
                #[cfg(target_os = "linux")]
                let (pin, identity) = {
                    let (pin, identity) =
                        admit_folder(&m.host_path, &policy).map_err(|r| r.error(&m.host_path))?;
                    let kind = nix::sys::statfs::fstatfs(&pin)
                        .map_err(boot_error)?
                        .filesystem_type();
                    check_filesystem(&m.guest_path, kind)?;
                    (pin, identity)
                };
                // Privacy before any open, then the walk, the file system,
                // and the ACL rule (P17).
                #[cfg(target_os = "macos")]
                let (pin, identity) = admit_folder_scope(m, &policy)?;
                Ok(AdmittedFolder {
                    pin,
                    identity,
                    read_only: m.read_only,
                    guest_path: m.guest_path.clone(),
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        // Rev 3.2 between folders; between folders and exact files it is
        // `check_exact_overlap`, once both are pinned.
        refuse_writable_overlap(mounts, &folders)?;
        for (m, folder) in mounts.iter().zip(&folders) {
            if !m.read_only && holds_open_reserved(folder.identity, &policy.reserved_paths) {
                return Err(SandboxError::BoundaryUnavailable(format!(
                    "folder grant at host path {}: a writable folder must not contain iii state \
                     (the adapter's or Compose's state, or the exact files' project) \
                     outside a `.iii` folder",
                    m.host_path
                )));
            }
        }
        Ok((folders, policy.reserved))
    }

    /// Rev 3.4, the managed route (no provisioned placement): each exact
    /// file by the host folder rules, in order, all or none. Only a project
    /// token grants a writable one (R9b); its write reservation is
    /// `ReservationPins::Host`.
    #[cfg(any(target_os = "linux", sealed_hvf))]
    pub(super) fn admit_host_files(
        &self,
        files: &[SealMount],
        authority: MountAuthority,
    ) -> Result<EligibleFiles, SandboxError> {
        let admitted = self.admit_host_file_grants(files, authority)?;
        EligibleFiles::host(files, authority, admitted).map_err(|e| match e {
            MountError::Scope => SandboxError::ScopeRefused("grant writable sealed mounts".into()),
            e => SandboxError::SourceRejected(e.to_string()),
        })
    }

    /// The checks of [`Self::admit_host_files`] for each file, in order,
    /// all or none: the scope, the folder walk and the file system; on
    /// macOS also privacy (first), and the ACL rule on the file and every
    /// folder above it.
    pub(super) fn admit_host_file_grants(
        &self,
        files: &[SealMount],
        authority: MountAuthority,
    ) -> Result<Vec<HostFile>, SandboxError> {
        if authority == MountAuthority::Scoped && files.iter().any(|m| !m.read_only) {
            return Err(SandboxError::ScopeRefused(
                "grant writable sealed mounts".into(),
            ));
        }
        let policy = self.folder_policy()?;
        let admitted = files
            .iter()
            .map(|m| {
                if m.kind != SealMountKind::File {
                    return Err(SandboxError::InvalidRequest(format!(
                        "{} is not an exact file grant",
                        m.guest_path
                    )));
                }
                #[cfg(target_os = "macos")]
                macos::privacy(&m.host_path, &format!("exact file {}", m.guest_path))?;
                let file = admit_host_file(&m.host_path, &policy, m.read_only)
                    .map_err(|r| r.file_error(&m.host_path))?;
                #[cfg(target_os = "linux")]
                {
                    let kind = nix::sys::statfs::fstatfs(&file.pin)
                        .map_err(boot_error)?
                        .filesystem_type();
                    refuse_unstable(&format!("exact file {}", m.guest_path), kind)?;
                }
                #[cfg(target_os = "macos")]
                macos::filesystem(&format!("exact file {}", m.guest_path), &file.pin)?;
                Ok(file)
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(admitted)
    }

    /// F12 v2: one run with host folders (any mode, plain host paths) and
    /// exact files. Both boundaries serve every folder and mediate every
    /// exact file, so the run takes the selected boundary.
    #[cfg(target_os = "linux")]
    pub(crate) async fn private_grants_session(
        &self,
        req: WorkerStartSealedRequest,
        parent: tokio::net::UnixStream,
        output: tokio::net::UnixStream,
    ) -> io::Result<()> {
        self.private_folder_exchange(req, parent, output, select, boot_command)
            .await
    }

    #[cfg(target_os = "linux")]
    pub(crate) async fn private_exact_session(
        &self,
        req: WorkerStartSealedRequest,
        parent: tokio::net::UnixStream,
        output: tokio::net::UnixStream,
    ) -> io::Result<()> {
        let mediated = super::jail_mediates(&req.seal.mounts);
        self.private_folder_exchange(
            req,
            parent,
            output,
            move || match select()? {
                SealBoundary::Vm => Ok(SealBoundary::Vm),
                SealBoundary::Jail if mediated => Ok(SealBoundary::Jail),
                _ => Err(SandboxError::BoundaryUnavailable(
                    super::EXACT_FILES_NEED_VM.into(),
                )),
            },
            boot_command,
        )
        .await
    }
}

#[cfg(all(test, target_os = "macos"))]
mod macos_tests;
#[cfg(all(test, target_os = "linux"))]
mod tests;

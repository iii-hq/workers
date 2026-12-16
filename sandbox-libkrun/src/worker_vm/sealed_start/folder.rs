// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Manager-only authority: the admission of host folders (R10), the folder
//! proxy's loss signal, the exact project's placement and the private manager
//! sessions. No pin enters the boot descriptor manifest.

use super::*;
use crate::sealed::mounts::ObjectIdentity;
use crate::wire::{SealMount, SealMountKind};
use nix::fcntl::{OFlag, OpenHow, ResolveFlag, openat, openat2};
use nix::sys::stat::Mode;
use nix::sys::statfs::{FsType, MSDOS_SUPER_MAGIC};
use std::collections::HashMap;
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd};
use std::os::unix::fs::MetadataExt;
use std::path::Component;
use tokio::io::unix::AsyncFd;

fn ordinary(c: Component<'_>) -> bool {
    matches!(c, Component::Normal(n) if !is_compose_state(n.as_encoded_bytes()))
}

/// The exact project `path`, opened `O_PATH` from `/` without symlinks.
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
    OutsideRoots,
    Unavailable,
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
            Self::OutsideRoots => "is outside the host roots (III_SANDBOX_HOST_ROOTS)",
            Self::Unavailable => "cannot be opened",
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
    pub(super) fn error(self, path: &str) -> SandboxError {
        SandboxError::SourceRejected(format!("folder {path} {}", self.text()))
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

/// Rev 3.2 and 3.3: file systems whose names or identities are not stable,
/// by their `statfs` magic (`linux/magic.h`). vfat and msdos (both
/// `MSDOS_SUPER_MAGIC`) and exFAT strip trailing dots and keep no stable inode
/// numbers; cifs, smb, smb2, ntfs and ntfs3 alias names (8.3 short names,
/// upcase tables); FUSE can do any of these. Fail closed.
const UNSTABLE: [(FsType, &str); 8] = [
    (MSDOS_SUPER_MAGIC, "vfat/msdos"),
    (FsType(0x2011_BAB0), "exfat"),
    (FsType(0xFF53_4D42), "cifs"),
    (FsType(0x517B), "smb"),
    (FsType(0xFE53_4D42), "smb2"),
    (FsType(0x5346_544E), "ntfs"),
    (FsType(0x7366_746E), "ntfs3"),
    (FsType(0x6573_5546), "fuse"),
];

/// Refuses a folder on an `UNSTABLE` file system. The text names the guest
/// path and the file system, never the host path.
pub(super) fn check_filesystem(guest_path: &str, kind: FsType) -> Result<(), SandboxError> {
    match UNSTABLE.iter().find(|(magic, _)| *magic == kind) {
        None => Ok(()),
        Some((_, name)) => Err(SandboxError::BoundaryUnavailable(format!(
            "folder {guest_path}: filesystem {name} is not supported \
             (names and identities are not stable)"
        ))),
    }
}

/// The identity of `dir` and of each directory above it, walking up with
/// `..` (mounts are crossed) until `..` is the directory itself.
pub(super) fn lineage(dir: &File) -> io::Result<Vec<ObjectIdentity>> {
    let flags = OFlag::O_PATH | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC | OFlag::O_NOFOLLOW;
    let mut chain = vec![identity(dir)?];
    let mut here = openat(dir, ".", flags, Mode::empty()).map(File::from)?;
    // A path holds at most PATH_MAX / 2 parts.
    for _ in 0..libc::PATH_MAX / 2 {
        let up = openat(&here, "..", flags, Mode::empty()).map(File::from)?;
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
/// equal to or holds another folder of the run; `inner` is `None` for the
/// exact files' project, whose identity chain is `exact`. Read-only folders
/// may overlap.
pub(super) fn writable_overlap(
    lineages: &[Vec<ObjectIdentity>],
    writable: &[bool],
    exact: Option<&[ObjectIdentity]>,
) -> Option<(usize, Option<usize>)> {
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
        .find_map(|(i, line)| Some((holder(line, Some(i))?, Some(i))))
        .or_else(|| Some((holder(exact?, None)?, None)))
}

/// One admitted host folder: its pin (`O_PATH | O_DIRECTORY`) and identity.
pub(super) struct AdmittedFolder {
    pub(super) pin: File,
    pub(super) identity: ObjectIdentity,
    pub(super) read_only: bool,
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
    // No O_NOFOLLOW: with O_PATH it would open a final symlink itself;
    // RESOLVE_NO_SYMLINKS refuses it (ELOOP) instead.
    let how = OpenHow::new()
        .flags(OFlag::O_PATH | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC)
        .resolve(
            ResolveFlag::RESOLVE_BENEATH
                | ResolveFlag::RESOLVE_NO_SYMLINKS
                | ResolveFlag::RESOLVE_NO_MAGICLINKS,
        );
    let mut dir: File = nix::fcntl::open(
        "/",
        OFlag::O_PATH | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC,
        nix::sys::stat::Mode::empty(),
    )
    .map_err(Refusal::of)?
    .into();
    let mut id = identity(&dir).map_err(|_| Refusal::Unavailable)?;
    let mut under = policy.roots.contains(&id);
    for name in names {
        // Rev 3.3: no existence oracle. Until the walk is under a host root,
        // every failure is `OutsideRoots`.
        let inside = under;
        let outside = move |r| if inside { r } else { Refusal::OutsideRoots };
        dir = openat2(&dir, name, how)
            .map_err(|e| outside(Refusal::of(e)))?
            .into();
        id = identity(&dir).map_err(|_| outside(Refusal::Unavailable))?;
        under |= policy.roots.contains(&id);
        if policy.reserved.contains(&id) {
            return Err(if under {
                Refusal::Reserved
            } else {
                Refusal::OutsideRoots
            });
        }
    }
    if !under {
        return Err(Refusal::OutsideRoots);
    }
    Ok((dir, id))
}

/// Non-consuming liveness evidence, not ownership or authority: an epoll set
/// that becomes readable on input or a hang-up of what it watches (the
/// proxy's control end and its pidfd), never on TreeFs traffic.
pub(super) struct Health(AsyncFd<File>);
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
    fn place_exact(mut self, project: File, root: &Path) -> io::Result<Self> {
        let expected = open_project(root)?;
        if project_id(&expected)? != project_id(&project)? {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        self.project_placement = Some(project);
        Ok(self)
    }

    /// The exact project is the one host root.
    pub(crate) fn with_exact_project(self, project: File) -> io::Result<Self> {
        let [root] = self.roots.as_slice() else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        let root = root.clone();
        self.place_exact(project, &root)
    }

    /// F10b: the exact project `root`, held as `project`, apart from the
    /// source root (a mixed run). Requires the identity of `project` to
    /// equal that of `root`.
    pub(crate) fn with_exact_placement(self, project: File, root: PathBuf) -> io::Result<Self> {
        let mut vms = self.place_exact(project, &root)?;
        vms.exact_root = Some(root);
        Ok(vms)
    }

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
        std::fs::create_dir_all(&self.base).map_err(boot_error)?;
        let base = self.base.canonicalize().map_err(boot_error)?;
        let mut reserved = vec![(
            dir(&base).ok_or_else(|| boot_error("no adapter state"))?,
            base,
        )];
        let home = dirs::home_dir().map(|home| home.join(".iii"));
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
        if let Some(project) = &self.project_placement {
            let path = std::fs::read_link(format!("/proc/self/fd/{}", project.as_raw_fd()))
                .map_err(boot_error)?;
            reserved.push((identity(project).map_err(boot_error)?, path));
        }
        let (reserved, reserved_paths) = reserved.into_iter().unzip();
        Ok(FolderPolicy {
            roots: self.roots.iter().filter_map(|root| dir(root)).collect(),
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
                let (pin, identity) =
                    admit_folder(&m.host_path, &policy).map_err(|r| r.error(&m.host_path))?;
                let kind = nix::sys::statfs::fstatfs(&pin)
                    .map_err(boot_error)?
                    .filesystem_type();
                check_filesystem(&m.guest_path, kind)?;
                Ok(AdmittedFolder {
                    pin,
                    identity,
                    read_only: m.read_only,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        // Rev 3.2 before rev 3.1: the exact project is also reserved, and the
        // grant overlap names it more exactly.
        self.refuse_writable_overlap(mounts, &folders)?;
        for (m, folder) in mounts.iter().zip(&folders) {
            if !m.read_only && holds_open_reserved(folder.identity, &policy.reserved_paths) {
                return Err(SandboxError::BoundaryUnavailable(format!(
                    "folder {}: a writable folder must not contain iii state \
                     (the adapter's or Compose's state, or the exact files' project) \
                     outside a `.iii` folder",
                    m.host_path
                )));
            }
        }
        Ok((folders, policy.reserved))
    }

    /// Rev 3.2: a writable folder must not be equal to or hold another
    /// grant of the run. Every exact file is a direct child of the exact
    /// project, so a folder that holds the project holds the files; this
    /// holds whenever the manager has an exact project.
    fn refuse_writable_overlap(
        &self,
        mounts: &[&SealMount],
        folders: &[AdmittedFolder],
    ) -> Result<(), SandboxError> {
        let lineages = folders
            .iter()
            .map(|f| lineage(&f.pin))
            .collect::<io::Result<Vec<_>>>()
            .map_err(boot_error)?;
        let exact = self
            .project_placement
            .as_ref()
            .map(lineage)
            .transpose()
            .map_err(boot_error)?;
        let writable: Vec<_> = folders.iter().map(|f| !f.read_only).collect();
        match writable_overlap(&lineages, &writable, exact.as_deref()) {
            None => Ok(()),
            Some((outer, inner)) => Err(SandboxError::BoundaryUnavailable(format!(
                "folder {}: a writable folder must not contain another grant ({})",
                mounts[outer].host_path,
                inner.map_or("the exact files", |i| mounts[i].host_path.as_str())
            ))),
        }
    }

    /// F12 v2: one run with host folders (any mode, plain host paths) and
    /// exact files. Both boundaries serve every folder and mediate every
    /// exact file, so the run takes the selected boundary.
    pub(crate) async fn private_grants_session(
        &self,
        req: WorkerStartSealedRequest,
        parent: tokio::net::UnixStream,
        output: tokio::net::UnixStream,
    ) -> io::Result<()> {
        self.private_folder_exchange(req, parent, output, select, boot_command)
            .await
    }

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

#[cfg(test)]
mod tests;

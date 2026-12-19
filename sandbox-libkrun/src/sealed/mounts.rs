// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Host admission only. The authenticated dispatcher supplies the project root, scope and
//! any additional reserved state directories. `BootFileGrants` is the gate for the
//! raw-FD startup lane. Pinning alone checks object identity and current state, not
//! lifetime control of a directory. A live directory would need a separate verified
//! authority and filtered transport; it must never become a boot descriptor here.

#[cfg(any(target_os = "linux", sealed_hvf))]
pub(crate) mod mediated;
mod source;
pub(crate) use source::PinnedSource;

use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, OsStr};
use std::fs::File;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, IntoRawFd};
use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};
use std::path::{Component, Path, PathBuf};

use iii_filesystem::GrantMode;
use nix::errno::Errno;
use nix::fcntl::{AtFlags, OFlag, openat};
use nix::sys::stat::{Mode, SFlag, fstat, fstatat};
use nix::unistd::{AccessFlags, faccessat};
use thiserror::Error;

use crate::cli::local_worker::ADAPTER_GUEST_PATHS;
use crate::cli::source_watcher::is_compose_state;
use crate::cli::vm_boot::{
    CMDLINE_ENV_BUDGET, CMDLINE_PLUMBING_RESERVE, cmdline_carries, worker_mounts_cmdline_bytes,
};
use crate::wire::{SealMount, SealMountKind, WorkerMount, is_at_or_under, validate_mounts};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Error)]
pub(crate) enum MountError {
    #[error("invalid, reserved or overlapping sealed mount paths")]
    Invalid,
    #[cfg(target_os = "linux")]
    #[error(
        "exact-file mediation requires an exclusively managed private tmpfs placement independent of all reserved state"
    )]
    IneligiblePlacement,
    #[error("sealed mount is not a child of the trusted project root")]
    OutsideRoot,
    #[error("III_SANDBOX_PROJECT_ROOT is not a host root")]
    ProjectRootNotHostRoot,
    #[error("sealed mount would expose reserved host state")]
    Reserved,
    #[error("cannot establish the reserved host state policy")]
    StateUnavailable,
    #[error("cannot pin the requested host object with the required access")]
    Unavailable,
    #[error("sealed mount has the wrong object kind")]
    WrongKind,
    #[error("a writable sealed mount requires project authority")]
    Scope,
    #[error(
        "live-dir-v1: no verified host policy lease for a live directory; use explicit file grants if fixed files suffice, otherwise do not start"
    )]
    DirectoryAuthorityUnavailable,
    #[error(
        "writable sealed directories are unsupported; use an explicit file grant if a fixed file suffices"
    )]
    WritableDirectory,
    #[cfg(target_os = "macos")]
    #[error(
        "a sealed grant is in a folder that macOS protects (TCC): give Full Disk Access to the app that starts iii, or move the folder"
    )]
    PrivacyProtected,
    #[cfg(target_os = "macos")]
    #[error("a sealed grant needs a local APFS volume (case-sensitive or not)")]
    NotLocalApfs,
    #[cfg(target_os = "macos")]
    #[error(
        "a sealed grant, or a folder above it, has an access control list that lets another user write it"
    )]
    SharedAcl,
}

type Result<T> = std::result::Result<T, MountError>;

/// Rev 3.2 and 3.3: file systems whose names or identities are not stable,
/// by their `statfs` magic (`linux/magic.h`). vfat and msdos (both
/// `MSDOS_SUPER_MAGIC`) and exFAT strip trailing dots and keep no stable inode
/// numbers; cifs, smb, smb2, ntfs and ntfs3 alias names (8.3 short names,
/// upcase tables); FUSE can do any of these. Fail closed.
#[cfg(target_os = "linux")]
const UNSTABLE: [(nix::sys::statfs::FsType, &str); 8] = {
    use nix::sys::statfs::{FsType, MSDOS_SUPER_MAGIC};
    [
        (MSDOS_SUPER_MAGIC, "vfat/msdos"),
        (FsType(0x2011_BAB0), "exfat"),
        (FsType(0xFF53_4D42), "cifs"),
        (FsType(0x517B), "smb"),
        (FsType(0xFE53_4D42), "smb2"),
        (FsType(0x5346_544E), "ntfs"),
        (FsType(0x7366_746E), "ntfs3"),
        (FsType(0x6573_5546), "fuse"),
    ]
};

/// The name of `kind` when it is on the `UNSTABLE` list.
#[cfg(target_os = "linux")]
pub(crate) fn unstable_filesystem(kind: nix::sys::statfs::FsType) -> Option<&'static str> {
    UNSTABLE
        .iter()
        .find(|(magic, _)| *magic == kind)
        .map(|(_, name)| *name)
}
/// (Device, inode) from the open object, not a substitute for holding its fd.
pub(crate) type ObjectIdentity = (u64, u64);

/// One exact file admitted by the host folder rules: its pin, identity and
/// the identities of its parent and every directory above it.
// R8: read on macOS once the managed exact files land there (agent C2).
#[cfg_attr(sealed_hvf, allow(dead_code))]
pub(crate) struct HostFile {
    pub(crate) pin: File,
    pub(crate) identity: ObjectIdentity,
    pub(crate) chain: Vec<ObjectIdentity>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum MountAuthority {
    Scoped,
    Project,
}

/// Only this exact immutable slice may be pinned for the boot command. A future
/// directory lease belongs to the read broker, not to this raw-descriptor lane.
pub(crate) struct BootFileGrants<'a> {
    mounts: &'a [SealMount],
    authority: MountAuthority,
}

impl<'a> BootFileGrants<'a> {
    pub(crate) fn check(mounts: &'a [SealMount], authority: MountAuthority) -> Result<Self> {
        if authority == MountAuthority::Scoped && mounts.iter().any(|m| !m.read_only) {
            return Err(MountError::Scope);
        }
        if mounts
            .iter()
            .any(|m| m.kind == SealMountKind::Directory && !m.read_only)
        {
            return Err(MountError::WritableDirectory);
        }
        if mounts.iter().any(|m| m.kind == SealMountKind::Directory) {
            // No provisioner can issue live-dir-v1 here. Do not open the directory,
            // inspect ambient host settings, or substitute an empty state inventory.
            return Err(MountError::DirectoryAuthorityUnavailable);
        }
        Ok(Self { mounts, authority })
    }

    #[cfg(any(target_os = "linux", sealed_hvf))]
    pub(crate) fn declarations(&self) -> (&'a [SealMount], MountAuthority) {
        (self.mounts, self.authority)
    }

    pub(crate) fn pin(self, root: &ProjectMountRoot, state: &[File]) -> Result<PinnedMountSet> {
        PinnedMountSet::admit(root, self.mounts, self.authority, state)
    }

    /// `pin` for mediated exact files: their guest paths reach the guest in
    /// the private boot plan, never on the kernel command line, so its budget
    /// does not apply (R7 rev 3: no caps).
    #[cfg(target_os = "linux")]
    pub(crate) fn pin_private(
        self,
        root: &ProjectMountRoot,
        state: &[File],
    ) -> Result<PinnedMountSet> {
        PinnedMountSet::admit_paths(root, self.mounts, self.authority, state, false)
    }
}

pub(crate) struct ProjectMountRoot {
    label: PathBuf,
    dir: File,
}

/// Reject either ancestry direction using the open directories, not their labels.
pub(crate) fn require_disjoint(a: &File, b: &File) -> Result<()> {
    for (start, other) in [(a, b), (b, a)] {
        let other = identity(other)?;
        walk_up(start, |id| {
            if id == other {
                Err(MountError::Reserved)
            } else {
                Ok(true)
            }
        })?;
    }
    Ok(())
}

impl ProjectMountRoot {
    /// The label is trusted configuration. Refuse a whole-host anchor, redirected roots
    /// (including symlinks above the root), and roots under Compose state/package caches.
    pub(crate) fn open(path: &Path) -> Result<Self> {
        let rel = path
            .strip_prefix("/")
            .map_err(|_| MountError::OutsideRoot)?;
        if rel.as_os_str().is_empty() || rel.components().any(|p| !plain(p)) {
            return Err(MountError::OutsideRoot);
        }
        let slash = File::open("/").map_err(|_| MountError::Unavailable)?;
        let dir =
            open_relative(&slash, rel, dir_flags(), false).map_err(|_| MountError::Unavailable)?;
        Ok(Self {
            label: path.to_owned(),
            dir,
        })
    }
}

pub(crate) struct PinnedMount {
    file: File,
    pub(crate) identity: ObjectIdentity,
    pub(crate) kind: SealMountKind,
    pub(crate) mode: GrantMode,
    pub(crate) guest_path: String,
}

impl AsFd for PinnedMount {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.file.as_fd()
    }
}

pub(crate) struct PinnedMountSet {
    mounts: Vec<PinnedMount>,
    state: ReservedState,
}

impl PinnedMountSet {
    /// Additional pins must cover any adapter-specific state and other configured host
    /// roots' state that can alias this project. Never substitute an incomplete inventory
    /// on an error. The primary project's `.iii`, `compose` and namespaces are discovered
    /// here. Redirected/ambiguous primary state layouts conservatively refuse admission.
    pub(crate) fn admit(
        root: &ProjectMountRoot,
        mounts: &[SealMount],
        authority: MountAuthority,
        additional_state: &[File],
    ) -> Result<Self> {
        Self::admit_paths(root, mounts, authority, additional_state, true)
    }

    fn admit_paths(
        root: &ProjectMountRoot,
        mounts: &[SealMount],
        authority: MountAuthority,
        additional_state: &[File],
        on_cmdline: bool,
    ) -> Result<Self> {
        let mut state = ReservedState::default();
        if mounts.is_empty() {
            return Ok(Self {
                mounts: Vec::new(),
                state,
            });
        }
        check_paths(mounts, authority, on_cmdline)?;
        // macOS privacy first: before the root rule, and before anything
        // opens a grant (a prompt is never waited for).
        #[cfg(target_os = "macos")]
        for m in mounts {
            if !matches!(
                crate::sealed::platform::privacy_refusal(Path::new(&m.host_path)),
                Ok(None)
            ) {
                return Err(MountError::PrivacyProtected);
            }
        }
        state.collect_project(&root.dir)?;
        for dir in additional_state {
            state.reserve(dir.try_clone().map_err(|_| MountError::StateUnavailable)?)?;
        }
        if !state.hidden.is_empty() {
            walk_up(&root.dir, |id| {
                if state.hidden.contains_key(&id) {
                    Err(MountError::Reserved)
                } else {
                    Ok(true)
                }
            })?;
        }
        let mounts = mounts
            .iter()
            .map(|mount| pin(root, &state, mount))
            .collect::<Result<_>>()?;
        Ok(Self { mounts, state })
    }

    pub(crate) fn mounts(&self) -> &[PinnedMount] {
        &self.mounts
    }

    pub(crate) fn hidden_directories(&self) -> impl Iterator<Item = ObjectIdentity> + '_ {
        self.state.hidden.keys().copied()
    }
}

/// `check_paths` for host-admitted exact files. Their guest paths reach the
/// guest in the private boot plan, so the kernel command line budget does not
/// apply.
#[cfg(any(target_os = "linux", sealed_hvf))]
fn validate_private(mounts: &[SealMount], authority: MountAuthority) -> Result<()> {
    check_paths(mounts, authority, false)
}

fn check_paths(mounts: &[SealMount], authority: MountAuthority, on_cmdline: bool) -> Result<()> {
    if authority == MountAuthority::Scoped && mounts.iter().any(|m| !m.read_only) {
        return Err(MountError::Scope);
    }
    if on_cmdline
        && worker_mounts_cmdline_bytes(mounts.iter().map(|m| m.guest_path.as_str()))
            > CMDLINE_ENV_BUDGET - CMDLINE_PLUMBING_RESERVE
    {
        return Err(MountError::Invalid);
    }
    for m in mounts {
        let guest = &m.guest_path;
        // Path components can normalize away a trailing slash or `/.`; POSIX requires
        // the last object to be a directory for both spellings.
        if m.kind == SealMountKind::File
            && (m.host_path.ends_with('/') || m.host_path.ends_with("/."))
        {
            return Err(MountError::WrongKind);
        }
        if m.host_path.len() >= libc::PATH_MAX as usize
            || !cmdline_carries(guest)
            || guest.contains(';')
            || ADAPTER_GUEST_PATHS
                .iter()
                .any(|p| is_at_or_under(guest, p) || is_at_or_under(p, guest))
        {
            return Err(MountError::Invalid);
        }
    }
    let paths: Vec<_> = mounts
        .iter()
        .map(|m| WorkerMount {
            host_path: m.host_path.clone(),
            guest_path: m.guest_path.clone(),
            read_only: m.read_only,
        })
        .collect();
    validate_mounts(&paths).map_err(|_| MountError::Invalid)
}

fn plain(part: Component<'_>) -> bool {
    matches!(part, Component::Normal(n) if !is_compose_state(n.as_bytes()))
}

fn identity(file: &File) -> Result<ObjectIdentity> {
    let meta = file.metadata().map_err(|_| MountError::Unavailable)?;
    Ok((meta.dev(), meta.ino()))
}

fn dir_flags() -> OFlag {
    OFlag::O_RDONLY | OFlag::O_DIRECTORY
}

// Resolve the *entire* relative path in the kernel. No canonicalize/open pair, no
// fall back to following links when the host lacks the required primitive.
fn open_relative(dir: &File, rel: &Path, flags: OFlag, same_fs: bool) -> nix::Result<File> {
    let flags = flags | OFlag::O_CLOEXEC | OFlag::O_NONBLOCK | OFlag::O_NOCTTY;
    #[cfg(target_os = "linux")]
    {
        use nix::fcntl::{OpenHow, ResolveFlag, openat2};
        let flags = flags | OFlag::O_NOFOLLOW;
        let mut resolve = ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS;
        if same_fs {
            resolve |= ResolveFlag::RESOLVE_NO_XDEV;
        }
        openat2(dir, rel, OpenHow::new().flags(flags).resolve(resolve)).map(File::from)
    }
    #[cfg(target_os = "macos")]
    {
        // P11: one plain name at a time, never through a link, and with
        // `same_fs` the device checked at each step, not only at the end.
        crate::sealed::platform::open_beneath(dir.as_fd(), rel, flags, Mode::empty(), same_fs)
            .map(File::from)
            .map_err(|e| Errno::from_raw(e.raw_os_error().unwrap_or(libc::ENOTSUP)))
    }
}

fn pin(root: &ProjectMountRoot, state: &ReservedState, m: &SealMount) -> Result<PinnedMount> {
    let rel = Path::new(&m.host_path)
        .strip_prefix(&root.label)
        .map_err(|_| MountError::OutsideRoot)?;
    let name = rel.file_name().ok_or(MountError::OutsideRoot)?;
    if !rel.components().all(plain) {
        return Err(MountError::Reserved);
    }
    let mut parent = None;
    for part in rel.parent().ok_or(MountError::OutsideRoot)?.components() {
        let dir = open_relative(
            parent.as_ref().unwrap_or(&root.dir),
            Path::new(part.as_os_str()),
            dir_flags(),
            true,
        )
        .map_err(|_| MountError::Unavailable)?;
        if state.hidden.contains_key(&identity(&dir)?) {
            return Err(MountError::Reserved);
        }
        parent = Some(dir);
    }
    // Preflight avoids normally opening special devices. It does not authorize the
    // object: the final root-relative open must yield this exact identity AND kind.
    let stat = fstatat(
        parent.as_ref().unwrap_or(&root.dir),
        name,
        AtFlags::AT_SYMLINK_NOFOLLOW,
    )
    .map_err(|_| MountError::Unavailable)?;
    let (expected, flags) = match m.kind {
        SealMountKind::Directory => (SFlag::S_IFDIR, dir_flags()),
        SealMountKind::File => (
            SFlag::S_IFREG,
            if m.read_only {
                OFlag::O_RDONLY
            } else {
                OFlag::O_RDWR
            },
        ),
    };
    if SFlag::from_bits_truncate(stat.st_mode) & SFlag::S_IFMT != expected {
        return Err(MountError::WrongKind);
    }
    let file = open_relative(&root.dir, rel, flags, true).map_err(|_| MountError::Unavailable)?;
    let actual = fstat(&file).map_err(|_| MountError::Unavailable)?;
    if (actual.st_dev, actual.st_ino) != (stat.st_dev, stat.st_ino)
        || SFlag::from_bits_truncate(actual.st_mode) & SFlag::S_IFMT != expected
    {
        return Err(MountError::Unavailable);
    }
    if m.kind == SealMountKind::File && actual.st_nlink != 1 {
        return Err(MountError::Reserved);
    }
    let identity = identity(&file)?;
    if state.hidden.contains_key(&identity) || state.ancestors.contains(&identity) {
        return Err(MountError::Reserved);
    }
    #[cfg(target_os = "macos")]
    mac_rules(&file, parent.as_ref().unwrap_or(&root.dir))?;
    let mode = if m.read_only {
        GrantMode::ReadOnly
    } else {
        GrantMode::ReadWrite
    };
    if m.kind == SealMountKind::Directory {
        // POSIX opens directories O_RDONLY in *both* modes. Check relative-to-fd
        // access now; the storage backend still enforces the ceiling on every use.
        let mut access = AccessFlags::R_OK | AccessFlags::X_OK;
        if !m.read_only {
            access |= AccessFlags::W_OK;
        }
        faccessat(&file, ".", access, AtFlags::AT_EACCESS).map_err(|_| MountError::Unavailable)?;
    }
    Ok(PinnedMount {
        file,
        identity,
        kind: m.kind,
        mode,
        guest_path: m.guest_path.clone(),
    })
}

/// macOS (P9, P17) for a pinned grant `file` in `parent`: a local APFS
/// volume, and no access control list that lets another user write the
/// grant, its folder or any folder above it.
#[cfg(target_os = "macos")]
fn mac_rules(file: &File, parent: &File) -> Result<()> {
    use crate::sealed::platform::{fs_refusal, others_may_write_acl};
    if !matches!(fs_refusal(file.as_fd()), Ok(None)) {
        return Err(MountError::NotLocalApfs);
    }
    if others_may_write_acl(file.as_fd()).unwrap_or(true) || acl_lets_others_up(parent) {
        return Err(MountError::SharedAcl);
    }
    Ok(())
}

/// P17 on macOS: an access control list of `dir` or of a folder above it,
/// up to `/` (mounts crossed), lets another user than its owner write it.
/// Each `..` is opened for search only (`O_SEARCH`: no read right needed).
/// A list or a folder that cannot be read counts as one (fail closed).
#[cfg(target_os = "macos")]
pub(crate) fn acl_lets_others_up(dir: &File) -> bool {
    let lets = |f: &File| crate::sealed::platform::others_may_write_acl(f.as_fd()).unwrap_or(true);
    let up = |f: &File| -> std::result::Result<File, Errno> {
        let open = |flags| {
            openat(
                f,
                "..",
                flags | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
                Mode::empty(),
            )
        };
        match open(OFlag::from_bits_retain(libc::O_SEARCH)) {
            Err(Errno::EINVAL) => open(OFlag::O_RDONLY | OFlag::O_DIRECTORY),
            fd => fd,
        }
        .map(File::from)
    };
    let Ok(mut here) = dir.try_clone() else {
        return true;
    };
    // A path holds at most PATH_MAX / 2 parts.
    for _ in 0..libc::PATH_MAX / 2 {
        if lets(&here) {
            return true;
        }
        let (Ok(id), Ok(next)) = (identity(&here), up(&here)) else {
            return true;
        };
        match identity(&next) {
            Ok(n) if n == id => return false,
            Ok(_) => here = next,
            Err(_) => return true,
        }
    }
    true
}

/// Walk kernel parent references of a trusted policy fd, never a request-supplied `..`.
fn walk_up(start: &File, mut visit: impl FnMut(ObjectIdentity) -> Result<bool>) -> Result<()> {
    let mut here = start
        .try_clone()
        .map_err(|_| MountError::StateUnavailable)?;
    let mut id = identity(&here)?;
    while visit(id)? {
        let up = openat(&here, "..", dir_flags() | OFlag::O_CLOEXEC, Mode::empty())
            .map(File::from)
            .map_err(|_| MountError::StateUnavailable)?;
        let next = identity(&up)?;
        if next == id {
            break;
        }
        here = up;
        id = next;
    }
    Ok(())
}

#[derive(Default)]
struct ReservedState {
    hidden: HashMap<ObjectIdentity, File>,
    ancestors: HashSet<ObjectIdentity>,
}

impl ReservedState {
    fn reserve(&mut self, dir: File) -> Result<()> {
        if !dir.metadata().is_ok_and(|m| m.is_dir()) {
            return Err(MountError::StateUnavailable);
        }
        let id = identity(&dir)?;
        if self.hidden.contains_key(&id) {
            return Ok(());
        }
        // Never export a directory that contains state, either.
        walk_up(&dir, |ancestor| Ok(self.ancestors.insert(ancestor)))?;
        self.hidden.insert(id, dir);
        Ok(())
    }

    fn collect_project(&mut self, root: &File) -> Result<()> {
        fn child(dir: &File, name: &str) -> Result<Option<File>> {
            match open_relative(dir, Path::new(name), dir_flags(), true) {
                Ok(f) => Ok(Some(f)),
                Err(Errno::ENOENT) => Ok(None),
                _ => Err(MountError::StateUnavailable),
            }
        }
        let Some(iii) = child(root, ".iii")? else {
            return Ok(());
        };
        if let Some(compose) = child(&iii, "compose")? {
            each_name(&compose, |name| {
                let st = fstatat(&compose, name, AtFlags::AT_SYMLINK_NOFOLLOW)
                    .map_err(|_| MountError::StateUnavailable)?;
                match SFlag::from_bits_truncate(st.st_mode) & SFlag::S_IFMT {
                    SFlag::S_IFDIR => self.reserve(
                        open_relative(&compose, Path::new(name), dir_flags(), true)
                            .map_err(|_| MountError::StateUnavailable)?,
                    ),
                    SFlag::S_IFREG => Ok(()),
                    _ => Err(MountError::StateUnavailable),
                }
            })?;
            self.reserve(compose)?;
        }
        self.reserve(iii)
    }
}

/// Safe `nix::dir` requires the optional `dir` feature. Use POSIX fdopendir here
/// rather than reopen the directory by pathname; only this duplicate belongs to DIR.
fn each_name(dir: &File, mut visit: impl FnMut(&OsStr) -> Result<()>) -> Result<()> {
    struct Stream(std::ptr::NonNull<libc::DIR>);
    impl Drop for Stream {
        fn drop(&mut self) {
            // SAFETY: we own the one live DIR returned by fdopendir.
            unsafe {
                libc::closedir(self.0.as_ptr());
            }
        }
    }
    let copy = dir.try_clone().map_err(|_| MountError::StateUnavailable)?;
    // SAFETY: live directory fd, ownership transfers to DIR only on success.
    let stream = Stream(
        std::ptr::NonNull::new(unsafe { libc::fdopendir(copy.as_raw_fd()) })
            .ok_or(MountError::StateUnavailable)?,
    );
    let _ = copy.into_raw_fd();
    for _ in 0..4096 {
        Errno::clear();
        // SAFETY: exclusive access to the stream; consume the name before the next call.
        let entry = unsafe { libc::readdir(stream.0.as_ptr()) };
        if entry.is_null() {
            return if Errno::last_raw() == 0 {
                Ok(())
            } else {
                Err(MountError::StateUnavailable)
            };
        }
        // SAFETY: a successful readdir provides a nul-terminated d_name.
        let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) }.to_bytes();
        if name != b"." && name != b".." {
            visit(OsStr::from_bytes(name))?;
        }
    }
    Err(MountError::StateUnavailable)
}

#[cfg(test)]
mod tests;

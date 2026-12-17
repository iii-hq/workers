// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Rev 3.6d: the adapter's own folders, from its root (`~/.iii/sandbox`)
//! down to the state folder, are private under any umask. The folders above
//! the root are the host's: they may be group-writable.

use std::fs::{File, Permissions};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};

use nix::fcntl::{OFlag, open, openat};
use nix::sys::stat::{Mode, mkdirat};

use crate::sandbox_daemon::SandboxError;

/// Through one descriptor walk from `/`, proves each folder above `root`
/// held by this user or root and not writable by others without the sticky
/// bit, and each folder from `root` down to `base` a directory (not a link)
/// of this user with no group or other write. An owned one with group write
/// only is set to 0700; one that others can write is refused, as content
/// they planted (a `<vm_id>` link, a folder of theirs) would stay. A missing
/// adapter folder is made 0700 inside its proven parent. Returns `base`
/// opened read-only, to lock and to name the folder by identity.
///
/// Known limit (review M2): after the proof, some state operations still
/// work by path: `Marker::create` (the record and the `SEALS` folder), the
/// sealed instance counter, `store_state_key`, `store_build_dir`, the files
/// `spawn` writes in a proven `<vm_id>/`, the build scratch, and a
/// release's `matches` and unlink. A group member of `~/.iii` who replaces
/// the state folder in that window redirects them. They are follow-ups as
/// "fd-relative state operations".
pub(super) fn ensure(root: &Path, base: &Path) -> Result<File, SandboxError> {
    walk(root, base, true)
}

/// The same walk without the host folder rule and without a mode change
/// (review L7): a destroy, like a marker release, never fails on a later
/// change to the host's folders. The adapter's own folders still must be
/// real folders of this user that others cannot write.
pub(super) fn reach(root: &Path, base: &Path) -> Result<File, SandboxError> {
    walk(root, base, false)
}

fn walk(root: &Path, base: &Path, rules: bool) -> Result<File, SandboxError> {
    let names = Names::of(root, base);
    let host = root.parent().unwrap_or(Path::new("/"));
    let own = base
        .strip_prefix(host)
        .map_err(|_| refused(names.state, base, "is not under the adapter root".into()))?;
    // The host's folders: the rule follows links there.
    private_dirs(host).map_err(|e| io(names.nearest, host, "cannot be created", e))?;
    let host = host
        .canonicalize()
        .map_err(|e| io(names.nearest, host, "cannot be resolved", e))?;
    let euid = unsafe { libc::geteuid() };
    let levels = host.components().count();
    let mut path = PathBuf::from("/");
    let mut dir = None;
    for (i, c) in host.components().enumerate() {
        if i > 0 {
            path.push(c);
        }
        let name = if i + 1 == levels {
            names.nearest
        } else {
            names.above
        };
        let next = enter(dir.as_ref().map(|d| (d, c.as_os_str())), name, &path, HOST)?;
        if rules {
            above(&next, name, &path, euid)?;
        }
        dir = Some(next);
    }
    let mut dir = dir.expect("`/` is a component");
    let depth = own.components().count();
    for (i, c) in own.components().enumerate() {
        let name = if i + 1 == depth {
            names.state
        } else {
            names.own
        };
        let Component::Normal(part) = c else {
            return Err(refused(name, base, "is not a plain path".into()));
        };
        path.push(part);
        dir = own_child(&dir, part, name, &path)?;
        // `reach` neither changes a mode nor applies the host rule.
        own_rules(&dir, name, &path, euid, rules)?;
    }
    Ok(dir)
}

/// Rev 3.6g: `<vm_id>` in the proven state folder `base` (at `shown`), made
/// 0700 when missing, by the rules of the adapter's own folders: a real
/// folder (never a link) of this user that others cannot write; group write
/// is set off. Folders that older adapters made under umask 002 are 0775.
pub(super) fn vm_folder(base: &File, shown: &Path, id: &str) -> Result<File, SandboxError> {
    const NAME: &str = "VM folder `~/.iii/sandbox/workers/<vm_id>`";
    let path = shown.join(id);
    let dir = own_child(base, id.as_ref(), NAME, &path)?;
    own_rules(&dir, NAME, &path, unsafe { libc::geteuid() }, true)?;
    Ok(dir)
}

/// An adapter folder: this user's, not writable by others. With `fix`, group
/// write is set off (to 0700) with a warning that names no path.
fn own_rules(
    dir: &File,
    name: &str,
    path: &Path,
    euid: u32,
    fix: bool,
) -> Result<(), SandboxError> {
    let m = dir
        .metadata()
        .map_err(|e| refused(name, path, format!("cannot be read ({e})")))?;
    if m.uid() != euid {
        return Err(refused(
            name,
            path,
            format!(
                "is owned by another user (uid {}); remove it, or make uid {euid} its owner",
                m.uid()
            ),
        ));
    }
    if m.mode() & 0o002 != 0 {
        return Err(refused(
            name,
            path,
            format!(
                "is writable by others (uid {}); check its contents, then chmod o-w",
                m.uid()
            ),
        ));
    }
    if fix && m.mode() & 0o020 != 0 {
        dir.set_permissions(Permissions::from_mode(0o700))
            .map_err(|e| refused(name, path, format!("cannot be set to 0700 ({e})")))?;
        tracing::warn!(folder = name, "set a group-writable folder to 0700");
    }
    Ok(())
}

/// Path-free names for the caller's errors: the fixed locations as a
/// template with a literal `~`. The expanded path goes to the host log only.
struct Names {
    state: &'static str,
    own: &'static str,
    nearest: &'static str,
    above: &'static str,
}

impl Names {
    fn of(root: &Path, base: &Path) -> &'static Self {
        const HOME: Names = Names {
            state: "adapter state folder `~/.iii/sandbox/workers`",
            own: "adapter folder `~/.iii/sandbox`",
            nearest: "`~/.iii`",
            above: "a folder above `~/.iii`",
        };
        const OTHER: Names = Names {
            state: "adapter state folder",
            own: "an adapter folder above the state folder",
            nearest: "the folder above the adapter's folders",
            above: "a folder above the adapter's folders",
        };
        if root.ends_with(".iii/sandbox") && base == root.join("workers") {
            &HOME
        } else {
            &OTHER
        }
    }
}

/// The adapter's own folder `path` and the missing folders above it, 0700
/// under any umask.
pub(super) fn private_dirs(path: &Path) -> std::io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
}

/// A folder above the adapter's own: held by this user or root, and not
/// writable by others unless sticky. Group write is allowed.
fn above(dir: &File, name: &str, path: &Path, euid: u32) -> Result<(), SandboxError> {
    let m = dir
        .metadata()
        .map_err(|e| refused(name, path, format!("cannot be read ({e})")))?;
    match host_fault(m.uid(), m.mode(), euid) {
        Some(fault) => Err(refused(name, path, fault)),
        None => Ok(()),
    }
}

fn host_fault(uid: u32, mode: u32, euid: u32) -> Option<String> {
    if uid != euid && uid != 0 {
        return Some(format!(
            "is owned by another user (uid {uid}); make uid {euid} or root its owner"
        ));
    }
    if mode & 0o002 != 0 && mode & 0o1000 == 0 {
        return Some(
            "is writable by others without the sticky bit; check its contents, then chmod o-w"
                .into(),
        );
    }
    None
}

#[cfg(target_os = "linux")]
const HOST: OFlag = OFlag::O_PATH;
#[cfg(not(target_os = "linux"))]
const HOST: OFlag = OFlag::O_RDONLY;
/// Readable, so a lax mode can be set through it.
const OWN: OFlag = OFlag::O_RDONLY;

fn enter(
    parent: Option<(&File, &std::ffi::OsStr)>,
    name: &str,
    path: &Path,
    access: OFlag,
) -> Result<File, SandboxError> {
    let flags = access | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
    match parent {
        None => open(path, flags, Mode::empty()),
        Some((dir, name)) => openat(dir, name, flags, Mode::empty()),
    }
    .map(File::from)
    .map_err(|e| {
        refused(
            name,
            path,
            format!("is not a directory, is a link, or cannot be opened ({e})"),
        )
    })
}

/// A new open of the proven folder `dir`, for a lock of its own: an flock
/// belongs to the open, so a copy of `dir` would share its lock.
pub(super) fn reopen(dir: &File) -> std::io::Result<File> {
    openat(
        dir,
        ".",
        OWN | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC,
        Mode::empty(),
    )
    .map(File::from)
    .map_err(Into::into)
}

/// An adapter folder, made 0700 inside `parent` when missing: never through
/// a link, as the parent is proven.
fn own_child(
    parent: &File,
    part: &std::ffi::OsStr,
    name: &str,
    path: &Path,
) -> Result<File, SandboxError> {
    let flags = OWN | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
    if let Err(nix::errno::Errno::ENOENT) = openat(parent, part, flags, Mode::empty()) {
        match mkdirat(parent, part, Mode::S_IRWXU) {
            Ok(()) | Err(nix::errno::Errno::EEXIST) => {}
            Err(e) => return Err(io(name, path, "cannot be created", e.into())),
        }
    }
    enter(Some((parent, part)), name, path, OWN)
}

/// A 0700 temporary folder: an ancestor of a test's state folder, whatever
/// umask an in-process passthrough left (it clears the umask).
#[cfg(test)]
pub(crate) fn private_tempdir() -> tempfile::TempDir {
    tempfile::Builder::new()
        .permissions(Permissions::from_mode(0o700))
        .tempdir()
        .unwrap()
}

/// The caller's error names `name`, never `path`: that is for the host log.
fn refused(name: &str, path: &Path, why: String) -> SandboxError {
    let text = format!("{name} {why}");
    tracing::warn!(path = %path.display(), "{text}");
    SandboxError::StateFolderRefused(text)
}

/// An I/O fault, as before this rule: S216, not a refusal; path-free too.
fn io(name: &str, path: &Path, what: &str, e: std::io::Error) -> SandboxError {
    let text = format!("{name} {what} ({e})");
    tracing::warn!(path = %path.display(), "{text}");
    SandboxError::FsIo(text)
}

#[cfg(test)]
mod tests;

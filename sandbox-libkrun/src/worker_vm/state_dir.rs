// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Rev 3.6d: the adapter's own folders, from its root (`~/.iii/sandbox`)
//! down to the state folder, are private under any umask. The folders above
//! the root are the host's: they may be group-writable.

use std::collections::VecDeque;
use std::fs::{File, Permissions};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};

use nix::fcntl::{OFlag, open, openat};
use nix::sys::stat::{Mode, mkdirat};

use crate::sandbox_daemon::SandboxError;

/// Through one descriptor walk from `/`, proves each folder above `root`
/// held by this user or root and not writable by others without the sticky
/// bit, and each folder from `root` down to `base` a directory (not a link)
/// of this user with no group or other write. An owned one with any group
/// bit, or other read, is set to 0700; one that others can write is refused, as content
/// they planted (a `<vm_id>` link, a folder of theirs) would stay. A missing
/// adapter folder is made 0700 inside its proven parent. Returns `base`
/// opened read-only, to lock and to name the folder by identity.
///
/// Rev 3.6h: the proof also checks the state folder's own entries
/// (`STATE_ENTRIES`, and the counter's `state.json`). After it, only this
/// user (or root) can write the folder: path operations of this user in it
/// (`Marker::create`, `store_build_dir`, a release) are safe.
pub(super) fn ensure(root: &Path, base: &Path) -> Result<File, SandboxError> {
    let dir = walk(root, base, true)?;
    state_entries(&dir, base, true)?;
    Ok(dir)
}

/// Rev 3.6h: the state folder's own entries (`STATE_ENTRIES`) and the
/// counter's `state.json`; with `fix`, group and other write go.
fn state_entries(dir: &File, base: &Path, fix: bool) -> Result<(), SandboxError> {
    let who = "the adapter state folder:";
    check_entries(dir, base, who, STATE_ENTRIES, fix)?;
    let name = super::mount_claims::SEALED_INSTANCES;
    match super::at::folder(dir, name.as_ref()) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        counter => {
            let counter = counter.map_err(|e| io(who, &base.join(name), "cannot be opened", e))?;
            let file = format!("{name}/{}", super::STATE_FILE);
            let entries = [(file.as_str(), Entry::Small(SMALL))];
            check_entries(&counter, &base.join(name), who, &entries, fix)
        }
    }
}

/// The same walk without the host folder rule and without a mode change
/// (review L7): a destroy, like a marker release, never fails on a later
/// change to the host's folders. The adapter's own folders still must be
/// real folders of this user that others cannot write, and the state
/// folder's own entries what `STATE_ENTRIES` says, none that others could
/// write (Rev 3.6h, review L6; a destroy's `launch_key` reads the claims
/// folder).
pub(super) fn reach(root: &Path, base: &Path) -> Result<File, SandboxError> {
    let dir = walk(root, base, false)?;
    state_entries(&dir, base, false)?;
    Ok(dir)
}

fn walk(root: &Path, base: &Path, rules: bool) -> Result<File, SandboxError> {
    let names = Names::of(root, base);
    let host = root.parent().unwrap_or(Path::new("/"));
    let own = base
        .strip_prefix(host)
        .map_err(|_| refused(names.state, base, "is not under the adapter root".into()))?;
    private_dirs(host).map_err(|e| io(names.nearest, host, "cannot be created", e))?;
    let (mut dir, mut path) = host_walk(host, names.nearest, names.above, rules)?;
    let euid = unsafe { libc::geteuid() };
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

/// Rev 3.6d: the host's folders, `/` down to `host`, each opened from its
/// parent's descriptor and, with `rules`, held by this user or root and not
/// writable by others unless sticky (`above`). The one walk of that rule:
/// the adapter state folder, the image cache, the sealed image cache and
/// `~/.iii/lib` take it. `nearest` names `host` in a refusal, `above_name`
/// the others. Returns `host` opened, and its resolved path.
///
/// Review round 2: `host` is resolved one name at a time, and each link is
/// read from the proven folder that holds it. So the rule holds both
/// chains: every folder that holds a name of `host` or of a link target
/// (`$HOME` and above for a linked `~/.iii`), and every folder of the
/// target. A linked `~/.iii` (moved to another disk) is not refused.
/// Review round 5: with `rules`, a link in a shared sticky folder also
/// takes `link_owner_fault`.
fn host_walk(
    host: &Path,
    nearest: &str,
    above_name: &str,
    rules: bool,
) -> Result<(File, PathBuf), SandboxError> {
    match resolve(host, nearest, above_name, rules, true)? {
        (Leaf::Folder(dir), path) => Ok((dir, path)),
        (Leaf::Name(_), path) => Err(refused(nearest, &path, "is not a directory".into())),
    }
}

/// Where `resolve` ends.
enum Leaf {
    /// The last folder, opened from its proven parent.
    Folder(File),
    /// With `folder` false: the last name, not a link, stat'd from the
    /// proven folder that holds it.
    Name(nix::sys::stat::FileStat),
}

/// The walk of `host_walk`. With `folder` false, the last name may be any
/// file: once it is no link, it is stat'd from its holder and not entered.
fn resolve(
    host: &Path,
    nearest: &str,
    above_name: &str,
    rules: bool,
    folder: bool,
) -> Result<(Leaf, PathBuf), SandboxError> {
    let todo: VecDeque<_> = parts(&absolute(host, nearest)?).collect();
    let mut walk = Walk::root(if todo.is_empty() { nearest } else { above_name }, rules)?;
    match walk.go(todo, nearest, above_name, rules, folder, None)? {
        Some(st) => Ok((Leaf::Name(st), walk.path)),
        None => Ok((Leaf::Folder(walk.held.pop().expect("`/` stays")), walk.path)),
    }
}

/// `host`, joined to the current folder when relative.
fn absolute(host: &Path, nearest: &str) -> Result<PathBuf, SandboxError> {
    match host.is_absolute() {
        true => Ok(host.to_path_buf()),
        false => std::env::current_dir()
            .map(|dir| dir.join(host))
            .map_err(|e| io(nearest, host, "cannot be resolved", e)),
    }
}

/// A walk of the host's folders (`resolve`): the proven folders it holds,
/// `/` first, and the path they resolve to.
struct Walk {
    held: Vec<File>,
    path: PathBuf,
    links: u32,
    euid: u32,
}

impl Walk {
    /// `/`, opened and, with `rules`, held to `above`.
    fn root(name: &str, rules: bool) -> Result<Self, SandboxError> {
        let (path, euid) = (PathBuf::from("/"), walk_euid());
        let root = enter(None, name, &path, HOST)?;
        if rules {
            above(&root, name, &path, euid)?;
        }
        Ok(Walk {
            held: vec![root],
            path,
            links: 0,
            euid,
        })
    }

    /// The names in `todo`, from the held folders. Each folder entered is
    /// pushed on `held`; with `folder` false, the last name, once no link,
    /// is stat'd and returned instead. Each folder that holds a link on the
    /// way goes to `holders`, when given.
    fn go(
        &mut self,
        mut todo: VecDeque<std::ffi::OsString>,
        nearest: &str,
        above_name: &str,
        rules: bool,
        folder: bool,
        mut holders: Option<&mut Vec<(File, PathBuf)>>,
    ) -> Result<Option<nix::sys::stat::FileStat>, SandboxError> {
        use nix::sys::stat::{SFlag, fstatat};
        // The kernel's own limit on links in one path.
        const MAX_LINKS: u32 = 40;
        let resolve = |name, path: &Path, e: nix::errno::Errno| {
            io(name, path, "cannot be resolved", e.into())
        };
        let euid = self.euid;
        while let Some(part) = todo.pop_front() {
            if part == ".." {
                if self.held.len() > 1 {
                    self.held.pop();
                    self.path.pop();
                }
                continue;
            }
            let dir = self.held.last().expect("`/` stays");
            let next_path = self.path.join(&part);
            let name = if todo.is_empty() { nearest } else { above_name };
            let st = fstatat(
                dir,
                part.as_os_str(),
                nix::fcntl::AtFlags::AT_SYMLINK_NOFOLLOW,
            )
            .map_err(|e| resolve(name, &next_path, e))?;
            if SFlag::from_bits_truncate(st.st_mode) & SFlag::S_IFMT == SFlag::S_IFLNK {
                self.links += 1;
                if self.links > MAX_LINKS {
                    return Err(resolve(name, &next_path, nix::errno::Errno::ELOOP));
                }
                if rules {
                    // The link's record and its folder's; tests can set their owners.
                    #[allow(unused_mut)]
                    let (mut link, mut holder) = (
                        st,
                        nix::sys::stat::fstat(dir).map_err(|e| {
                            refused(name, &self.path, format!("cannot be read ({e})"))
                        })?,
                    );
                    #[cfg(test)]
                    {
                        link.st_uid = LINK_UID.get().unwrap_or(link.st_uid);
                        holder.st_uid = LINK_FOLDER_UID.get().unwrap_or(holder.st_uid);
                    }
                    #[allow(clippy::useless_conversion)]
                    let mode = u32::from(holder.st_mode);
                    if let Some(fault) = link_owner_fault(link.st_uid, holder.st_uid, mode, euid) {
                        return Err(refused(name, &next_path, fault));
                    }
                }
                if let Some(holders) = holders.as_deref_mut() {
                    let copy = dir
                        .try_clone()
                        .map_err(|e| io(name, &self.path, "cannot be read", e))?;
                    holders.push((copy, self.path.clone()));
                }
                let target = PathBuf::from(
                    nix::fcntl::readlinkat(dir, part.as_os_str())
                        .map_err(|e| resolve(name, &next_path, e))?,
                );
                if target.is_absolute() {
                    self.held.truncate(1);
                    self.path = PathBuf::from("/");
                }
                let target: Vec<_> = parts(&target).collect();
                for part in target.into_iter().rev() {
                    todo.push_front(part);
                }
                continue;
            }
            if !folder && todo.is_empty() {
                self.path = next_path;
                return Ok(Some(st));
            }
            let next = enter(Some((dir, &part)), name, &next_path, HOST)?;
            if rules {
                above(&next, name, &next_path, euid)?;
            }
            self.path = next_path;
            self.held.push(next);
        }
        Ok(None)
    }
}

/// Round 4 review: the file `path` names, by the walk of `host_walk`: every
/// folder that holds a name of `path` or of a link target takes the 3.6d
/// rule, and the last name, once no link, is stat'd from the proven folder
/// that holds it. `nearest` names that file in an error, `above` the
/// folders; the text names no path.
pub(crate) fn host_file(
    path: &Path,
    nearest: &str,
    above: &str,
) -> Result<nix::sys::stat::FileStat, SandboxError> {
    match resolve(path, nearest, above, true, false)? {
        (Leaf::Name(st), _) => Ok(st),
        (Leaf::Folder(dir), shown) => {
            nix::sys::stat::fstat(&dir).map_err(|e| io(nearest, &shown, "cannot be read", e.into()))
        }
    }
}

/// The names of `path` to resolve: `..` kept, `/` and `.` dropped.
fn parts(path: &Path) -> impl Iterator<Item = std::ffi::OsString> + '_ {
    path.components().filter_map(|c| match c {
        Component::Normal(part) => Some(part.to_owned()),
        Component::ParentDir => Some("..".into()),
        Component::RootDir | Component::CurDir | Component::Prefix(_) => None,
    })
}

/// Round 4: the 3.6d rule for `~/.iii` (`iii`, which exists) and every
/// folder above it, `$HOME` among them, for the image cache, the sealed
/// image cache and `~/.iii/lib`. The error text names no path.
///
/// Decision 3: on these paths `$HOME` (the folder that holds `.iii`) and
/// `~/.iii` also take `group_rule`. The state folder's walk does not come
/// here: it calls `host_walk` itself.
///
/// Review F2: `.iii` is resolved from the held folders of `$HOME`, and
/// `group_rule` also takes the folder that holds the resolved `~/.iii` and
/// each folder that holds a link on its chain, by their held descriptors.
/// One who can write any of them could swap `~/.iii`.
pub(crate) fn home_folders(iii: &Path) -> std::io::Result<File> {
    let above = "a folder above `~/.iii`";
    let walked = || {
        let (Some(home), Some(dot_iii)) = (iii.parent(), iii.file_name()) else {
            return Err(refused("`~/.iii`", iii, "is not a plain path".into()));
        };
        let todo: VecDeque<_> = parts(&absolute(home, above)?).collect();
        let mut walk = Walk::root(above, true)?;
        walk.go(todo, above, above, true, true, None)?;
        let home_dir = walk.held.last().expect("`/` stays");
        group_rule(home_dir, &walk.path, "`$HOME`", "run `chmod g-w $HOME`")?;
        let mut holders = Vec::new();
        let todo = VecDeque::from([dot_iii.to_owned()]);
        walk.go(todo, "`~/.iii`", above, true, true, Some(&mut holders))?;
        let iii_dir = walk.held.pop().expect("`~/.iii` was entered");
        // Review G2: a `~/.iii` that resolves to `/` has no folder that holds it.
        let Some(parent_dir) = walk.held.last() else {
            return Err(refused(
                "`~/.iii`",
                &walk.path,
                "is the root folder `/`".into(),
            ));
        };
        group_rule(&iii_dir, &walk.path, "`~/.iii`", "run `chmod g-w ~/.iii`")?;
        let parent = walk.path.parent().unwrap_or(Path::new("/"));
        for (dir, path) in std::iter::once((parent_dir, parent))
            .chain(holders.iter().map(|(dir, path)| (dir, path.as_path())))
        {
            group_rule(dir, path, HOLDER, HOLDER_FIX)?;
        }
        Ok(iii_dir)
    };
    walked().map_err(|e| match e {
        SandboxError::StateFolderRefused(m) => {
            std::io::Error::new(std::io::ErrorKind::PermissionDenied, m)
        }
        SandboxError::FsIo(m) => std::io::Error::other(m),
        e => std::io::Error::other(e.to_string()),
    })
}

/// How `home_folders` names a folder that holds `~/.iii` or a link on its
/// chain, and the remedy; the warning log names its path.
const HOLDER: &str = "a folder that holds `~/.iii` or a link to it";
const HOLDER_FIX: &str = "run `chmod g-w` on that folder (the warning log names it)";

/// Decision 3: `dir` (`$HOME`, `~/.iii` or a `HOLDER`, at `path`), when
/// its group can write it, must have this user's private group
/// (`private_group`, the one rule of M1), or another user of that group
/// could swap what is in it. Any failed lookup is not private; on macOS no
/// group is. `name` names the folder, `fix` is the remedy; the text names
/// no path.
///
/// Review F1: a sticky folder of root or this user, the owners the 3.6d
/// sticky rule trusts, is not held to it. There the sticky bit already
/// stops others from renaming this user's entries, which is the swap this
/// rule guards against. So `/tmp`, the home when HOME is unset and the uid
/// has no passwd home, is not refused.
fn group_rule(dir: &File, path: &Path, name: &str, fix: &str) -> Result<(), SandboxError> {
    #[cfg(test)]
    if let Some(hook) = BEFORE_GROUP.get() {
        hook(path);
    }
    #[allow(unused_mut)]
    let mut st =
        nix::sys::stat::fstat(dir).map_err(|e| io(name, path, "cannot be read", e.into()))?;
    #[cfg(test)]
    {
        st.st_gid = HOME_GID.get().unwrap_or(st.st_gid);
    }
    #[allow(clippy::useless_conversion)]
    let mode = u32::from(st.st_mode);
    match group_fault(mode, st.st_uid, st.st_gid, walk_euid(), private_group) {
        Some(why) => Err(refused(name, path, format!("{why}; {fix}"))),
        None => Ok(()),
    }
}

/// Why a folder of `mode`, owner `uid` and group `gid` is refused by
/// `group_rule`, for this user `euid`.
fn group_fault(
    mode: u32,
    uid: u32,
    gid: u32,
    euid: u32,
    private: impl FnOnce(u32) -> bool,
) -> Option<String> {
    let sticky = mode & 0o1000 != 0 && (uid == 0 || uid == euid);
    (mode & 0o020 != 0 && !sticky && !private(gid))
        .then(|| "is writable by a group that other users share".into())
}

/// The euid the host rule holds folders to; a test may name another.
fn walk_euid() -> u32 {
    #[cfg(test)]
    if let Some(uid) = WALK_EUID.get() {
        return uid;
    }
    unsafe { libc::geteuid() }
}

#[cfg(test)]
thread_local! {
    /// Tests only: the euid `host_walk` holds folders to on this thread.
    pub(crate) static WALK_EUID: std::cell::Cell<Option<u32>> =
        const { std::cell::Cell::new(None) };
    /// Tests only: the owner set on the record of each link `host_walk`
    /// meets on this thread.
    pub(crate) static LINK_UID: std::cell::Cell<Option<u32>> =
        const { std::cell::Cell::new(None) };
    /// Tests only: the owner set on the record of the folder that holds
    /// each such link.
    pub(crate) static LINK_FOLDER_UID: std::cell::Cell<Option<u32>> =
        const { std::cell::Cell::new(None) };
    /// Tests only: the group set on the records of `$HOME` and `~/.iii`
    /// that `group_rule` reads on this thread.
    pub(crate) static HOME_GID: std::cell::Cell<Option<u32>> =
        const { std::cell::Cell::new(None) };
    /// Tests only: runs with the path of each folder before `group_rule`
    /// reads it on this thread.
    pub(crate) static BEFORE_GROUP: std::cell::Cell<Option<fn(&Path)>> =
        const { std::cell::Cell::new(None) };
    /// Tests only: the one group `private_group` takes as private on this
    /// thread.
    pub(crate) static PRIVATE_GID: std::cell::Cell<Option<u32>> =
        const { std::cell::Cell::new(None) };
}

/// How `refused` names `<vm_id>`.
const VM_FOLDER: &str = "VM folder `~/.iii/sandbox/workers/<vm_id>`";

/// Rev 3.6h: `<vm_id>` in the proven state folder `base` (at `shown`), made
/// 0700 when missing, locked down (`vm_dir_locked`), and then its entries
/// in `VM_ENTRIES` checked. After this, only this user (or root) can write
/// the folder, and nothing planted before the lock-down is in use: path
/// operations of this user in it are safe.
pub(super) fn vm_dir_proven(base: &File, shown: &Path, id: &str) -> Result<File, SandboxError> {
    let dir = vm_dir_locked(base, shown, id)?;
    let who = format!("VM {id}:");
    check_entries(&dir, &shown.join(id), &who, VM_ENTRIES, true)?;
    Ok(dir)
}

/// The first step of `vm_dir_proven`: `<vm_id>` is a real folder of this
/// user, set 0700 on its descriptor when group or others have any bit
/// (older adapters made it 0775 under umask 002, 0755 under 022). A destroy stops here: it
/// only removes names and moves data, by descriptor, and opens no entry to
/// write.
pub(super) fn vm_dir_locked(base: &File, shown: &Path, id: &str) -> Result<File, SandboxError> {
    let path = shown.join(id);
    // Review L7: the refusal names the VM.
    let folder = format!("VM {id}: {VM_FOLDER}");
    let dir = own_child(base, id.as_ref(), &folder, &path)?;
    let m = dir
        .metadata()
        .map_err(|e| refused(&folder, &path, format!("cannot be read ({e})")))?;
    let euid = unsafe { libc::geteuid() };
    if m.uid() != euid {
        return Err(refused(
            &folder,
            &path,
            format!(
                "is owned by another user (uid {}); remove it, or make uid {euid} its owner",
                m.uid()
            ),
        ));
    }
    #[cfg(target_os = "macos")]
    if let Some(why) = acl_fault(&dir) {
        return Err(refused(&folder, &path, why));
    }
    // Review M4: exactly 0700; only a lost group or other write is told.
    if m.mode() & 0o077 != 0 {
        dir.set_permissions(Permissions::from_mode(0o700))
            .map_err(|e| refused(&folder, &path, format!("cannot be set to 0700 ({e})")))?;
    }
    if m.mode() & 0o022 != 0 {
        tracing::warn!(
            vm_id = id,
            "set a VM folder that others could write to 0700"
        );
    }
    Ok(dir)
}

/// Rev 3.6h: in the overlay start without a build, the one entry of the
/// guest's `root/` the adapter uses, its data disk `root/upper.ext4`, by the
/// rules of `VM_ENTRIES`. Nothing else in `root/` is read.
pub(super) fn overlay_upper_proven(vm: &File, shown: &Path, id: &str) -> Result<(), SandboxError> {
    let path = shown.join(id).join("root");
    let root = match super::at::folder(vm, "root".as_ref()) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        root => root.map_err(|e| io(&format!("VM {id}: `root`"), &path, "cannot be opened", e))?,
    };
    let who = format!("VM {id}:");
    check_entries(
        &root,
        &path,
        &who,
        &[("root/upper.ext4", Entry::Disk)],
        true,
    )
}

/// Review H1: the guest's `root/` in the proven `vm`, before a start uses it.
/// A missing one is made 0755 (the guest's `/`) under any umask. One that
/// others could write, or a group other than this user's private group, is
/// not used again (`replace_root`). A kept one holds only entries of this
/// user at its top level; nothing deeper is read. `overlay`: the start
/// boots the overlay rootfs, whose data disk is `root/upper.ext4`.
/// Returns, for a replaced `root`, the line that says where it went.
pub(super) fn root_proven(
    vm: &File,
    shown: &Path,
    id: &str,
    overlay: bool,
) -> Result<Option<String>, SandboxError> {
    root_proven_with(vm, shown, id, overlay, &private_group)
}

/// `root_proven`, with `private` telling whether a group id is this user's
/// private group (tests give their own).
fn root_proven_with(
    vm: &File,
    shown: &Path,
    id: &str,
    overlay: bool,
    private: &dyn Fn(u32) -> bool,
) -> Result<Option<String>, SandboxError> {
    use nix::sys::stat::fstatat;
    let path = shown.join(id).join("root");
    let who = format!("VM {id}:");
    let root = match super::at::folder(vm, "root".as_ref()) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return match super::at::new_folder(vm, "root", 0o755) {
                Ok(_) => Ok(None),
                Err(e) => Err(io(&who, &path, "cannot be created", e)),
            };
        }
        root => root.map_err(|e| io(&who, &path, "cannot be opened", e))?,
    };
    // `vm_dir_proven` checked the type and the owner.
    let st =
        nix::sys::stat::fstat(&root).map_err(|e| io(&who, &path, "cannot be read", e.into()))?;
    #[allow(clippy::useless_conversion)]
    let mode = u32::from(st.st_mode) & 0o7777;
    if mode & 0o002 != 0 || (mode & 0o020 != 0 && !private(st.st_gid)) {
        return replace_root(vm, shown, id, overlay).map(Some);
    }
    // Group write of this user's private group (USERGROUPS_ENAB, umask 002):
    // no other user is in it, so `root` stays. An older adapter made only
    // this top folder 0775 there: `cp -a` keeps the image's modes below it,
    // so a deeper plant needs a group-writable subfolder, and the check of
    // the top-level owners below covers this folder. Once it is 0755, the
    // kernel refuses a create through a descriptor opened before too.
    if mode & 0o020 != 0 {
        root.set_permissions(Permissions::from_mode(mode & !0o022))
            .map_err(|e| io(&who, &path, "cannot be made private", e))?;
        tracing::warn!(vm_id = id, "{who} set off the group write of `root`");
    }
    let names = super::at::names(&root).map_err(|e| io(&who, &path, "cannot be read", e))?;
    let euid = unsafe { libc::geteuid() };
    for name in names {
        let st = match fstatat(
            &root,
            name.as_os_str(),
            nix::fcntl::AtFlags::AT_SYMLINK_NOFOLLOW,
        ) {
            Err(nix::errno::Errno::ENOENT) => continue,
            Err(e) => return Err(io(&who, &path.join(&name), "cannot be read", e.into())),
            Ok(st) => st,
        };
        if st.st_uid != euid {
            let text = format!(
                "{who} `root/{}` is not yours; check and remove it",
                name.to_string_lossy()
            );
            tracing::warn!(path = %path.join(&name).display(), uid = st.st_uid, "{text}");
            return Err(SandboxError::StateFolderRefused(text));
        }
    }
    Ok(None)
}

/// What `private_group` reads of the account database.
struct Account {
    euid: u32,
    egid: u32,
    /// The name of `euid`; `None` when the lookup failed.
    user: Option<String>,
    /// The name and members of the group asked for; `None` when the lookup failed.
    group: Option<(String, Vec<String>)>,
}

/// Whether `gid` is this user's private group: the effective group, with
/// the user's number and name, no member but the user, and the primary
/// group of no other account (review M1: `gr_mem` never lists those). Any
/// failed lookup is not private. It runs only for a lax `root/`, and
/// (decision 3) for a `$HOME` or `~/.iii` its group can write.
pub(crate) fn private_group(gid: u32) -> bool {
    use nix::unistd::{Gid, Group, Uid, User};
    #[cfg(test)]
    if let Some(only) = PRIVATE_GID.get() {
        return gid == only;
    }
    let euid = unsafe { libc::geteuid() };
    let account = Account {
        euid,
        egid: unsafe { libc::getegid() },
        // `getpwuid_r` and `getgrgid_r`: no static buffer.
        user: User::from_uid(Uid::from_raw(euid))
            .ok()
            .flatten()
            .map(|u| u.name),
        group: Group::from_gid(Gid::from_raw(gid))
            .ok()
            .flatten()
            .map(|g| (g.name, g.mem)),
    };
    private_group_of(gid, &account, || others_primary(gid, euid))
}

/// `others_primary`: whether another account has `gid` as its primary
/// group, `None` when that cannot be told. It is asked last, so the scan
/// of every account runs only for a group that passes the rest.
fn private_group_of(
    gid: u32,
    account: &Account,
    others_primary: impl FnOnce() -> Option<bool>,
) -> bool {
    let (Some(user), Some((group, members))) = (&account.user, &account.group) else {
        return false;
    };
    gid == account.egid
        && gid == account.euid
        && group == user
        && members.iter().all(|m| m == user)
        && others_primary() == Some(false)
}

/// Whether an account other than `euid` has `gid` as its primary group:
/// every passwd entry, through `getpwent_r`. `None` on any error.
///
/// Residual: with NSS enumeration off (sssd's default), only local
/// accounts are seen; the rule that the group's name is the user's still
/// applies to the others.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn others_primary(gid: u32, euid: u32) -> Option<bool> {
    // The enumeration cursor is one for the whole process.
    static CURSOR: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _held = CURSOR
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut buf: Vec<libc::c_char> = vec![0; 4096];
    let mut found = Some(false);
    // SAFETY: the cursor is held; each entry is read into `pwd` and `buf`,
    // which outlive the call, and only its numbers are read.
    unsafe { libc::setpwent() };
    loop {
        let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
        let mut entry: *mut libc::passwd = std::ptr::null_mut();
        let rc = unsafe { libc::getpwent_r(&mut pwd, buf.as_mut_ptr(), buf.len(), &mut entry) };
        if rc == libc::ERANGE && buf.len() < 1 << 20 {
            // The same entry again, into a larger buffer.
            buf.resize(buf.len() * 2, 0);
            continue;
        }
        if entry.is_null() {
            // The end of the entries, or an error.
            if rc != 0 && rc != libc::ENOENT {
                found = None;
            }
            break;
        }
        if pwd.pw_gid == gid && pwd.pw_uid != euid {
            found = Some(true);
            break;
        }
    }
    unsafe { libc::endpwent() };
    found
}

/// Not glibc: no `getpwent_r`, so no group is private. On macOS a user's
/// primary group is the shared `staff`.
#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn others_primary(_gid: u32, _euid: u32) -> Option<bool> {
    None
}

/// A `root` that group or others could write, and so could hold entries of
/// theirs: it moves aside to `root.replaced[.<n>]` (never over a name) and a
/// new `root` is made, a new trampoline or a new clone. For an overlay
/// start (`carry`), its data disk `upper.ext4` moves into the new `root`
/// when it is a regular file of this user with one name, whatever its mode,
/// and is set to 0600: the disk is never lost. A descriptor opened on it
/// before stays open (a known limit). A legacy start clears the new `root`
/// for its clone, so there the disk stays aside with the old `root`.
/// Returns the line that says where the old `root` went.
fn replace_root(vm: &File, shown: &Path, id: &str, carry: bool) -> Result<String, SandboxError> {
    use crate::cli::upper::UPPER_NAME;
    use nix::sys::stat::{SFlag, fstatat};
    let vm_path = shown.join(id);
    let who = format!("VM {id}:");
    let fault = |what: &str, e: std::io::Error| io(&who, &vm_path.join("root"), what, e);
    let old = super::at::folder(vm, "root".as_ref()).map_err(|e| fault("cannot be opened", e))?;
    let kept = super::at::move_to_unused(vm, "root".as_ref(), vm, super::ROOT_REPLACED)
        .map_err(|e| fault("cannot be moved aside", e))?;
    let new =
        super::at::new_folder(vm, "root", 0o755).map_err(|e| fault("cannot be made again", e))?;
    let euid = unsafe { libc::geteuid() };
    let ours = |st: &nix::sys::stat::FileStat| {
        SFlag::from_bits_truncate(st.st_mode & SFlag::S_IFMT.bits()) == SFlag::S_IFREG
            && st.st_uid == euid
            && st.st_nlink == 1
    };
    let disk = std::ffi::OsStr::new(UPPER_NAME);
    let found = fstatat(&old, disk, nix::fcntl::AtFlags::AT_SYMLINK_NOFOLLOW).ok();
    let carried = carry && found.as_ref().is_some_and(ours);
    if carried {
        super::at::move_new(&old, disk, &new, UPPER_NAME)
            .map_err(|e| fault("cannot take its data disk", e))?;
        // Checked again on the moved file: `old` could still be written.
        let file = super::at::regular_file(&new, disk);
        let fixed = file.and_then(|f| {
            let st = nix::sys::stat::fstat(&f)?;
            if !ours(&st) {
                return Err(std::io::Error::other(
                    "is not a file of this user with one name",
                ));
            }
            f.set_permissions(Permissions::from_mode(0o600))
        });
        fixed.map_err(|e| {
            let text = format!("{who} `root/{UPPER_NAME}` {e}; check and remove it");
            tracing::warn!(path = %vm_path.join("root").join(UPPER_NAME).display(), "{text}");
            SandboxError::StateFolderRefused(text)
        })?;
    }
    let note = format!(
        "`root` could be written by group or others: it moved to \
         `~/.iii/sandbox/workers/<vm_id>/{kept}`, and a new `root` is made{}",
        match (carried, found.is_some(), carry) {
            (true, ..) => " with its data disk",
            (false, true, true) => {
                "; its `upper.ext4` is not a file of this user with one name and stays there"
            }
            (false, true, false) => "; its `upper.ext4` stays there",
            (false, false, _) => "",
        }
    );
    tracing::warn!(path = %vm_path.join(&kept).display(), vm_id = id, "{note}");
    Ok(note)
}

/// What a structural entry of an adapter folder must be: never a link, a
/// FIFO, a socket or a device; this user's; a file with one name.
#[derive(Clone, Copy)]
enum Entry {
    /// A folder of the adapter: exactly 0700 (review M4).
    Folder,
    /// The guest's `root/`: its mode stays as it is here. A start decides
    /// on it (`root_proven`), and a `root` that others could write is not
    /// used again (review H1).
    Guest,
    /// A large file kept in place, the data disk or a rotated log: exactly
    /// 0600 by `fchmod` (review M4). A descriptor opened before stays open
    /// (a known limit).
    Disk,
    /// A file of at most this many bytes. One with any group or other bit
    /// is made again (read, written to a new 0600 file, renamed over it), so
    /// no descriptor opened before the lock-down reads or writes the file at
    /// the name (review M4).
    Small(u64),
    /// The current log, `console.log`. One with any group or other bit is
    /// rotated (`rotated`): nothing is copied or lost, whatever its size.
    Log,
}

const SMALL: u64 = 64 * 1024;

/// Rev 3.6h: the entries of `<vm_id>/` the adapter itself uses. Others are
/// the VM's data (`upper.ext4.pre-build[.<n>]`, `root.pre-build[.<n>]`) or
/// names made with O_EXCL (`build-<pid>-<seq>`, the temp files); the
/// contents of `root/` are the guest's and never read.
const VM_ENTRIES: &[(&str, Entry)] = &[
    ("root", Entry::Guest),
    (crate::cli::upper::UPPER_NAME, Entry::Disk),
    (super::STATE_FILE, Entry::Small(SMALL)),
    (super::STATE_KEY_FILE, Entry::Small(SMALL)),
    (super::BUILD_MODE_SEAL, Entry::Small(SMALL)),
    (super::BUILD_DIR_RECORD, Entry::Small(SMALL)),
    (super::CONSOLE_LOG, Entry::Log),
    (super::CONSOLE_LOG_OLD, Entry::Disk),
];

/// Rev 3.6h: the entries of the state folder the adapter itself uses. The
/// claim records in `SEALS`, the `.active-build-writer-<n>` records and the
/// `.active-build-owner-<n>` and `.active-build-child-<n>` records beside
/// them have variable names: made with O_EXCL (or linked whole, R7 soak S1),
/// and read only when a regular 0600 file of this user with one name.
const STATE_ENTRIES: &[(&str, Entry)] = &[
    (super::mount_claims::SEALED_INSTANCES, Entry::Folder),
    (super::mount_claims::SEALS, Entry::Folder),
    (super::mount_claims::OLD_SEAL, Entry::Small(SMALL)),
];

/// Checks `list` in `dir` (at `path`): each entry there must be what its
/// `Entry` says; with `fix`, its mode is made what the `Entry` says. Any
/// other is S300, named by `who` and its name only.
fn check_entries(
    dir: &File,
    path: &Path,
    who: &str,
    list: &[(&str, Entry)],
    fix: bool,
) -> Result<(), SandboxError> {
    for &(shown, entry) in list {
        // Review L1: a small file that a writer replaced while it was made
        // private is checked again.
        let mut tries = 0;
        while !check_entry(dir, path, who, shown, entry, fix)? {
            tries += 1;
            if tries == FIX_TRIES {
                let text = format!("{who} `{shown}` keeps changing while it is made private");
                tracing::warn!(path = %path.join(shown).display(), "{text}");
                return Err(SandboxError::StateFolderRefused(text));
            }
        }
    }
    Ok(())
}

/// How many times `check_entries` checks one entry that keeps changing.
const FIX_TRIES: u32 = 3;

/// One entry of `check_entries`; `false` when it changed while it was fixed.
fn check_entry(
    dir: &File,
    path: &Path,
    who: &str,
    shown: &str,
    entry: Entry,
    fix: bool,
) -> Result<bool, SandboxError> {
    use nix::sys::stat::{SFlag, fstatat};
    let euid = unsafe { libc::geteuid() };
    // `root/upper.ext4` is named so in texts.
    let name = shown.rsplit('/').next().unwrap_or(shown);
    let at = path.join(name);
    let bad = |why: String| {
        let text = format!("{who} `{shown}` {why}; check and remove it");
        tracing::warn!(path = %at.display(), "{text}");
        SandboxError::StateFolderRefused(text)
    };
    let st = match fstatat(dir, name, nix::fcntl::AtFlags::AT_SYMLINK_NOFOLLOW) {
        Err(nix::errno::Errno::ENOENT) => return Ok(true),
        Err(e) => return Err(io(who, &at, "cannot be read", e.into())),
        Ok(st) => st,
    };
    let kind = SFlag::from_bits_truncate(st.st_mode & SFlag::S_IFMT.bits());
    let folder = matches!(entry, Entry::Folder | Entry::Guest);
    match (folder, kind) {
        (true, SFlag::S_IFDIR) | (false, SFlag::S_IFREG) => {}
        (true, _) => return Err(bad("is not a folder".into())),
        (false, _) => return Err(bad("is not a regular file".into())),
    }
    if st.st_uid != euid {
        return Err(bad(format!("is owned by another user (uid {})", st.st_uid)));
    }
    if !folder && st.st_nlink as u64 != 1 {
        return Err(bad(format!("has {} names (hard links)", st.st_nlink)));
    }
    // P17: the adapter's own entries, not the guest's folders.
    #[cfg(target_os = "macos")]
    if !matches!(entry, Entry::Guest) {
        let flags = OFlag::O_RDONLY | OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK | OFlag::O_CLOEXEC;
        match openat(dir, name, flags, Mode::empty()) {
            Err(nix::errno::Errno::ENOENT) => return Ok(true),
            Err(e) => return Err(io(who, &at, "cannot be opened", e.into())),
            Ok(fd) => {
                // The list of the object checked above, not of a swap.
                let fd = File::from(fd);
                let now = nix::sys::stat::fstat(&fd)
                    .map_err(|e| io(who, &at, "cannot be read", e.into()))?;
                if (now.st_dev, now.st_ino) != (st.st_dev, st.st_ino) {
                    return Err(bad("changed while it was checked".into()));
                }
                if let Some(why) = acl_fault(&fd) {
                    return Err(bad(why));
                }
            }
        }
    }
    // `st_mode` is a u16 on macOS.
    #[allow(clippy::useless_conversion)]
    let mode = u32::from(st.st_mode) & 0o7777;
    // Review M4: exact modes. Only a lost group or other write is told.
    let lax = match entry {
        Entry::Folder | Entry::Small(_) | Entry::Log => mode & 0o077 != 0,
        Entry::Disk => mode != 0o600,
        Entry::Guest => false,
    };
    // Review L6: with no fix (`reach`), an entry others could write is not
    // used; a start makes it private.
    if !fix && lax && mode & 0o002 != 0 {
        return Err(bad("could be written by other users".into()));
    }
    if !fix || !lax {
        return Ok(true);
    }
    let fixed = match entry {
        Entry::Folder => super::at::folder(dir, name.as_ref())
            .and_then(|f| f.set_permissions(Permissions::from_mode(0o700))),
        Entry::Disk => super::at::regular_file(dir, name.as_ref())
            .and_then(|f| f.set_permissions(Permissions::from_mode(0o600))),
        Entry::Small(bound) => match remade(dir, name, bound) {
            Ok(false) => return Ok(false),
            done => done.map(drop),
        },
        Entry::Log => match rotated(dir, name) {
            Ok(false) => return Ok(false),
            done => done.map(drop),
        },
        Entry::Guest => return Ok(true),
    };
    fixed.map_err(|e| bad(format!("cannot be made private ({e})")))?;
    if mode & 0o022 != 0 {
        tracing::warn!(entry = shown, "{who} set off group and other write");
    }
    Ok(true)
}

/// `name` in `dir` made again as a 0600 file with the same bytes, at most
/// `bound`: a descriptor opened on the old file no longer reads or writes
/// the file at the name.
///
/// Review L1: this runs without the flock, next to writers that hold it
/// (`at::replace_file`, always 0600). The new file has a name of its own,
/// and it goes over `name` only while `name` is still the file read: a
/// writer that replaced it meanwhile wins, and `false` says to check again.
/// A writer between that check and the rename is a known window.
fn remade(dir: &File, name: &str, bound: u64) -> std::io::Result<bool> {
    use nix::fcntl::AtFlags;
    use std::io::{Read, Write};
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let file = super::at::regular_file(dir, name.as_ref())?;
    let read = nix::sys::stat::fstat(&file)?;
    let mut data = Vec::new();
    file.take(bound + 1).read_to_end(&mut data)?;
    if data.len() as u64 > bound {
        return Err(std::io::Error::other(format!("larger than {bound} bytes")));
    }
    let tmp = format!(
        "{name}.{}-{}.private",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    );
    let written = super::at::fresh_file(dir, &tmp, 0o600).and_then(|mut out| {
        out.write_all(&data)?;
        out.sync_all()
    });
    let gone = || nix::unistd::unlinkat(dir, tmp.as_str(), nix::unistd::UnlinkatFlags::NoRemoveDir);
    if let Err(e) = written {
        let _ = gone();
        return Err(e);
    }
    #[cfg(test)]
    if let Some(writer) = tests::BEFORE_SWAP.with(|h| h.borrow_mut().take()) {
        writer();
    }
    let same = nix::sys::stat::fstatat(dir, name, AtFlags::AT_SYMLINK_NOFOLLOW)
        .is_ok_and(|now| now.st_dev == read.st_dev && now.st_ino == read.st_ino);
    if !same {
        let _ = gone();
        return Ok(false);
    }
    nix::fcntl::renameat(dir, tmp.as_str(), dir, name)?;
    dir.sync_all()?;
    Ok(true)
}

/// Review L7: a lax `console.log` (an older adapter's) rotates as a full one
/// does: renamed over `console.log.1`, set 0600 on its descriptor, and a new
/// empty 0600 `console.log` (O_EXCL) takes its name. No byte is copied or
/// lost. A descriptor opened before writes only the rotated file, which the
/// adapter never writes again.
///
/// Review M2: as `remade`, this runs without the flock. Only the file that
/// was opened is moved: when `name` is another file now (a proof that
/// raced, or a new instance's log), `false` says to check again. A writer
/// between that check and the rename is a known window.
fn rotated(dir: &File, name: &str) -> std::io::Result<bool> {
    use nix::fcntl::{AtFlags, OFlag, openat, renameat};
    let file = super::at::regular_file(dir, name.as_ref())?;
    let read = nix::sys::stat::fstat(&file)?;
    #[cfg(test)]
    if let Some(writer) = tests::BEFORE_SWAP.with(|h| h.borrow_mut().take()) {
        writer();
    }
    let same = nix::sys::stat::fstatat(dir, name, AtFlags::AT_SYMLINK_NOFOLLOW)
        .is_ok_and(|now| now.st_dev == read.st_dev && now.st_ino == read.st_ino);
    if !same {
        return Ok(false);
    }
    renameat(dir, name, dir, super::CONSOLE_LOG_OLD)?;
    file.set_permissions(Permissions::from_mode(0o600))?;
    let flags =
        OFlag::O_WRONLY | OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
    match openat(
        dir,
        name,
        flags,
        nix::sys::stat::Mode::from_bits_truncate(0o600),
    ) {
        // A start made it meanwhile, as new (`at::fresh_file`).
        Ok(_) | Err(nix::errno::Errno::EEXIST) => {}
        Err(e) => return Err(e.into()),
    }
    dir.sync_all()?;
    Ok(true)
}

/// An adapter folder: this user's, not writable by others. With `fix`, it is
/// set to 0700, with a warning that names no path for a lost group write.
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
    #[cfg(target_os = "macos")]
    if let Some(why) = acl_fault(dir) {
        return Err(refused(name, path, why));
    }
    // Review M4: exactly 0700 (an older adapter under umask 022 left
    // 0755); only a lost group write is told.
    if fix && m.mode() & 0o077 != 0 {
        dir.set_permissions(Permissions::from_mode(0o700))
            .map_err(|e| refused(name, path, format!("cannot be set to 0700 ({e})")))?;
        if m.mode() & 0o020 != 0 {
            tracing::warn!(folder = name, "set a group-writable folder to 0700");
        }
    }
    Ok(())
}

/// P17 on macOS: why an access control list of `dir` lets another user
/// than its owner write it (deny entries pass); `None` when none does. A
/// list that cannot be read counts as one (fail closed).
#[cfg(target_os = "macos")]
fn acl_fault(dir: &File) -> Option<String> {
    use std::os::fd::AsFd;
    match crate::sealed::platform::others_may_write_acl(dir.as_fd()) {
        Ok(false) => None,
        Ok(true) => Some(
            "has an access control list (ACL) that lets another user write it; check its \
             contents, then remove the entry (`ls -led` shows it, `chmod -N` removes all)"
                .into(),
        ),
        Err(e) => Some(format!(
            "has an access control list that cannot be read ({e})"
        )),
    }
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
/// writable by others unless sticky. Group write is allowed. macOS: no ACL
/// entry lets another user write it (P17).
fn above(dir: &File, name: &str, path: &Path, euid: u32) -> Result<(), SandboxError> {
    let m = dir
        .metadata()
        .map_err(|e| refused(name, path, format!("cannot be read ({e})")))?;
    if let Some(fault) = host_fault(m.uid(), m.mode(), euid) {
        return Err(refused(name, path, fault));
    }
    // Review G6 L3: an ACL entry that lets another user write a folder
    // above the adapter's own is a lax mode too (`~/.iii` and above).
    #[cfg(target_os = "macos")]
    if let Some(why) = acl_fault(dir) {
        return Err(refused(name, path, why));
    }
    Ok(())
}

/// Review round 5: the kernel's `protected_symlinks` rule, which macOS does
/// not have. In a sticky folder that others can write (`/tmp`), another
/// user can own a link and repoint it at any time, and the 3.6d rule passes
/// that folder. Such a link is followed only when this user, root or the
/// folder's owner owns it. A link in any other folder can be replaced only
/// by one who can write the folder, which `host_fault` already holds.
///
/// Review G1: a sticky folder that only its group can write (1770) is
/// shared too. Its owner's group may be shared, and `group_rule` does not
/// hold a sticky folder of this user or root to a private group, so a link
/// that a group member owns there would stay theirs to repoint.
fn link_owner_fault(link_uid: u32, folder_uid: u32, folder_mode: u32, euid: u32) -> Option<String> {
    let shared = folder_mode & 0o1000 != 0 && folder_mode & 0o022 != 0;
    if !shared || [euid, 0, folder_uid].contains(&link_uid) {
        return None;
    }
    Some(format!(
        "is reached through a link in a shared sticky folder that another user \
         (uid {link_uid}) owns; use a path without that link"
    ))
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

//! Only PID 1 runs during installation. The image is staged per run; no source
//! tree is live. Still resolve destinations one component at a time, without
//! following links, and never open an existing image file for data I/O.

use std::fs::{self, DirBuilder, File};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, chown};
use std::path::{Path, PathBuf};

use iii_supervisor::sealed_gate::{FILES_TAG, FOLDERS_TAG, MountSpec, entry_name};
use nix::errno::Errno;
use nix::fcntl::{OFlag, openat};
use nix::mount::{MsFlags, mount, umount};
use nix::sys::stat::{Mode, mkdirat};

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid sealed mount target")
}

fn fd_path(fd: &File) -> PathBuf {
    format!("/proc/self/fd/{}", fd.as_raw_fd()).into()
}

fn target(root: &File, guest: &str, file: bool) -> io::Result<File> {
    let mut parent = root.try_clone()?;
    let mut parts = guest
        .strip_prefix('/')
        .ok_or_else(invalid)?
        .split('/')
        .peekable();
    let flags = OFlag::O_PATH | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
    while let Some(name) = parts.next() {
        if matches!(name, "" | "." | "..") {
            return Err(invalid());
        }
        let leaf = parts.peek().is_none();
        let directory = !leaf || !file;
        let open_flags = if directory {
            flags | OFlag::O_DIRECTORY
        } else {
            flags
        };
        let fd = match openat(&parent, name, open_flags, Mode::empty()) {
            Ok(fd) => fd,
            Err(Errno::ENOENT) => {
                if directory {
                    mkdirat(&parent, name, Mode::from_bits_truncate(0o755))?;
                } else {
                    let create = OFlag::O_CREAT
                        | OFlag::O_EXCL
                        | OFlag::O_NOFOLLOW
                        | OFlag::O_CLOEXEC
                        | OFlag::O_WRONLY;
                    drop(openat(
                        &parent,
                        name,
                        create,
                        Mode::from_bits_truncate(0o600),
                    )?);
                }
                openat(&parent, name, open_flags, Mode::empty())?
            }
            Err(e) => return Err(e.into()),
        };
        let child = File::from(fd);
        if leaf {
            if file && !child.metadata()?.is_file() {
                return Err(invalid());
            }
            if mount_id(&parent)? != mount_id(&child)? {
                return Err(invalid());
            }
            return Ok(child);
        }
        parent = child;
    }
    Err(invalid())
}

fn mount_id(f: &File) -> io::Result<u64> {
    let info = fs::read_to_string(format!("/proc/self/fdinfo/{}", f.as_raw_fd()))?;
    info.lines()
        .find_map(|s| s.strip_prefix("mnt_id:")?.trim().parse().ok())
        .ok_or_else(invalid)
}
/// Both callers mounted a fresh tmpfs-backed overlay and have not released any
/// workload. Never substitute the legacy root or a mounted workspace for it.
pub(crate) fn prepare_workspace(root: &Path, worker: u32) -> io::Result<()> {
    use nix::sys::statfs::{OVERLAYFS_SUPER_MAGIC, fstatfs};
    let root = File::open(root)?;
    if fstatfs(&root)?.filesystem_type() != OVERLAYFS_SUPER_MAGIC {
        return Err(invalid());
    }
    workspace_on(&root, (worker, worker), &mount_id)
}

fn workspace_on(
    root: &File,
    worker: (u32, u32),
    mount_of: &impl Fn(&File) -> io::Result<u64>,
) -> io::Result<()> {
    let expected = mount_of(root)?;
    let dir = target(root, "/workspace", false)?;
    prepare_entry(&dir, expected, worker, mount_of, 0)
}

fn prepare_entry(
    fd: &File,
    expected: u64,
    worker: (u32, u32),
    mount_of: &impl Fn(&File) -> io::Result<u64>,
    depth: usize,
) -> io::Result<()> {
    // The staged image is depth-bounded. Check every pinned entry, including
    // the workspace root: a bind on the same device is still a different mount.
    if depth > 48 || mount_of(fd)? != expected {
        return Err(invalid());
    }
    let m = fd.metadata()?;
    if m.is_symlink() {
        return Ok(()); // retain installed dependency links; never follow them
    }
    if !(m.is_dir() || m.is_file() && m.nlink() == 1) {
        return Err(invalid()); // cannot establish exclusive scope for a hard link
    }
    let pinned = fd_path(fd);
    let mode = if m.is_dir() || m.mode() & 0o111 != 0 {
        0o700
    } else {
        0o600
    };
    if (m.uid(), m.gid()) != worker {
        chown(&pinned, Some(worker.0), Some(worker.1))?;
    }
    if m.mode() & 0o7777 != mode {
        fs::set_permissions(&pinned, fs::Permissions::from_mode(mode))?;
    }
    if m.is_dir() {
        for entry in fs::read_dir(pinned)? {
            let child = openat(
                fd,
                entry?.file_name().as_os_str(),
                OFlag::O_PATH | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
                Mode::empty(),
            )?;
            prepare_entry(&child.into(), expected, worker, mount_of, depth + 1)?;
        }
    }
    Ok(())
}

/// The folders of the root where a sealed workload writes, besides its tmpfs
/// mounts (`/tmp`, `/dev/shm`) and its writable grants. The same on both
/// boundaries: `var/tmp` only when it is a real folder that others can reach
/// and write (1777 in most images), as for the VM's uid 65534.
pub(crate) const WRITABLE_DIRS: [&str; 2] = ["workspace", "var/tmp"];
/// What [`seal_root`] makes read-only: the root overlay and the system
/// mounts that only a jail's uid 0 owns (`/dev`, `/sys` and `/run` are tmpfs
/// there; a VM's are root's). Device nodes still open for writing.
const READ_ONLY_MOUNTS: [&str; 4] = ["", "run", "dev", "sys"];

/// Before the release, on both boundaries: bind each [`WRITABLE_DIRS`] entry
/// onto itself, then remount the root mount and [`READ_ONLY_MOUNTS`]
/// read-only, with their other flags kept. A write elsewhere in the root
/// fails with EROFS in a VM (uid 65534) and in a jail (uid 0 of its user
/// namespace) alike, instead of EACCES in one and a silent private write in
/// the other. `root` is the root mount (`/` after the pivot);
/// `prepare_workspace` made `workspace`.
pub(crate) fn seal_root(root: &Path) -> io::Result<()> {
    use nix::sys::statvfs::{FsFlags, fstatvfs, statvfs};
    let base = File::open(root)?;
    let expected = mount_id(&base)?;
    let mut bound = Vec::new();
    for (i, rel) in WRITABLE_DIRS.iter().enumerate() {
        let dir = match real_dir(&base, rel) {
            Ok(dir) => dir,
            Err(e) if i > 0 && missing(&e) => continue,
            Err(e) => return Err(e),
        };
        // A folder that is already its own mount keeps its own mode.
        if mount_id(&dir)? != expected {
            continue;
        }
        // In the jail the workload owns every folder: open only what the
        // VM's uid 65534 could write too.
        if i > 0 && !others_can_write(&base, rel)? {
            continue;
        }
        let at = fd_path(&dir);
        mount(
            Some(at.as_path()),
            at.as_path(),
            None::<&str>,
            MsFlags::MS_BIND,
            None::<&str>,
        )?;
        bound.push(*rel);
    }
    for rel in READ_ONLY_MOUNTS {
        let at = root.join(rel);
        if !rel.is_empty() && !is_mount_point(&at)? {
            continue;
        }
        // No atime flag: the remount keeps the mount's (in a user namespace
        // it is locked). nosuid, nodev and noexec are kept, never cleared.
        let held = statvfs(&at)?.flags();
        let mut flags = MsFlags::MS_BIND | MsFlags::MS_REMOUNT | MsFlags::MS_RDONLY;
        for (st, ms) in [
            (FsFlags::ST_NOSUID, MsFlags::MS_NOSUID),
            (FsFlags::ST_NODEV, MsFlags::MS_NODEV),
            (FsFlags::ST_NOEXEC, MsFlags::MS_NOEXEC),
        ] {
            if held.contains(st) {
                flags |= ms;
            }
        }
        mount(
            None::<&str>,
            at.as_path(),
            None::<&str>,
            flags,
            None::<&str>,
        )?;
        if !statvfs(&at)?.flags().contains(FsFlags::ST_RDONLY) {
            return Err(invalid());
        }
    }
    // Resolved again: the walk now enters each new bind.
    for rel in bound {
        if fstatvfs(real_dir(&base, rel)?)?
            .flags()
            .contains(FsFlags::ST_RDONLY)
        {
            return Err(invalid());
        }
    }
    Ok(())
}

/// `rel` below `root`, every component a real directory (no link followed).
fn real_dir(root: &File, rel: &str) -> io::Result<File> {
    let mut at = root.try_clone()?;
    for name in rel.split('/') {
        let flags = OFlag::O_PATH | OFlag::O_NOFOLLOW | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC;
        at = File::from(openat(&at, name, flags, Mode::empty())?);
    }
    Ok(at)
}

/// Whether others (the VM's uid 65534) can create entries in `rel`: search
/// on the root and on each folder on the way, write and search on `rel`.
fn others_can_write(root: &File, rel: &str) -> io::Result<bool> {
    let mode = |f: &File| nix::sys::stat::fstat(f).map(|st| st.st_mode);
    if mode(root)? & 0o001 == 0 {
        return Ok(false);
    }
    let mut at = root.try_clone()?;
    for name in rel.split('/') {
        let flags = OFlag::O_PATH | OFlag::O_NOFOLLOW | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC;
        at = File::from(openat(&at, name, flags, Mode::empty())?);
        if mode(&at)? & 0o001 == 0 {
            return Ok(false);
        }
    }
    Ok(mode(&at)? & 0o002 != 0)
}

/// Absent, or not a real directory (a link or a file on the way).
fn missing(e: &io::Error) -> bool {
    matches!(
        e.raw_os_error(),
        Some(libc::ENOENT | libc::ENOTDIR | libc::ELOOP)
    )
}

fn is_mount_point(path: &Path) -> io::Result<bool> {
    let Some(parent) = path.parent() else {
        return Ok(true);
    };
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => (),
        Ok(_) => return Ok(false),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    }
    Ok(mount_id(&File::open(path)?)? != mount_id(&File::open(parent)?)?)
}

fn restrictions(slot: &MountSpec) -> MsFlags {
    let base = MsFlags::MS_NODEV | MsFlags::MS_NOSUID | MsFlags::MS_NOEXEC;
    if slot.read_only {
        base | MsFlags::MS_RDONLY
    } else {
        base
    }
}

fn allowed(slot: &MountSpec) -> bool {
    let path = Path::new(&slot.guest_path);
    if slot.tag == "workspace" || path == Path::new("/mnt/host-src") {
        return slot == &MountSpec::source_snapshot();
    }
    ![
        "/workspace",
        "/dev",
        "/proc",
        "/sys",
        "/run",
        "/tmp",
        "/etc",
        "/bin",
        "/boot",
        "/lib",
        "/lib32",
        "/lib64",
        "/libx32",
        "/sbin",
        "/usr",
        "/var",
        "/mnt/host-src",
        "/opt/iii",
    ]
    .iter()
    .any(|p| path.starts_with(p) || Path::new(p).starts_with(path))
}

/// What one tag of a validated plan is: the workspace snapshot, mounted as
/// its device, or the entries of the one `folders` (directories) or `files`
/// device, each entry in its own mode. Nothing else installs.
#[derive(Debug, PartialEq)]
enum Group {
    Snapshot,
    Entries,
}
fn group(slots: &[MountSpec]) -> io::Result<Group> {
    let ok = match slots {
        [one] if one.entry.is_none() => one == &MountSpec::source_snapshot(),
        _ => slots.iter().all(|s| {
            s.entry.is_some()
                && allowed(s)
                && match s.tag.as_str() {
                    FOLDERS_TAG => !s.file,
                    FILES_TAG => s.file,
                    _ => false,
                }
        }),
    };
    if !ok {
        return Err(invalid());
    }
    Ok(match slots[0].entry {
        None => Group::Snapshot,
        Some(_) => Group::Entries,
    })
}

/// Every slot of a validated plan (the gate keeps each tag's slots adjacent,
/// its entries from 0). Each device is mounted once.
pub(super) fn install_all(slots: &[MountSpec]) -> io::Result<()> {
    for slots in slots.chunk_by(|a, b| a.tag == b.tag) {
        match group(slots)? {
            Group::Snapshot => install_device(&slots[0])?,
            Group::Entries => install_entries(slots)?,
        }
    }
    Ok(())
}

fn install_device(slot: &MountSpec) -> io::Result<()> {
    let dst = target(&File::open("/")?, &slot.guest_path, false)?;
    mount(
        Some(slot.tag.as_str()),
        fd_path(&dst).as_path(),
        Some("virtiofs"),
        restrictions(slot),
        None::<&str>,
    )?;
    Ok(())
}

/// Mount the device once on a private stage (not read-only: each bind has
/// its entry's mode), bind each entry onto its destination and verify the
/// bind's identity, then unmount the stage. A private parent remains
/// inaccessible even when the mounted synthetic root has mode 0555. Both
/// staging names disappear before Installed.
fn install_entries(slots: &[MountSpec]) -> io::Result<()> {
    let tag = slots[0].tag.as_str();
    let parent = Path::new("/run").join(format!("iii-slot-{}", uuid::Uuid::new_v4()));
    DirBuilder::new().mode(0o700).create(&parent)?;
    let stage = parent.join("share");
    fs::create_dir(&stage)?;
    let device = MsFlags::MS_NODEV | MsFlags::MS_NOSUID | MsFlags::MS_NOEXEC;
    mount(
        Some(tag),
        stage.as_path(),
        Some("virtiofs"),
        device,
        None::<&str>,
    )?;
    let stage_dev = fs::symlink_metadata(&stage)?.dev();
    let root = File::open("/")?;
    for slot in slots {
        let index = slot.entry.ok_or_else(invalid)?;
        let source = stage.join(entry_name(index));
        let entry = fs::symlink_metadata(&source)?;
        let kind = if slot.file {
            entry.is_file()
        } else {
            entry.is_dir()
        };
        if !kind || entry.dev() != stage_dev {
            return Err(invalid());
        }
        let dst = target(&root, &slot.guest_path, slot.file)?;
        mount(
            Some(source.as_path()),
            fd_path(&dst).as_path(),
            None::<&str>,
            MsFlags::MS_BIND,
            None::<&str>,
        )?;
        drop(dst);
        // A bind ignores ordinary mount flags on the first call. Resolve the
        // NEW mount at its destination (dst still refers to the covered
        // placeholder).
        let bound = fs::symlink_metadata(&slot.guest_path)?;
        if bound.file_type() != entry.file_type()
            || (bound.dev(), bound.ino()) != (entry.dev(), entry.ino())
        {
            return Err(invalid());
        }
        mount(
            None::<&str>,
            slot.guest_path.as_str(),
            None::<&str>,
            MsFlags::MS_BIND | MsFlags::MS_REMOUNT | restrictions(slot),
            None::<&str>,
        )?;
    }
    umount(stage.as_path())?;
    fs::remove_dir(stage)?;
    fs::remove_dir(parent)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run `body` in a forked child with its own user and mount namespaces.
    /// Exit 77: no user namespace with mounts here (skip).
    fn in_mount_namespace(body: impl FnOnce() -> i32) -> Option<i32> {
        // SAFETY: getuid and getgid have no preconditions.
        let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
        let maps = [
            (c"/proc/self/setgroups", "deny".to_string()),
            (c"/proc/self/uid_map", format!("0 {uid} 1")),
            (c"/proc/self/gid_map", format!("0 {gid} 1")),
        ];
        // SAFETY: the child sets up its own namespaces, runs `body`, then
        // `_exit`s.
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0);
        if pid == 0 {
            // SAFETY: syscalls on this child's own state.
            let code = unsafe {
                let ready = libc::unshare(libc::CLONE_NEWUSER | libc::CLONE_NEWNS) == 0
                    && maps.iter().all(|(file, text)| {
                        let fd = libc::open(file.as_ptr(), libc::O_WRONLY);
                        fd >= 0
                            && libc::write(fd, text.as_ptr().cast(), text.len())
                                == text.len() as isize
                    })
                    && libc::mount(
                        std::ptr::null(),
                        c"/".as_ptr(),
                        std::ptr::null(),
                        libc::MS_REC | libc::MS_PRIVATE,
                        std::ptr::null(),
                    ) == 0;
                if ready { body() } else { 77 }
            };
            unsafe { libc::_exit(code) }
        }
        let mut status = 0;
        // SAFETY: valid out pointer.
        assert_eq!(unsafe { libc::waitpid(pid, &mut status, 0) }, pid);
        assert!(libc::WIFEXITED(status), "{status:#x}");
        match libc::WEXITSTATUS(status) {
            77 => {
                eprintln!("[skip] no user namespace with mounts here");
                None
            }
            code => Some(code),
        }
    }

    fn errno(r: io::Result<()>) -> i32 {
        match r {
            Ok(()) => 0,
            Err(e) => e.raw_os_error().unwrap_or(-1),
        }
    }

    /// A fake guest root: a tmpfs with `workspace`, `var/tmp`, `etc` and a
    /// `run` tmpfs, as `prepare_workspace` and the system mounts leave it.
    fn fake_root(root: &Path) -> io::Result<()> {
        let tmpfs = |at: &Path| {
            mount(
                Some("tmpfs"),
                at,
                Some("tmpfs"),
                MsFlags::MS_NOSUID | MsFlags::MS_NODEV,
                Some("mode=0755"),
            )
            .map_err(io::Error::from)
        };
        tmpfs(root)?;
        for dir in ["workspace", "var/tmp", "etc", "run", "data"] {
            fs::create_dir_all(root.join(dir))?;
        }
        fs::set_permissions(root.join("var"), fs::Permissions::from_mode(0o755))?;
        fs::set_permissions(root.join("var/tmp"), fs::Permissions::from_mode(0o1777))?;
        tmpfs(&root.join("run"))
    }

    fn flags(path: &Path) -> nix::sys::statvfs::FsFlags {
        nix::sys::statvfs::statvfs(path).unwrap().flags()
    }

    #[test]
    fn a_sealed_root_refuses_writes_outside_the_scratch_folders() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().to_path_buf();
        let Some(code) = in_mount_namespace(move || {
            if fake_root(&root).is_err() {
                return 77;
            }
            if seal_root(&root).is_err() {
                return 2;
            }
            let write = |rel: &str| errno(fs::write(root.join(rel), b"x"));
            let checks = [
                // A cwd-relative or absolute store outside the scratch: EROFS.
                (write("data/queue"), libc::EROFS),
                (write("new-file"), libc::EROFS),
                (write("etc/hosts"), libc::EROFS),
                (errno(fs::create_dir(root.join("data/x"))), libc::EROFS),
                (write("run/pid"), libc::EROFS),
                // The workload's own scratch stays writable.
                (write("workspace/queue"), 0),
                (errno(fs::create_dir(root.join("workspace/db"))), 0),
                (write("var/tmp/x"), 0),
            ];
            for (i, (got, want)) in checks.into_iter().enumerate() {
                if got != want {
                    return 10 + i as i32;
                }
            }
            // The other flags stay: nosuid and nodev on the root and /run.
            use nix::sys::statvfs::FsFlags;
            let kept = FsFlags::ST_NOSUID | FsFlags::ST_NODEV;
            if !flags(&root).contains(kept | FsFlags::ST_RDONLY)
                || !flags(&root.join("run")).contains(kept | FsFlags::ST_RDONLY)
                || !flags(&root.join("workspace")).contains(kept)
            {
                return 9;
            }
            0
        }) else {
            return;
        };
        assert_eq!(code, 0, "check {code} failed (9: flags, 10+: writes)");
    }

    #[test]
    fn a_linked_var_tmp_is_not_made_writable() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().to_path_buf();
        let Some(code) = in_mount_namespace(move || {
            if fake_root(&root).is_err() {
                return 77;
            }
            // An image's var/tmp that is a link into the root: the link is not
            // followed, so its target stays read-only (even one others can write).
            if fs::set_permissions(root.join("etc"), fs::Permissions::from_mode(0o1777)).is_err()
                || fs::remove_dir(root.join("var/tmp")).is_err()
                || std::os::unix::fs::symlink("../etc", root.join("var/tmp")).is_err()
                || seal_root(&root).is_err()
            {
                return 2;
            }
            let through = errno(fs::write(root.join("var/tmp/x"), b"x"));
            let target = errno(fs::write(root.join("etc/x"), b"x"));
            if (through, target) == (libc::EROFS, libc::EROFS) {
                0
            } else {
                3
            }
        }) else {
            return;
        };
        assert_eq!(code, 0);
    }

    #[test]
    fn a_var_tmp_that_others_cannot_write_stays_read_only() {
        // Not writable by others, writable but not searchable, behind a
        // folder others cannot search.
        for (dir, mode) in [("var/tmp", 0o755), ("var/tmp", 0o702), ("var", 0o700)] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().to_path_buf();
            let Some(code) = in_mount_namespace(move || {
                if fake_root(&root).is_err() {
                    return 77;
                }
                if fs::set_permissions(root.join(dir), fs::Permissions::from_mode(mode)).is_err()
                    || seal_root(&root).is_err()
                {
                    return 2;
                }
                // The jail's uid 0 owns it, the VM's 65534 cannot write in
                // it: the same EROFS.
                let wrote = errno(fs::write(root.join("var/tmp/x"), b"x"));
                if wrote == libc::EROFS { 0 } else { 3 }
            }) else {
                return;
            };
            assert_eq!(code, 0, "{dir} {mode:o}");
        }
    }

    #[test]
    fn a_root_without_workspace_is_refused() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().to_path_buf();
        let Some(code) = in_mount_namespace(move || {
            if fake_root(&root).is_err() {
                return 77;
            }
            if fs::remove_dir(root.join("workspace")).is_err() {
                return 2;
            }
            match seal_root(&root) {
                Err(_) => 0,
                Ok(()) => 3,
            }
        }) else {
            return;
        };
        assert_eq!(code, 0);
    }
    #[test]
    fn slots_never_allow_devices_setid_or_execution() {
        let mut slot = MountSpec {
            tag: "s0".into(),
            guest_path: "/data".into(),
            file: false,
            read_only: false,
            entry: None,
        };
        let base = MsFlags::MS_NODEV | MsFlags::MS_NOSUID | MsFlags::MS_NOEXEC;
        for file in [true, false] {
            for read_only in [true, false] {
                slot.file = file;
                slot.read_only = read_only;
                assert!(allowed(&slot));
                assert!(restrictions(&slot).contains(base));
                assert_eq!(restrictions(&slot).contains(MsFlags::MS_RDONLY), read_only);
            }
        }
        for path in ["/dev/control", "/sys", "/run/stage", "/workspace"] {
            slot.guest_path = path.into();
            assert!(!allowed(&slot));
        }
        slot.read_only = true;
        assert!(!allowed(&slot)); // never cover the guest's writable workspace
        let mut snapshot = MountSpec::source_snapshot();
        assert!(allowed(&snapshot));
        snapshot.read_only = false;
        assert!(!allowed(&snapshot));
        snapshot.read_only = true;
        snapshot.tag = "grant0".into();
        assert!(!allowed(&snapshot));
    }

    fn entry(tag: &str, i: u32, file: bool, read_only: bool) -> MountSpec {
        MountSpec {
            tag: tag.into(),
            guest_path: format!("/data/{tag}/{i}"),
            file,
            read_only,
            entry: Some(i),
        }
    }
    #[test]
    fn a_plan_installs_only_the_snapshot_and_entries_of_the_two_devices() {
        let folder = |i, read_only| entry(FOLDERS_TAG, i, false, read_only);
        let file = |i, read_only| entry(FILES_TAG, i, true, read_only);
        assert_eq!(
            group(&[MountSpec::source_snapshot()]).unwrap(),
            Group::Snapshot
        );
        // Folders and files, each entry read-only or writable.
        for slots in [
            vec![folder(0, true), folder(1, false)],
            vec![file(0, true), file(1, false)],
        ] {
            assert_eq!(group(&slots).unwrap(), Group::Entries);
        }
        let mut device = folder(0, true);
        device.entry = None;
        let mut grant = file(0, true);
        grant.tag = "grant0".into();
        let mut snapshot_entry = MountSpec::source_snapshot();
        snapshot_entry.entry = Some(0);
        let mut hidden = file(0, true);
        hidden.guest_path = "/run/secret".into();
        for slots in [
            // No device mount but the snapshot, no old grant tag.
            vec![device],
            vec![grant],
            vec![snapshot_entry],
            // A folder is a directory, a file is a file.
            vec![entry(FOLDERS_TAG, 0, true, true)],
            vec![entry(FILES_TAG, 0, false, true)],
            // A destination the guest keeps.
            vec![hidden],
        ] {
            assert!(group(&slots).is_err(), "{slots:?}");
        }
    }

    #[test]
    fn workspace_preserves_installed_content_and_makes_it_owner_writable() {
        let temp = tempfile::tempdir().unwrap();
        let root = File::open(temp.path()).unwrap();
        let m = root.metadata().unwrap();
        let ids = (m.uid(), m.gid());
        workspace_on(&root, ids, &mount_id).unwrap(); // absent from image
        let ws = temp.path().join("workspace");
        let deps = ws.join("vendor");
        fs::create_dir(&deps).unwrap();
        let tool = deps.join("tool");
        fs::write(&tool, b"installed").unwrap();
        fs::set_permissions(&tool, fs::Permissions::from_mode(0o555)).unwrap();
        let data = deps.join("data");
        fs::write(&data, b"data").unwrap();
        fs::set_permissions(&data, fs::Permissions::from_mode(0o444)).unwrap();
        let outside = temp.path().join("source");
        fs::create_dir(&outside).unwrap();
        fs::set_permissions(&outside, fs::Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink(&outside, ws.join("link")).unwrap();
        fs::set_permissions(&deps, fs::Permissions::from_mode(0o555)).unwrap();
        workspace_on(&root, ids, &mount_id).unwrap();
        for (p, mode) in [
            (&ws, 0o700),
            (&deps, 0o700),
            (&tool, 0o700),
            (&data, 0o600),
            (&outside, 0o755),
        ] {
            assert_eq!(fs::metadata(p).unwrap().mode() & 0o7777, mode);
        }
        assert_eq!(fs::read(tool).unwrap(), b"installed");
        fs::write(data, b"changed").unwrap();
        fs::write(deps.join("new"), b"new").unwrap();
    }

    #[test]
    fn refuses_workspace_aliases_and_foreign_mounts_before_changing_them() {
        let temp = tempfile::tempdir().unwrap();
        let root = File::open(temp.path()).unwrap();
        let m = root.metadata().unwrap();
        let ids = (m.uid(), m.gid());
        let ws = temp.path().join("workspace");
        let other = temp.path().join("snapshot");
        fs::create_dir(&other).unwrap();
        std::os::unix::fs::symlink(&other, &ws).unwrap();
        assert!(workspace_on(&root, ids, &mount_id).is_err());
        fs::remove_file(&ws).unwrap();
        fs::create_dir(&ws).unwrap();
        let item = ws.join("item");
        fs::write(&item, b"unchanged").unwrap();
        for foreign in [&ws, &item] {
            fs::set_permissions(foreign, fs::Permissions::from_mode(0o755)).unwrap();
            let ino = fs::metadata(foreign).unwrap().ino();
            assert!(
                workspace_on(&root, ids, &|f| Ok(u64::from(f.metadata()?.ino() == ino))).is_err()
            );
            assert_eq!(fs::metadata(foreign).unwrap().mode() & 0o7777, 0o755);
        }
        fs::hard_link(&item, other.join("item")).unwrap();
        assert!(workspace_on(&root, ids, &mount_id).is_err());
        assert_eq!(fs::metadata(item).unwrap().mode() & 0o7777, 0o755);
    }

    #[test]
    fn validates_existing_leaf_and_parents_without_truncation_or_mounts() {
        let temp = tempfile::tempdir().unwrap();
        let root = File::open(temp.path()).unwrap();
        fs::write(temp.path().join("existing"), b"preserve").unwrap();
        assert!(
            target(&root, "/existing", true)
                .unwrap()
                .metadata()
                .unwrap()
                .is_file()
        );
        assert_eq!(fs::read(temp.path().join("existing")).unwrap(), b"preserve");
        assert!(target(&root, "/existing", false).is_err());
        assert!(
            target(&root, "/new/directory", false)
                .unwrap()
                .metadata()
                .unwrap()
                .is_dir()
        );
        assert!(target(&root, "/new/directory", true).is_err());
        assert!(
            target(&root, "/new/leaf", true)
                .unwrap()
                .metadata()
                .unwrap()
                .is_file()
        );
        std::os::unix::fs::symlink("new", temp.path().join("link")).unwrap();
        assert!(target(&root, "/link", true).is_err());
        assert!(target(&root, "/link/leaf", true).is_err());
    }
}

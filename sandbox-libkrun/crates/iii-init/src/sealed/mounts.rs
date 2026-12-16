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
/// its device, or the entries of the one `folders` (read-only directories)
/// or `files` (files of their own modes) device. Nothing else installs.
#[derive(Debug, PartialEq)]
enum Group {
    Snapshot,
    Entries { read_only: bool },
}
fn group(slots: &[MountSpec]) -> io::Result<Group> {
    let ok = match slots {
        [one] if one.entry.is_none() => one == &MountSpec::source_snapshot(),
        _ => slots.iter().all(|s| {
            s.entry.is_some()
                && allowed(s)
                && match s.tag.as_str() {
                    FOLDERS_TAG => !s.file && s.read_only,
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
        // The superblock is read-only iff every entry is.
        Some(_) => Group::Entries {
            read_only: slots.iter().all(|s| s.read_only),
        },
    })
}

/// Every slot of a validated plan (the gate keeps each tag's slots adjacent,
/// its entries from 0). Each device is mounted once.
pub(super) fn install_all(slots: &[MountSpec]) -> io::Result<()> {
    for slots in slots.chunk_by(|a, b| a.tag == b.tag) {
        match group(slots)? {
            Group::Snapshot => install_device(&slots[0])?,
            Group::Entries { read_only } => install_entries(slots, read_only)?,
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

/// Mount the device once on a private stage, bind each entry onto its
/// destination in its own mode and verify the bind's identity, then
/// unmount the stage. A private parent remains inaccessible even when the
/// mounted synthetic root has mode 0555. Both staging names disappear
/// before Installed.
fn install_entries(slots: &[MountSpec], read_only: bool) -> io::Result<()> {
    let tag = slots[0].tag.as_str();
    let parent = Path::new("/run").join(format!("iii-slot-{}", uuid::Uuid::new_v4()));
    DirBuilder::new().mode(0o700).create(&parent)?;
    let stage = parent.join("share");
    fs::create_dir(&stage)?;
    let base = MsFlags::MS_NODEV | MsFlags::MS_NOSUID | MsFlags::MS_NOEXEC;
    let device = if read_only {
        base | MsFlags::MS_RDONLY
    } else {
        base
    };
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
        let folder = |i| entry(FOLDERS_TAG, i, false, true);
        let file = |i, read_only| entry(FILES_TAG, i, true, read_only);
        assert_eq!(
            group(&[MountSpec::source_snapshot()]).unwrap(),
            Group::Snapshot
        );
        let ro = Group::Entries { read_only: true };
        assert_eq!(group(&[folder(0), folder(1)]).unwrap(), ro);
        assert_eq!(group(&[file(0, true), file(1, true)]).unwrap(), ro);
        // One writable file makes the files device writable; its read-only
        // entries are read-only binds.
        assert_eq!(
            group(&[file(0, true), file(1, false)]).unwrap(),
            Group::Entries { read_only: false }
        );
        let mut device = folder(0);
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
            // A folder is a read-only directory, a file is a file.
            vec![folder(0), entry(FOLDERS_TAG, 1, false, false)],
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

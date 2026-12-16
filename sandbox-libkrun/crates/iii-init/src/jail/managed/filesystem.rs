//! No host file or folder descriptor becomes a guest mount. Each slot must
//! be an entry of a private stage this launcher mounted for its own FUSE
//! device: a folder of the folders stage, or an exact file of the files
//! stage, in the file's mode.
use super::{Args, View, step, unsupported, view};
use crate::jail::sys;
use iii_supervisor::sealed_gate::{FILES_TAG, FOLDERS_TAG, MountSpec};
use std::os::fd::AsRawFd;
use std::os::fd::RawFd;
use std::{
    ffi::CString,
    fs, io,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

const SAFE: libc::c_ulong = libc::MS_NODEV | libc::MS_NOSUID;
pub(super) fn descriptor(fd: RawFd) -> String {
    format!("/proc/self/fd/{fd}")
}

pub(super) fn mount(
    src: &str,
    dst: &Path,
    ty: Option<&str>,
    flags: libc::c_ulong,
    data: Option<&str>,
) -> io::Result<()> {
    step(sys::mount(
        src,
        dst.to_str()
            .ok_or_else(|| unsupported("non-UTF8 mount target"))?,
        ty,
        flags,
        data,
    ))
}
fn attach(src: &str, dst: &Path, flags: libc::c_ulong) -> io::Result<()> {
    mount(src, dst, None, libc::MS_BIND, None)?;
    let held = view::at("bind attributes", statvfs(dst))?;
    view::at(
        "bind remount",
        mount("none", dst, None, remount(flags, held), None),
    )
}

fn statvfs(p: &Path) -> io::Result<libc::c_ulong> {
    let p = CString::new(p.as_os_str().as_bytes())?;
    let mut s = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: a valid path and a pointer to one statvfs.
    if unsafe { libc::statvfs(p.as_ptr(), s.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: statvfs succeeded and filled it.
    Ok(unsafe { s.assume_init() }.f_flag)
}
/// In a user namespace the kernel locks noexec on a mount copied from the
/// host: a remount that clears it fails with EPERM. Keep it. With no atime
/// flag, a remount keeps the bind's (also locked) atime mode.
fn remount(flags: libc::c_ulong, held: libc::c_ulong) -> libc::c_ulong {
    let noexec = if held & libc::ST_NOEXEC != 0 {
        libc::MS_NOEXEC
    } else {
        0
    };
    libc::MS_BIND | libc::MS_REMOUNT | flags | noexec
}

// No workload runs yet. Every ancestor is a real directory in the private
// overlay. Do not follow even the image's own symlinks while the host root exists.
fn target(root: &Path, name: &str, file: bool) -> io::Result<PathBuf> {
    let mut at = root.to_owned();
    let mut parts = name.strip_prefix('/').unwrap_or("").split('/').peekable();
    while let Some(part) = parts.next() {
        if part.is_empty() || matches!(part, "." | "..") || part.contains('\0') {
            return Err(unsupported("noncanonical jail mount target"));
        }
        at.push(part);
        let is_file = file && parts.peek().is_none();
        match fs::symlink_metadata(&at) {
            Ok(m) if (is_file && m.is_file()) || (!is_file && m.is_dir()) => (),
            Ok(_) => {
                return Err(unsupported(
                    "jail mount target is a link or has the wrong type",
                ));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if is_file {
                    fs::File::create_new(&at)?;
                } else {
                    fs::create_dir(&at)?;
                }
            }
            Err(e) => return Err(e),
        }
    }
    Ok(at)
}

/// The gate's slots must be exactly the view's entries, in the gate's order:
/// folders `0..K` (tag `folders`, read-only directories), then files
/// `0..N` (tag `files`, each in its stage mode), and a stage root for each
/// kind that has entries.
fn check_slots(view: &View, specs: &[MountSpec], roots: &view::Roots) -> io::Result<()> {
    let folders = (0..view.folders).map(|j| (FOLDERS_TAG, j, false, true));
    let files = view
        .files
        .iter()
        .enumerate()
        .map(|(i, &ro)| (FILES_TAG, i, true, ro));
    let expected: Vec<_> = folders.chain(files).collect();
    let ok = specs.len() == expected.len()
        && specs.iter().zip(&expected).all(|(s, &(tag, i, file, ro))| {
            s.tag == tag
                && s.entry.and_then(|e| usize::try_from(e).ok()) == Some(i)
                && s.file == file
                && s.read_only == ro
        })
        && roots.folders.is_some() == (view.folders > 0)
        && roots.files.is_some() == !view.files.is_empty();
    if !ok {
        return Err(unsupported(
            "jail slots do not match the launcher's private stages",
        ));
    }
    Ok(())
}

pub fn build(args: &Args, specs: &[MountSpec], roots: &view::Roots) -> io::Result<()> {
    check_slots(&args.view, specs, roots)?;
    mount(
        "none",
        Path::new("/"),
        None,
        libc::MS_REC | libc::MS_PRIVATE,
        None,
    )?;
    let state = Path::new(&descriptor(args.scratch)).join("jail-root");
    fs::create_dir(&state)?;
    let size = format!("size={}m,mode=0755", args.mib);
    mount("tmpfs", &state, Some("tmpfs"), SAFE, Some(&size))?;
    for sub in ["lower", "upper", "work", "root"] {
        fs::create_dir(state.join(sub))?;
    }
    attach(
        &descriptor(args.lower),
        &state.join("lower"),
        SAFE | libc::MS_RDONLY,
    )?;
    let root = state.join("root");
    // The interpolated prefix consists solely of /proc/self/fd/<integer>/jail-root.
    let st = state.display();
    let options = format!(
        "lowerdir={st}/lower,upperdir={st}/upper,workdir={st}/work,userxattr,redirect_dir=nofollow,metacopy=off,index=off"
    );
    mount("overlay", &root, Some("overlay"), SAFE, Some(&options))?;
    for (path, mode) in [
        ("/tmp", "1777"),
        ("/run", "0755"),
        ("/dev", "0755"),
        ("/sys", "0555"),
    ] {
        let dst = target(&root, path, false)?;
        mount(
            "tmpfs",
            &dst,
            Some("tmpfs"),
            SAFE,
            Some(&format!("size={}m,mode={mode}", args.mib)),
        )?;
    }
    // Only these individual devices, not the host's /dev or a tty.
    for node in ["null", "zero", "random", "urandom"] {
        let src = format!("/dev/{node}");
        mount(&src, &target(&root, &src, true)?, None, libc::MS_BIND, None)?;
    }
    fs::create_dir(root.join("dev/shm"))?;
    mount(
        "tmpfs",
        &root.join("dev/shm"),
        Some("tmpfs"),
        SAFE | libc::MS_NOEXEC,
        Some(&format!("mode=1777,size={}m", args.mib)),
    )?;
    std::os::unix::fs::symlink("/proc/self/fd", root.join("dev/fd"))?;
    mount(
        "proc",
        &target(&root, "/proc", false)?,
        Some("proc"),
        SAFE | libc::MS_NOEXEC | libc::MS_RDONLY,
        Some("subset=pid"),
    )?;
    // The only mapped uid/gid is the non-root service account (0:0 inside).
    // Prepare the overlay before attaching even the data-only source snapshot.
    crate::sealed::prepare_workspace(&root, 0)?;
    if let Some(fd) = args.workspace {
        attach(
            &descriptor(fd),
            &target(&root, "/mnt/host-src", false)?,
            SAFE | libc::MS_NOEXEC | libc::MS_RDONLY,
        )?;
    }
    // As the VM guest: each entry bound onto its target in the slot's mode
    // (`check_slots`: the spec's is the stage's), and its identity verified.
    for spec in specs {
        let index = spec
            .entry
            .ok_or_else(|| unsupported("slot without entry"))?;
        let stage = if spec.file {
            &roots.files
        } else {
            &roots.folders
        };
        let stage = stage
            .as_ref()
            .ok_or_else(|| unsupported("slot without stage"))?;
        let entry = view::entry(stage, index, spec.file)?;
        let dst = target(&root, &spec.guest_path, spec.file)?;
        attach(
            &descriptor(entry.as_raw_fd()),
            &dst,
            view::flags(spec.read_only),
        )?;
        if spec.file {
            view::verify_leaf_bind(&entry, &dst, spec.read_only)?;
        } else {
            view::verify_bind(&entry, &dst)?;
        }
    }
    // pivot_root(".", ".") stacks the old root at the CWD; detach precisely
    // that mount. No old-root directory needs to be created in an image.
    std::env::set_current_dir(&root)?;
    if unsafe { libc::syscall(libc::SYS_pivot_root, c".".as_ptr(), c".".as_ptr()) } != 0
        || unsafe { libc::umount2(c".".as_ptr(), libc::MNT_DETACH) } != 0
    {
        return Err(io::Error::last_os_error());
    }
    std::env::set_current_dir("/")?;
    // A link in the image must not redirect a trusted write into a grant.
    // Create new files in the private upper (never truncate a grant inode).
    for (name, value) in [
        ("resolv.conf", format!("nameserver {}\n", args.net.gateway)),
        ("hosts", format!("{} localhost\n", args.net.gateway)),
    ] {
        let etc = target(Path::new("/"), "/etc", false)?;
        let dst = etc.join(name);
        match fs::remove_file(&dst) {
            Ok(()) => (),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
        use std::io::Write;
        fs::File::create_new(dst)?.write_all(value.as_bytes())?;
    }
    // New workspace, HOME and temporary files have the same default privacy
    // as in the VM, independent of the launching service's umask.
    unsafe { libc::umask(0o077) };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn entry(tag: &str, i: u32, file: bool, read_only: bool) -> MountSpec {
        MountSpec {
            tag: tag.into(),
            guest_path: format!("/data/{tag}/{i}"),
            file,
            read_only,
            entry: Some(i),
        }
    }
    fn roots(folders: bool, files: bool) -> view::Roots {
        let dir = || Some(fs::File::open("/").unwrap());
        view::Roots {
            folders: folders.then(dir).flatten(),
            files: files.then(dir).flatten(),
        }
    }
    #[test]
    fn every_slot_must_be_its_stages_entry_in_the_gate_order_and_mode() {
        let view = |folders, files: &[bool]| View {
            folders,
            files: files.to_vec(),
        };
        let folder = |j| entry(FOLDERS_TAG, j, false, true);
        let file = |i, ro| entry(FILES_TAG, i, true, ro);
        let mixed = [folder(0), folder(1), file(0, true), file(1, false)];
        let both = roots(true, true);
        check_slots(&view(2, &[true, false]), &mixed, &both).unwrap();
        check_slots(&view(0, &[]), &[], &roots(false, false)).unwrap();
        check_slots(&view(2, &[]), &mixed[..2], &roots(true, false)).unwrap();
        check_slots(&view(0, &[true, false]), &mixed[2..], &roots(false, true)).unwrap();
        let lane: Vec<bool> = (0..1024).map(|i| i % 64 != 0).collect();
        let specs: Vec<_> = (0..1024u32).map(|i| file(i, lane[i as usize])).collect();
        check_slots(&view(0, &lane), &specs, &roots(false, true)).unwrap();
        let mut snapshot = MountSpec::source_snapshot();
        snapshot.entry = Some(0);
        let mut old = file(0, true);
        old.tag = "grant0".into();
        let mut no_entry = file(0, true);
        no_entry.entry = None;
        for (v, specs, stages) in [
            // A slot with no stage of its own, or a stage with no slot.
            (view(0, &[]), vec![file(0, true)], roots(false, false)),
            (view(0, &[true]), vec![], roots(false, true)),
            (view(1, &[]), vec![folder(0)], roots(false, false)),
            (view(0, &[true]), vec![file(0, true)], roots(true, true)),
            // Files before folders, entries out of order or missing.
            (
                view(1, &[true]),
                vec![file(0, true), folder(0)],
                roots(true, true),
            ),
            (
                view(0, &[true, true]),
                vec![file(1, true), file(0, true)],
                roots(false, true),
            ),
            (
                view(0, &[true, true]),
                vec![file(0, true)],
                roots(false, true),
            ),
            // A read-write spec on a read-only entry, and the reverse.
            (view(0, &[true]), vec![file(0, false)], roots(false, true)),
            (view(0, &[false]), vec![file(0, true)], roots(false, true)),
            // A writable folder, a folder as a file, a file as a folder.
            (
                view(1, &[]),
                vec![entry(FOLDERS_TAG, 0, false, false)],
                roots(true, false),
            ),
            (
                view(1, &[]),
                vec![entry(FOLDERS_TAG, 0, true, true)],
                roots(true, false),
            ),
            (
                view(0, &[true]),
                vec![entry(FILES_TAG, 0, false, true)],
                roots(false, true),
            ),
            // Old tags, device mounts, the snapshot.
            (view(0, &[true]), vec![old], roots(false, true)),
            (view(0, &[true]), vec![no_entry], roots(false, true)),
            (view(1, &[]), vec![snapshot], roots(true, false)),
        ] {
            assert!(check_slots(&v, &specs, &stages).is_err(), "{v:?} {specs:?}");
        }
    }
    #[test]
    fn a_bind_remount_keeps_a_locked_host_noexec() {
        let base = libc::MS_BIND | libc::MS_REMOUNT;
        let atime =
            libc::MS_NOATIME | libc::MS_NODIRATIME | libc::MS_RELATIME | libc::MS_STRICTATIME;
        for flags in [
            SAFE | libc::MS_RDONLY,
            SAFE | libc::MS_NOEXEC | libc::MS_RDONLY,
            view::FLAGS,
            view::flags(false),
        ] {
            for held in [0, libc::ST_NOSUID | libc::ST_NODEV, libc::ST_NOATIME] {
                // Never weaker than asked; atime stays the bind's own.
                assert_eq!(remount(flags, held), base | flags);
                assert_eq!(remount(flags, held) & atime, 0);
                assert_eq!(
                    remount(flags, held | libc::ST_NOEXEC),
                    base | flags | libc::MS_NOEXEC
                );
            }
        }
        // The raw call agrees with nix on a real mount.
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let st = nix::sys::statvfs::statvfs(dir).unwrap();
        assert_eq!(
            statvfs(dir).unwrap() & libc::ST_NOEXEC != 0,
            st.flags().contains(nix::sys::statvfs::FsFlags::ST_NOEXEC)
        );
    }
    #[test]
    fn target_only_descends_through_directories() {
        let dir = tempfile::tempdir().unwrap();
        let path = target(dir.path(), "/data/entry", true).unwrap();
        assert!(path.is_file());
        std::os::unix::fs::symlink("data", dir.path().join("alias")).unwrap();
        for path in [
            "/alias/entry",
            "/data//entry",
            "/data/../entry",
            "/data/entry/nested",
        ] {
            assert!(target(dir.path(), path, true).is_err());
        }
    }
}

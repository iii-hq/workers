//! No host file or folder descriptor becomes a guest mount. Each slot must
//! come from a private stage this launcher mounted for its own FUSE device:
//! the one folder view, or one stage per exact file, in the file's mode.
use super::{Args, View, frame, step, unsupported, view};
use crate::jail::sys;
use iii_supervisor::sealed_gate::MountSpec;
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

/// The gate's slots must be exactly the stages: none, the one read-only
/// folder, or N files tagged `grant0`..`grantN-1` in order, each with its
/// stage's mode.
fn check_slots(view: View, specs: &[MountSpec], stages: usize) -> io::Result<()> {
    let ok = match view {
        View::None => specs.is_empty() && stages == 0,
        View::Filtered => {
            stages == 1
                && matches!(specs, [s] if !s.file && s.read_only && s.tag == frame::FILTERED)
        }
        View::Files { count, .. } => {
            stages == count
                && specs.len() == count
                && specs.iter().enumerate().all(|(i, s)| {
                    s.file && s.read_only == view.read_only(i) && s.tag == format!("grant{i}")
                })
        }
    };
    if !ok {
        return Err(unsupported(
            "jail slots do not match the launcher's private stages",
        ));
    }
    Ok(())
}

pub fn build(args: &Args, specs: &[MountSpec], stages: &[fs::File]) -> io::Result<()> {
    check_slots(args.view, specs, stages.len())?;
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
    match args.view {
        View::Filtered => {
            let dst = target(&root, &specs[0].guest_path, false)?;
            attach(&descriptor(stages[0].as_raw_fd()), &dst, view::FLAGS)?;
            view::verify_bind(&stages[0], &dst)?;
        }
        // As the VM guest: the stage's one leaf, bound onto the file target
        // in the slot's mode (`check_slots`: the spec's is the stage's).
        View::Files { .. } => {
            for (spec, stage) in specs.iter().zip(stages) {
                let leaf = view::leaf(stage)?;
                let dst = target(&root, &spec.guest_path, true)?;
                attach(
                    &descriptor(leaf.as_raw_fd()),
                    &dst,
                    view::flags(spec.read_only),
                )?;
                view::verify_leaf_bind(&leaf, &dst, spec.read_only)?;
            }
        }
        View::None => (),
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
    fn slot(tag: &str, file: bool, read_only: bool) -> MountSpec {
        MountSpec {
            tag: tag.into(),
            guest_path: format!("/data/{tag}"),
            file,
            read_only,
            entry: None,
        }
    }
    #[test]
    fn every_slot_must_be_one_of_the_launchers_stages_in_its_mode() {
        let ro = |count| View::Files { count, writable: 0 };
        let files = [slot("grant0", true, true), slot("grant1", true, true)];
        check_slots(ro(2), &files, 2).unwrap();
        // Slot 1 read-write: the spec and the stage agree.
        let mixed = [slot("grant0", true, true), slot("grant1", true, false)];
        let rw1 = View::Files {
            count: 2,
            writable: 0b10,
        };
        check_slots(rw1, &mixed, 2).unwrap();
        check_slots(View::None, &[], 0).unwrap();
        let folder = [slot(frame::FILTERED, false, true)];
        check_slots(View::Filtered, &folder, 1).unwrap();
        for (view, specs, stages) in [
            // A slot with no stage of its own: no host file is mounted.
            (View::None, &files[..1], 0),
            (ro(2), &files[..1], 2),
            (ro(2), &files[..], 1),
            (ro(1), &files[..], 1),
            // A read-write spec on a read-only stage, and the reverse.
            (ro(1), &[slot("grant0", true, false)][..], 1),
            (ro(2), &mixed[..], 2),
            (rw1, &files[..], 2),
            (
                View::Files {
                    count: 2,
                    writable: 0b01,
                },
                &mixed[..],
                2,
            ),
            (ro(1), &[slot("grant0", false, true)][..], 1),
            (ro(1), &[slot("grant1", true, true)][..], 1),
            (ro(2), &[files[1].clone(), files[0].clone()][..], 2),
            (ro(1), &folder[..], 1),
            (View::Filtered, &files[..1], 1),
            (View::Filtered, &folder[..], 0),
        ] {
            assert!(
                check_slots(view, specs, stages).is_err(),
                "{view:?} {specs:?}"
            );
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

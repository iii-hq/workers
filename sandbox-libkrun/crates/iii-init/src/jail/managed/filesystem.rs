//! No host file or folder descriptor becomes a guest mount. Each slot must
//! come from a private stage this launcher mounted for its own FUSE device:
//! the one folder view, or one read-only stage per exact file.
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
    let held = view::at("bind attributes", held(dst))?;
    view::at(
        "bind remount",
        mount(
            "none",
            dst,
            None,
            libc::MS_BIND | libc::MS_REMOUNT | flags | held,
            None,
        ),
    )
}

/// A bind of a host mount keeps its flags. In a user namespace the kernel
/// locks the noexec and atime flags of a mount copied from the host: a
/// remount that would change them fails with EPERM. Keep them as they are.
fn held(p: &Path) -> io::Result<libc::c_ulong> {
    let p = CString::new(p.as_os_str().as_bytes())?;
    let mut s = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: a valid path and a pointer to one statvfs.
    if unsafe { libc::statvfs(p.as_ptr(), s.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: statvfs succeeded and filled it.
    Ok(kept(unsafe { s.assume_init() }.f_flag))
}
/// The kernel's value; libc has no `ST_RELATIME` for musl.
const ST_RELATIME: libc::c_ulong = 0x1000;
fn kept(st: libc::c_ulong) -> libc::c_ulong {
    let mut ms = 0;
    for (s, m) in [
        (libc::ST_NOEXEC, libc::MS_NOEXEC),
        (libc::ST_NOATIME, libc::MS_NOATIME),
        (libc::ST_NODIRATIME, libc::MS_NODIRATIME),
    ] {
        if st & s != 0 {
            ms |= m;
        }
    }
    // With no atime flag, a remount means relatime.
    if st & (libc::ST_NOATIME | ST_RELATIME) == 0 {
        ms |= libc::MS_STRICTATIME;
    }
    ms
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
/// folder, or N read-only files tagged `grant0`..`grantN-1` in order.
fn check_slots(view: View, specs: &[MountSpec], stages: usize) -> io::Result<()> {
    let ok = match view {
        View::None => specs.is_empty() && stages == 0,
        View::Filtered => {
            stages == 1
                && matches!(specs, [s] if !s.file && s.read_only && s.tag == frame::FILTERED)
        }
        View::Files(n) => {
            stages == n
                && specs.len() == n
                && specs
                    .iter()
                    .enumerate()
                    .all(|(i, s)| s.file && s.read_only && s.tag == format!("grant{i}"))
        }
    };
    if !ok {
        return Err(unsupported(
            "jail slots do not match the launcher's private read-only stages",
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
        // As the VM guest: the stage's one leaf, bound onto the file target.
        View::Files(_) => {
            for (spec, stage) in specs.iter().zip(stages) {
                let leaf = view::leaf(stage)?;
                let dst = target(&root, &spec.guest_path, true)?;
                attach(&descriptor(leaf.as_raw_fd()), &dst, view::FLAGS)?;
                view::verify_leaf_bind(&leaf, &dst)?;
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
        }
    }
    #[test]
    fn every_slot_must_be_one_of_the_launchers_read_only_stages() {
        let files = [slot("grant0", true, true), slot("grant1", true, true)];
        check_slots(View::Files(2), &files, 2).unwrap();
        check_slots(View::None, &[], 0).unwrap();
        let folder = [slot(frame::FILTERED, false, true)];
        check_slots(View::Filtered, &folder, 1).unwrap();
        for (view, specs, stages) in [
            // A slot with no stage of its own: no host file is mounted.
            (View::None, &files[..1], 0),
            (View::Files(2), &files[..1], 2),
            (View::Files(2), &files[..], 1),
            (View::Files(1), &files[..], 1),
            (View::Files(1), &[slot("grant0", true, false)][..], 1),
            (View::Files(1), &[slot("grant0", false, true)][..], 1),
            (View::Files(1), &[slot("grant1", true, true)][..], 1),
            (View::Files(2), &[files[1].clone(), files[0].clone()][..], 2),
            (View::Files(1), &folder[..], 1),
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
    fn a_bind_remount_keeps_the_locked_host_flags() {
        let relatime = ST_RELATIME | libc::ST_NOSUID;
        assert_eq!(kept(relatime), 0);
        assert_eq!(kept(relatime | libc::ST_NOEXEC), libc::MS_NOEXEC);
        assert_eq!(kept(libc::ST_NOATIME), libc::MS_NOATIME);
        assert_eq!(kept(relatime | libc::ST_NODIRATIME), libc::MS_NODIRATIME);
        assert_eq!(kept(0), libc::MS_STRICTATIME);
        // A real mount: its own atime mode comes back unchanged.
        let here = held(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
        assert_eq!(
            here & !(libc::MS_NOEXEC
                | libc::MS_NOATIME
                | libc::MS_NODIRATIME
                | libc::MS_STRICTATIME),
            0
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

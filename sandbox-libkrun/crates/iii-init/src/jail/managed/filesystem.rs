//! File slots never accept a host directory. The one directory slot must come
//! from the private stage constructed by this launcher for its filtered device.
use super::{Args, frame, step, unsupported, view};
use crate::jail::sys;
use iii_supervisor::sealed_gate::MountSpec;
use std::os::fd::AsRawFd;
use std::os::fd::RawFd;
use std::{
    fs, io,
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
    mount(
        "none",
        dst,
        None,
        libc::MS_BIND | libc::MS_REMOUNT | flags,
        None,
    )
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

pub fn build(args: &Args, specs: &[MountSpec], view: Option<&fs::File>) -> io::Result<()> {
    if view.is_some()
        && (!args.filtered
            || !args.grants.is_empty()
            || !matches!(specs, [s] if !s.file && s.read_only && s.tag == frame::FILTERED))
    {
        return Err(unsupported(
            "filtered jail requires exactly one read-only directory slot",
        ));
    }
    if view.is_none() && (args.filtered || specs.len() != args.grants.len()) {
        return Err(unsupported("pinned jail mount count mismatch"));
    }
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
    if let Some(source) = view {
        let dst = target(&root, &specs[0].guest_path, false)?;
        attach(&descriptor(source.as_raw_fd()), &dst, view::FLAGS)?;
        view::verify_bind(source, &dst)?;
    }
    for (i, (spec, fd)) in specs.iter().zip(&args.grants).enumerate() {
        if !spec.file
            || spec.tag != format!("grant{i}")
            || !fs::metadata(descriptor(*fd))?.is_file()
        {
            return Err(unsupported(
                "managed jail accepts only indexed pinned regular file grants",
            ));
        }
        let dst = target(&root, &spec.guest_path, true)?;
        attach(
            &descriptor(*fd),
            &dst,
            SAFE | libc::MS_NOEXEC | if spec.read_only { libc::MS_RDONLY } else { 0 },
        )?;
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

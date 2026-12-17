//! The root of a jail, built as `crate::root_pivot` and `crate::mount` build
//! a sandbox VM's: the image as the read-only lower of an overlay, a
//! writable upper that dies with the sandbox, fresh tmpfs on `/tmp`, `/run`
//! and `/dev/shm`, and a `/proc` of the jail's processes only.
//!
//! ```text
//! <state>/upper/root ─┐
//! <rootfs> (lower) ───┴─ overlay ─> <state>/root ── pivot_root ──> /
//! ```

use std::path::Path;

use super::sys::{Res, check, cstr, fail, mkdir_p, mount, write_file};

const NOSUID: libc::c_ulong = libc::MS_NOSUID;
const NODEV: libc::c_ulong = libc::MS_NODEV;
const NOEXEC: libc::c_ulong = libc::MS_NOEXEC;

/// A host folder a build jail sees at `guest` (`iii-jail build`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bind {
    pub host: String,
    pub guest: String,
    pub read_only: bool,
}

/// Mount the root of the jail under `state` and pivot into it. `tmpfs_mb`
/// caps each tmpfs, as the VM's RAM caps its own.
pub fn build(rootfs: &Path, state: &Path, tmpfs_mb: u32) -> Res<()> {
    build_with(rootfs, state, tmpfs_mb, &[])
}

/// [`build`], with `binds` mounted in the root before the pivot.
pub fn build_with(rootfs: &Path, state: &Path, tmpfs_mb: u32, binds: &[Bind]) -> Res<()> {
    let state = state
        .to_str()
        .ok_or_else(|| fail("--state", std::io::Error::other("not UTF-8")))?;
    let lower = rootfs
        .to_str()
        .ok_or_else(|| fail("--rootfs", std::io::Error::other("not UTF-8")))?;
    mount("none", "/", None, libc::MS_REC | libc::MS_PRIVATE, None)?;

    let (upper, work, root) = (
        format!("{state}/upper"),
        format!("{state}/work"),
        format!("{state}/root"),
    );
    for dir in [&upper, &work, &root] {
        mkdir_p(dir)?;
    }
    if lower.contains([',', ':']) || state.contains([',', ':']) {
        return Err(fail(
            "overlay options",
            std::io::Error::other("a path with ',' or ':'"),
        ));
    }
    let data = format!("lowerdir={lower},upperdir={upper},workdir={work},userxattr");
    mount("overlay", &root, Some("overlay"), 0, Some(&data))?;

    let size = format!("size={tmpfs_mb}m");
    tmpfs(&root, "/tmp", NOSUID | NODEV, &format!("mode=1777,{size}"))?;
    tmpfs(&root, "/run", NOSUID | NODEV, &format!("mode=755,{size}"))?;
    devices(&root, &size)?;
    let proc = target(&root, "/proc")?;
    mount("proc", &proc, Some("proc"), NOSUID | NODEV | NOEXEC, None)?;
    // The VM mounts sysfs; a jail sees it read-only, if the kernel allows.
    if let Ok(sys) = target(&root, "/sys") {
        let _ = mount(
            "sysfs",
            &sys,
            Some("sysfs"),
            NOSUID | NODEV | NOEXEC | libc::MS_RDONLY,
            None,
        );
    }

    for b in binds {
        bind(&root, b)?;
    }

    let old = target(&root, "/.old")?;
    let (root_c, old_c) = (cstr(&root)?, cstr(&old)?);
    // SAFETY: two valid C strings.
    let ret = unsafe { libc::syscall(libc::SYS_pivot_root, root_c.as_ptr(), old_c.as_ptr()) };
    check(ret as libc::c_int, "pivot_root")?;
    let slash = cstr("/")?;
    // SAFETY: valid C string.
    check(unsafe { libc::chdir(slash.as_ptr()) }, "chdir /")?;
    let old_in = cstr("/.old")?;
    // SAFETY: valid C string.
    check(
        unsafe { libc::umount2(old_in.as_ptr(), libc::MNT_DETACH) },
        "detach the old root",
    )?;
    let _ = std::fs::remove_dir("/.old");
    Ok(())
}

/// The two files `crate::network` writes in a VM, written after the pivot so
/// a link in the image resolves inside the jail.
pub fn name_files(gateway: Option<std::net::Ipv4Addr>) -> Res<()> {
    let _ = std::fs::create_dir_all("/etc");
    // iii-init's fallback when the VM has no network.
    let nameserver = gateway.map_or("10.0.2.2".to_string(), |gw| gw.to_string());
    write_file("/etc/resolv.conf", &format!("nameserver {nameserver}\n"))?;
    if let Some(gw) = gateway {
        write_file("/etc/hosts", &format!("{gw}\tlocalhost\n"))?;
    }
    Ok(())
}

/// `root` + `path` as a real folder to mount on: a link or a file the image
/// has there is replaced (in the upper only), so no mount follows a link out
/// of the root.
fn target(root: &str, path: &str) -> Res<String> {
    let full = format!("{root}{path}");
    match std::fs::symlink_metadata(&full) {
        Ok(meta) if meta.is_dir() => return Ok(full),
        Ok(_) => std::fs::remove_file(&full).map_err(|e| fail(format!("remove {full}"), e))?,
        Err(_) => {}
    }
    std::fs::create_dir(&full).map_err(|e| fail(format!("mkdir {full}"), e))?;
    Ok(full)
}

/// Bind `b.host` at `b.guest` in `root`, `nosuid,nodev`, and `ro` when asked.
/// A remount keeps a `noexec` the kernel locked on the host's mount.
fn bind(root: &str, b: &Bind) -> Res<()> {
    let at = bind_target(root, &b.guest)?;
    mount(&b.host, &at, None, libc::MS_BIND, None)?;
    let held = statvfs_flags(&at)?;
    let mut flags = libc::MS_BIND | libc::MS_REMOUNT | NOSUID | NODEV;
    if b.read_only {
        flags |= libc::MS_RDONLY;
    }
    if held & libc::ST_NOEXEC != 0 {
        flags |= NOEXEC;
    }
    mount("none", &at, None, flags, None)
}

/// `root` + `guest` as a real folder: each missing part is made, and a part
/// that is a link or not a folder stops the build. No command runs yet, but
/// the host's root is still `/`: no link of the image may be followed here.
fn bind_target(root: &str, guest: &str) -> Res<String> {
    let mut at = root.to_string();
    for part in guest.strip_prefix('/').unwrap_or(guest).split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Err(fail(
                format!("bind target {guest}"),
                std::io::Error::other("not a plain absolute path"),
            ));
        }
        at.push('/');
        at.push_str(part);
        match std::fs::symlink_metadata(&at) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {
                return Err(fail(
                    format!("bind target {guest}"),
                    std::io::Error::other(format!(
                        "the image has a link or a file at {}",
                        &at[root.len()..]
                    )),
                ));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir(&at).map_err(|e| fail(format!("mkdir {at}"), e))?;
            }
            Err(e) => return Err(fail(format!("stat {at}"), e)),
        }
    }
    Ok(at)
}

fn statvfs_flags(path: &str) -> Res<libc::c_ulong> {
    let c = cstr(path)?;
    let mut s = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: a valid path and a pointer to one statvfs.
    check(
        unsafe { libc::statvfs(c.as_ptr(), s.as_mut_ptr()) },
        format!("statvfs {path}"),
    )?;
    // SAFETY: statvfs succeeded and filled it.
    Ok(unsafe { s.assume_init() }.f_flag)
}

fn tmpfs(root: &str, path: &str, flags: libc::c_ulong, data: &str) -> Res<()> {
    let at = target(root, path)?;
    mount("tmpfs", &at, Some("tmpfs"), flags, Some(data))
}

/// A tmpfs `/dev` with the host's harmless nodes bound in, `/dev/pts`,
/// `/dev/shm`, and the usual links; then read-only.
fn devices(root: &str, size: &str) -> Res<()> {
    let dev = target(root, "/dev")?;
    mount("tmpfs", &dev, Some("tmpfs"), NOSUID, Some("mode=755"))?;
    for node in ["null", "zero", "full", "random", "urandom", "tty"] {
        let at = format!("{dev}/{node}");
        write_file(&at, "")?;
        mount(&format!("/dev/{node}"), &at, None, libc::MS_BIND, None)?;
    }
    for (link, to) in [
        ("fd", "/proc/self/fd"),
        ("stdin", "/proc/self/fd/0"),
        ("stdout", "/proc/self/fd/1"),
        ("stderr", "/proc/self/fd/2"),
        ("ptmx", "pts/ptmx"),
    ] {
        std::os::unix::fs::symlink(to, format!("{dev}/{link}"))
            .map_err(|e| fail(format!("link /dev/{link}"), e))?;
    }
    mkdir_p(&format!("{dev}/pts"))?;
    // A new instance: the ptys of the jail only. Without it a tty exec fails.
    mount(
        "devpts",
        &format!("{dev}/pts"),
        Some("devpts"),
        NOSUID | NOEXEC,
        Some("newinstance,ptmxmode=0666,mode=620"),
    )?;
    mkdir_p(&format!("{dev}/shm"))?;
    mount(
        "tmpfs",
        &format!("{dev}/shm"),
        Some("tmpfs"),
        NOSUID | NOEXEC,
        Some(&format!("mode=1777,{size}")),
    )?;
    mount(
        "none",
        &dev,
        None,
        libc::MS_REMOUNT | libc::MS_BIND | libc::MS_RDONLY | NOSUID,
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bind_target_makes_its_missing_folders() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().to_str().unwrap();
        std::fs::create_dir(t.path().join("mnt")).unwrap();
        let at = bind_target(root, "/mnt/host-src").unwrap();
        assert_eq!(at, format!("{root}/mnt/host-src"));
        assert!(t.path().join("mnt/host-src").is_dir());
        // Again: the folder is there and stays.
        assert_eq!(bind_target(root, "/mnt/host-src").unwrap(), at);
        bind_target(root, "/a/b/c").unwrap();
        assert!(t.path().join("a/b/c").is_dir());
    }

    /// The image's own links are never followed: before the pivot, an
    /// absolute link would point into the host.
    #[test]
    fn a_bind_target_through_a_link_or_a_file_is_refused() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().to_str().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), t.path().join("opt")).unwrap();
        let err = bind_target(root, "/opt/iii").unwrap_err().to_string();
        assert!(err.contains("link or a file at /opt"), "{err}");
        assert!(!outside.path().join("iii").exists());
        std::fs::write(t.path().join("file"), "x").unwrap();
        assert!(bind_target(root, "/file/x").is_err());
        for bad in ["/", "/a/../b", "/a//b", "/a/./b"] {
            assert!(bind_target(root, bad).is_err(), "{bad}");
        }
    }
}

// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.
// This software is patent protected. We welcome discussions - reach out at team@iii.dev
// See LICENSE and PATENTS files for details.

//! The jail of a `worker::build` on a host with no KVM: the build VM's
//! script, env and base image, run by `__jail-build`. The code is not a live
//! share: the host copies it into the build's scratch first.
//!
//! ```text
//! <scratch>/src            (private copy) ── ro ─> /mnt/host-src
//! <scratch>/mounts/<n>     (private copy) ── ro ─> a mount's guest_path
//! <scratch>/root/runtime   (script, tar)  ── rw ─> /opt/iii
//! <scratch>/jail           upper, work and root of the overlay
//! ```

use std::collections::HashMap;
use std::ffi::{CStr, CString, OsStr, OsString};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::{
    BUILD_COPIES, BUILD_EXPORT_ENV, BUILD_EXPORT_GUEST, BuildVm, RUN_SCRIPT_CMD, build_project,
    build_script, left_out, npm_lock_script, vm_resources, write_run_script,
};
use crate::cli::source_watcher::{ROOT_IGNORED_DIR_NAMES, compose_state_dirs, is_compose_state};
use crate::wire::WorkerMount;

/// What a private copy leaves out. Compose's state (`.iii` in any case, at
/// any depth, and its folders by identity) is always out.
#[derive(Debug, Default, Clone)]
pub(crate) struct CopyRules {
    /// Names left out at any depth, whatever the entry is.
    pub names: Vec<String>,
    /// Names left out only as a real folder at the root.
    pub root_dirs: Vec<String>,
    /// (device, inode) of the folders left out.
    pub hidden: Vec<(u64, u64)>,
}

impl CopyRules {
    /// The build's copy of a local worker: what `BUILD_COPY` copies into
    /// `/workspace`, so `/mnt/host-src` shows nothing more.
    pub fn build_source(hidden: Vec<(u64, u64)>) -> Self {
        CopyRules {
            names: left_out(BUILD_COPIES).map(str::to_string).collect(),
            root_dirs: ROOT_IGNORED_DIR_NAMES
                .iter()
                .map(|s| s.to_string())
                .collect(),
            hidden,
        }
    }

    /// A bundle, a binary package or a read-only mount: all but Compose's state.
    pub fn whole(hidden: Vec<(u64, u64)>) -> Self {
        CopyRules {
            hidden,
            ..Default::default()
        }
    }

    fn skips(&self, name: &OsStr, root: bool, is_dir: bool, id: (u64, u64)) -> bool {
        is_compose_state(name.as_bytes())
            || (is_dir && self.hidden.contains(&id))
            || self.names.iter().any(|n| n.as_bytes() == name.as_bytes())
            || (root
                && is_dir
                && self
                    .root_dirs
                    .iter()
                    .any(|n| n.as_bytes() == name.as_bytes()))
    }
}

/// Copy the tree at `src` into `dest`, a new folder, as the guest's `tar`
/// would see it through a share. No link is followed: a link stays a link.
/// Set-id bits go, special files and folders of other filesystems (mount
/// points) are left out, hard links stay linked, and mtimes are kept. It
/// stops when `stop` is set, or when the disk of `dest` is almost full (the
/// build's disk guard). Returns the number of entries copied.
pub(crate) fn private_copy(
    src: &Path,
    dest: &Path,
    rules: &CopyRules,
    stop: &AtomicBool,
) -> io::Result<u64> {
    let root = open_path(src, libc::O_DIRECTORY)?;
    let meta = fstat(root.as_raw_fd())?;
    std::fs::create_dir(dest)?;
    let mut copy = Copy {
        rules,
        dev: meta.st_dev,
        links: HashMap::new(),
        entries: 0,
        dest: dest.to_path_buf(),
        stop,
    };
    copy.dir(root.as_raw_fd(), dest, true)?;
    set_dir_meta(dest, &meta)?;
    Ok(copy.entries)
}

struct Copy<'a> {
    rules: &'a CopyRules,
    dev: libc::dev_t,
    /// (device, inode) of files with more than one link, and their copy.
    links: HashMap<(u64, u64), PathBuf>,
    entries: u64,
    /// The copy's root, for the disk check.
    dest: PathBuf,
    stop: &'a AtomicBool,
}

/// Entries between two checks of the disk.
const DISK_CHECK_EVERY: u64 = 256;
/// Bytes of one file between two checks of the stop flag and the disk.
const FILE_CHUNK: u64 = 64 << 20;

impl Copy<'_> {
    /// Stop when asked, or before the copy fills the host disk.
    fn check(&self) -> io::Result<()> {
        self.stopped()?;
        if self.entries.is_multiple_of(DISK_CHECK_EVERY) {
            self.disk()?;
        }
        Ok(())
    }

    fn stopped(&self) -> io::Result<()> {
        if self.stop.load(Ordering::Relaxed) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "the build stopped",
            ));
        }
        Ok(())
    }

    fn disk(&self) -> io::Result<()> {
        match crate::cli::jail_build::disk_low(&self.dest)? {
            Some(reason) => Err(io::Error::other(reason)),
            None => Ok(()),
        }
    }

    /// One file, in chunks: a big file stops on the flag or a full disk too.
    fn file(&self, from: OwnedFd, to: &Path, meta: &libc::stat) -> io::Result<()> {
        use std::io::Read;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut from = std::fs::File::from(from);
        let mut out = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(to)?;
        while io::copy(&mut (&mut from).take(FILE_CHUNK), &mut out)? > 0 {
            self.stopped()?;
            self.disk()?;
        }
        out.set_permissions(std::fs::Permissions::from_mode(plain_mode(meta.st_mode)))?;
        drop(out);
        set_times(to, meta, 0)
    }

    fn dir(&mut self, fd: RawFd, dest: &Path, root: bool) -> io::Result<()> {
        let mut names = list(fd)?;
        names.sort();
        for name in names {
            self.check()?;
            let c = CString::new(name.as_bytes()).map_err(io::Error::other)?;
            let meta = match stat_at(fd, &c) {
                Ok(meta) => meta,
                // Gone since the listing.
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            };
            let kind = meta.st_mode & libc::S_IFMT;
            let id = (meta.st_dev as u64, meta.st_ino as u64);
            let is_dir = kind == libc::S_IFDIR;
            // A folder on another filesystem is a mount point. Files are not
            // checked: an overlayfs without xino gives them their layer's
            // device.
            if self.rules.skips(&name, root, is_dir, id) || (is_dir && meta.st_dev != self.dev) {
                continue;
            }
            let to = dest.join(&name);
            match kind {
                libc::S_IFDIR => {
                    // O_NOFOLLOW: what the name is now, never a link's target.
                    let sub = match open_at(fd, &c, libc::O_DIRECTORY) {
                        Ok(sub) => sub,
                        Err(e) if changed(&e) => continue,
                        Err(e) => return Err(e),
                    };
                    let opened = fstat(sub.as_raw_fd())?;
                    let id = (opened.st_dev as u64, opened.st_ino as u64);
                    if opened.st_dev != self.dev || self.rules.skips(&name, root, true, id) {
                        continue;
                    }
                    std::fs::create_dir(&to)?;
                    self.dir(sub.as_raw_fd(), &to, false)?;
                    set_dir_meta(&to, &opened)?;
                }
                libc::S_IFREG => {
                    // The file the name holds now (an editor may have saved
                    // it again since the stat), never a link's target.
                    let file = match open_at(fd, &c, libc::O_NONBLOCK) {
                        Ok(file) => file,
                        Err(e) if changed(&e) => continue,
                        Err(e) => return Err(e),
                    };
                    let opened = fstat(file.as_raw_fd())?;
                    if opened.st_mode & libc::S_IFMT != libc::S_IFREG {
                        continue;
                    }
                    let id = (opened.st_dev as u64, opened.st_ino as u64);
                    if opened.st_nlink > 1
                        && let Some(first) = self.links.get(&id)
                    {
                        std::fs::hard_link(first, &to)?;
                        self.entries += 1;
                        continue;
                    }
                    self.file(file, &to, &opened)?;
                    if opened.st_nlink > 1 {
                        self.links.insert(id, to);
                    }
                }
                libc::S_IFLNK => {
                    let target = match read_link_at(fd, &c) {
                        Ok(target) => target,
                        Err(e) if changed(&e) => continue,
                        Err(e) => return Err(e),
                    };
                    std::os::unix::fs::symlink(&target, &to)?;
                    set_times(&to, &meta, libc::AT_SYMLINK_NOFOLLOW)?;
                }
                // FIFOs, sockets and devices: no build needs them.
                _ => continue,
            }
            self.entries += 1;
        }
        Ok(())
    }
}

/// The bits a copy keeps: permissions, no set-id or sticky bit.
fn plain_mode(mode: libc::mode_t) -> u32 {
    mode & 0o777
}

/// The name changed since the stat (gone, or now of another kind): an edit
/// during the copy, so the entry is skipped.
fn changed(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::NotFound
        || matches!(
            e.raw_os_error(),
            Some(libc::ELOOP | libc::ENOTDIR | libc::EINVAL)
        )
}

/// A folder's mode and mtime, once its entries are in.
fn set_dir_meta(dir: &Path, meta: &libc::stat) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(
        dir,
        std::fs::Permissions::from_mode(plain_mode(meta.st_mode)),
    )?;
    set_times(dir, meta, 0)
}

fn set_times(path: &Path, meta: &libc::stat, flags: libc::c_int) -> io::Result<()> {
    let c = CString::new(path.as_os_str().as_bytes()).map_err(io::Error::other)?;
    let times = [
        libc::timespec {
            tv_sec: meta.st_atime,
            tv_nsec: meta.st_atime_nsec,
        },
        libc::timespec {
            tv_sec: meta.st_mtime,
            tv_nsec: meta.st_mtime_nsec,
        },
    ];
    // SAFETY: a valid path and two timespecs.
    cvt(unsafe { libc::utimensat(libc::AT_FDCWD, c.as_ptr(), times.as_ptr(), flags) })
}

fn cvt(ret: libc::c_int) -> io::Result<()> {
    if ret < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn open_path(path: &Path, flags: libc::c_int) -> io::Result<OwnedFd> {
    let c = CString::new(path.as_os_str().as_bytes()).map_err(io::Error::other)?;
    open_at(libc::AT_FDCWD, &c, flags)
}

/// `openat`, read-only, that follows no link at `name`.
fn open_at(dir: RawFd, name: &CStr, flags: libc::c_int) -> io::Result<OwnedFd> {
    // SAFETY: a valid C string.
    let fd = unsafe {
        libc::openat(
            dir,
            name.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | flags,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a new fd, owned here.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn fstat(fd: RawFd) -> io::Result<libc::stat> {
    let mut s = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: an open fd and room for one stat.
    cvt(unsafe { libc::fstat(fd, s.as_mut_ptr()) })?;
    // SAFETY: fstat filled it.
    Ok(unsafe { s.assume_init() })
}

fn stat_at(dir: RawFd, name: &CStr) -> io::Result<libc::stat> {
    let mut s = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: a valid C string and room for one stat.
    cvt(unsafe {
        libc::fstatat(
            dir,
            name.as_ptr(),
            s.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    })?;
    // SAFETY: fstatat filled it.
    Ok(unsafe { s.assume_init() })
}

fn read_link_at(dir: RawFd, name: &CStr) -> io::Result<OsString> {
    let mut buf = vec![0u8; libc::PATH_MAX as usize];
    // SAFETY: a valid C string and a buffer of `buf.len()` bytes.
    let n = unsafe { libc::readlinkat(dir, name.as_ptr(), buf.as_mut_ptr().cast(), buf.len()) };
    if n < 0 {
        return Err(io::Error::last_os_error());
    }
    buf.truncate(n as usize);
    Ok(OsString::from_vec(buf))
}

/// The names in the open folder `fd`.
fn list(fd: RawFd) -> io::Result<Vec<OsString>> {
    std::fs::read_dir(format!("/proc/self/fd/{fd}"))?
        .map(|e| e.map(|e| e.file_name()))
        .collect()
}

/// The (device, inode) of each folder of Compose's state under `roots`.
pub(crate) fn hidden_ids(roots: &[PathBuf]) -> Vec<(u64, u64)> {
    roots
        .iter()
        .flat_map(|iii| compose_state_dirs(iii))
        .map(|(_, id)| id)
        .collect()
}

/// Builds the jail of a worker's build: [`super::image_build_command`]'s
/// script, env and base image, with private copies in place of the shares.
/// Nothing is spawned. Also returns the build VM's vCPUs and RAM in MiB,
/// the limits of the jail's cgroup. A writable `worker_mounts` entry is
/// refused (the caller already turned it into S305).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn jail_build_command(
    worker_dir: &Path,
    package: Option<&str>,
    run_override: Option<&str>,
    executable: Option<&str>,
    base_image: Option<&str>,
    scratch: &Path,
    env: HashMap<String, String>,
    worker_mounts: &[WorkerMount],
    compose_state: &[PathBuf],
    launcher: &crate::sandbox_daemon::jail::Launcher,
) -> Result<(BuildVm, (u32, u32)), String> {
    use super::super::worker_manager::oci;

    let (project, kind, is_bundle) =
        build_project(worker_dir, package, run_override, executable, base_image)?;
    let reference = oci::base_image_ref(&kind, project.base_image.as_deref());
    let base_rootfs = oci::prepare_rootfs(&kind, project.base_image.as_deref())
        .await
        .map_err(|e| format!("cannot pull the base image {reference}: {e:#}"))?;

    let root = scratch.join("root");
    std::fs::create_dir_all(&root)
        .map_err(|e| format!("cannot create the build's dir {}: {e}", root.display()))?;
    let npm_lock = npm_lock_script(worker_dir, worker_mounts);
    let script_dir = write_run_script(
        &root,
        true,
        &build_script(&project, is_bundle, executable, &npm_lock, true),
    )
    .map_err(|e| format!("Failed to write the build script: {e}"))?;

    let mut binds = vec![
        (scratch.join("src"), "/mnt/host-src".to_string(), true),
        (script_dir.clone(), "/opt/iii".to_string(), false),
    ];
    let mut copies = vec![(worker_dir.to_path_buf(), scratch.join("src"), !is_bundle)];
    for (n, mount) in worker_mounts.iter().enumerate() {
        if !mount.read_only {
            return Err(format!(
                "a jail build takes read-only mounts only: {} is writable",
                mount.guest_path
            ));
        }
        let copy = scratch.join("mounts").join(n.to_string());
        copies.push((PathBuf::from(&mount.host_path), copy.clone(), false));
        binds.push((copy, mount.guest_path.clone(), true));
    }
    let hidden = hidden_ids(compose_state);
    let mounts_dir = scratch.join("mounts");
    // A dropped build (cancel) stops the copy at its next entry.
    let stop = Arc::new(AtomicBool::new(false));
    let _stop_on_drop = StopOnDrop(stop.clone());
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        std::fs::create_dir_all(&mounts_dir).map_err(|e| e.to_string())?;
        for (from, to, source) in copies {
            let rules = if source {
                CopyRules::build_source(hidden.clone())
            } else {
                CopyRules::whole(hidden.clone())
            };
            private_copy(&from, &to, &rules, &stop)
                .map_err(|e| format!("cannot copy {} for the build: {e}", from.display()))?;
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())??;

    let mut env_all = project.env.clone();
    env_all.extend(env);
    for (key, value) in oci::read_oci_env(&base_rootfs) {
        env_all.entry(key).or_insert(value);
    }
    env_all.insert(BUILD_EXPORT_ENV.to_string(), BUILD_EXPORT_GUEST.to_string());
    // As the build VM's env: the same script sees the same marker.
    let env_pairs: Vec<(String, String)> =
        super::super::worker_manager::libkrun::build_vm_env(env_all)
            .into_iter()
            .collect();
    let env_stdin = iii_supervisor::env_channel::encode_frame(&env_pairs)
        .map_err(|e| format!("cannot pass the build environment to the jail: {e}"))?;

    let (vcpus, ram) = vm_resources(worker_dir, is_bundle, &project.name);
    let args = jail_build_args(launcher, &base_rootfs, scratch, ram, &binds)?;
    let mut command =
        tokio::process::Command::new(super::super::worker_manager::libkrun::vm_boot_program()?);
    command.args(args);
    Ok((
        BuildVm {
            command: super::super::worker_manager::libkrun::VmCommand { command, env_stdin },
            root,
            reference,
            base_rootfs,
        },
        (vcpus, ram),
    ))
}

struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// `__jail-build` and its arguments. A host path holds no `:`, which ends it
/// in `HOST:GUEST`.
pub(crate) fn jail_build_args(
    launcher: &crate::sandbox_daemon::jail::Launcher,
    rootfs: &Path,
    scratch: &Path,
    ram_mib: u32,
    binds: &[(PathBuf, String, bool)],
) -> Result<Vec<OsString>, String> {
    let mut args: Vec<OsString> = vec!["__jail-build".into()];
    args.extend(launcher.args());
    args.extend::<[OsString; 6]>([
        "--rootfs".into(),
        rootfs.into(),
        "--state".into(),
        scratch.join("jail").into(),
        "--tmpfs-mb".into(),
        ram_mib.to_string().into(),
    ]);
    for (host, guest, read_only) in binds {
        if host.as_os_str().as_bytes().contains(&b':') {
            return Err(format!("the build's folder {} has a ':'", host.display()));
        }
        args.push(if *read_only { "--bind-ro" } else { "--bind-rw" }.into());
        let mut bind = host.as_os_str().to_os_string();
        bind.push(":");
        bind.push(guest);
        args.push(bind);
    }
    args.extend(
        [
            "--exec",
            "/bin/sh",
            "--arg",
            "-c",
            "--arg",
            RUN_SCRIPT_CMD,
            "--env-stdin",
        ]
        .map(OsString::from),
    );
    Ok(args)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

    fn tree(dest: &Path) -> Vec<String> {
        let mut out = Vec::new();
        fn walk(dir: &Path, base: &Path, out: &mut Vec<String>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                let rel = p.strip_prefix(base).unwrap().display().to_string();
                let t = e.file_type().unwrap();
                if t.is_dir() {
                    out.push(format!("{rel}/"));
                    walk(&p, base, out);
                } else if t.is_symlink() {
                    out.push(format!("{rel}@"));
                } else {
                    out.push(rel);
                }
            }
        }
        walk(dest, dest, &mut out);
        out.sort();
        out
    }

    #[test]
    fn a_build_copy_leaves_out_what_the_workspace_copy_leaves_out() {
        let t = tempfile::tempdir().unwrap();
        let src = t.path().join("w");
        for dir in [
            "src/.iii",
            "src/.III.",
            "node_modules/x",
            "a/node_modules",
            "vendor/lib",
            "build",
            "a/build",
        ] {
            std::fs::create_dir_all(src.join(dir)).unwrap();
        }
        std::fs::write(src.join("src/.iii/token"), "secret").unwrap();
        std::fs::write(src.join("main.py"), "print(1)").unwrap();
        std::fs::write(src.join("vendor/lib/x.go"), "").unwrap();
        std::fs::write(src.join("a/build/keep"), "").unwrap();
        std::fs::write(src.join("node_modules.txt"), "").unwrap();
        let dest = t.path().join("copy");
        private_copy(
            &src,
            &dest,
            &CopyRules::build_source(Vec::new()),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(
            tree(&dest),
            [
                "a/",
                "a/build/",
                "a/build/keep",
                "main.py",
                "node_modules.txt",
                "src/",
                "vendor/",
                "vendor/lib/",
                "vendor/lib/x.go",
            ]
        );
    }

    #[test]
    fn a_whole_copy_keeps_all_but_compose_state() {
        let t = tempfile::tempdir().unwrap();
        let src = t.path().join("w");
        std::fs::create_dir_all(src.join("node_modules")).unwrap();
        std::fs::create_dir_all(src.join("deep/.Iii")).unwrap();
        std::fs::create_dir_all(src.join("build")).unwrap();
        let dest = t.path().join("copy");
        private_copy(
            &src,
            &dest,
            &CopyRules::whole(Vec::new()),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(tree(&dest), ["build/", "deep/", "node_modules/"]);
    }

    /// Compose's state, reached by a name that is not `.iii` (a link the
    /// walk does not follow, or a second name for the folder), stays out by
    /// its identity.
    #[test]
    fn compose_state_stays_out_by_identity() {
        let t = tempfile::tempdir().unwrap();
        let project = t.path().join("project");
        std::fs::create_dir_all(project.join(".iii/compose/ns")).unwrap();
        std::fs::write(project.join(".iii/compose/ns/state.json"), "token").unwrap();
        let hidden = hidden_ids(&[project.join(".iii")]);
        assert_eq!(hidden.len(), 3);
        let src = project.join("w");
        std::fs::create_dir(&src).unwrap();
        symlink(project.join(".iii"), src.join("state")).unwrap();
        // A bind mount would keep the inode; a rename keeps it too.
        std::fs::rename(project.join(".iii/compose/ns"), src.join("ns")).unwrap();
        let dest = t.path().join("copy");
        private_copy(
            &src,
            &dest,
            &CopyRules::whole(hidden),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(tree(&dest), ["state@"]);
    }

    #[test]
    fn links_stay_links_and_set_id_bits_and_specials_go() {
        let t = tempfile::tempdir().unwrap();
        let src = t.path().join("w");
        std::fs::create_dir(&src).unwrap();
        let outside = t.path().join("outside");
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(outside.join("secret"), "host").unwrap();
        symlink(&outside, src.join("out")).unwrap();
        symlink("../etc/passwd", src.join("rel")).unwrap();
        std::fs::write(src.join("tool"), "#!/bin/sh").unwrap();
        std::fs::set_permissions(src.join("tool"), std::fs::Permissions::from_mode(0o4755))
            .unwrap();
        std::fs::hard_link(src.join("tool"), src.join("tool2")).unwrap();
        nix::unistd::mkfifo(
            &src.join("fifo"),
            nix::sys::stat::Mode::from_bits_truncate(0o600),
        )
        .unwrap();
        let sock = std::os::unix::net::UnixListener::bind(src.join("sock")).unwrap();
        let old = filetime::FileTime::from_unix_time(1_000_000, 5);
        filetime::set_file_mtime(src.join("tool"), old).unwrap();
        let dest = t.path().join("copy");
        let n = private_copy(
            &src,
            &dest,
            &CopyRules::whole(Vec::new()),
            &AtomicBool::new(false),
        )
        .unwrap();
        drop(sock);
        assert_eq!(n, 4);
        assert_eq!(tree(&dest), ["out@", "rel@", "tool", "tool2"]);
        assert_eq!(
            std::fs::read_link(dest.join("out")).unwrap(),
            outside.as_path()
        );
        let tool = std::fs::metadata(dest.join("tool")).unwrap();
        assert_eq!(tool.mode() & 0o7777, 0o755);
        assert_eq!(
            tool.ino(),
            std::fs::metadata(dest.join("tool2")).unwrap().ino()
        );
        assert_eq!((tool.mtime(), tool.mtime_nsec()), (1_000_000, 5));
    }

    #[test]
    fn a_stopped_copy_ends_before_its_next_entry() {
        let t = tempfile::tempdir().unwrap();
        let src = t.path().join("w");
        std::fs::create_dir(&src).unwrap();
        std::fs::write(src.join("a"), "x").unwrap();
        let err = private_copy(
            &src,
            &t.path().join("copy"),
            &CopyRules::whole(Vec::new()),
            &AtomicBool::new(true),
        )
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Interrupted);
        assert!(!t.path().join("copy/a").exists());
    }

    #[test]
    fn a_file_stops_after_one_chunk_when_asked() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("a"), "x").unwrap();
        let rules = CopyRules::whole(Vec::new());
        let stop = AtomicBool::new(true);
        let copy = Copy {
            rules: &rules,
            dev: 0,
            links: HashMap::new(),
            entries: 0,
            dest: t.path().to_path_buf(),
            stop: &stop,
        };
        let from = open_path(&t.path().join("a"), 0).unwrap();
        let meta = fstat(from.as_raw_fd()).unwrap();
        let err = copy.file(from, &t.path().join("b"), &meta).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Interrupted);
    }

    #[test]
    fn a_name_changed_during_the_copy_is_skipped() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("file"), "x").unwrap();
        std::os::unix::fs::symlink("file", t.path().join("link")).unwrap();
        let dir = open_path(t.path(), libc::O_DIRECTORY).unwrap();
        let name = |n: &str| CString::new(n).unwrap();
        let open = |n: &str, flags| open_at(dir.as_raw_fd(), &name(n), flags).unwrap_err();
        // Gone, now a link, now a file, no longer a link.
        assert!(changed(&open("gone", 0)));
        assert!(changed(&open("link", 0)));
        assert!(changed(&open("file", libc::O_DIRECTORY)));
        assert!(changed(
            &read_link_at(dir.as_raw_fd(), &name("file")).unwrap_err()
        ));
        assert!(!changed(&io::Error::from_raw_os_error(libc::EIO)));
    }

    #[test]
    fn the_jail_script_is_the_vm_script_but_for_the_share() {
        let project = crate::cli::project::ProjectInfo {
            name: "w".into(),
            kind: Some("typescript".into()),
            setup_cmd: "apk add git".into(),
            install_cmd: "npm ci".into(),
            run_cmd: "node index.js".into(),
            env: HashMap::new(),
            base_image: None,
        };
        let npm_lock = "node -e LOCKS\n";
        for bundle in [false, true] {
            let vm = build_script(&project, bundle, None, npm_lock, false);
            let jail = build_script(&project, bundle, None, npm_lock, true);
            assert!(vm.contains("umount \"$SRC\""));
            assert!(!jail.contains("umount"));
            assert!(!jail.contains("virtiofs"));
            assert!(jail.contains("/proc/self/mountinfo"));
            // The host's copy left out what the VM's tar excludes.
            assert!(vm.contains("--exclude="));
            assert!(!jail.contains("--exclude") && !jail.contains("ROOT_EXCLUDES"));
            let copied = "workspace copy-in failed\" >&2; exit 1; }";
            let vm_rest = vm.split(copied).nth(1).unwrap();
            let jail_rest = jail.split(copied).nth(1).unwrap();
            let strip = |s: &str| {
                s.replace(
                    "cd /\numount \"$SRC\" || { echo \"iii: ERROR could not detach $SRC\" >&2; exit 1; }\ncd /workspace\necho $$ > /sys/fs/cgroup/worker/cgroup.procs 2>/dev/null || true",
                    "cd /workspace",
                )
            };
            assert_eq!(strip(vm_rest), jail_rest);
        }
    }

    /// The jail script's copy and checks with the host's tools and busybox's
    /// (the platform test's base image), on a host copy of a tree that umask 077
    /// made. Each set's tar refuses `--exclude`, as busybox's does (the old
    /// script used it). The script runs under umask 022, as the jail's PID 1
    /// sets it: busybox's tar, not root here, applies the umask.
    #[test]
    fn the_jail_script_copies_with_busybox_tar() {
        for bundle in [true, false] {
            let t = tempfile::tempdir().unwrap();
            let t = t.path();
            // The paths go into the script as they are.
            let plain = t.to_str().unwrap();
            if plain.contains(' ') || plain.contains("/workspace") {
                eprintln!("[skip] the temp folder {plain} has a space or /workspace");
                return;
            }
            let (src, copy) = (t.join("src"), t.join("copy"));
            // As umask 077 leaves them.
            for dir in [&src, &src.join(".iii"), &src.join("lib")] {
                std::fs::create_dir(dir).unwrap();
            }
            std::fs::write(src.join(".iii/state"), "x").unwrap();
            std::fs::write(src.join("lib/a"), "a").unwrap();
            std::fs::write(src.join("peer"), "#!/bin/sh\n").unwrap();
            // The copy keeps each mode, whatever the umask of its process.
            for (path, mode) in [
                (src.clone(), 0o700),
                (src.join("lib"), 0o700),
                (src.join("lib/a"), 0o600),
                (src.join("peer"), 0o755),
            ] {
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
            }
            let rules = if bundle {
                CopyRules::whole(Vec::new())
            } else {
                CopyRules::build_source(Vec::new())
            };
            private_copy(&src, &copy, &rules, &AtomicBool::new(false)).unwrap();
            let mode = |p: &Path| std::fs::metadata(p).unwrap().mode() & 0o777;
            assert_eq!(
                [
                    &copy,
                    &copy.join("lib"),
                    &copy.join("lib/a"),
                    &copy.join("peer")
                ]
                .map(|p| mode(p)),
                [0o700, 0o700, 0o600, 0o755]
            );
            let project = crate::cli::project::ProjectInfo {
                name: "w".into(),
                kind: None,
                setup_cmd: String::new(),
                install_cmd: String::new(),
                run_cmd: "./peer".into(),
                env: HashMap::new(),
                base_image: None,
            };
            for tools in super::super::guest_tools(t) {
                let what = format!("bundle {bundle}, {}", tools.name);
                let (ws, state) = (
                    t.join(format!("ws-{}", tools.name)),
                    t.join(format!("state-{}", tools.name)),
                );
                std::fs::create_dir(&ws).unwrap();
                let mut script = build_script(&project, bundle, Some("peer"), "", true);
                // The jail's paths, `/workspace` first (no temp path has it),
                // no mount here, and only the test's PATH.
                for (from, to) in [
                    ("/workspace", ws.to_str().unwrap()),
                    ("mountpoint -q \"$SRC\"", "true"),
                    ("/mnt/host-src", copy.to_str().unwrap()),
                    (super::super::WORKSPACE_STATE, state.to_str().unwrap()),
                    (
                        "export PATH=${PATH:+$PATH:}/usr/local/bin:/usr/bin:/bin",
                        "",
                    ),
                ] {
                    // A bundle keeps no manifest.
                    let state_of_bundle = bundle && from == super::super::WORKSPACE_STATE;
                    assert!(script.contains(from) || state_of_bundle, "{from}");
                    script = script.replace(from, to);
                }
                let out = std::process::Command::new(&tools.sh)
                    .args(["-c", &format!("umask 022\n{script}")])
                    .env_clear()
                    .env("PATH", &tools.path)
                    .output()
                    .unwrap();
                let log = String::from_utf8_lossy(&out.stderr);
                assert!(out.status.success(), "{what}: {log}");
                assert!(log.contains("scripts done"), "{what}: {log}");
                assert_eq!(tree(&ws), ["lib/", "lib/a", "peer"], "{what}");
                assert_eq!(
                    [ws.join("lib/a"), ws.join("peer")].map(|p| mode(&p)),
                    [0o600, 0o755],
                    "{what}"
                );
                assert_eq!(
                    bundle,
                    !state.join(super::super::BUILD_MANIFEST).exists(),
                    "{what}"
                );
            }
        }
    }

    #[test]
    fn jail_build_args_name_every_folder() {
        let binds = [
            (PathBuf::from("/s/src"), "/mnt/host-src".to_string(), true),
            (
                PathBuf::from("/s/root/runtime"),
                "/opt/iii".to_string(),
                false,
            ),
            (
                PathBuf::from("/s/mounts/0"),
                "/worker-clients".to_string(),
                true,
            ),
        ];
        let args = jail_build_args(
            &crate::sandbox_daemon::jail::Launcher::File(PathBuf::from("/l/iii-jail")),
            Path::new("/c/rootfs"),
            Path::new("/s"),
            2048,
            &binds,
        )
        .unwrap();
        let args: Vec<_> = args.iter().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(
            args,
            [
                "__jail-build",
                "--launcher",
                "/l/iii-jail",
                "--rootfs",
                "/c/rootfs",
                "--state",
                "/s/jail",
                "--tmpfs-mb",
                "2048",
                "--bind-ro",
                "/s/src:/mnt/host-src",
                "--bind-rw",
                "/s/root/runtime:/opt/iii",
                "--bind-ro",
                "/s/mounts/0:/worker-clients",
                "--exec",
                "/bin/sh",
                "--arg",
                "-c",
                "--arg",
                RUN_SCRIPT_CMD,
                "--env-stdin",
            ]
        );
        let colon = [(PathBuf::from("/s:x/src"), "/g".to_string(), true)];
        assert!(
            jail_build_args(
                &crate::sandbox_daemon::jail::Launcher::File(PathBuf::from("/l")),
                Path::new("/c"),
                Path::new("/s"),
                1,
                &colon
            )
            .is_err()
        );
    }
}

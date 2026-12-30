// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.
// This software is patent protected. We welcome discussions - reach out at team@iii.dev
// See LICENSE and PATENTS files for details.

//! Where a `worker::build` runs: a build VM when the host has KVM, else a
//! jail when the jail works, and its resource cgroup.
//!
//! ```text
//! KVM + init ─────────────────────────> VM
//! else: jail usable, delegated cgroup,
//!       not root ─────────────────────> jail (leaf iii-build-<uuid>)
//! else, KVM ─────────────────────────> VM
//! else ───────────────────────────────> none: S305 at the build's start
//! ```

use crate::sandbox_daemon::jail::Launcher;

/// The boundary of one build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum BuildBoundary {
    Vm,
    /// How to start the `iii-jail` launcher.
    Jail(Launcher),
    /// No KVM and no jail build: why the jail is out.
    Unavailable(String),
}

/// Why a host with a jail still has no jail build.
#[cfg(target_os = "linux")]
pub(super) const NEEDS_CGROUP: &str =
    "worker::build needs a delegated cgroup v2 parent the adapter can write (cgroup.kill)";

/// S305 at the start of a build with no boundary.
pub(super) fn no_boundary(reason: &str) -> crate::sandbox_daemon::SandboxError {
    crate::sandbox_daemon::SandboxError::BoundaryUnavailable(format!(
        "this host has no KVM and no jail build: {reason}"
    ))
}

/// S305 for a jail build whose leaf the host refused after the probe.
#[cfg(target_os = "linux")]
pub(super) fn no_leaf(e: std::io::Error) -> crate::sandbox_daemon::SandboxError {
    crate::sandbox_daemon::SandboxError::BoundaryUnavailable(format!("{NEEDS_CGROUP}: {e}"))
}

/// The choice, given what the host has.
pub(super) fn choose(
    vm: bool,
    init: bool,
    jail: impl FnOnce() -> Result<Launcher, String>,
) -> BuildBoundary {
    if vm && init {
        return BuildBoundary::Vm;
    }
    match jail() {
        Ok(launcher) => BuildBoundary::Jail(launcher),
        Err(reason) if vm => {
            tracing::debug!(%reason, "no jail build on this host");
            BuildBoundary::Vm
        }
        Err(reason) => BuildBoundary::Unavailable(reason),
    }
}

/// A jail build takes read-only mounts only: S305 for a writable one.
pub(super) fn admit_mounts(
    boundary: &BuildBoundary,
    writable: bool,
) -> Result<(), crate::sandbox_daemon::SandboxError> {
    if writable && matches!(boundary, BuildBoundary::Jail(_)) {
        return Err(crate::sandbox_daemon::SandboxError::BoundaryUnavailable(
            "this host builds in a jail (no KVM), and a jail build takes read-only mounts only"
                .into(),
        ));
    }
    Ok(())
}

/// [`choose`] for this host now. It can run the jail probe: call it off the
/// async runtime.
pub(super) fn this_host() -> BuildBoundary {
    choose(
        crate::sandbox_daemon::boundary::vm_usable(),
        iii_filesystem::init::has_init(),
        jail_ready,
    )
}

#[cfg(target_os = "linux")]
fn jail_ready() -> Result<Launcher, String> {
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } == 0 {
        return Err("the adapter runs as root".into());
    }
    cgroup_ready(crate::sealed::cgroup::delegated())?;
    crate::sandbox_daemon::jail::usable()
}

/// The parent where a build leaf can be made now: proved by an empty probe
/// leaf, as a parent can look delegated and still refuse a mkdir.
#[cfg(target_os = "linux")]
fn cgroup_ready(parent: std::io::Result<std::path::PathBuf>) -> Result<std::path::PathBuf, String> {
    parent
        .and_then(|p| leaf::probe(&p).map(|()| p))
        .map_err(|e| format!("{NEEDS_CGROUP}: {e}"))
}

#[cfg(not(target_os = "linux"))]
fn jail_ready() -> Result<Launcher, String> {
    Err("no jail on this OS".into())
}

#[cfg(target_os = "linux")]
pub(super) use leaf::BuildLeaf;

// Only the aarch64 platform test runs it; built wherever the feature is, so
// clippy checks it on every host.
#[cfg(all(test, target_os = "linux", feature = "integration-jail"))]
#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub(super) mod platform;

#[cfg(target_os = "linux")]
mod leaf {
    use std::fs::{self, File, OpenOptions};
    use std::io::{self, Read, Seek, SeekFrom, Write};
    use std::os::fd::AsRawFd;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    /// Make and remove an empty leaf under `parent`; it must have `cgroup.kill`.
    pub(super) fn probe(parent: &Path) -> io::Result<()> {
        let path = parent.join(format!("iii-build-probe-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir(&path)?;
        let kill = path.join("cgroup.kill").exists();
        fs::remove_dir(&path)?;
        if !kill {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "the kernel has no cgroup.kill",
            ));
        }
        Ok(())
    }

    /// The processes a build may have at once.
    const PIDS_MAX: u32 = 4096;
    const RETIRE_WAIT: Duration = Duration::from_secs(10);
    /// A leaf older than this with no process is left over (its adapter
    /// exited before the removal).
    const STALE: Duration = Duration::from_secs(60);

    /// The cgroup of one jail build, `iii-build-<uuid>` under the delegated
    /// parent: the build VM's RAM and vCPUs as limits. Dropped, it kills
    /// what is in it, then removes itself (off the caller's thread).
    pub(in crate::worker_vm) struct BuildLeaf {
        path: PathBuf,
        procs: File,
    }

    impl BuildLeaf {
        pub fn create(ram_mib: u32, vcpus: u32) -> io::Result<Self> {
            let parent = crate::sealed::cgroup::delegated()?;
            Self::create_in(&parent, ram_mib, vcpus)
        }

        pub(super) fn create_in(parent: &Path, ram_mib: u32, vcpus: u32) -> io::Result<Self> {
            sweep(parent);
            let path = parent.join(format!("iii-build-{}", uuid::Uuid::new_v4().simple()));
            fs::create_dir(&path)?;
            // From here the folder is removed on any error.
            let procs = OpenOptions::new()
                .write(true)
                .open(path.join("cgroup.procs"));
            let leaf = match procs {
                Ok(procs) => BuildLeaf { path, procs },
                Err(e) => {
                    let _ = fs::remove_dir(&path);
                    return Err(e);
                }
            };
            for (file, value) in limits(ram_mib, vcpus) {
                // No O_CREAT: cgroupfs says EACCES, not ENOENT, to a create.
                let write = OpenOptions::new()
                    .write(true)
                    .open(leaf.path.join(file))
                    .and_then(|mut f| f.write_all(value.as_bytes()));
                match write {
                    Ok(()) => {}
                    // No swap accounting on this kernel: nothing to cap.
                    Err(e) if file == "memory.swap.max" && e.kind() == io::ErrorKind::NotFound => {}
                    Err(e) => return Err(io::Error::new(e.kind(), format!("{file}: {e}"))),
                }
            }
            Ok(leaf)
        }

        /// Make the command enter this cgroup before its exec. A failed
        /// write fails the spawn, so a running command is in the cgroup.
        pub fn enroll(&self, cmd: &mut tokio::process::Command) {
            let fd = self.procs.as_raw_fd();
            // SAFETY: one write(2), async-signal-safe, between fork and exec;
            // `fd` is open for as long as `self`, which outlives the spawn.
            unsafe {
                cmd.pre_exec(move || {
                    if libc::write(fd, b"0".as_ptr().cast(), 1) != 1 {
                        return Err(io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }

        #[cfg(test)]
        pub(in crate::worker_vm) fn path(&self) -> &Path {
            &self.path
        }

        /// The delegated cgroup the leaf is in.
        #[cfg(all(test, feature = "integration-jail"))]
        #[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
        pub(in crate::worker_vm) fn parent(&self) -> &Path {
            self.path.parent().unwrap_or(&self.path)
        }
    }

    /// Remove the old build leaves under `parent` that hold no process. The
    /// kernel refuses to remove one that does.
    fn sweep(parent: &Path) {
        let Ok(entries) = fs::read_dir(parent) else {
            return;
        };
        for entry in entries.flatten() {
            let old = entry
                .metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|at| at.elapsed().is_ok_and(|age| age > STALE));
            if old
                && entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("iii-build-")
            {
                let _ = fs::remove_dir(entry.path());
            }
        }
    }

    /// The limit files of a leaf and their values.
    pub(super) fn limits(ram_mib: u32, vcpus: u32) -> [(&'static str, String); 4] {
        [
            ("memory.max", (u64::from(ram_mib) << 20).to_string()),
            ("memory.swap.max", "0".to_string()),
            (
                "cpu.max",
                format!("{} 100000", u64::from(vcpus.max(1)) * 100_000),
            ),
            ("pids.max", PIDS_MAX.to_string()),
        ]
    }

    impl Drop for BuildLeaf {
        fn drop(&mut self) {
            let path = self.path.clone();
            let kill = OpenOptions::new()
                .write(true)
                .open(path.join("cgroup.kill"))
                .and_then(|mut f| f.write_all(b"1"));
            if let Err(e) = kill {
                tracing::warn!(cgroup = %path.display(), error = %e, "cannot kill the build's cgroup");
            }
            std::thread::spawn(move || {
                let until = Instant::now() + RETIRE_WAIT;
                let removed = wait_empty(&path, until).and_then(|()| fs::remove_dir(&path));
                if let Err(e) = removed {
                    tracing::warn!(cgroup = %path.display(), error = %e, "cannot remove the build's cgroup");
                }
            });
        }
    }

    /// Wait until `populated 0` in the leaf's `cgroup.events`.
    fn wait_empty(path: &Path, until: Instant) -> io::Result<()> {
        let mut events = File::open(path.join("cgroup.events"))?;
        let mut text = String::new();
        loop {
            text.clear();
            events.seek(SeekFrom::Start(0))?;
            events.read_to_string(&mut text)?;
            if text.lines().any(|l| l == "populated 0") {
                return Ok(());
            }
            if Instant::now() >= until {
                return Err(io::ErrorKind::TimedOut.into());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn a_jail_build_refuses_a_writable_mount_with_s305() {
        let jail = BuildBoundary::Jail(Launcher::File(PathBuf::from("/l/iii-jail")));
        let err = admit_mounts(&jail, true).unwrap_err();
        assert_eq!(err.code().as_str(), "S305");
        assert!(admit_mounts(&jail, false).is_ok());
        assert!(admit_mounts(&BuildBoundary::Vm, true).is_ok());
    }

    #[test]
    fn kvm_with_init_builds_in_a_vm_and_never_probes_the_jail() {
        let jail = || -> Result<Launcher, String> { panic!("probed") };
        assert_eq!(choose(true, true, jail), BuildBoundary::Vm);
    }

    #[test]
    fn without_a_usable_vm_a_usable_jail_builds() {
        let launcher = Launcher::File(PathBuf::from("/l/iii-jail"));
        for (vm, init) in [(false, true), (true, false), (false, false)] {
            assert_eq!(
                choose(vm, init, || Ok(launcher.clone())),
                BuildBoundary::Jail(launcher.clone()),
                "kvm {vm} init {init}"
            );
            // No jail either: the VM where KVM is, else no boundary.
            let none = choose(vm, init, || Err("no".into()));
            let want = if vm {
                BuildBoundary::Vm
            } else {
                BuildBoundary::Unavailable("no".into())
            };
            assert_eq!(none, want, "kvm {vm} init {init}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_parent_that_refuses_a_probe_leaf_has_no_jail_build() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        // A plain folder takes the mkdir but has no cgroup.kill; the probe
        // goes away all the same.
        let err = cgroup_ready(Ok(t.path().to_path_buf())).unwrap_err();
        assert!(err.starts_with(NEEDS_CGROUP), "{err}");
        assert!(err.ends_with("the kernel has no cgroup.kill"), "{err}");
        assert_eq!(std::fs::read_dir(t.path()).unwrap().count(), 0);
        let err = cgroup_ready(Err(std::io::Error::other("not delegated"))).unwrap_err();
        assert_eq!(err, format!("{NEEDS_CGROUP}: not delegated"));
        // Both build-time refusals are S305 and name the reason.
        let none = no_boundary(&err);
        assert_eq!(none.code().as_str(), "S305");
        assert!(none.to_string().contains(&err), "{none}");
        let leaf = no_leaf(std::io::Error::from_raw_os_error(libc::EACCES));
        assert_eq!(leaf.code().as_str(), "S305");
        assert!(leaf.to_string().contains(NEEDS_CGROUP), "{leaf}");
        // SAFETY: geteuid has no preconditions.
        if unsafe { libc::geteuid() } != 0 {
            std::fs::set_permissions(t.path(), std::fs::Permissions::from_mode(0o555)).unwrap();
            let err = cgroup_ready(Ok(t.path().to_path_buf())).unwrap_err();
            assert!(
                err.starts_with(NEEDS_CGROUP) && err.contains("ermission denied"),
                "{err}"
            );
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_leaf_has_the_build_vms_limits() {
        let l = leaf::limits(2048, 2);
        assert_eq!(l[0], ("memory.max", (2048u64 << 20).to_string()));
        assert_eq!(l[1], ("memory.swap.max", "0".to_string()));
        assert_eq!(l[2], ("cpu.max", "200000 100000".to_string()));
        assert_eq!(l[3], ("pids.max", "4096".to_string()));
        // A zero vCPU count still gets one CPU, not an invalid quota.
        assert_eq!(leaf::limits(256, 0)[2].1, "100000 100000");
    }

    /// The real kernel files, where this host delegates a cgroup (CI's
    /// acceptance unit does); skipped elsewhere.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_leaf_holds_its_command_and_kills_it_when_dropped() {
        let parent = match cgroup_ready(crate::sealed::cgroup::delegated()) {
            Ok(parent) => parent,
            Err(reason) => {
                eprintln!("[skip] {reason}");
                return;
            }
        };
        let leaf = BuildLeaf::create_in(&parent, 64, 1).unwrap();
        let path = leaf.path().to_path_buf();
        assert_eq!(
            std::fs::read_to_string(path.join("pids.max"))
                .unwrap()
                .trim(),
            "4096"
        );
        let mut cmd = tokio::process::Command::new("sleep");
        cmd.arg("30");
        leaf.enroll(&mut cmd);
        let mut child = cmd.spawn().unwrap();
        let pid = child.id().unwrap().to_string();
        let procs = std::fs::read_to_string(path.join("cgroup.procs")).unwrap();
        assert!(procs.lines().any(|l| l == pid), "{procs}");
        drop(leaf);
        let status = tokio::time::timeout(std::time::Duration::from_secs(5), child.wait())
            .await
            .unwrap()
            .unwrap();
        assert!(!status.success());
        for _ in 0..250 {
            if !path.exists() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        panic!("the leaf {} is still there", path.display());
    }
}

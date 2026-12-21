// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.
// This software is patent protected. We welcome discussions - reach out at team@iii.dev
// See LICENSE and PATENTS files for details.

//! Hidden `__vm-boot` subcommand -- boots a libkrun microVM.
//!
//! Runs in a separate process (spawned via `current_exe() __vm-boot`)
//! for crash isolation. If libkrun segfaults, only this child dies.
//!
//! Uses msb_krun VmBuilder for type-safe VM configuration.

use super::source_watcher::{compose_state_dirs, is_compose_state};
use iii_filesystem::{
    Context, DirEntry, DynFileSystem, Entry, Extensions, FsOptions, OpenOptions, SetattrValid,
    ZeroCopyReader, ZeroCopyWriter, stat64, statvfs64,
};
use msb_krun::backends::fs::{AddDirEntry, AddDirEntryPlus};
use std::{
    ffi::{CStr, CString},
    io,
    path::Path,
    sync::Arc,
    time::Duration,
};

/// Arguments for the `__vm-boot` hidden subcommand.
#[derive(clap::Args, Debug)]
pub struct VmBootArgs {
    /// Path to the guest rootfs directory (the boot trampoline; in overlay
    /// mode this is a minimal dir serving only the injected /init.krun).
    #[arg(long)]
    pub rootfs: String,

    /// Overlay mode: host path to the prebuilt read-only base erofs
    /// (attached as the overlay lower, /dev/vda). Built host-side by the
    /// start path; absent => legacy per-worker-rootfs boot.
    #[arg(long)]
    pub rootfs_lower: Option<String>,

    /// Rootfs mode signalled by the start path: "overlay" or "" (legacy).
    #[arg(long, default_value = "")]
    pub rootfs_mode: String,

    /// Overlay mode: host path to this worker's writable upper image
    /// (a pre-formatted ext4 materialized from the embedded golden image,
    /// attached as /dev/vdb). Absent => iii-init uses a non-persistent
    /// tmpfs upper (dev builds without the embedded golden).
    #[arg(long)]
    pub rootfs_upper: Option<String>,

    /// Serve `--rootfs` read-only over virtio-fs: every guest write through
    /// `/dev/root` fails with EROFS. The sandbox adapter sets this for its
    /// per-sandbox trampoline; worker VMs leave it off.
    #[arg(long)]
    pub rootfs_readonly: bool,

    /// Executable path inside the guest
    #[arg(long)]
    pub exec: String,

    /// Arguments to pass to the guest executable
    #[arg(long, allow_hyphen_values = true)]
    pub arg: Vec<String>,

    /// Working directory inside the guest
    #[arg(long, default_value = "/")]
    pub workdir: String,

    /// Number of vCPUs
    #[arg(long, default_value = "2")]
    pub vcpus: u32,

    /// RAM in MiB
    #[arg(long, default_value = "2048")]
    pub ram: u32,

    /// No worker memory cap: iii-init sets no `memory.max` on the worker
    /// cgroup and keeps the real `/proc/meminfo`. The sandbox adapter sets
    /// this: its PID 1 only holds the VM open, and `sandbox::exec` commands
    /// run outside the worker cgroup, so the guest shows its whole RAM.
    #[arg(long)]
    pub no_worker_mem_cap: bool,

    /// Volume mounts (host_path:guest_path)
    #[arg(long)]
    pub mount: Vec<String>,

    /// A worker's writable `mounts` (host_path:guest_path, `worker.mounts`).
    #[arg(long)]
    pub worker_mount: Vec<String>,

    /// A worker's `mounts` with `read_only` (host_path:guest_path), served as
    /// the `--source-readonly` dir is: Compose's state hidden, every change EROFS.
    #[arg(long)]
    pub worker_mount_readonly: Vec<String>,

    /// A host root's Compose state folder, `<root>/.iii`. The read-only shares
    /// hide it, its `compose/` and each folder in that by identity (device,
    /// inode), under any name: a `.iii` that is a symlink to `<project>/real`.
    #[arg(long)]
    pub compose_state: Vec<String>,

    /// Environment variables (KEY=VALUE). Visible to every local user in
    /// `ps`; launchers pass the worker env with `--env-stdin` instead.
    #[arg(long)]
    pub env: Vec<String>,

    /// Read more environment variables from stdin, as one
    /// `iii_supervisor::env_channel` frame. Keeps the worker env
    /// (credentials included) out of this process's argv, where `ps` shows
    /// it to every local user (MOT-5492). Applied after `--env`.
    #[arg(long)]
    pub env_stdin: bool,

    /// Network slot for IP/MAC address derivation (0-65535)
    #[arg(long, default_value = "0")]
    pub slot: u64,

    /// Enable SMT / hyperthreading in the guest. Default off — matches
    /// Firecracker's conservative default and avoids noisy-neighbour
    /// effects between co-tenant workers. Flip on to squeeze more
    /// throughput on Intel hosts where the perf delta is measurable.
    #[arg(long, default_value = "false")]
    pub hyperthreading: bool,

    /// Enable nested virtualization. Default off — a microworker VM has
    /// no need to run its own hypervisor, and enabling nested-KVM is a
    /// measurable perf hit. Flip on only for CI/test scenarios that
    /// explicitly boot a VM inside the worker. Ignored, with a warning,
    /// on hosts that cannot provide it (Linux ARM64 always).
    #[arg(long, default_value = "false")]
    pub nested_virt: bool,

    /// DAX window size (MiB) for every virtiofs mount. 0 means
    /// "take the msb_krun default". Larger windows cut syscall
    /// roundtrips on read-heavy mounts (node_modules, .venv,
    /// site-packages); cost is guest virtual address space and a
    /// small amount of host RAM per mount. Safe starting point:
    /// 256 for dev workflows with large dep trees.
    #[arg(long, default_value = "0")]
    pub virtiofs_shm_size_mib: u32,

    /// Soft / hard limit for `RLIMIT_NOFILE` applied to the guest
    /// worker process via libkrun's `KRUN_RLIMITS`. Complements the
    /// guest-side raise in `iii-init::rlimit::raise_nofile` — setting
    /// it here means every fd opened by `init.krun` BEFORE iii-init
    /// runs (dynamic loader, early allocations) also sees the raised
    /// limit. 0 means "don't set" (fall back to iii-init's raise).
    #[arg(long, default_value = "65536")]
    pub nofile_limit: u64,

    /// Unix socket path where this `__vm-boot` process will listen for
    /// exec and fs clients (`sandbox::exec`, `sandbox::fs::*`). Sessions
    /// are multiplexed: many concurrent requests on one virtio-console
    /// port.
    ///
    /// When set, `__vm-boot` creates a `socketpair(AF_UNIX)`,
    /// wires one end into the VM as a named virtio-console port
    /// (`iii.exec`), and spawns the async [`crate::cli::shell_relay`]
    /// task on the existing tokio runtime to route frames between
    /// connecting clients and the VM. The in-VM `iii-init` shell
    /// dispatcher reads/writes the other end.
    ///
    /// When absent, the VM boots without an exec port, and an exec
    /// client fails on the missing socket rather than hanging.
    #[arg(long)]
    pub shell_sock: Option<String>,

    /// Host source directory whose changes are forwarded into the guest over
    /// `iii.source-sync`. Local-path workers set this; immutable bundles and
    /// ordinary volume mounts do not.
    #[arg(long)]
    pub source_sync: Option<String>,

    /// A `--mount` host directory served read-only, Compose's state hidden, as
    /// the `--source-sync` one is, without forwarding its changes: the worker's
    /// code a build VM copies in.
    #[arg(long)]
    pub source_readonly: Option<String>,

    /// Enable network egress for the guest. When false, the smoltcp
    /// userspace TCP/IP stack is not initialized and no virtio-net
    /// device is attached, so the VM has no network interface — useful
    /// for fully-isolated build steps. When true, the host runs an
    /// `iii_network::SmoltcpNetwork` instance and proxies guest TCP
    /// connections to the host (gateway IP rewrites to 127.0.0.1, see
    /// `iii-network/src/proxy.rs`); guest-side `iii-init` reads
    /// `III_INIT_IP` / `III_INIT_GW` / `III_INIT_CIDR` and configures
    /// `eth0`. The host-side adapter (`sandbox::create`) passes
    /// `--network` only when the request's `network` field is true.
    #[arg(long, default_value = "false")]
    pub network: bool,

    /// Network-activity beacon file (only meaningful with `--network`).
    /// The smoltcp stack refreshes this file's mtime whenever guest
    /// payload is relayed (TCP data, UDP datagrams, DNS queries), so the
    /// sandbox daemon's idle reaper — a separate process with no other
    /// view into this one — can tell a network-serving sandbox from an
    /// idle one. Absent => no beacon; the sandbox is reaped on
    /// exec-idleness alone, as before.
    #[arg(long)]
    pub net_activity_file: Option<String>,

    /// File that gets one JSON line per DNS query, TCP connection and UDP
    /// flow of the guest once a policy is set (only meaningful with
    /// `--network`; see `iii-network/src/observe.rs`).
    #[arg(long)]
    pub net_events_file: Option<String>,

    /// File that holds the network policy as JSON. The daemon writes it
    /// (`sandbox::network::set`) while the VM runs.
    #[arg(long)]
    pub net_policy_file: Option<String>,
}

/// One `--mount`, `--worker-mount` or `--worker-mount-readonly` CLI arg,
/// expanded into the virtiofs attach plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VirtiofsMountEntry {
    pub tag: String,
    pub host_path: String,
    pub guest_path: String,
    /// A worker's mount (`--worker-mount*`), not one of the VM's own: it
    /// follows its own `read_only`, never the source dirs' rule.
    pub worker: bool,
    /// From `--worker-mount-readonly`: served by [`ReadOnlyShareFs`].
    pub read_only: bool,
}

/// Output of [`build_virtiofs_mount_plan`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VirtiofsMountPlan {
    /// Virtio-fs attach entries: the `--mount` args in order, then the
    /// `--worker-mount` ones, then the `--worker-mount-readonly` ones. Each
    /// gets a `virtiofs_N` tag.
    pub entries: Vec<VirtiofsMountEntry>,
    /// Value of `III_VIRTIOFS_MOUNTS` to pass into the guest env:
    /// `tag1=/guest/path1;tag2=/guest/path2`.
    pub env_var: String,
}

/// Parse the VM's own `--mount host:guest` args, then a worker's
/// `--worker-mount` and `--worker-mount-readonly` ones, into a virtiofs attach
/// plan and the matching `III_VIRTIOFS_MOUNTS` env string the guest (iii-init)
/// will consume.
///
/// Returns `Err` on the first malformed entry so a bad CLI arg fails the VM
/// boot instead of producing a partial attach plan.
pub fn build_virtiofs_mount_plan(
    mounts: &[String],
    worker_mounts: &[String],
    worker_read_only: &[String],
) -> Result<VirtiofsMountPlan, String> {
    let mut entries =
        Vec::with_capacity(mounts.len() + worker_mounts.len() + worker_read_only.len());
    let mut env_var = String::new();
    let all = mounts
        .iter()
        .map(|m| (m, false, false))
        .chain(worker_mounts.iter().map(|m| (m, true, false)))
        .chain(worker_read_only.iter().map(|m| (m, true, true)));
    for (i, (mount_str, worker, read_only)) in all.enumerate() {
        let (host_path, guest_path) = match mount_str.split_once(':') {
            Some((h, g)) if !h.is_empty() && !g.is_empty() => (h.to_string(), g.to_string()),
            _ => {
                return Err(format!(
                    "Invalid mount format '{}'. Expected host:guest",
                    mount_str
                ));
            }
        };
        let tag = format!("virtiofs_{}", i);
        if !env_var.is_empty() {
            env_var.push(';');
        }
        env_var.push_str(&tag);
        env_var.push('=');
        env_var.push_str(&guest_path);
        entries.push(VirtiofsMountEntry {
            tag,
            host_path,
            guest_path,
            worker,
            read_only,
        });
    }
    Ok(VirtiofsMountPlan { entries, env_var })
}

/// The libkrunfw file to load; a file override keeps its own name. None on
/// macOS: the kernel is linked into the binary.
pub fn resolve_krunfw_file_path() -> Option<std::path::PathBuf> {
    crate::cli::firmware::resolve::resolve_libkrunfw_file()
}

/// Round 4: the kernel `__vm-boot` boots: libkrunfw by the full path of a
/// checked copy (`libkrunfw_choice`), and `/init.krun`. Without a copy, the
/// boot fails here with the reason (no path): never a load by name through
/// the dynamic linker's search path, which could find another copy.
/// macOS: the kernel linked into the binary, with no path (no file).
pub(crate) fn kernel() -> Result<msb_krun::KernelBuilder, String> {
    let kernel = msb_krun::KernelBuilder::new().init_path("/init.krun");
    if cfg!(target_os = "macos") {
        crate::cli::firmware::static_kernel::require()?;
        return Ok(kernel);
    }
    let krunfw = crate::cli::firmware::resolve::libkrunfw_choice()?;
    Ok(kernel.krunfw_path(krunfw))
}

/// Pre-flight check for KVM availability on Linux.
#[cfg(target_os = "linux")]
fn check_kvm_available() -> Result<(), String> {
    check_kvm_at_path(std::path::Path::new("/dev/kvm"))
}

#[cfg(target_os = "linux")]
fn check_kvm_at_path(kvm: &std::path::Path) -> Result<(), String> {
    if !kvm.exists() {
        return Err("KVM not available -- /dev/kvm does not exist. \
             Ensure KVM is enabled in your kernel and loaded (modprobe kvm_intel or kvm_amd). \
             This can also occur on Windows with WSL. \
             See https://iii.dev/docs/troubleshooting#kvm-not-accessible"
            .to_string());
    }
    match std::fs::File::options().read(true).write(true).open(kvm) {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => Err(
            "KVM not accessible -- /dev/kvm exists but current user lacks permission. \
             Add your user to the 'kvm' group: sudo usermod -aG kvm $USER. \
             See https://iii.dev/docs/troubleshooting#kvm-not-accessible"
                .to_string(),
        ),
        Err(e) => Err(format!("KVM check failed: {}", e)),
    }
}

/// `III_WORKER_MEM_BYTES` for iii-init: the worker cgroup's `memory.max` and
/// the `MemTotal` of the rewritten `/proc/meminfo`, 3/4 of the guest RAM (at
/// least 128 MiB). None under `--no-worker-mem-cap`.
pub(crate) fn worker_mem_bytes(args: &VmBootArgs) -> Option<u64> {
    (!args.no_worker_mem_cap).then(|| (u64::from(args.ram) * 3 / 4).max(128) << 20)
}

/// The guest's `/dev/root` share: `--rootfs` served by PassthroughFs,
/// read-only under `--rootfs-readonly` (the sandbox trampoline).
pub(crate) fn root_share(args: &VmBootArgs) -> Result<iii_filesystem::PassthroughFs, String> {
    passthrough_share(&args.rootfs, args.rootfs_readonly)
}

fn passthrough_share(dir: &str, read_only: bool) -> Result<iii_filesystem::PassthroughFs, String> {
    iii_filesystem::PassthroughFs::builder()
        .root_dir(dir)
        .read_only(read_only)
        .build()
        .map_err(|e| format!("PassthroughFs failed for '{}': {}", dir, e))
}

/// The backend of a mount when it is not msb_krun's own `fs.path`: every
/// worker mount ([`worker_share`]), and the VM's own `--mount` of the
/// `--source-sync` or `--source-readonly` dir, served read-only. The guest
/// unmounts the source share after its copy-in, but guest root can mount a tag
/// again, or remount it writable, so only the backend can keep it from writing
/// the host (the project's `.git/hooks`). A worker mount of the same dir
/// follows its own `read_only`.
fn custom_share(
    entry: &VirtiofsMountEntry,
    source_sync: Option<&str>,
    source_readonly: Option<&str>,
    hidden: &Hidden,
) -> Result<Option<Box<dyn DynFileSystem>>, String> {
    if entry.worker {
        return worker_share(entry, hidden).map(Some);
    }
    let share = source_share(entry, source_sync, source_readonly, hidden)?;
    Ok(share.map(|fs| Box::new(fs) as Box<dyn DynFileSystem>))
}

/// The VM's own `--mount` of the `--source-sync` or `--source-readonly` dir,
/// read-only; `None` for any other mount.
fn source_share(
    entry: &VirtiofsMountEntry,
    source_sync: Option<&str>,
    source_readonly: Option<&str>,
    hidden: &Hidden,
) -> Result<Option<ReadOnlyShareFs>, String> {
    let host = Some(entry.host_path.as_str());
    if entry.worker || (source_sync != host && source_readonly != host) {
        return Ok(None);
    }
    passthrough_share(&entry.host_path, true).map(|fs| Some(ReadOnlyShareFs(fs, hidden.clone())))
}

/// A worker's mount (`worker.mounts`). Its host path was canonical when the
/// adapter admitted it; the root is opened with no symlink in any part, so a
/// symlink swapped in since, in the last part or a parent, fails the boot
/// here. No virtual init.krun: a real one there is a plain file. A read-only
/// mount gets [`ReadOnlyShareFs`]; a writable one is the plain backend.
pub(crate) fn worker_share(
    entry: &VirtiofsMountEntry,
    hidden: &Hidden,
) -> Result<Box<dyn DynFileSystem>, String> {
    let fs = iii_filesystem::PassthroughFs::builder()
        .root_dir(&entry.host_path)
        .refuse_root_symlinks(true)
        .virtual_init(false)
        .read_only(entry.read_only)
        .build()
        .map_err(|e| {
            format!(
                "cannot share the worker mount {} at {}: {e}",
                entry.host_path, entry.guest_path
            )
        })?;
    Ok(if entry.read_only {
        Box::new(ReadOnlyShareFs(fs, hidden.clone()))
    } else {
        Box::new(fs)
    })
}

/// The sealed VMM supplies a directory reopened *inside* its own read-only
/// bind mount of the pinned private snapshot. Never open a host path here.
#[cfg(all(
    target_os = "linux",
    target_arch = "x86_64",
    target_pointer_width = "64"
))]
pub(super) fn sealed_snapshot(
    dir: std::fs::File,
    hidden: &[(u64, u64)],
) -> io::Result<Box<dyn DynFileSystem + Send + Sync>> {
    use std::os::unix::fs::MetadataExt;
    let st = dir.metadata()?;
    if hidden.contains(&(st.dev(), st.ino())) {
        return Err(io::Error::other("reserved sealed snapshot root"));
    }
    let fs =
        iii_filesystem::PassthroughFs::from_directory(dir, iii_filesystem::GrantMode::ReadOnly)?;
    Ok(Box::new(ReadOnlyShareFs(fs, Hidden(Arc::from(hidden)))))
}

/// A read-only share (the source, or a read-only mount): the read-only
/// PassthroughFs without Compose's state, and without the virtual `init.krun` it
/// lists at every share root, which dev-run.sh's `tar -cf - .` would copy into
/// `/workspace` (msb_krun's `fs.path` only answered lookups for it). Only the
/// read path is passed on; every op that could change the host answers EROFS
/// here, before the backend, and any other op keeps the trait's ENOSYS. The
/// [`Hidden`] folders are not there either, under any name.
struct ReadOnlyShareFs(iii_filesystem::PassthroughFs, Hidden);

/// Folders no read-only share shows, by host identity (device, inode):
/// Compose's state, which holds the project token, reached by a name other
/// than `.iii` (a `.iii` that is a symlink to `<project>/real`). Taken when the
/// VM boots, from each `--compose-state`.
#[derive(Clone, Default)]
pub(crate) struct Hidden(Arc<[(u64, u64)]>);

impl Hidden {
    pub(crate) fn of(state_dirs: &[String]) -> Self {
        Self(
            state_dirs
                .iter()
                .flat_map(|dir| compose_state_dirs(Path::new(dir)))
                .map(|(_, id)| id)
                .collect(),
        )
    }

    // `st_dev` is an i32 on macOS.
    #[allow(clippy::unnecessary_cast)]
    fn hides(&self, st: &stat64) -> bool {
        self.0.contains(&(st.st_dev as u64, st.st_ino as u64))
    }
}

impl ReadOnlyShareFs {
    /// The virtual init.krun the backend lists at the root, when it serves one.
    fn is_listed_init(&self, dir: u64, name: &[u8]) -> bool {
        dir == 1 && self.0.serves_init() && name == b"init.krun"
    }

    /// Whether the entry `e` of `dir` is a hidden folder. A listing has no
    /// device, and at a mount point its inode number is the covered folder's
    /// (a bind mount of `.iii` at `<project>/alias`), so each folder it lists
    /// is looked up, when something is hidden. Any other entry is not one.
    fn hides_listed(&self, ctx: Context, dir: u64, e: &DirEntry<'_>) -> bool {
        let folder = [libc::DT_DIR, libc::DT_UNKNOWN]
            .map(u32::from)
            .contains(&e.type_);
        if self.1.0.is_empty() || !folder {
            return false;
        }
        let Ok(name) = CString::new(e.name) else {
            return false;
        };
        match self.0.lookup(ctx, dir, &name) {
            Ok(entry) => {
                // Requests are served one at a time: no other one names it meanwhile.
                self.0.forget(ctx, entry.inode, 1);
                self.1.hides(&entry.attr)
            }
            Err(_) => false,
        }
    }
}

/// The guest's errno, whatever the host's numbering.
const LINUX_EROFS: i32 = 30;

fn read_only_fs<T>() -> io::Result<T> {
    Err(io::Error::from_raw_os_error(LINUX_EROFS))
}

impl DynFileSystem for ReadOnlyShareFs {
    fn init(&self, capable: FsOptions) -> io::Result<FsOptions> {
        self.0.init(capable)
    }

    fn destroy(&self) {
        self.0.destroy()
    }

    fn lookup(&self, ctx: Context, parent: u64, name: &CStr) -> io::Result<Entry> {
        // Guest root can mount this share again after dev-run.sh's copy-in. At any
        // depth: a compose file can sit below the worker's dir.
        if is_compose_state(name.to_bytes()) {
            return Err(io::Error::from_raw_os_error(libc::ENOENT));
        }
        let entry = self.0.lookup(ctx, parent, name)?;
        if self.1.hides(&entry.attr) {
            self.0.forget(ctx, entry.inode, 1);
            return Err(io::Error::from_raw_os_error(libc::ENOENT));
        }
        Ok(entry)
    }

    fn forget(&self, ctx: Context, ino: u64, count: u64) {
        self.0.forget(ctx, ino, count)
    }

    fn batch_forget(&self, ctx: Context, requests: Vec<(u64, u64)>) {
        self.0.batch_forget(ctx, requests)
    }

    fn getattr(
        &self,
        ctx: Context,
        ino: u64,
        handle: Option<u64>,
    ) -> io::Result<(stat64, Duration)> {
        self.0.getattr(ctx, ino, handle)
    }

    fn readlink(&self, ctx: Context, ino: u64) -> io::Result<Vec<u8>> {
        self.0.readlink(ctx, ino)
    }

    fn access(&self, ctx: Context, ino: u64, mask: u32) -> io::Result<()> {
        self.0.access(ctx, ino, mask)
    }

    fn statfs(&self, ctx: Context, ino: u64) -> io::Result<statvfs64> {
        self.0.statfs(ctx, ino)
    }

    fn open(
        &self,
        ctx: Context,
        ino: u64,
        kill_priv: bool,
        flags: u32,
    ) -> io::Result<(Option<u64>, OpenOptions)> {
        self.0.open(ctx, ino, kill_priv, flags)
    }

    #[allow(clippy::too_many_arguments)]
    fn read(
        &self,
        ctx: Context,
        ino: u64,
        handle: u64,
        w: &mut dyn ZeroCopyWriter,
        size: u32,
        offset: u64,
        lock_owner: Option<u64>,
        flags: u32,
    ) -> io::Result<usize> {
        self.0
            .read(ctx, ino, handle, w, size, offset, lock_owner, flags)
    }

    fn flush(&self, ctx: Context, ino: u64, handle: u64, lock_owner: u64) -> io::Result<()> {
        self.0.flush(ctx, ino, handle, lock_owner)
    }

    #[allow(clippy::too_many_arguments)]
    fn release(
        &self,
        ctx: Context,
        ino: u64,
        flags: u32,
        handle: u64,
        flush: bool,
        flock_release: bool,
        lock_owner: Option<u64>,
    ) -> io::Result<()> {
        self.0
            .release(ctx, ino, flags, handle, flush, flock_release, lock_owner)
    }

    fn opendir(
        &self,
        ctx: Context,
        ino: u64,
        flags: u32,
    ) -> io::Result<(Option<u64>, OpenOptions)> {
        // Not by inode number either.
        if !self.1.0.is_empty() && self.1.hides(&self.0.getattr(ctx, ino, None)?.0) {
            return Err(io::Error::from_raw_os_error(libc::ENOENT));
        }
        self.0.opendir(ctx, ino, flags)
    }

    // Skipped entries report 1 byte: 0 would tell the server its page is full.
    fn readdir_for_each(
        &self,
        ctx: Context,
        ino: u64,
        handle: u64,
        size: u32,
        offset: u64,
        add_entry: &mut AddDirEntry<'_>,
    ) -> io::Result<()> {
        self.0
            .readdir_for_each(ctx, ino, handle, size, offset, &mut |e: DirEntry<'_>| {
                if self.is_listed_init(ino, e.name)
                    || is_compose_state(e.name)
                    || self.hides_listed(ctx, ino, &e)
                {
                    Ok(1)
                } else {
                    add_entry(e)
                }
            })
    }

    fn readdirplus_for_each(
        &self,
        ctx: Context,
        ino: u64,
        handle: u64,
        size: u32,
        offset: u64,
        add_entry: &mut AddDirEntryPlus<'_>,
    ) -> io::Result<()> {
        self.0.readdirplus_for_each(
            ctx,
            ino,
            handle,
            size,
            offset,
            &mut |d: DirEntry<'_>, e: Entry| {
                if is_compose_state(d.name) || self.1.hides(&e.attr) {
                    // The backend looked it up before this callback. Requests are
                    // served one at a time, so no other request can name this inode.
                    self.0.forget(ctx, e.inode, 1);
                    Ok(1)
                } else if self.is_listed_init(ino, d.name) {
                    Ok(1)
                } else {
                    add_entry(d, e)
                }
            },
        )
    }

    fn releasedir(&self, ctx: Context, ino: u64, flags: u32, handle: u64) -> io::Result<()> {
        self.0.releasedir(ctx, ino, flags, handle)
    }

    // Every change: EROFS, so the guest sees a read-only filesystem.

    fn setattr(
        &self,
        _: Context,
        _: u64,
        _: stat64,
        _: Option<u64>,
        _: SetattrValid,
    ) -> io::Result<(stat64, Duration)> {
        read_only_fs()
    }

    fn symlink(&self, _: Context, _: &CStr, _: u64, _: &CStr, _: Extensions) -> io::Result<Entry> {
        read_only_fs()
    }

    #[allow(clippy::too_many_arguments)]
    fn mknod(
        &self,
        _: Context,
        _: u64,
        _: &CStr,
        _: u32,
        _: u32,
        _: u32,
        _: Extensions,
    ) -> io::Result<Entry> {
        read_only_fs()
    }

    fn mkdir(
        &self,
        _: Context,
        _: u64,
        _: &CStr,
        _: u32,
        _: u32,
        _: Extensions,
    ) -> io::Result<Entry> {
        read_only_fs()
    }

    fn unlink(&self, _: Context, _: u64, _: &CStr) -> io::Result<()> {
        read_only_fs()
    }

    fn rmdir(&self, _: Context, _: u64, _: &CStr) -> io::Result<()> {
        read_only_fs()
    }

    fn rename(&self, _: Context, _: u64, _: &CStr, _: u64, _: &CStr, _: u32) -> io::Result<()> {
        read_only_fs()
    }

    fn link(&self, _: Context, _: u64, _: u64, _: &CStr) -> io::Result<Entry> {
        read_only_fs()
    }

    #[allow(clippy::too_many_arguments)]
    fn create(
        &self,
        _: Context,
        _: u64,
        _: &CStr,
        _: u32,
        _: bool,
        _: u32,
        _: u32,
        _: Extensions,
    ) -> io::Result<(Entry, Option<u64>, OpenOptions)> {
        read_only_fs()
    }

    #[allow(clippy::too_many_arguments)]
    fn write(
        &self,
        _: Context,
        _: u64,
        _: u64,
        _: &mut dyn ZeroCopyReader,
        _: u32,
        _: u64,
        _: Option<u64>,
        _: bool,
        _: bool,
        _: u32,
    ) -> io::Result<usize> {
        read_only_fs()
    }

    fn fallocate(&self, _: Context, _: u64, _: u64, _: u32, _: u64, _: u64) -> io::Result<()> {
        read_only_fs()
    }

    fn setxattr(&self, _: Context, _: u64, _: &CStr, _: &[u8], _: u32) -> io::Result<()> {
        read_only_fs()
    }

    fn removexattr(&self, _: Context, _: u64, _: &CStr) -> io::Result<()> {
        read_only_fs()
    }

    #[allow(clippy::too_many_arguments)]
    fn copyfilerange(
        &self,
        _: Context,
        _: u64,
        _: u64,
        _: u64,
        _: u64,
        _: u64,
        _: u64,
        _: u64,
        _: u64,
    ) -> io::Result<usize> {
        read_only_fs()
    }
}

/// Raise the process fd limit (RLIMIT_NOFILE) to accommodate PassthroughFs.
fn raise_fd_limit() {
    use nix::libc;
    let mut rlim: libc::rlimit = unsafe { std::mem::zeroed() };
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut rlim) } == 0 {
        let target = rlim.rlim_max.min(1_048_576);
        if rlim.rlim_cur < target {
            rlim.rlim_cur = target;
            unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &rlim) };
        }
    }
}

pub fn shell_quote(s: &str) -> String {
    // An empty word must still be quoted, or the shell drops it.
    if !s.is_empty()
        && s.chars()
            .all(|c| c.is_alphanumeric() || "-_/.:=".contains(c))
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

pub fn build_worker_cmd(exec: &str, args: &[String]) -> String {
    if args.is_empty() {
        shell_quote(exec)
    } else {
        let mut parts = vec![shell_quote(exec)];
        for arg in args {
            parts.push(shell_quote(arg));
        }
        parts.join(" ")
    }
}

/// Rewrite localhost/loopback URLs to use the given gateway IP.
/// Used by the VM boot process to redirect traffic into the guest network.
pub fn rewrite_localhost(s: &str, gateway_ip: &str) -> String {
    s.replace("://localhost:", &format!("://{}:", gateway_ip))
        .replace("://127.0.0.1:", &format!("://{}:", gateway_ip))
}

/// Default PATH for the guest VM when neither the caller nor the OCI
/// image config provides one. Mirrors the value every standard
/// Debian/Ubuntu image (and most other distros) ships in
/// `/etc/profile`.
///
/// Why this matters: libkrun starts iii-init (PID 1) with whatever
/// env we pass to `set_env`, and only that. When `args.env` doesn't
/// carry `PATH`, PID 1 has none — and neither does any process it
/// spawns (the worker boot script, the shell dispatcher, `sandbox::exec`
/// children). dash's compile-time default fills `$PATH`
/// internally so `node` typed at a shell prompt still works, but
/// **dash does not mark that internal default as exported**. So a
/// `#!/usr/bin/env <prog>` shebang re-execs through `/usr/bin/env`,
/// which inherits the empty env, falls back to libc's
/// `_PATH_DEFPATH` (`/usr/bin:/bin`), and can't find anything in
/// `/usr/local/bin` — breaking npm/npx/yarn/pip/etc.
///
/// The caller-supplied env wins: if the worker env already carries
/// `PATH`, this constant is not used.
pub const DEFAULT_GUEST_PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";

/// Conditionally rewrite localhost/loopback URLs.
///
/// `None` means networking is disabled — no virtio-net device is attached,
/// so there is no gateway and `localhost`/`127.0.0.1` resolve correctly via
/// the guest's loopback. The rewrite is skipped to avoid mangling URLs into
/// `://:PORT`.
///
/// `Some(gw)` mirrors the original behaviour: replace `://localhost:` and
/// `://127.0.0.1:` with `://gw:`.
pub fn maybe_rewrite_localhost(s: &str, gateway_ip: Option<&str>) -> String {
    match gateway_ip {
        Some(gw) => rewrite_localhost(s, gw),
        None => s.to_string(),
    }
}

/// Create a unix stream `socketpair` for one virtio-console port. The guest
/// fd will be handed to `ConsoleBuilder::port` and must remain open for
/// the lifetime of the VM; we deliberately `forget` the owned wrapper
/// and return the raw fd number so it isn't closed when this function
/// returns. The host end is kept as a `UnixStream` in the caller.
///
/// Rationale: libkrun takes ownership of the guest fd internally at
/// VM build time. Dropping our Rust-owned wrapper after handing the
/// raw fd to libkrun would close the fd underneath the VM; forgetting
/// keeps it alive. Closing happens on process exit, which is exactly
/// when the VM goes down — correct.
#[cfg(unix)]
fn setup_port_socketpair() -> Result<(std::os::unix::net::UnixStream, i32), String> {
    use std::os::fd::{AsRawFd, IntoRawFd};
    use std::os::unix::net::UnixStream;

    let (host_end, guest_end) =
        UnixStream::pair().map_err(|e| format!("console port socketpair: {e}"))?;

    // Clear CLOEXEC on the guest fd so it remains open through any
    // libkrun internal fork/exec pathway. (On most platforms
    // UnixStream::pair sets FD_CLOEXEC; libkrun consumes the fd
    // in-process so CLOEXEC doesn't matter today, but this is cheap
    // insurance against future changes.)
    unsafe {
        let fd = guest_end.as_raw_fd();
        let flags = nix::libc::fcntl(fd, nix::libc::F_GETFD);
        if flags >= 0 {
            nix::libc::fcntl(fd, nix::libc::F_SETFD, flags & !nix::libc::FD_CLOEXEC);
        }
    }

    let guest_fd = guest_end.into_raw_fd();
    Ok((host_end, guest_fd))
}

/// Reads the `--env-stdin` frame, then points stdin at /dev/null so the
/// detached VM does not keep the launcher's pipe open. A missing or
/// truncated frame (launcher died mid-write) is an error: booting a worker
/// without its env fails later and less clearly.
pub(crate) fn read_env_stdin() -> Result<Vec<(String, String)>, String> {
    use std::os::fd::AsRawFd;

    let pairs = iii_supervisor::env_channel::read_frame(&mut std::io::stdin().lock())
        .map_err(|e| format!("--env-stdin: cannot read the worker environment: {e}"))?;
    if let Ok(devnull) = std::fs::File::open("/dev/null") {
        // SAFETY: dup2 onto fd 0 with a valid open fd; `devnull` closes its
        // own copy on drop.
        unsafe {
            nix::libc::dup2(devnull.as_raw_fd(), 0);
        }
    }
    Ok(pairs)
}

/// Writes the env frame into the host end of the `iii.env` port on its own
/// thread (a socketpair buffer can be smaller than the frame, and the guest
/// only drains it once iii-init runs), then keeps that end open for the VM's
/// lifetime: closing it would hang the port up under the guest.
#[cfg(unix)]
fn spawn_env_writer(
    mut host_end: std::os::unix::net::UnixStream,
    frame: Vec<u8>,
) -> Result<(), String> {
    use std::io::{Read, Write};

    std::thread::Builder::new()
        .name("iii-env-port".to_string())
        .spawn(move || {
            if let Err(e) = host_end.write_all(&frame) {
                let _ = writeln!(
                    std::io::stderr(),
                    "error: cannot send the worker environment to the VM: {e}"
                );
                return;
            }
            drop(frame);
            let mut sink = [0u8; 64];
            while matches!(host_end.read(&mut sink), Ok(n) if n > 0) {}
        })
        .map(|_| ())
        .map_err(|e| format!("cannot start the env writer thread: {e}"))
}

/// Budget for what iii adds to the kernel command line. msb_krun's limit is
/// 16 KiB for the whole line; past it the boot fails (`TooLarge`).
/// Its own part (default cmdline, root/init, KRUN_INIT, KRUN_RLIMITS,
/// KRUN_BOOT_START_NS, the `--` epilog) is about 260 bytes; 1 KiB is left
/// for it.
pub(crate) const CMDLINE_ENV_BUDGET: usize = 15 * 1024;

/// What iii's own pairs may take of [`CMDLINE_ENV_BUDGET`] besides a worker's
/// mounts (under 1 KiB in the overlay mode, the only one with mounts): the
/// adapter gives the mounts the rest, so a list that cannot boot fails its
/// request before anything is created.
pub(crate) const CMDLINE_PLUMBING_RESERVE: usize = 4 * 1024;

/// What a worker's mounts with these guest paths add to `III_VIRTIOFS_MOUNTS`
/// at most: `virtiofs_N=` (N up to 4 digits), the path, and `;` each.
pub(crate) fn worker_mounts_cmdline_bytes<'a>(guest_paths: impl Iterator<Item = &'a str>) -> usize {
    guest_paths
        .map(|guest| "virtiofs_9999=;".len() + guest.len())
        .sum()
}

/// What msb_krun can put in a ` KEY="VALUE"` pair of the kernel command line:
/// printable ASCII, no `"`.
pub(crate) fn cmdline_carries(s: &str) -> bool {
    s.chars().all(|c| matches!(c, ' '..='~') && c != '"')
}

/// Variables iii-init owns that a worker env must never set: the worker
/// command, the port announcement and the worker memory cap. Compose
/// forwards the whole machine env, so a stray one there would otherwise
/// replace them (on the legacy command line the last duplicate wins).
const RESERVED_WORKER_ENV: &[&str] = &[
    "III_WORKER_CMD",
    iii_supervisor::env_channel::ENV_PORT_ENV,
    "III_WORKER_MEM_BYTES",
];

/// Where each variable reaches the guest.
#[derive(Debug, PartialEq)]
struct VmEnvPlan {
    /// Kernel command line: iii-init's plumbing, plus the worker command and
    /// env on the legacy path.
    cmdline: Vec<(String, String)>,
    /// The `iii.env` frame (port path only): the worker env, then the worker
    /// command last.
    frame: Option<Vec<(String, String)>>,
}

/// Splits the guest environment between the kernel command line and the
/// `iii.env` frame (MOT-5493). `plumbing` is iii-init's own configuration,
/// in order; `worker_pairs` is the worker env, already localhost-rewritten.
fn split_vm_env(
    plumbing: Vec<(String, String)>,
    worker_pairs: Vec<(String, String)>,
    worker_cmd: &str,
    use_env_port: bool,
) -> VmEnvPlan {
    let worker_pairs: Vec<(String, String)> = worker_pairs
        .into_iter()
        .filter(|(key, _)| !RESERVED_WORKER_ENV.contains(&key.as_str()))
        .collect();
    // Fallback PATH for rootfs caches that pre-date the
    // `.oci-config.json` write step (`oci.rs:604`) — `read_oci_env`
    // returns [] on those, so PATH never makes it into the worker env,
    // and shebang scripts like `#!/usr/bin/env node` then fail to
    // resolve binaries that live in /usr/local/bin. An explicit
    // `PATH` (or an OCI image that does ship PATH) always wins.
    let needs_path = !worker_pairs.iter().any(|(key, _)| key == "PATH");
    let command = ("III_WORKER_CMD".to_string(), worker_cmd.to_string());

    let mut cmdline = Vec::new();
    let frame = if use_env_port {
        cmdline.extend(plumbing);
        cmdline.push((
            iii_supervisor::env_channel::ENV_PORT_ENV.to_string(),
            iii_supervisor::env_channel::ENV_PORT_NAME.to_string(),
        ));
        let mut frame = worker_pairs;
        frame.push(command);
        Some(frame)
    } else {
        // The order the exec closure always used.
        cmdline.push(command);
        cmdline.extend(plumbing);
        cmdline.extend(worker_pairs);
        None
    };
    if needs_path {
        cmdline.push(("PATH".to_string(), DEFAULT_GUEST_PATH.to_string()));
    }
    VmEnvPlan { cmdline, frame }
}

/// Checks everything iii puts on the kernel command line before msb_krun
/// builds it. msb_krun writes each pair as ` KEY="VALUE"` and only accepts
/// printable ASCII without `"` (0.1.16 panicked the boot, MOT-5493; 0.1.42
/// fails the build). Checking here first adds the size budget and an error
/// that names the key, never the value.
fn validate_cmdline_env(env: &[(String, String)]) -> Result<(), String> {
    for (key, value) in env {
        if !cmdline_carries(key) || key.contains(' ') {
            return Err(format!(
                "{key:?} cannot be passed to the VM: the kernel command line only carries \
                 printable ASCII names without spaces or quotes"
            ));
        }
        if !cmdline_carries(value) {
            return Err(format!(
                "the value of {key} cannot be passed to the VM: the kernel command line \
                 only carries printable ASCII without '\"'"
            ));
        }
    }
    let total: usize = env.iter().map(|(k, v)| k.len() + v.len() + 4).sum();
    if total > CMDLINE_ENV_BUDGET {
        return Err(format!(
            "iii's part of the VM kernel command line is {total} bytes, over the \
             {CMDLINE_ENV_BUDGET}-byte budget"
        ));
    }
    Ok(())
}

/// Boot the VM. Called from `main()` when `__vm-boot` is parsed.
/// This function does NOT return -- `krun_start_enter` replaces the process.
pub fn run(args: &VmBootArgs) -> ! {
    // Drain the launcher's env pipe before anything else can make us exit:
    // a launcher blocked writing a large frame must not outlive us.
    let stdin_env = if args.env_stdin {
        match read_env_stdin() {
            Ok(pairs) => pairs,
            Err(e) => {
                eprintln!("error: {e}");
                std::process::exit(1);
            }
        }
    } else {
        Vec::new()
    };

    if !std::path::Path::new(&args.rootfs).exists() {
        eprintln!("error: rootfs path does not exist: {}", args.rootfs);
        std::process::exit(1);
    }

    match boot_vm(args, stdin_env) {
        Ok(infallible) => match infallible {},
        Err(e) => {
            eprintln!("error: VM execution failed: {}", e);
            std::process::exit(1);
        }
    }
}

fn boot_vm(
    args: &VmBootArgs,
    stdin_env: Vec<(String, String)>,
) -> Result<std::convert::Infallible, String> {
    use msb_krun::VmBuilder;

    #[cfg(target_os = "linux")]
    check_kvm_available()?;

    raise_fd_limit();

    // Worker env: argv `--env` pairs (manual runs, tests) plus the frame a
    // launcher piped in with `--env-stdin`. Later entries win.
    let worker_env = args
        .env
        .iter()
        .filter_map(|kv| kv.split_once('='))
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .chain(stdin_env);

    // Pre-boot validation: ensure init binary is available either embedded or on-disk
    if !iii_filesystem::init::has_init() {
        let init_on_disk = std::path::Path::new(&args.rootfs).join("init.krun");
        if !init_on_disk.exists() {
            return Err(format!(
                "No init binary available. /init.krun not found in rootfs '{}' \
                 and no init binary is embedded in this build.\n\
                 Hint: rebuild sandbox-libkrun with --features embed-init.",
                args.rootfs
            ));
        }
    }

    if args.vcpus > u8::MAX as u32 {
        return Err(format!(
            "vcpus {} exceeds maximum {} for VmBuilder",
            args.vcpus,
            u8::MAX
        ));
    }

    let kernel = kernel()?;
    let passthrough_fs = root_share(args)?;

    let worker_cmd = build_worker_cmd(&args.exec, &args.arg);

    let hyperthreading = args.hyperthreading;
    let nested_virt = nested_virt_or_warn(args.nested_virt, msb_krun::nested_virt_supported);
    let mut builder = VmBuilder::new()
        .machine(|m| {
            m.vcpus(args.vcpus as u8)
                .memory_mib(args.ram as usize)
                .hyperthreading(hyperthreading)
                .nested_virt(nested_virt)
                // iii's guest kernel has no driver for msb_krun's private metrics device.
                .msb_metrics(false)
                // KVM's in-kernel IOAPIC gives x86_64 only 11 virtio IRQs, all of which a
                // default overlay worker with net already uses; no effect on other arches.
                .split_irqchip(true)
        })
        .kernel(|_| kernel)
        .fs(move |fs| fs.tag("/dev/root").custom(Box::new(passthrough_fs)));

    let mount_plan =
        build_virtiofs_mount_plan(&args.mount, &args.worker_mount, &args.worker_mount_readonly)?;
    let virtiofs_mount_env = mount_plan.env_var.clone();
    // Per-mount DAX window. 0 (the CLI default) skips the call so
    // msb_krun's built-in default applies; any positive value is
    // converted to bytes and set on every virtiofs attach.
    let shm_bytes_per_mount: usize =
        (args.virtiofs_shm_size_mib as usize).saturating_mul(1024 * 1024);
    let hidden = Hidden::of(&args.compose_state);
    for entry in mount_plan.entries {
        let custom = custom_share(
            &entry,
            args.source_sync.as_deref(),
            args.source_readonly.as_deref(),
            &hidden,
        )?;
        let VirtiofsMountEntry { tag, host_path, .. } = entry;
        builder = builder.fs(move |fs| {
            let mut fs = fs.tag(&tag);
            if shm_bytes_per_mount > 0 {
                fs = fs.shm_size(shm_bytes_per_mount);
            }
            match custom {
                Some(share) => fs.custom(share),
                None => fs.path(&host_path),
            }
        });
    }

    // Overlay mode is decided by the START path (which evaluated the feature
    // flag + the embedded-init capability handshake — same binary, so the
    // decision is authoritative) and passed down as --rootfs-mode + the
    // prebuilt --rootfs-lower erofs. We attach it here; the erofs is
    // built host-side in the start path, not in this detached child.
    let overlay_mode = args.rootfs_mode == "overlay" && args.rootfs_lower.is_some();
    if overlay_mode {
        let lower_img = args
            .rootfs_lower
            .clone()
            .expect("overlay_mode implies --rootfs-lower");
        eprintln!("iii: overlay base erofs -> /dev/vda: {lower_img}");
        // Disk attach ORDER is the guest device order: the lower MUST be the
        // first disk (/dev/vda) and the upper the second (/dev/vdb). iii-init
        // reads III_BLOCK_ROOT_LOWER=/dev/vda and III_BLOCK_ROOT_UPPER=/dev/vdb.
        builder = builder.disk(move |d| {
            d.path(&lower_img)
                .format(msb_krun::DiskImageFormat::Raw)
                .read_only(true)
        });
        if let Some(upper) = args.rootfs_upper.clone() {
            // Advisory flock guards the rw ext4 upper against a SECOND VM
            // attaching it concurrently (ext4 has no multi-mount protection →
            // silent corruption). The adapter stops the old VM before a
            // restart; this catches a concurrent same-worker start. The lock
            // fd is leaked so the lock is held for the VM's whole lifetime and
            // released automatically when this __vm-boot process exits.
            // ponytail: flock is per-host; a cross-host lock manager only if
            // workers ever share storage across machines.
            use std::os::unix::fs::OpenOptionsExt;
            use std::os::unix::io::AsRawFd;
            // The upper sits in a guest-writable dir: never follow a link there.
            match std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .custom_flags(libc::O_NOFOLLOW)
                .open(&upper)
            {
                Ok(lock) => {
                    // Bounded retry: on a restart, the old __vm-boot can be
                    // signalled but not yet reaped by the kernel, which has
                    // not yet dropped its leaked lock fd, so the first LOCK_NB here
                    // can lose the race against the dying VM. Retry for ~2s
                    // before giving up, so a normal restart doesn't surface as a
                    // spurious "already attached" that leaves the worker down. A
                    // genuine concurrent second start still fails after the
                    // window (the old VM never exits).
                    let mut waited_ms = 0u32;
                    let acquired = loop {
                        let rc =
                            unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
                        if rc == 0 {
                            break true;
                        }
                        if waited_ms >= 2000 {
                            break false;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(100));
                        waited_ms += 100;
                    };
                    if !acquired {
                        return Err(format!(
                            "overlay upper {upper} is still attached to a running VM after 2s; \
                             refusing to double-mount (concurrent start, or a prior VM that \
                             won't exit?)"
                        ));
                    }
                    std::mem::forget(lock);
                }
                Err(e) => return Err(format!("cannot lock overlay upper {upper}: {e}")),
            }
            eprintln!("iii: overlay writable upper -> /dev/vdb: {upper}");
            builder = builder.disk(move |d| {
                d.path(&upper)
                    .format(msb_krun::DiskImageFormat::Raw)
                    .read_only(false)
            });
        }
    }

    // 2 workers when the shell relay is active (benefits from
    // parallel read/write task scheduling); 1 otherwise (the network
    // runs fine on a single worker).
    let worker_threads = if args.shell_sock.is_some() { 2 } else { 1 };
    let tokio_rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(worker_threads)
        .enable_all()
        .build()
        .map_err(|e| format!("tokio runtime failed: {}", e))?;

    // Network plumbing is gated on `--network`. When disabled, no virtio-net
    // device is attached and the III_INIT_* env vars are left unset, so
    // iii-init's `configure_network()` short-circuits (network.rs:42-44).
    //
    // The triple is `Option<String>` so absence is explicit at the type level:
    // empty-string sentinels would silently turn `://localhost:` into `://:`
    // when the rewrite below ran with networking off (see `rewrite_localhost`).
    let (dns_nameserver, guest_ip, gateway_ip): (Option<String>, Option<String>, Option<String>) =
        if args.network {
            let net_cfg = iii_network::NetworkConfig {
                activity_file: args.net_activity_file.clone().map(std::path::PathBuf::from),
                events_file: args.net_events_file.clone().map(std::path::PathBuf::from),
                policy_file: args.net_policy_file.clone().map(std::path::PathBuf::from),
                ..Default::default()
            };
            let mut network = iii_network::SmoltcpNetwork::new(net_cfg, args.slot);
            network.start(tokio_rt.handle().clone());
            builder =
                builder.net(|net| net.mac(network.guest_mac()).custom(network.take_backend()));
            (
                Some(network.gateway_ipv4().to_string()),
                Some(network.guest_ipv4().to_string()),
                Some(network.gateway_ipv4().to_string()),
            )
        } else {
            (None, None, None)
        };

    // Skip the rewrite entirely when networking is off — no gateway exists,
    // and `localhost`/`127.0.0.1` resolve via the guest's loopback interface
    // unchanged.
    let rewrite_localhost =
        |s: &str| -> String { maybe_rewrite_localhost(s, gateway_ip.as_deref()) };
    let worker_cmd = rewrite_localhost(&worker_cmd);

    // Set up the shell-exec channel BEFORE constructing the exec
    // closure so `shell_port_env` reflects whether the host relay
    // actually started. Otherwise a failed `shell_relay::spawn` still
    // sets III_SHELL_PORT and the guest dispatcher spins on a port
    // nobody reads, silently breaking `sandbox::exec` for the VM's
    // lifetime. Fail-closed: on relay spawn failure, skip the env var
    // and drop the attached fd so the VM boots without the port.
    let mut shell_port_env = false;
    let mut guest_shell_fd: Option<i32> = None;
    let mut shell_sock_fingerprint: Option<crate::cli::shell_relay::ShellSocketFingerprint> = None;
    if let Some(sock_path) = args.shell_sock.clone() {
        let (host_end, guest_fd) = setup_port_socketpair()?;
        match crate::cli::shell_relay::spawn(
            tokio_rt.handle(),
            std::path::PathBuf::from(sock_path),
            host_end,
        ) {
            Ok(fp) => {
                shell_sock_fingerprint = Some(fp);
                guest_shell_fd = Some(guest_fd);
                shell_port_env = true;
            }
            Err(e) => {
                eprintln!(
                    "warning: shell relay failed to start ({e}). \
                     sandbox exec disabled; VM boots normally."
                );
                // `host_end` was moved into `shell_relay::spawn` and is
                // dropped on its Err path. Close our guest half so we
                // don't leak the fd for the __vm-boot process lifetime.
                unsafe {
                    libc::close(guest_fd);
                }
            }
        }
    }
    let mut source_sync_port_env = false;
    let mut guest_source_sync_fd: Option<i32> = None;
    if let Some(source_root) = args.source_sync.clone() {
        let (host_end, guest_fd) = setup_port_socketpair()?;
        match crate::cli::source_sync_host::spawn(std::path::PathBuf::from(source_root), host_end) {
            Ok(()) => {
                guest_source_sync_fd = Some(guest_fd);
                source_sync_port_env = true;
            }
            Err(error) => {
                eprintln!(
                    "warning: source sync failed to start ({error}). \
                     Host source changes will not reach the guest."
                );
                unsafe {
                    libc::close(guest_fd);
                }
            }
        }
    }
    // Worker env and command transport (MOT-5493). The kernel command line
    // is readable in the guest's `/proc/cmdline`, only carries printable
    // ASCII without quotes, and msb_krun refuses anything else. With an
    // embedded init, which is guaranteed to be this build's, both cross the
    // `iii.env` virtio-console port and iii-init exports them before
    // starting the worker. An on-disk init may predate the port, so that
    // case keeps the command line. Either way, whatever stays on the line is
    // validated below: a bad value is a clear error instead of a panic.
    let worker_env_pairs: Vec<(String, String)> = worker_env
        .map(|(key, value)| {
            let value = rewrite_localhost(&value);
            (key, value)
        })
        .collect();
    let use_env_port = iii_filesystem::init::has_init();
    let kv = |key: &str, value: &str| (key.to_string(), value.to_string());

    // iii-init's plumbing, in the order the old exec closure set it
    // (`split_vm_env` adds the worker command, the env and PATH).
    let mut plumbing: Vec<(String, String)> = Vec::new();
    // III_INIT_* are only meaningful when the smoltcp stack is wired up.
    // Leaving them unset makes iii-init's configure_network() a no-op.
    if let (Some(dns), Some(ip), Some(gw)) = (
        dns_nameserver.as_deref(),
        guest_ip.as_deref(),
        gateway_ip.as_deref(),
    ) {
        plumbing.push(kv("III_INIT_DNS", dns));
        plumbing.push(kv("III_INIT_IP", ip));
        plumbing.push(kv("III_INIT_GW", gw));
        plumbing.push(kv("III_INIT_CIDR", "30"));
    }
    if let Some(bytes) = worker_mem_bytes(args) {
        plumbing.push(kv("III_WORKER_MEM_BYTES", &bytes.to_string()));
    }
    // Overlay rootfs: tell iii-init to build `/` from the read-only base
    // disk (/dev/vda) + a writable upper instead of the virtiofs root.
    // The upper is a pre-formatted ext4 image on /dev/vdb (materialized
    // host-side from the embedded golden image) when one was attached;
    // iii-init mounts it as-is (no in-guest format). When absent (dev
    // builds without the embedded golden), fall back to a non-persistent
    // tmpfs upper so the overlay still boots — deps just don't persist.
    if overlay_mode {
        plumbing.push(kv("III_BLOCK_ROOT_LOWER", "/dev/vda"));
        plumbing.push(kv("III_BLOCK_ROOT_LOWER_FSTYPE", "erofs"));
        if args.rootfs_upper.is_some() {
            plumbing.push(kv("III_BLOCK_ROOT_UPPER", "/dev/vdb"));
            plumbing.push(kv("III_BLOCK_ROOT_UPPER_FSTYPE", "ext4"));
        } else {
            plumbing.push(kv("III_BLOCK_ROOT_UPPER", "tmpfs"));
        }
    }
    // iii-init starts the worker in this directory, in its own process group.
    plumbing.push(kv("III_WORKER_WORKDIR", &args.workdir));
    if shell_port_env {
        plumbing.push(kv(
            "III_SHELL_PORT",
            iii_supervisor::shell_protocol::SHELL_PORT_NAME,
        ));
    }
    if source_sync_port_env {
        plumbing.push(kv(
            "III_SOURCE_SYNC_PORT",
            iii_supervisor::source_sync::SOURCE_SYNC_PORT_NAME,
        ));
        plumbing.push(kv("III_SOURCE_SYNC_ROOT", "/workspace"));
        plumbing.push(kv("III_SOURCE_SYNC_READY", "/run/iii/source-ready"));
    }
    if !virtiofs_mount_env.is_empty() {
        plumbing.push(kv("III_VIRTIOFS_MOUNTS", &virtiofs_mount_env));
    }

    let VmEnvPlan {
        cmdline: cmdline_env,
        frame,
    } = split_vm_env(plumbing, worker_env_pairs, &worker_cmd, use_env_port);
    let mut guest_env_fd: Option<i32> = None;
    if let Some(frame_env) = frame {
        let frame = iii_supervisor::env_channel::encode_frame(&frame_env)
            .map_err(|e| format!("cannot pass the worker environment to the VM: {e}"))?;
        let (host_end, guest_fd) = setup_port_socketpair()?;
        spawn_env_writer(host_end, frame)?;
        guest_env_fd = Some(guest_fd);
    }

    // msb_krun also writes the workdir there, as KRUN_WORKDIR. It is not
    // quoted, so a space splits it into a stray token. That is harmless and
    // deliberately not rejected (it would refuse workdirs that boot today):
    // nothing in the guest reads KRUN_WORKDIR, and iii-init takes the
    // worker's directory from III_WORKER_WORKDIR, which is quoted.
    let mut on_cmdline = cmdline_env.clone();
    on_cmdline.push(kv("KRUN_WORKDIR", &args.workdir));
    validate_cmdline_env(&on_cmdline).map_err(|e| {
        if use_env_port {
            e
        } else {
            format!(
                "{e}. This init binary predates the iii.env channel; a sandbox-libkrun \
                 built with an embedded init sends the worker env and command over it instead"
            )
        }
    })?;

    let nofile_limit = args.nofile_limit;

    builder = builder.exec(|mut e| {
        e = e.path("/init.krun").workdir(&args.workdir);
        // Bound the open-file table for the guest worker from the host
        // builder. iii-init also calls setrlimit(RLIMIT_NOFILE) as its
        // first act, but KRUN_RLIMITS is applied by init.krun before
        // iii-init's Rust code runs — belt-and-suspenders for fds opened
        // during dynamic loader setup and early allocator state.
        // nofile_limit=0 means "let the guest rlimit::raise_nofile path
        // own it" and skips the call.
        if nofile_limit > 0 {
            e = e.rlimit("RLIMIT_NOFILE", nofile_limit, nofile_limit);
        }
        for (key, value) in &cmdline_env {
            e = e.env(key, value);
        }
        e
    });

    // Configure the console device: each `port(name, fd, fd)` adds a named
    // virtio-console port backed by the guest-side end of a socketpair
    // (msb_krun builder.rs:367-391).
    // Shell-exec channel was already set up above (before the exec
    // closure was built) so `shell_port_env` correctly reflects whether
    // the relay actually spawned. `guest_shell_fd` is `Some` only when
    // spawn succeeded; on Err we dropped the guest fd to fail closed.

    builder = builder.console(move |mut c| {
        if let Some(fd) = guest_shell_fd {
            c = c.port(iii_supervisor::shell_protocol::SHELL_PORT_NAME, fd, fd);
        }
        if let Some(fd) = guest_source_sync_fd {
            c = c.port(iii_supervisor::source_sync::SOURCE_SYNC_PORT_NAME, fd, fd);
        }
        if let Some(fd) = guest_env_fd {
            c = c.port(iii_supervisor::env_channel::ENV_PORT_NAME, fd, fd);
        }
        c
    });

    // Register VM-exit cleanup for the shell socket.
    if let Some(fp) = shell_sock_fingerprint {
        builder = builder.on_exit(move |exit_code| {
            // Only unlink the shell socket if it's still the one we
            // bound — a fast `stop → start` can let a new VM rebind
            // the same path before this hook fires. The fingerprint
            // check makes stale unlinks a no-op.
            fp.remove_if_unchanged();
            if exit_code != 0 {
                eprintln!("  VM exited with code {}", exit_code);
            }
        });
    }

    let vm = builder
        .build()
        .map_err(|e| format!("VM build failed: {}", e))?;

    // Capture an exit handle BEFORE `enter()` moves `vm`. SIGTERM or
    // SIGINT delivered to this __vm-boot process now triggers the
    // VMM's shutdown path (event-loop reads the exit eventfd, notifies
    // on_exit observers, `_exit`s with the current exit code), so the
    // on_exit closure installed above unlinks the shell socket.
    // Nothing reaches the guest: the worker gets no SIGTERM and
    // iii-init's sync-on-exit does not run, so guest writes still in
    // its page cache (the ext4 upper) are lost.
    // shortcut: there is no host-to-iii-init shutdown port; add one if a
    // stop must flush the guest.
    //
    // Register the two signal streams SYNCHRONOUSLY before spawning
    // the awaiter task. Doing registration inside the spawned task
    // leaves a race window: SIGTERM arriving between `spawn` and the
    // task's first poll hits the default action (process kill).
    // Registering via `block_on` here closes that window — once the
    // block_on returns, the runtime's signal driver is already
    // listening; the spawned task just awaits the notification.
    let exit_handle_for_signals = vm.exit_handle();
    let signals_registered: Result<
        (tokio::signal::unix::Signal, tokio::signal::unix::Signal),
        std::io::Error,
    > = tokio_rt.block_on(async {
        use tokio::signal::unix::{SignalKind, signal};
        let sigterm = signal(SignalKind::terminate())?;
        let sigint = signal(SignalKind::interrupt())?;
        Ok((sigterm, sigint))
    });
    if let Ok((mut sigterm, mut sigint)) = signals_registered {
        tokio_rt.spawn(async move {
            tokio::select! {
                _ = sigterm.recv() => {}
                _ = sigint.recv() => {}
            }
            // `trigger` is async-signal-safe and idempotent per
            // msb_krun's ExitHandle docs — repeat fires after shutdown
            // has already begun are no-ops.
            exit_handle_for_signals.trigger();
        });
    } else {
        eprintln!(
            "  warning: failed to register SIGTERM/SIGINT handlers; \
             `stop` will fall back to abrupt SIGTERM kills."
        );
    }

    // Lifeline cascade: the adapter attaches a lifeline pipe to every VM it
    // boots, so tear the VM down the instant the adapter dies — ANY death,
    // SIGKILL included. Without this, VMs are session leaders that nothing
    // ever reaps once their adapter is gone. Routed through the same
    // ExitHandle as SIGTERM/SIGINT so the on_exit cleanup (shell socket
    // fingerprint) runs instead of an abrupt process::exit. Plain OS
    // threads, because libkrun owns the main thread once `enter()` runs; if
    // the spawner died during boot the first read/poll fires immediately.
    // The spawner-pid poll backstops the one lifeline failure mode (a write
    // end leaked through the macOS non-atomic CLOEXEC window delaying EOF).
    #[cfg(unix)]
    {
        if let Some(fd) = crate::daemon_exit::take_early_lifeline() {
            let handle = vm.exit_handle();
            std::thread::spawn(move || {
                if crate::daemon_exit::blocking_wait_lifeline_eof(fd) {
                    shut_down_vm(|| handle.trigger(), "spawner lifeline closed");
                }
            });
        }
        if let Some(pid) = crate::daemon_exit::early_spawner_pid() {
            let handle = vm.exit_handle();
            std::thread::spawn(move || {
                crate::daemon_exit::blocking_wait_pid_gone(pid);
                shut_down_vm(|| handle.trigger(), &format!("spawner pid {pid} exited"));
            });
        }
    }

    let vcpu_label = if args.vcpus == 1 { "vCPU" } else { "vCPUs" };
    eprintln!(
        "  Booting VM ({} {}, {} MiB RAM)...",
        args.vcpus, vcpu_label, args.ram
    );
    vm.enter().map_err(|e| format!("VM enter failed: {}", e))
}

/// msb_krun refuses to boot a VM that asks for nested virtualization on a host
/// without it (Linux ARM64 always), so drop the opt-in with a warning instead.
fn nested_virt_or_warn(requested: bool, supported: impl FnOnce() -> std::io::Result<bool>) -> bool {
    requested
        && match supported() {
            Ok(true) => true,
            other => {
                eprintln!("iii: --nested-virt ignored, the host cannot provide it ({other:?})");
                false
            }
        }
}

/// The spawner is gone: shut the VM down, then say why. A worker
/// VM's stderr is a pipe the dead spawner read, so `eprintln!` would panic on
/// EPIPE and end this watcher before the trigger, leaving the VM running.
#[cfg(unix)]
fn shut_down_vm(trigger: impl FnOnce(), why: &str) {
    use std::io::Write;
    trigger();
    let _ = writeln!(std::io::stderr(), "vm-boot: {why}; shutting down VM");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// macOS: the kernel is the one linked into the binary, with no path,
    /// whatever `III_LIBKRUNFW_PATH` or `~/.iii/lib` holds.
    #[cfg(target_os = "macos")]
    #[test]
    fn macos_boots_the_linked_kernel_only() {
        let _home = crate::cli::test_support::TempHome::new();
        let prior = std::env::var_os("III_LIBKRUNFW_PATH");
        let lib = dirs::home_dir().unwrap().join(".iii/lib");
        crate::cli::rootfs_cache::private_folder(&lib, "lib").unwrap();
        let file = lib.join(crate::cli::firmware::constants::libkrunfw_filename());
        std::fs::write(&file, b"fixture").unwrap();
        // SAFETY: `TempHome` holds TEST_HOME_LOCK, which serializes env changes.
        unsafe { std::env::set_var("III_LIBKRUNFW_PATH", &file) };
        let shown = kernel().map(|k| format!("{k:?}"));
        match prior {
            // SAFETY: as above.
            Some(v) => unsafe { std::env::set_var("III_LIBKRUNFW_PATH", v) },
            None => unsafe { std::env::remove_var("III_LIBKRUNFW_PATH") },
        }
        match (shown, cfg!(has_static_kernel)) {
            (Ok(k), true) => assert!(
                k.contains("krunfw_path: None") && k.contains("init_path: Some(\"/init.krun\")"),
                "{k}"
            ),
            (Err(why), false) => assert!(why.contains("embed-libkrunfw"), "{why}"),
            other => panic!("{other:?}"),
        }
    }

    /// Round 4: the kernel loads libkrunfw only by the full path of a
    /// checked copy. With none, the boot fails with the reason, which names
    /// no path; never a kernel without a path (a load by name). A relative
    /// III_LIBKRUNFW_PATH is refused.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_kernel_loads_only_a_checked_copy_by_its_full_path() {
        use std::os::unix::fs::PermissionsExt;
        let _home = crate::cli::test_support::TempHome::new();
        let prior = std::env::var_os("III_LIBKRUNFW_PATH");
        // SAFETY: `TempHome` holds TEST_HOME_LOCK, which serializes env changes.
        unsafe { std::env::remove_var("III_LIBKRUNFW_PATH") };
        let lib = dirs::home_dir().unwrap().join(".iii/lib");
        crate::cli::rootfs_cache::private_folder(&lib, "lib").unwrap();
        let name = crate::cli::firmware::constants::libkrunfw_filename();
        let file = lib.join(&name);
        std::fs::write(&file, b"fixture").unwrap();
        let chmod = |m| std::fs::set_permissions(&file, std::fs::Permissions::from_mode(m));
        let shown = |k: Result<msb_krun::KernelBuilder, String>| k.map(|k| format!("{k:?}"));
        chmod(0o755).unwrap();
        let strict = shown(kernel());
        chmod(0o775).unwrap();
        let lax = shown(kernel());
        chmod(0o755).unwrap();
        // SAFETY: as above.
        unsafe { std::env::set_var("III_LIBKRUNFW_PATH", &name) };
        let relative = shown(kernel());
        match prior {
            // SAFETY: as above.
            Some(v) => unsafe { std::env::set_var("III_LIBKRUNFW_PATH", v) },
            None => unsafe { std::env::remove_var("III_LIBKRUNFW_PATH") },
        }
        let strict = strict.unwrap();
        assert!(
            strict.contains(&format!("krunfw_path: Some({file:?})"))
                && strict.contains("init_path: Some(\"/init.krun\")"),
            "{strict}"
        );
        match lax {
            // A system copy: by its full path too.
            Ok(other) => assert!(
                !other.contains("krunfw_path: None") && !other.contains(lib.to_str().unwrap()),
                "{other}"
            ),
            Err(text) => assert_eq!(
                text,
                format!(
                    "libkrunfw is not available: the firmware folder `~/.iii/lib` holds \
                     `{name}`, which another user owns or the group or others can write; \
                     remove it; no other copy is in III_LIBKRUNFW_PATH or a system library \
                     folder"
                )
            ),
        }
        assert_eq!(
            relative.unwrap_err(),
            "III_LIBKRUNFW_PATH is not an absolute path; set it to the full path of libkrunfw \
             or of its folder"
        );
    }

    #[test]
    fn nested_virt_is_dropped_when_the_host_cannot_provide_it() {
        assert!(nested_virt_or_warn(true, || Ok(true)));
        assert!(!nested_virt_or_warn(true, || Ok(false)));
        assert!(!nested_virt_or_warn(true, || Err(std::io::Error::other(
            "no /dev/kvm"
        ))));
        assert!(!nested_virt_or_warn(false, || panic!(
            "probed the host without a request"
        )));
    }

    #[test]
    fn worker_vm_caps_its_worker_at_three_quarters_of_the_ram() {
        use clap::Parser;

        #[derive(Parser)]
        struct TestCli {
            #[command(flatten)]
            args: VmBootArgs,
        }

        let at = |ram: &str| {
            let cli = TestCli::parse_from([
                "test",
                "--rootfs",
                "/tmp/rootfs",
                "--exec",
                "/usr/bin/node",
                "--ram",
                ram,
            ]);
            worker_mem_bytes(&cli.args)
        };
        assert_eq!(at("1024"), Some(768 << 20));
        assert_eq!(at("64"), Some(128 << 20));
    }

    #[test]
    fn test_vm_boot_args_parse() {
        use clap::Parser;

        #[derive(Parser)]
        struct TestCli {
            #[command(flatten)]
            args: VmBootArgs,
        }

        let cli = TestCli::parse_from([
            "test",
            "--rootfs",
            "/tmp/rootfs",
            "--exec",
            "/usr/bin/python3",
            "--workdir",
            "/workspace",
            "--vcpus",
            "4",
            "--ram",
            "1024",
            "--env",
            "FOO=bar",
            "--arg",
            "script.py",
        ]);

        assert_eq!(cli.args.rootfs, "/tmp/rootfs");
        assert_eq!(cli.args.exec, "/usr/bin/python3");
        assert_eq!(cli.args.workdir, "/workspace");
        assert_eq!(cli.args.vcpus, 4);
        assert_eq!(cli.args.ram, 1024);
        assert_eq!(cli.args.env, vec!["FOO=bar"]);
        assert_eq!(cli.args.arg, vec!["script.py"]);
    }

    #[test]
    fn test_shell_quote_safe_chars() {
        assert_eq!(shell_quote("simple"), "simple");
        assert_eq!(shell_quote("/usr/bin/node"), "/usr/bin/node");
    }

    #[test]
    fn test_shell_quote_unsafe_chars() {
        assert_eq!(shell_quote("has space"), "'has space'");
    }

    #[test]
    fn test_build_worker_cmd_no_args() {
        assert_eq!(build_worker_cmd("/usr/bin/node", &[]), "/usr/bin/node");
    }

    #[test]
    fn test_build_worker_cmd_with_args() {
        let args = vec![
            "script.js".to_string(),
            "--port".to_string(),
            "3000".to_string(),
        ];
        assert_eq!(
            build_worker_cmd("/usr/bin/node", &args),
            "/usr/bin/node script.js --port 3000"
        );
    }

    #[test]
    fn build_virtiofs_mount_plan_empty() {
        let plan = build_virtiofs_mount_plan(&[], &[], &[]).unwrap();
        assert!(plan.entries.is_empty());
        assert!(plan.env_var.is_empty());
    }

    #[test]
    fn build_virtiofs_mount_plan_single() {
        let plan =
            build_virtiofs_mount_plan(&["/host/proj:/workspace".to_string()], &[], &[]).unwrap();
        assert_eq!(plan.entries.len(), 1);
        assert_eq!(plan.entries[0].tag, "virtiofs_0");
        assert_eq!(plan.entries[0].host_path, "/host/proj");
        assert_eq!(plan.entries[0].guest_path, "/workspace");
        assert_eq!(plan.env_var, "virtiofs_0=/workspace");
    }

    #[test]
    fn build_virtiofs_mount_plan_multiple_preserves_order_and_indexes_tags() {
        let plan = build_virtiofs_mount_plan(
            &["/host/a:/b".to_string(), "/host/c:/d".to_string()],
            &[],
            &[],
        )
        .unwrap();
        assert_eq!(plan.entries.len(), 2);
        assert_eq!(plan.entries[0].tag, "virtiofs_0");
        assert_eq!(plan.entries[0].host_path, "/host/a");
        assert_eq!(plan.entries[0].guest_path, "/b");
        assert_eq!(plan.entries[1].tag, "virtiofs_1");
        assert_eq!(plan.entries[1].host_path, "/host/c");
        assert_eq!(plan.entries[1].guest_path, "/d");
        assert_eq!(plan.env_var, "virtiofs_0=/b;virtiofs_1=/d");
    }

    #[test]
    fn build_virtiofs_mount_plan_rejects_missing_colon() {
        let err = build_virtiofs_mount_plan(&["/host/noguest".to_string()], &[], &[]).unwrap_err();
        assert!(err.contains("Invalid mount format"));
    }

    #[test]
    fn build_virtiofs_mount_plan_rejects_empty_host() {
        let err = build_virtiofs_mount_plan(&[":/guest".to_string()], &[], &[]).unwrap_err();
        assert!(err.contains("Invalid mount format"));
    }

    #[test]
    fn build_virtiofs_mount_plan_rejects_empty_guest() {
        let err = build_virtiofs_mount_plan(&["/host:".to_string()], &[], &[]).unwrap_err();
        assert!(err.contains("Invalid mount format"));
    }

    /// Guest root can remount the source tag after dev-run.sh unmounts it,
    /// so the share itself must refuse writes to the host project.
    #[test]
    fn source_sync_share_refuses_guest_writes() {
        use iii_filesystem::Extensions;

        let project = tempfile::tempdir().unwrap();
        std::fs::write(project.path().join("a"), b"src").unwrap();
        let host = project.path().to_str().unwrap();
        let plan = build_virtiofs_mount_plan(
            &[
                format!("{host}:/mnt/host-src"),
                "/elsewhere:/opt/iii".to_string(),
            ],
            &[],
            &[],
        )
        .unwrap();

        assert!(
            custom_share(&plan.entries[1], Some(host), None, &Hidden::default())
                .unwrap()
                .is_none()
        );
        assert!(
            custom_share(&plan.entries[0], None, None, &Hidden::default())
                .unwrap()
                .is_none()
        );
        // A build VM's read-only copy of the source gets the same backend.
        assert!(
            custom_share(&plan.entries[0], None, Some(host), &Hidden::default())
                .unwrap()
                .is_some()
        );
        let fs = custom_share(&plan.entries[0], Some(host), None, &Hidden::default())
            .unwrap()
            .expect("the source-sync share gets its own backend");
        fs.init(FsOptions::empty()).unwrap();
        let ctx = Context {
            uid: 0,
            gid: 0,
            pid: 1,
        };
        let name = std::ffi::CString::new(".git").unwrap();
        let err = fs
            .mkdir(ctx, 1, &name, 0o755, 0, Extensions::default())
            .err()
            .expect("mkdir on the source share must fail");
        assert_eq!(err.raw_os_error(), Some(30), "expected EROFS, got {err:?}");
        let a = fs
            .lookup(ctx, 1, &std::ffi::CString::new("a").unwrap())
            .unwrap();
        let err = fs
            .open(ctx, a.inode, false, libc::O_RDWR as u32)
            .expect_err("a writable open on the source share must fail");
        assert_eq!(err.raw_os_error(), Some(30), "expected EROFS, got {err:?}");
        let entries: Vec<_> = std::fs::read_dir(project.path()).unwrap().collect();
        assert_eq!(entries.len(), 1);
        assert_eq!(std::fs::read(project.path().join("a")).unwrap(), b"src");
    }

    fn share_listing(fs: &dyn DynFileSystem, ino: u64, plus: bool) -> Vec<Vec<u8>> {
        let ctx = Context {
            uid: 0,
            gid: 0,
            pid: 1,
        };
        let (handle, _) = fs.opendir(ctx, ino, 0).unwrap();
        let handle = handle.unwrap();
        let mut names = Vec::new();
        if plus {
            fs.readdirplus_for_each(ctx, ino, handle, 64 * 1024, 0, &mut |d, _| {
                names.push(d.name.to_vec());
                Ok(1)
            })
        } else {
            fs.readdir_for_each(ctx, ino, handle, 64 * 1024, 0, &mut |d| {
                names.push(d.name.to_vec());
                Ok(1)
            })
        }
        .unwrap();
        fs.releasedir(ctx, ino, 0, handle).unwrap();
        names
    }

    /// dev-run.sh copies the whole share root into /workspace, so the share
    /// must not list the virtual init.krun that PassthroughFs adds there in
    /// `embed-init` builds (the backend alone does: checked below).
    #[test]
    fn source_sync_share_does_not_list_init_krun() {
        let project = tempfile::tempdir().unwrap();
        std::fs::write(project.path().join("a"), b"src").unwrap();
        let host = project.path().to_str().unwrap();
        let plan = build_virtiofs_mount_plan(&[format!("{host}:/mnt/host-src")], &[], &[]).unwrap();
        let fs = source_share(&plan.entries[0], Some(host), None, &Hidden::default())
            .unwrap()
            .unwrap();
        fs.init(FsOptions::empty()).unwrap();
        let init = b"init.krun".to_vec();
        for plus in [false, true] {
            let names = share_listing(&fs, 1, plus);
            assert!(names.contains(&b"a".to_vec()), "{names:?}");
            assert!(!names.contains(&init), "readdirplus={plus}: {names:?}");
            assert_eq!(
                share_listing(&fs.0, 1, plus).contains(&init),
                iii_filesystem::init::has_init(),
                "the backend lists init.krun only with an embedded init"
            );
        }
    }

    /// Guest root can mount the source tag again and `.iii` holds the project's
    /// token, so the share must not answer for that name, at any depth or in
    /// any case, and must leave no inode for it behind.
    #[test]
    fn source_sync_share_hides_compose_state() {
        use std::{ffi::CString, os::unix::fs::symlink};

        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        for dir in [".iii", "sub/.iii", "cased/.III"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
            std::fs::write(root.join(dir).join("secret"), b"token").unwrap();
        }
        std::fs::write(root.join("sibling"), b"src").unwrap();
        std::fs::write(root.join("sub/sibling"), b"src").unwrap();
        symlink(".iii", root.join("link")).unwrap();

        let host = root.to_str().unwrap();
        let plan = build_virtiofs_mount_plan(&[format!("{host}:/mnt/host-src")], &[], &[]).unwrap();
        let fs = source_share(&plan.entries[0], Some(host), None, &Hidden::default())
            .unwrap()
            .unwrap();
        fs.init(FsOptions::empty()).unwrap();
        let ctx = Context {
            uid: 0,
            gid: 0,
            pid: 1,
        };
        let lookup = |parent, name: &str| fs.lookup(ctx, parent, &CString::new(name).unwrap());
        let sub = lookup(1, "sub").unwrap().inode;
        let cased = lookup(1, "cased").unwrap().inode;

        for (dir, name) in [
            (1, ".iii"),
            (1, ".III"),
            (1, ".iIi"),
            (sub, ".iii"),
            (sub, ".III"),
            (cased, ".III"),
            (cased, ".iii"),
        ] {
            let errno = lookup(dir, name).err().and_then(|e| e.raw_os_error());
            assert_eq!(errno, Some(libc::ENOENT), "{name}");
        }
        // A name is one path component: the backend refuses anything else.
        for name in ["./.iii", ".iii/secret", "sub/.iii"] {
            assert!(lookup(1, name).is_err(), "{name}");
        }
        for plus in [false, true] {
            for dir in [1, sub, cased] {
                let names = share_listing(&fs, dir, plus);
                assert!(
                    !names.iter().any(|n| n.eq_ignore_ascii_case(b".iii")),
                    "readdirplus={plus}: {names:?}"
                );
            }
            for dir in [1, sub] {
                let names = share_listing(&fs, dir, plus);
                assert!(names.contains(&b"sibling".to_vec()), "{names:?}");
            }
        }
        lookup(1, "sibling").unwrap();
        lookup(sub, "sibling").unwrap();

        // READDIRPLUS looks an entry up before its callback sees it. That
        // reference must not outlive the listing: the guest could name the inode.
        let hidden =
            fs.0.lookup(ctx, 1, &CString::new(".iii").unwrap())
                .unwrap()
                .inode;
        fs.0.forget(ctx, hidden, 1);
        assert!(
            fs.getattr(ctx, hidden, None).is_err(),
            "a listing left the .iii inode in the backend's table"
        );

        // The guest kernel walks a symlink itself, which ends at the lookup
        // above; the backend never follows one.
        let link = lookup(1, "link").unwrap().inode;
        assert_eq!(fs.readlink(ctx, link).unwrap(), b".iii");
        assert!(fs.open(ctx, link, false, libc::O_RDONLY as u32).is_err());
        assert!(fs.opendir(ctx, link, 0).is_err());
    }

    /// `.iii` a symlink to `<project>/real`: the source share and a read-only
    /// worker mount hide `real`, and the state folders in it, by identity, in
    /// lookup and both listings, with no inode left behind, and refuse to open
    /// one by inode number. A plain project's other folders stay listed and
    /// reachable.
    #[test]
    fn read_only_shares_hide_compose_state_under_any_name() {
        use std::{ffi::CString, os::unix::fs::symlink};

        let t = tempfile::tempdir().unwrap();
        let t = t.path().canonicalize().unwrap();
        let ctx = Context {
            uid: 0,
            gid: 0,
            pid: 1,
        };
        for linked in [true, false] {
            let project = t.join(if linked { "linked" } else { "plain" });
            let state = if linked { "real" } else { ".iii" };
            std::fs::create_dir_all(project.join(state).join("compose/default")).unwrap();
            std::fs::write(
                project.join(state).join("compose/default/state.json"),
                b"token",
            )
            .unwrap();
            std::fs::create_dir_all(project.join("src")).unwrap();
            std::fs::write(project.join("src/main.py"), b"src").unwrap();
            if linked {
                symlink("real", project.join(".iii")).unwrap();
            }
            let hidden = Hidden::of(&[project.join(".iii").display().to_string()]);
            let host = project.to_str().unwrap();
            let plan = build_virtiofs_mount_plan(
                &[format!("{host}:/mnt/host-src")],
                &[],
                &[format!("{host}:/data")],
            )
            .unwrap();
            let source = source_share(&plan.entries[0], Some(host), None, &hidden)
                .unwrap()
                .unwrap();
            let worker = worker_share(&plan.entries[1], &hidden).unwrap();
            for fs in [&source as &dyn DynFileSystem, worker.as_ref()] {
                fs.init(FsOptions::empty()).unwrap();
                let lookup =
                    |parent, name: &str| fs.lookup(ctx, parent, &CString::new(name).unwrap());
                for name in [state, ".iii"] {
                    let errno = lookup(1, name).err().and_then(|e| e.raw_os_error());
                    assert_eq!(errno, Some(libc::ENOENT), "{project:?}: {name}");
                }
                for plus in [false, true] {
                    let names = share_listing(fs, 1, plus);
                    assert!(!names.contains(&state.as_bytes().to_vec()), "{names:?}");
                    assert!(names.contains(&b"src".to_vec()), "{names:?}");
                }
                let src = lookup(1, "src").unwrap().inode;
                lookup(src, "main.py").unwrap();
                assert_eq!(share_listing(fs, src, true), [b"main.py".to_vec()]);
            }
            // Hiding it left no reference behind in the backend.
            let name = |n: &str| CString::new(n).unwrap();
            let dir = source.0.lookup(ctx, 1, &name(state)).unwrap().inode;
            source.0.forget(ctx, dir, 1);
            assert!(source.0.getattr(ctx, dir, None).is_err(), "{project:?}");
            // The same inodes on another device are other folders.
            let elsewhere = Hidden(hidden.0.iter().map(|&(dev, ino)| (dev + 1, ino)).collect());
            let fs = source_share(&plan.entries[0], Some(host), None, &elsewhere)
                .unwrap()
                .unwrap();
            fs.init(FsOptions::empty()).unwrap();
            if linked {
                fs.lookup(ctx, 1, &name(state)).unwrap();
                for plus in [false, true] {
                    let names = share_listing(&fs, 1, plus);
                    assert!(names.contains(&state.as_bytes().to_vec()), "{names:?}");
                }
            }
            // The backend's own lookups hand out the inode numbers a guest could
            // name: the share refuses to open them, and to look up below them.
            let fs = source_share(&plan.entries[0], Some(host), None, &hidden)
                .unwrap()
                .unwrap();
            fs.init(FsOptions::empty()).unwrap();
            let dir = fs.0.lookup(ctx, 1, &name(state)).unwrap().inode;
            let compose = fs.0.lookup(ctx, dir, &name("compose")).unwrap().inode;
            let default = fs.0.lookup(ctx, compose, &name("default")).unwrap().inode;
            for ino in [dir, compose, default] {
                let errno = fs.opendir(ctx, ino, 0).err().and_then(|e| e.raw_os_error());
                assert_eq!(errno, Some(libc::ENOENT), "{project:?}: {ino}");
            }
            let errno = fs.lookup(ctx, dir, &name("compose")).err();
            assert_eq!(errno.and_then(|e| e.raw_os_error()), Some(libc::ENOENT));
            let errno = fs.lookup(ctx, compose, &name("default")).err();
            assert_eq!(errno.and_then(|e| e.raw_os_error()), Some(libc::ENOENT));
        }
    }

    /// A listed folder is matched by its identity, whatever inode number the
    /// listing gives it (at a mount point, the covered folder's); an entry the
    /// listing calls a file is not looked up.
    #[test]
    fn a_listed_folder_is_matched_by_identity_not_its_listed_inode() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("real/compose/default")).unwrap();
        std::os::unix::fs::symlink("real", root.join(".iii")).unwrap();
        let hidden = Hidden::of(&[root.join(".iii").display().to_string()]);
        let ctx = Context {
            uid: 0,
            gid: 0,
            pid: 1,
        };
        let fs = ReadOnlyShareFs(
            passthrough_share(root.to_str().unwrap(), true).unwrap(),
            hidden,
        );
        fs.init(FsOptions::empty()).unwrap();
        for (type_, hides) in [
            (libc::DT_DIR, true),
            (libc::DT_UNKNOWN, true),
            (libc::DT_REG, false),
        ] {
            let listed = DirEntry {
                ino: u64::MAX,
                offset: 0,
                type_: type_.into(),
                name: b"real",
            };
            assert_eq!(fs.hides_listed(ctx, 1, &listed), hides, "d_type {type_}");
        }
    }

    /// `/proc` is a mount point: a listing of `/` gives the inode of the folder
    /// it covers, not procfs's own, as a bind mount of `.iii` at
    /// `<project>/alias` would. With procfs's identity hidden, neither listing
    /// nor a lookup shows it, and the other folders stay.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_hidden_folder_at_a_mount_point_is_not_listed() {
        use std::os::unix::fs::{DirEntryExt, MetadataExt};

        let proc = std::fs::metadata("/proc").unwrap();
        let listed = std::fs::read_dir("/")
            .unwrap()
            .flatten()
            .find(|e| e.file_name() == "proc")
            .map(|e| e.ino());
        if listed.is_none_or(|ino| ino == proc.ino()) {
            eprintln!("/proc lists its own inode here: not a mount point to check");
            return;
        }
        let ctx = Context {
            uid: 0,
            gid: 0,
            pid: 1,
        };
        let hidden = Hidden(Arc::from([(proc.dev(), proc.ino())]));
        let fs = ReadOnlyShareFs(passthrough_share("/", true).unwrap(), hidden);
        fs.init(FsOptions::empty()).unwrap();
        for plus in [false, true] {
            let names = share_listing(&fs, 1, plus);
            assert!(
                !names.contains(&b"proc".to_vec()),
                "readdirplus={plus}: {names:?}"
            );
            assert!(
                names.contains(&b"etc".to_vec()),
                "readdirplus={plus}: {names:?}"
            );
        }
        let errno = fs
            .lookup(ctx, 1, c"proc")
            .err()
            .and_then(|e| e.raw_os_error());
        assert_eq!(errno, Some(libc::ENOENT));
        fs.lookup(ctx, 1, c"etc").unwrap();
    }

    #[test]
    fn build_virtiofs_mount_plan_appends_worker_mounts() {
        let plan = build_virtiofs_mount_plan(
            &["/host/a:/b".to_string()],
            &["/host/data:/data".to_string()],
            &["/host/clients:/worker-clients".to_string()],
        )
        .unwrap();
        let kinds: Vec<_> = plan
            .entries
            .iter()
            .map(|e| (e.worker, e.read_only))
            .collect();
        assert_eq!(kinds, [(false, false), (true, false), (true, true)]);
        assert_eq!(plan.entries[2].tag, "virtiofs_2");
        assert_eq!(plan.entries[2].host_path, "/host/clients");
        assert_eq!(
            plan.env_var,
            "virtiofs_0=/b;virtiofs_1=/data;virtiofs_2=/worker-clients"
        );
        for (rw, ro) in [
            (vec!["/host:".to_string()], vec![]),
            (vec![], vec!["/host:".to_string()]),
        ] {
            let err = build_virtiofs_mount_plan(&[], &rw, &ro).unwrap_err();
            assert!(err.contains("Invalid mount format"), "{err}");
        }
    }

    /// A worker's writable mount of the source dir stays writable: the source
    /// dirs' rule is for the VM's own `--mount` of them only.
    #[test]
    fn a_writable_worker_mount_of_the_source_dir_stays_writable() {
        use std::ffi::CString;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().canonicalize().unwrap();
        let host = path.to_str().unwrap();
        let plan = build_virtiofs_mount_plan(
            &[format!("{host}:/mnt/host-src")],
            &[format!("{host}:/data")],
            &[format!("{host}:/worker-clients")],
        )
        .unwrap();
        let ctx = Context {
            uid: 0,
            gid: 0,
            pid: 1,
        };
        for (sync, readonly) in [(Some(host), None), (None, Some(host))] {
            for (i, writable) in [(0, false), (1, true), (2, false)] {
                let fs = custom_share(&plan.entries[i], sync, readonly, &Hidden::default())
                    .unwrap()
                    .expect("a source share or a worker mount");
                fs.init(FsOptions::empty()).unwrap();
                let name = CString::new(format!("d{i}")).unwrap();
                let made = fs.mkdir(ctx, 1, &name, 0o755, 0, Extensions::default());
                if writable {
                    made.unwrap_or_else(|e| panic!("entry {i}: {e}"));
                } else {
                    let err = made.err().expect("a read-only share");
                    assert_eq!(err.raw_os_error(), Some(30), "entry {i}");
                }
                assert_eq!(path.join(format!("d{i}")).is_dir(), writable, "entry {i}");
            }
            std::fs::remove_dir(path.join("d1")).unwrap();
        }
    }

    /// A worker mount serves a real `init.krun` at its root as a plain file,
    /// read-only or not: the host's bytes, in both listings, and, writable,
    /// unlink and create reach the host. The virtual init is the guest
    /// root's, not a worker mount's.
    #[test]
    fn a_worker_mount_serves_a_real_init_krun_as_a_plain_file() {
        use std::ffi::CString;
        use std::os::unix::fs::FileExt;

        struct Sink(Vec<u8>);
        impl ZeroCopyWriter for Sink {
            fn write_from(
                &mut self,
                f: &std::fs::File,
                count: usize,
                off: u64,
            ) -> io::Result<usize> {
                let mut buf = vec![0u8; count];
                let n = f.read_at(&mut buf, off)?;
                self.0.extend_from_slice(&buf[..n]);
                Ok(n)
            }
        }
        let ctx = Context {
            uid: 0,
            gid: 0,
            pid: 1,
        };
        let name = CString::new("init.krun").unwrap();
        for read_only in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            let host = root.join("init.krun");
            std::fs::write(&host, b"host").unwrap();
            let spec = vec![format!("{}:/data", root.display())];
            let plan = if read_only {
                build_virtiofs_mount_plan(&[], &[], &spec)
            } else {
                build_virtiofs_mount_plan(&[], &spec, &[])
            };
            let fs = worker_share(&plan.unwrap().entries[0], &Hidden::default()).unwrap();
            fs.init(FsOptions::empty()).unwrap();

            let entry = fs.lookup(ctx, 1, &name).unwrap();
            let (handle, _) = fs
                .open(ctx, entry.inode, false, libc::O_RDONLY as u32)
                .unwrap();
            let mut sink = Sink(Vec::new());
            fs.read(
                ctx,
                entry.inode,
                handle.unwrap(),
                &mut sink,
                1 << 20,
                0,
                None,
                0,
            )
            .unwrap();
            assert_eq!(sink.0, b"host", "read_only={read_only}");
            for plus in [false, true] {
                let names = share_listing(&*fs, 1, plus);
                let inits = names.iter().filter(|n| *n == b"init.krun").count();
                assert_eq!(inits, 1, "read_only={read_only} plus={plus}: {names:?}");
            }
            if !read_only {
                fs.unlink(ctx, 1, &name).unwrap();
                assert!(!host.exists());
                fs.create(
                    ctx,
                    1,
                    &name,
                    0o644,
                    false,
                    libc::O_WRONLY as u32,
                    0,
                    Extensions::default(),
                )
                .unwrap();
                assert!(host.exists());
            }
        }
    }

    /// A worker mount's root is opened with no symlink in any part: one in
    /// the last part or a parent fails the boot with an error that names it.
    /// (The swap after admission: `worker_vm`'s tests.)
    #[test]
    fn a_worker_mount_with_a_symlink_in_any_part_fails_the_boot() {
        let t = tempfile::tempdir().unwrap();
        let t = t.path().canonicalize().unwrap();
        std::fs::create_dir_all(t.join("project/a/b")).unwrap();
        std::fs::create_dir_all(t.join("outside/b")).unwrap();
        std::os::unix::fs::symlink(t.join("outside/b"), t.join("project/last")).unwrap();
        std::os::unix::fs::symlink(t.join("outside"), t.join("project/parent")).unwrap();
        for read_only in [false, true] {
            let share = |host: &std::path::Path| {
                let spec = vec![format!("{}:/data", host.display())];
                let plan = if read_only {
                    build_virtiofs_mount_plan(&[], &[], &spec)
                } else {
                    build_virtiofs_mount_plan(&[], &spec, &[])
                };
                custom_share(&plan.unwrap().entries[0], None, None, &Hidden::default()).map(drop)
            };
            share(&t.join("project/a/b")).unwrap();
            for (host, link) in [
                (t.join("project/last"), t.join("project/last")),
                (t.join("project/parent/b"), t.join("project/parent")),
            ] {
                let err = share(&host).expect_err("a symlink in the path");
                assert!(
                    err.contains(&format!("{} is a symlink", link.display())),
                    "{err}"
                );
            }
        }
    }

    /// A read-only mount (`worker.mounts`): guest root can remount it writable,
    /// so the backend refuses every change, with the guest's EROFS, and shows
    /// neither Compose's state nor the virtual init.krun.
    #[test]
    fn a_read_only_mount_refuses_every_change_with_erofs() {
        use std::ffi::CString;

        let dir = tempfile::tempdir().unwrap();
        // Canonical, as admission sends it: on macOS the temp folder is under
        // the `/var` symlink, which the boot-side open refuses.
        let root = &std::fs::canonicalize(dir.path()).unwrap();
        std::fs::create_dir_all(root.join("javascript")).unwrap();
        std::fs::write(root.join("javascript/index.js"), b"js").unwrap();
        std::fs::create_dir(root.join(".iii")).unwrap();
        let host = root.to_str().unwrap();
        let plan = build_virtiofs_mount_plan(
            &[],
            &[format!("{host}:/data")],
            &[format!("{host}:/worker-clients")],
        )
        .unwrap();
        let fs = custom_share(&plan.entries[1], None, None, &Hidden::default())
            .unwrap()
            .expect("a read-only mount gets the read-only backend");
        fs.init(FsOptions::empty()).unwrap();
        let ctx = Context {
            uid: 0,
            gid: 0,
            pid: 1,
        };
        let name = |n: &str| CString::new(n).unwrap();
        let js = fs.lookup(ctx, 1, &name("javascript")).unwrap().inode;
        let file = fs.lookup(ctx, js, &name("index.js")).unwrap().inode;
        fs.open(ctx, file, false, libc::O_RDONLY as u32).unwrap();
        let erofs = |r: io::Result<()>, op: &str| {
            assert_eq!(r.err().and_then(|e| e.raw_os_error()), Some(30), "{op}");
        };
        let ext = Extensions::default;
        erofs(
            fs.mkdir(ctx, 1, &name("d"), 0o755, 0, ext()).map(drop),
            "mkdir",
        );
        erofs(
            fs.create(ctx, 1, &name("f"), 0o644, false, 0, 0, ext())
                .map(drop),
            "create",
        );
        erofs(
            fs.mknod(ctx, 1, &name("f"), 0o644, 0, 0, ext()).map(drop),
            "mknod",
        );
        erofs(fs.unlink(ctx, js, &name("index.js")), "unlink");
        erofs(fs.rmdir(ctx, 1, &name("javascript")), "rmdir");
        erofs(
            fs.rename(ctx, js, &name("index.js"), 1, &name("moved"), 0),
            "rename",
        );
        erofs(
            fs.symlink(ctx, &name("index.js"), js, &name("l"), ext())
                .map(drop),
            "symlink",
        );
        erofs(fs.link(ctx, file, 1, &name("hard")).map(drop), "link");
        let attr: stat64 = unsafe { std::mem::zeroed() };
        erofs(
            fs.setattr(ctx, file, attr, None, SetattrValid::empty())
                .map(drop),
            "setattr",
        );
        erofs(fs.setxattr(ctx, file, &name("user.x"), b"v", 0), "setxattr");
        erofs(fs.removexattr(ctx, file, &name("user.x")), "removexattr");
        erofs(fs.fallocate(ctx, file, 0, 0, 0, 1), "fallocate");
        erofs(
            fs.open(ctx, file, false, libc::O_WRONLY as u32).map(drop),
            "open for write",
        );
        for plus in [false, true] {
            let mut names = share_listing(&*fs, 1, plus);
            names.retain(|n| n != b"." && n != b"..");
            assert_eq!(names, [b"javascript".to_vec()], "readdirplus={plus}");
        }
        assert_eq!(
            std::fs::read(root.join("javascript/index.js")).unwrap(),
            b"js"
        );
        let mut left: Vec<_> = std::fs::read_dir(root)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        left.sort();
        assert_eq!(left, [".iii", "javascript"]);
    }

    // --- 6.1: check_kvm_nonexistent_path (Linux only) ---
    #[cfg(target_os = "linux")]
    #[test]
    fn test_check_kvm_nonexistent_path() {
        let result = check_kvm_at_path(std::path::Path::new("/dev/nonexistent_kvm"));
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("does not exist"));
    }

    // --- 6.2: shell_quote with embedded single quotes ---
    #[test]
    fn test_shell_quote_with_embedded_single_quotes() {
        let result = shell_quote("it's a test");
        assert_eq!(result, "'it'\\''s a test'");
    }

    // --- 6.3: DEFAULT_GUEST_PATH (guards the npm shebang fallback added
    // when a rootfs cache lacks `.oci-config.json`). The fallback condition
    // itself is tested through `split_vm_env`. See the `DEFAULT_GUEST_PATH`
    // docstring for the full rationale.
    // --- MOT-5493: legacy kernel-cmdline transport must refuse, not panic.

    fn pair(key: &str, value: &str) -> Vec<(String, String)> {
        vec![(key.to_string(), value.to_string())]
    }

    #[test]
    fn cmdline_env_accepts_printable_ascii() {
        assert!(validate_cmdline_env(&pair("III_URL", "ws://10.0.2.2:49134")).is_ok());
        assert!(validate_cmdline_env(&pair("EMPTY", "")).is_ok());
        assert!(validate_cmdline_env(&pair("SPACES", "a b c")).is_ok());
    }

    #[test]
    fn cmdline_env_rejects_what_msb_krun_cannot_carry_naming_only_the_key() {
        for value in [
            "Ol\u{e1}",
            "\u{1f496}",
            "line1\nline2",
            "tab\there",
            r#"say "hi""#,
        ] {
            let err = validate_cmdline_env(&pair("API_KEY", value)).unwrap_err();
            assert!(err.contains("API_KEY"), "{err}");
            assert!(!err.contains(value), "value leaked into: {err}");
        }
    }

    #[test]
    fn cmdline_env_rejects_bad_names() {
        assert!(validate_cmdline_env(&pair("A B", "x")).is_err());
        assert!(validate_cmdline_env(&pair("CH\u{c3}VE", "x")).is_err());
    }

    #[test]
    fn cmdline_env_rejects_oversized_env() {
        let big = "x".repeat(CMDLINE_ENV_BUDGET);
        assert!(validate_cmdline_env(&pair("BIG", &big)).is_err());
    }

    #[test]
    fn env_writer_delivers_a_frame_larger_than_the_socket_buffer() {
        let (host, mut guest) = std::os::unix::net::UnixStream::pair().unwrap();
        // Over a Linux socketpair's ~180 KiB, so the writer really blocks;
        // each variable stays under the 128 KiB execve limit.
        let mut env: Vec<(String, String)> = (0..3)
            .map(|i| (format!("BIG{i}"), "x".repeat(100 * 1024)))
            .collect();
        env.push((
            "III_WORKER_CMD".to_string(),
            "exec bash /opt/iii/dev-run.sh".to_string(),
        ));
        let frame = iii_supervisor::env_channel::encode_frame(&env).unwrap();
        spawn_env_writer(host, frame).unwrap();
        assert_eq!(
            iii_supervisor::env_channel::read_frame(&mut guest).unwrap(),
            env
        );
        // Dropping `guest` ends the writer thread's keep-open loop.
    }

    #[test]
    fn workdir_and_plumbing_on_the_cmdline_are_checked_too() {
        let err = validate_cmdline_env(&[("KRUN_WORKDIR".to_string(), "/s\u{e3}o".to_string())])
            .unwrap_err();
        assert!(err.contains("KRUN_WORKDIR"), "{err}");
    }

    fn kvs(items: &[(&str, &str)]) -> Vec<(String, String)> {
        items
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    /// The memory cap is the launcher's to set: a worker env value must not
    /// put a rewritten `/proc/meminfo` back under `--no-worker-mem-cap`.
    #[test]
    fn worker_env_cannot_set_the_worker_memory_cap() {
        for use_env_port in [true, false] {
            let plan = split_vm_env(
                Vec::new(),
                kvs(&[("III_WORKER_MEM_BYTES", "1048576"), ("A", "1")]),
                "sleep infinity",
                use_env_port,
            );
            let every = plan.cmdline.iter().chain(plan.frame.iter().flatten());
            assert!(
                !every.clone().any(|(k, _)| k == "III_WORKER_MEM_BYTES"),
                "use_env_port={use_env_port}: {plan:?}"
            );
        }
    }

    #[test]
    fn port_path_keeps_worker_values_and_the_command_off_the_cmdline() {
        let plan = split_vm_env(
            kvs(&[("III_WORKER_MEM_BYTES", "1")]),
            kvs(&[
                ("API_KEY", "sk-secret"),
                ("III_WORKER_CMD", "echo HIJACKED"),
                ("III_ENV_PORT", "evil"),
            ]),
            "exec bash /opt/iii/dev-run.sh",
            true,
        );
        assert!(
            !plan
                .cmdline
                .iter()
                .any(|(k, v)| k == "API_KEY" || k == "III_WORKER_CMD" || v.contains("sk-secret")),
            "{:?}",
            plan.cmdline
        );
        assert!(
            plan.cmdline
                .contains(&("III_ENV_PORT".to_string(), "iii.env".to_string()))
        );
        let frame = plan.frame.expect("frame on the port path");
        assert_eq!(
            frame,
            kvs(&[
                ("API_KEY", "sk-secret"),
                ("III_WORKER_CMD", "exec bash /opt/iii/dev-run.sh"),
            ])
        );
    }

    #[test]
    fn legacy_path_keeps_the_old_order_and_drops_a_forwarded_command() {
        let plan = split_vm_env(
            kvs(&[("III_WORKER_MEM_BYTES", "1")]),
            kvs(&[("A", "1"), ("III_WORKER_CMD", "echo HIJACKED")]),
            "run",
            false,
        );
        assert!(plan.frame.is_none());
        assert_eq!(
            plan.cmdline,
            kvs(&[
                ("III_WORKER_CMD", "run"),
                ("III_WORKER_MEM_BYTES", "1"),
                ("A", "1"),
                ("PATH", DEFAULT_GUEST_PATH),
            ])
        );
    }

    #[test]
    fn path_fallback_only_when_the_worker_env_has_none() {
        let with = split_vm_env(vec![], kvs(&[("PATH", "/x")]), "run", true);
        assert!(!with.cmdline.iter().any(|(k, _)| k == "PATH"));
        assert!(
            with.frame
                .unwrap()
                .contains(&("PATH".to_string(), "/x".to_string()))
        );
        // Exact, case-sensitive name: `path` and `PATHEXT` are not PATH.
        let lookalikes = split_vm_env(
            vec![],
            kvs(&[("path", "/x"), ("PATHEXT", "y")]),
            "run",
            true,
        );
        assert!(
            lookalikes
                .cmdline
                .contains(&("PATH".to_string(), DEFAULT_GUEST_PATH.to_string()))
        );
        // An empty PATH is still the worker's own choice.
        let empty = split_vm_env(vec![], kvs(&[("PATH", "")]), "run", true);
        assert!(!empty.cmdline.iter().any(|(k, _)| k == "PATH"));
        let without = split_vm_env(vec![], vec![], "run", true);
        assert!(
            without
                .cmdline
                .contains(&("PATH".to_string(), DEFAULT_GUEST_PATH.to_string()))
        );
    }

    #[test]
    fn env_stdin_flag_parses() {
        #[derive(clap::Parser)]
        struct TestCli {
            #[command(flatten)]
            args: VmBootArgs,
        }
        use clap::Parser;
        let cli = TestCli::parse_from([
            "test",
            "--rootfs",
            "/tmp/rootfs",
            "--exec",
            "/bin/sh",
            "--env-stdin",
        ]);
        assert!(cli.args.env_stdin);
        assert!(cli.args.env.is_empty());
    }

    /// `__vm-boot --help` names no command of the retired `iii worker` CLI.
    #[test]
    fn help_names_no_iii_worker_command() {
        #[derive(clap::Parser)]
        struct TestCli {
            #[command(flatten)]
            args: VmBootArgs,
        }
        let help = <TestCli as clap::CommandFactory>::command()
            .render_long_help()
            .to_string();
        assert!(help.contains("--shell-sock"), "{help}");
        for retired in ["iii-worker", "iii worker"] {
            assert!(!help.contains(retired), "{retired}: {help}");
        }
    }

    #[test]
    fn default_guest_path_matches_debian_default() {
        // Smoke test: keep the constant aligned with `/etc/profile` on
        // the Debian-family base images the worker rootfs ships from.
        // If you change this, also bump the constant docstring and the
        // related test that asserts the fallback fix for shebang
        // scripts in /usr/local/bin.
        assert_eq!(
            DEFAULT_GUEST_PATH,
            "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"
        );
    }

    /// A worker VM whose spawner (its stderr reader) died must still shut
    /// down. Re-runs itself as a child test process so fd 2 can be a broken
    /// pipe and `--nocapture` sends `eprintln!` there, as in `__vm-boot`.
    #[cfg(unix)]
    #[test]
    fn shut_down_vm_triggers_when_stderr_is_a_broken_pipe() {
        const CHILD: &str = "III_TEST_BROKEN_STDERR_CHILD";
        if std::env::var_os(CHILD).is_some() {
            let mut fds = [0; 2];
            assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
            unsafe {
                libc::close(fds[0]);
                libc::dup2(fds[1], 2);
            }
            let (tx, rx) = std::sync::mpsc::channel();
            let watcher = std::thread::spawn(move || {
                shut_down_vm(move || tx.send(()).unwrap(), "spawner lifeline closed")
            });
            assert!(watcher.join().is_ok(), "the watcher panicked");
            assert!(rx.try_recv().is_ok(), "the VM was never triggered");
            return;
        }
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "cli::vm_boot::tests::shut_down_vm_triggers_when_stderr_is_a_broken_pipe",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&child.stdout);
        assert!(stdout.contains("1 passed"), "child test failed: {stdout}");
    }
}

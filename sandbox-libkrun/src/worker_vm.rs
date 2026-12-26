// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0;
// you may not use this file except in compliance with the Elastic License 2.0.
// This software is patent protected. We welcome discussions - reach out at team@iii.dev
// See LICENSE and PATENTS files for details.

//! `sandbox-libkrun::worker::*`: worker VMs that Compose or `iii sandbox run` supervises.

mod at;
mod jail_build;
mod mount_claims;
mod sealed_start;
mod state_dir;
use mount_claims::Marker;
#[cfg(test)]
pub(crate) use state_dir::WALK_EUID;
#[cfg(test)]
pub(crate) use state_dir::private_group;
#[cfg(test)]
pub(crate) use state_dir::{HOME_GID, PRIVATE_GID};
pub(crate) use state_dir::{home_folders, host_file};

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{File, OpenOptions};
use std::future::Future;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hmac::{Hmac, KeyInit, Mac};
use iii_sdk::IIIClient;
use iii_sdk::OutputStream;
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::watch;

use crate::cli::local_worker::{
    ADAPTER_GUEST_PATHS, BootImage, VmOverride, binary_vm_command, bundle_vm_command,
    image_build_command, local_vm_command, open_build_export, validate_binary, validate_source,
    validate_source_with,
};
use crate::cli::source_watcher::{compose_state_dirs, is_compose_state};
use crate::cli::vm_boot::{
    CMDLINE_ENV_BUDGET, CMDLINE_PLUMBING_RESERVE, cmdline_carries, worker_mounts_cmdline_bytes,
};
use crate::cli::worker_manager::oci;
use crate::daemon_exit::Lifeline;
use crate::sandbox_daemon::SandboxError;
#[cfg(any(sealed_hvf, test))]
use crate::sandbox_daemon::errors::SandboxErrorCode;
use crate::wire::{
    BaseImageRef, LogRecord, LogStream, State, WorkerBuildRef, WorkerBuildRequest,
    WorkerBuildResponse, WorkerDestroyRequest, WorkerDestroyResponse, WorkerLogsRequest,
    WorkerLogsResponse, WorkerMount, WorkerPrepareRequest, WorkerPrepareResponse, WorkerSource,
    WorkerStartRequest, WorkerStartResponse, WorkerStatus, WorkerStatusRequest, WorkerStopRequest,
    is_at_or_under, scoped_auth_matches, validate_mounts,
};

/// Compose's own worker-log cap: past it `console.log` rotates to `console.log.1`.
const CONSOLE_LOG_CAP: u64 = 10 * 1024 * 1024;
/// Longer output without a newline is split, so a guest cannot grow the adapter's memory.
const MAX_LINE: u64 = 64 * 1024;
/// How long the waiter lets the pumps drain after the VM exits: a grandchild
/// that inherited the pipes could hold them open forever.
const DRAIN_GRACE: Duration = Duration::from_secs(1);
/// How often a following `worker::logs` looks for new records.
const FOLLOW_POLL: Duration = Duration::from_millis(200);
const CONSOLE_LOG: &str = "console.log";
/// Where `console.log` rotates to; one rotated file is kept.
const CONSOLE_LOG_OLD: &str = "console.log.1";
const STATE_FILE: &str = "state.json";
/// How long a leased VM may go without a log follower. `iii sandbox run` gives up on an
/// adapter that has not answered for as long (its `LOST_AFTER`).
const LEASE_GRACE: Duration = Duration::from_secs(45);
/// How long a VM whose lease lapsed gets to exit before it is killed.
const LEASE_STOP_GRACE: Duration = Duration::from_secs(10);
/// How many times per grace a leased VM's quiet follower is probed: 5 s by default.
const LEASE_PROBES: u32 = 9;
/// Records the VM's `state_key`: `status`, `stop` and `logs` name it by `vm_id`.
const STATE_KEY_FILE: &str = "state_key";
/// What `worker::build` leaves in its `output_dir`: the image, then its build id.
const IMAGE_FILE: &str = "image.erofs";
const IMAGE_ID_FILE: &str = "image.id";
/// `<vm_id>/build-mode`, beside `root/` and out of the guest's reach: the VM's
/// data disk belongs to builds. Written by the first `worker::start` with `build`.
const BUILD_MODE_SEAL: &str = "build-mode";
/// Where the first start of a build keeps what an earlier adapter left in the VM
/// dir: a 0.26 overlay disk (`root/upper.ext4`) and a legacy rootfs clone (`root/`).
const PRE_BUILD_DISK: &str = "upper.ext4.pre-build";
const PRE_BUILD_ROOT: &str = "root.pre-build";
/// Where a start moves a `root/` that group or others could write
/// (`state_dir::root_proven`, review H1), as `root.replaced[.<n>]`.
const ROOT_REPLACED: &str = "root.replaced";
/// `<vm_id>/build-dir`, beside `root/` and out of the guest's reach: the build
/// directory the VM's scoped token claimed (see `claim_build_dir`).
const BUILD_DIR_RECORD: &str = "build-dir";
/// What the MAC of a `build-dir` record covers first, so it can never equal
/// another MAC of the project token over the same bytes.
const BUILD_DIR_DOMAIN: &[u8] = b"iii-sandbox/build-dir/v1\0";
/// A binary package runs only from a build: no prepare, no start without `build`.
const BINARY_NEEDS_A_BUILD: &str = "a binary source boots only a build: build it with \
     worker::build (with base_image), then start it with `build`";
/// A build's scratch dir in `<vm_id>/`: `build-<pid>-<seq>`.
const BUILD_SCRATCH_PREFIX: &str = "build-";
/// A build writes to its `logs` channel at least this often, a one-byte binary
/// frame when it has nothing to say, so a reader that left is noticed.
const BUILD_KEEPALIVE: Duration = Duration::from_secs(5);
/// The lines of build output an S507 carries.
const BUILD_TAIL_LINES: usize = 20;
/// `worker::build` and a `worker::start` of a build need the overlay rootfs.
const LEGACY_NO_BUILD: &str = "this adapter runs in the legacy rootfs mode \
     (III_ROOTFS_MODE=legacy, or a build without an embedded iii-init), which cannot boot a build";
/// A build's commit state, shared with its blocking image writer.
const BUILD_RUNNING: u8 = 0;
const BUILD_CANCELLED: u8 = 1;
const BUILD_COMMITTED: u8 = 2;

/// The worker VMs of one project, behind its token and host roots.
pub struct WorkerVms {
    state: Arc<WorkerVmState>,
    shutdown_on_drop: bool,
}
impl std::ops::Deref for WorkerVms {
    type Target = WorkerVmState;
    fn deref(&self) -> &Self::Target {
        &self.state
    }
}
impl std::ops::DerefMut for WorkerVms {
    fn deref_mut(&mut self) -> &mut Self::Target {
        Arc::get_mut(&mut self.state).expect("deployment configuration is immutable during launch")
    }
}
#[doc(hidden)]
pub struct WorkerVmState {
    /// Per-VM state lives in `<base>/<vm_id>/`: the control files, and the VM's
    /// writable share `root/`, which a uid-0 guest controls.
    base: PathBuf,
    /// The home whose `.iii` is the adapter's own state, set by
    /// [`WorkerVms::from_env`]: its image cache (sealed starts boot on it),
    /// its firmware and `base` ([`MountGuard`]).
    home: Option<PathBuf>,
    /// The adapter's top own folder: `base` or a folder above it, kept
    /// private with it (`state_dir`).
    state_root: PathBuf,
    /// Files the adapter loads from outside its state: `III_LIBKRUNFW_PATH`
    /// (not on macOS) and `III_INIT_PATH`, when set.
    own_files: Vec<PathBuf>,
    token: Option<String>,
    roots: Vec<PathBuf>,
    /// `III_SANDBOX_PROJECT_ROOT`: the one host root that sealed mounts may
    /// be under. `None`: a sealed run with mounts needs exactly one root.
    project_root: Option<PathBuf>,
    /// Keyed by `vm_id`. An exited VM stays, so `status` can report it.
    slots: Mutex<HashMap<String, Slot>>,
    preparations: Mutex<HashMap<String, (u64, Arc<sealed_start::Process>)>>,
    /// Names each `start` call in its `Slot::Preparing` reservation.
    shutting_down: AtomicBool,
    starts: AtomicU64,
    /// Notified as each `start` drops its reservation, for a `stop` that
    /// waits out the build it cancelled.
    unreserved: tokio::sync::Notify,
    /// The last instance of each `vm_id` this process destroyed, so its next
    /// boot still follows it and a stale stop gets S503.
    /// shortcut: in memory, so a daemon restart forgets it; persist it outside
    /// `<base>` if a stale stop can ever outlive the daemon.
    destroyed: Mutex<HashMap<String, u64>>,
    /// The `vm_id`s with a `worker::build` running: one at a time each (S509).
    /// Taken only while `slots` is held, as `destroyed` is.
    builds: Mutex<HashSet<String>>,
    /// Names each build's scratch dir and temporary files.
    build_seq: AtomicU64,
    /// Held while a scoped token claims a build directory, so two VMs never
    /// claim the same one.
    claims: Mutex<()>,
    #[cfg(target_os = "linux")]
    project_placement: Option<File>,
    /// The exact files' project when it is not `roots[0]` (a mixed run).
    #[cfg(target_os = "linux")]
    exact_root: Option<PathBuf>,
    seal_notices: tokio::sync::broadcast::Sender<crate::wire::WorkerSealBreach>,
    /// How long a VM a scoped `start` booted may go without a log follower before
    /// it is stopped. A field so tests can shorten it.
    pub lease_grace: Duration,
}

#[derive(Clone)]
enum Slot {
    /// `start` call `.1` is building the VM that will boot as instance `.0`;
    /// `.2` once `worker::stop` cancelled it. It stays until that build
    /// returns, so no other build or `destroy` of the key overlaps it.
    Preparing(u64, u64, bool),
    Booted(Arc<Vm>),
    /// `destroy` is removing the state of what was this instance.
    Destroying(u64),
}

struct Vm {
    instance: u64,
    pid: Pid,
    started_at_ms: u64,
    /// Set by `stop` before it signals, so the exit reads as `Stopped`.
    stopping: AtomicBool,
    /// Set once the waiter reaps the process: its pid may then be reused.
    reaped: AtomicBool,
    /// `None` until the waiter records the exit, after the pumps drain.
    ended: watch::Sender<Option<Ended>>,
    /// The log its pumps append to; `worker::logs` reads it under this lock.
    console: Arc<Mutex<Console>>,
    /// How many `worker::logs` streams follow it now.
    followers: watch::Sender<usize>,
    /// Booted by a scoped `start`: stopped when nothing follows it (see `lease`).
    leased: AtomicBool,
    /// Present only for an internal sealed boot; ordinary spawns cannot publish a seal.
    sealed: Option<Arc<sealed_start::Process>>,
}

struct SpawnedVm {
    vm: Arc<Vm>,
    child: VmChild,
    lifeline: Lifeline,
    pumps: [tokio::task::JoinHandle<()>; 2],
}

/// How a VM's process starts: a `Command`, or on macOS the sealed boot
/// owner's clean spawn (`sealed_start::BootLaunch`).
enum Launch {
    Command(Command),
    #[cfg(sealed_hvf)]
    Clean(sealed_start::CleanLaunch),
}
impl From<Command> for Launch {
    fn from(cmd: Command) -> Self {
        Self::Command(cmd)
    }
}
#[cfg(sealed_hvf)]
impl From<sealed_start::CleanLaunch> for Launch {
    fn from(clean: sealed_start::CleanLaunch) -> Self {
        Self::Clean(clean)
    }
}

/// The writer of a VM process's stdin (the env frame).
type VmStdin = Box<dyn tokio::io::AsyncWrite + Send + Unpin>;
/// One output stream of a VM process.
type VmOutput = Box<dyn AsyncRead + Send + Unpin>;

/// A VM's process, a child of this one until its reap.
enum VmChild {
    Plain(Child),
    #[cfg(sealed_hvf)]
    Clean(sealed_start::BootChild),
}
impl VmChild {
    fn id(&self) -> Option<u32> {
        match self {
            Self::Plain(child) => child.id(),
            #[cfg(sealed_hvf)]
            Self::Clean(child) => Some(child.id()),
        }
    }
    fn take_stdin(&mut self) -> Option<VmStdin> {
        match self {
            Self::Plain(child) => child.stdin.take().map(|w| Box::new(w) as VmStdin),
            #[cfg(sealed_hvf)]
            Self::Clean(child) => child.stdin.take().map(|w| Box::new(w) as VmStdin),
        }
    }
    fn take_output(&mut self) -> Option<(VmOutput, VmOutput)> {
        match self {
            Self::Plain(child) => Some((
                Box::new(child.stdout.take()?),
                Box::new(child.stderr.take()?),
            )),
            #[cfg(sealed_hvf)]
            Self::Clean(child) => Some((
                Box::new(child.stdout.take()?),
                Box::new(child.stderr.take()?),
            )),
        }
    }
    async fn wait(&mut self) -> io::Result<std::process::ExitStatus> {
        match self {
            Self::Plain(child) => child.wait().await,
            #[cfg(sealed_hvf)]
            Self::Clean(child) => child.wait().await,
        }
    }
    fn try_wait(&mut self) -> io::Result<Option<std::process::ExitStatus>> {
        match self {
            Self::Plain(child) => child.try_wait(),
            #[cfg(sealed_hvf)]
            Self::Clean(child) => child.try_wait(),
        }
    }
    fn start_kill(&mut self) -> io::Result<()> {
        match self {
            Self::Plain(child) => child.start_kill(),
            #[cfg(sealed_hvf)]
            Self::Clean(child) => child.start_kill(),
        }
    }
}

#[derive(Clone, Copy)]
struct Ended {
    exit_code: Option<i32>,
    signal: Option<i32>,
    at_ms: u64,
}

#[derive(Serialize, Deserialize)]
struct StateFile {
    instance: u64,
}

impl WorkerVms {
    /// For tests: no home, so no mount is checked against `~/.iii`, the
    /// firmware or the binary. The adapter is made by [`Self::from_env`].
    #[doc(hidden)]
    pub fn new(base: PathBuf, token: Option<String>, roots: Vec<PathBuf>) -> Self {
        Self {
            shutdown_on_drop: true,
            state: Arc::new(WorkerVmState {
                state_root: base.clone(),
                base,
                home: None,
                own_files: Vec::new(),
                token,
                roots,
                project_root: None,
                slots: Mutex::default(),
                preparations: Mutex::default(),
                shutting_down: AtomicBool::new(false),
                starts: AtomicU64::new(0),
                unreserved: tokio::sync::Notify::new(),
                destroyed: Mutex::default(),
                builds: Mutex::default(),
                build_seq: AtomicU64::new(0),
                claims: Mutex::default(),
                #[cfg(target_os = "linux")]
                project_placement: None,
                #[cfg(target_os = "linux")]
                exact_root: None,
                seal_notices: tokio::sync::broadcast::channel(64).0,
                lease_grace: LEASE_GRACE,
            }),
        }
    }

    /// Compose sets the token and the roots on this container only.
    pub fn from_env() -> Self {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/tmp"));
        let token = std::env::var("III_SANDBOX_WORKER_TOKEN").ok();
        let roots = std::env::var_os("III_SANDBOX_HOST_ROOTS")
            .map(|v| {
                std::env::split_paths(&v)
                    .filter(|p| !p.as_os_str().is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let project = std::env::var_os("III_SANDBOX_PROJECT_ROOT")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        let mut vms = Self::in_home(&home, token, roots).with_project_root(project);
        // The firmware and init it loads, and its own binary. macOS loads no
        // firmware file (the kernel is linked in), so III_LIBKRUNFW_PATH names none.
        let named = ["III_LIBKRUNFW_PATH", "III_INIT_PATH"]
            .into_iter()
            .filter(|var| !(cfg!(target_os = "macos") && *var == "III_LIBKRUNFW_PATH"))
            .filter_map(std::env::var_os)
            .filter(|path| !path.is_empty())
            .map(PathBuf::from);
        let found = [
            crate::cli::firmware::resolve::resolve_libkrunfw_file(),
            std::env::current_exe().ok(),
        ];
        vms.own_files = named
            .chain(found.into_iter().flatten())
            .map(|path| std::path::absolute(&path).unwrap_or(path))
            .collect();
        vms
    }

    /// Sets the home whose `.iii` is the adapter's own state, which no mount
    /// may show ([`MountGuard`]).
    pub fn with_home(mut self, home: PathBuf) -> Self {
        self.home = Some(home);
        self
    }

    /// The sealed mount authority (`III_SANDBOX_PROJECT_ROOT`).
    pub(crate) fn with_project_root(mut self, project: Option<PathBuf>) -> Self {
        self.project_root = project;
        self
    }

    /// The adapter state in `<home>/.iii/sandbox/workers`; its own folders
    /// start at `<home>/.iii/sandbox`.
    pub(crate) fn in_home(home: &Path, token: Option<String>, roots: Vec<PathBuf>) -> Self {
        let mut vms = Self::new(home.join(".iii/sandbox/workers"), token, roots)
            .with_home(home.to_path_buf());
        vms.state_root = home.join(".iii/sandbox");
        vms
    }

    /// Validate the source and pull its base image (and, under overlay, build
    /// the shared base erofs) so `worker::start` stays fast. Idempotent.
    pub async fn prepare(
        &self,
        req: WorkerPrepareRequest,
    ) -> Result<WorkerPrepareResponse, SandboxError> {
        self.authorize(&req.auth, req.state_key.as_deref())?;
        let source = Source::of(&req.source);
        if source.executable.is_some() {
            return Err(SandboxError::SourceRejected(
                BINARY_NEEDS_A_BUILD.to_string(),
            ));
        }
        let dir = self.admit_source(source.host_path)?;
        let (project, kind) = validate_source(&dir, source.package, source.run_override)
            .map_err(SandboxError::SourceRejected)?;
        let rootfs = oci::prepare_rootfs(&kind, project.base_image.as_deref())
            .await
            .map_err(|e| SandboxError::PrepareFailed(format!("{e:#}")))?;
        if crate::cli::overlay::overlay_active() {
            tokio::task::spawn_blocking(move || crate::cli::erofs::ensure_base_erofs(&rootfs))
                .await
                .map_err(|e| SandboxError::PrepareFailed(e.to_string()))?
                .map_err(SandboxError::PrepareFailed)?;
        }
        // For a client reattaching to a live boot: its `start` writes nothing, it gets S502.
        if let Some(state_key) = &req.state_key {
            let id = vm_id(state_key);
            let vm_dir = self.base.join(&id);
            // Review M2: the state folder is proven before anything is made in it.
            blocking(|| {
                let base = state_dir::ensure(&self.state_root, &self.base)?;
                let vm = state_dir::vm_dir_proven(&base, &self.base, &id)?;
                store_state_key(&vm, state_key).map_err(|e| {
                    tracing::warn!(path = %vm_dir.display(), error = %e, "cannot record the state key");
                    SandboxError::PrepareFailed(format!(
                        "the state key cannot be recorded in `~/.iii/sandbox/workers/<vm_id>` ({e})"
                    ))
                })
            })?;
        }
        Ok(WorkerPrepareResponse {})
    }

    /// Build the VM for `state_key` and boot it. S502 while that VM is
    /// preparing or running; a source `prepare` would reject is S501, as there;
    /// any other build error is S300.
    pub async fn start(
        &self,
        req: WorkerStartRequest,
    ) -> Result<WorkerStartResponse, SandboxError> {
        self.authorize(&req.auth, Some(&req.state_key))?;
        // Compose presents the project token and supervises its VMs itself.
        let leased = !self.is_project_token(&req.auth);
        let source = Source::of(&req.source);
        if source.executable.is_some() && req.build.is_none() {
            return Err(SandboxError::SourceRejected(
                BINARY_NEEDS_A_BUILD.to_string(),
            ));
        }
        let dir = self.admit_source(source.host_path)?;
        let mounts = self.admit_mounts(&req.auth, &req.mounts)?;
        if req.build.is_some() && !crate::cli::overlay::overlay_active() {
            return Err(SandboxError::BootFailed(LEGACY_NO_BUILD.to_string()));
        }
        let id = vm_id(&req.state_key);
        let start = self.starts.fetch_add(1, Ordering::SeqCst);
        let stored = blocking(|| self.stored_instance(&id))?;
        {
            let mut slots = self.slots();
            refuse_busy(&id, slots.get(&id))?;
            let next = self.next_instance(&id, stored, slots.get(&id))?;
            slots.insert(id.clone(), Slot::Preparing(next, start, false));
        }
        let _unreserve = Unreserve(self, &id, start);
        // Rev 3.6h: `<vm_id>` proven and locked down before anything in it is
        // read or written: the build-dir record, the data disk, the command.
        let overlay = crate::cli::overlay::overlay_active();
        let (vm, replaced) = blocking(|| {
            let base = state_dir::ensure(&self.state_root, &self.base)?;
            let vm = state_dir::vm_dir_proven(&base, &self.base, &id)?;
            let replaced = state_dir::root_proven(&vm, &self.base, &id, overlay)?;
            if overlay && req.build.is_none() {
                state_dir::overlay_upper_proven(&vm, &self.base, &id)?;
            }
            Ok::<_, SandboxError>((vm, replaced))
        })?;
        // Under the reservation: no destroy runs while the claim writes the
        // VM's build-dir record, so none leaves it behind.
        let image = match &req.build {
            Some(build) => Some(blocking(|| {
                self.admit_build(&req.auth, &req.state_key, build)
            })?),
            None => None,
        };
        // A build's image is made: its base image no longer matters.
        source.validate(&dir, req.build.is_none())?;
        // Review H1: the client reads where a replaced `root` went.
        let mut notes: Vec<String> = replaced
            .map(|note| format!("{}: {note}", req.worker_name))
            .into_iter()
            .collect();
        let image = match image {
            Some(image) => {
                let vm_dir = self.base.join(&id);
                let (upper, kept) = blocking(|| adopt_build_mode(&vm, &vm_dir, &req.worker_name))
                    .map_err(|e| {
                    tracing::warn!(path = %vm_dir.display(), "cannot set up the data disk: {e}");
                    let text = format!(
                        "cannot set up the data disk in `~/.iii/sandbox/workers/<vm_id>` ({e})"
                    );
                    // Review L2: a filesystem with no safe move (SMB, exFAT).
                    if e.kind() == io::ErrorKind::Unsupported {
                        SandboxError::FsIo(text)
                    } else {
                        SandboxError::BootFailed(text)
                    }
                })?;
                // Now: the seal is written, so no later start logs them again.
                for note in &kept {
                    tracing::warn!(vm_id = %id, "{note}");
                }
                notes.extend(kept);
                Some(BootImage { image, upper })
            }
            None => None,
        };
        let over = VmOverride {
            state_dir: self.base.join(&id).join("root"),
            engine_url: &req.engine_url,
            extra_env: req.env.into_iter().collect(),
            image,
            mounts,
            compose_state: self.compose_state_roots(),
        };
        let built = match (source.package, source.executable) {
            (Some(package), Some(executable)) => {
                binary_vm_command(package, executable, &req.worker_name, &dir, over).await
            }
            (Some(package), None) => bundle_vm_command(package, &req.worker_name, &dir, over).await,
            (None, _) => local_vm_command(&req.worker_name, &dir, source.run_override, over).await,
        }
        .map_err(|e| SandboxError::BootFailed(with_notes(e, &notes)))?;
        let started = self
            .launch(
                &req.state_key,
                built.command,
                built.env_stdin,
                Some(start),
                overlay && req.build.is_none(),
            )
            .map_err(|e| match e {
                SandboxError::BootFailed(e) => SandboxError::BootFailed(with_notes(e, &notes)),
                e => e,
            })?;
        if leased {
            self.arm_lease(&started.vm_id);
        }
        self.note(&started.vm_id, &notes);
        Ok(started)
    }

    /// Append `notes` to `vm_id`'s console, where its client reads them.
    fn note(&self, vm_id: &str, notes: &[String]) {
        if notes.is_empty() {
            return;
        }
        let Some(Slot::Booted(vm)) = self.slots().get(vm_id).cloned() else {
            return;
        };
        let mut console = vm.console.lock().unwrap_or_else(PoisonError::into_inner);
        for note in notes {
            let _ = console.append(&LogStream::Stderr, note.as_bytes());
        }
    }

    /// The image a start of `build` boots: S508 unless `build_dir/image.id` names
    /// `build_id` and the image is there. The image is not hashed. A scoped
    /// token boots no directory another VM recorded (S505, `claim_build_dir`),
    /// checked before any id is read.
    fn admit_build(
        &self,
        auth: &str,
        state_key: &str,
        build: &WorkerBuildRef,
    ) -> Result<PathBuf, SandboxError> {
        self.admit_build_for(auth, state_key, build, None)
    }

    fn admit_build_for(
        &self,
        auth: &str,
        state_key: &str,
        build: &WorkerBuildRef,
        reservation: Option<&Marker>,
    ) -> Result<PathBuf, SandboxError> {
        let dir = self.admit(&build.build_dir)?;
        self.claim_build_dir_for(auth, state_key, &dir, "build_dir", None, reservation)?;
        let wanted = build.build_id.trim();
        match read_image_id(&dir) {
            Some(found) if found == wanted => {}
            Some(found) => {
                return Err(SandboxError::BuildMismatch(format!(
                    "{} names {found}, not {wanted}; build again",
                    dir.join(IMAGE_ID_FILE).display()
                )));
            }
            None => {
                return Err(SandboxError::BuildMismatch(format!(
                    "{} is missing; build again",
                    dir.join(IMAGE_ID_FILE).display()
                )));
            }
        }
        let image = dir.join(IMAGE_FILE);
        if !std::fs::symlink_metadata(&image).is_ok_and(|m| m.is_file()) {
            return Err(SandboxError::BuildMismatch(format!(
                "{} is missing; build again",
                image.display()
            )));
        }
        Ok(image)
    }

    /// Build the image of `state_key`'s VM into `output_dir`: a build VM on the
    /// base image runs `scripts.setup` and `scripts.install`, and its root becomes
    /// `image.erofs`, then `image.id`. The output streams into `logs`, and the
    /// build ends with the reader of `logs`: a closed channel, or a write that
    /// fails, stops the build VM, drops the temporary image and frees the key.
    /// S509 while another build of the key runs, S507 when a step fails, S505
    /// when a scoped token names a directory another VM recorded (`claim_build_dir`).
    pub async fn build(
        &self,
        iii: &IIIClient,
        req: WorkerBuildRequest,
    ) -> Result<WorkerBuildResponse, SandboxError> {
        self.authorize(&req.auth, Some(&req.state_key))?;
        if !crate::cli::overlay::overlay_active() {
            return Err(SandboxError::BuildFailed(LEGACY_NO_BUILD.to_string()));
        }
        let source = Source::of(&req.source);
        let base_image = build_base_image(req.base_image.as_deref(), source.executable.is_some())?;
        let dir = self.admit_source(source.host_path)?;
        let mounts = self.admit_mounts(&req.auth, &req.mounts)?;
        let boundary = tokio::task::spawn_blocking(jail_build::this_host)
            .await
            .map_err(|e| {
                SandboxError::BuildFailed(format!("cannot choose the build's boundary: {e}"))
            })?;
        jail_build::admit_mounts(&boundary, mounts.iter().any(|m| !m.read_only))?;
        let planned = self.plan_output(&req.output_dir)?;
        let id = vm_id(&req.state_key);
        // Dropped last of the locals below: the key is free only once the
        // writer stopped and the scratch dir is gone.
        let _held = self.hold_build(&id)?;
        // Under the hold, so no `destroy` removes the claim while this build
        // writes; the claim creates the directory, so a refused token creates
        // nothing and two claims never both create one directory.
        // Rev 3.6h, review M2: `<vm_id>` proven and locked down before the
        // claim records anything in it; the scratch is made in it.
        let vm = blocking(|| {
            let base = state_dir::ensure(&self.state_root, &self.base)?;
            state_dir::vm_dir_proven(&base, &self.base, &id)
        })?;
        let (out, writer_claim) = blocking(|| {
            self.claim_build_output(
                &req.auth,
                &req.state_key,
                &planned,
                &req.output_dir,
                &mounts,
            )
        })?;
        // A base image in the request stands in for the manifest's.
        source.validate(&dir, base_image.is_none())?;
        let vm_dir = self.base.join(&id);
        sweep_build_scratch(&vm);
        sweep_image_partials(&out);
        let tag = format!(
            "{}-{}",
            std::process::id(),
            self.build_seq.fetch_add(1, Ordering::SeqCst)
        );
        let name = format!("{BUILD_SCRATCH_PREFIX}{tag}");
        let scratch = vm_dir.join(&name);
        let _scratch = RemoveIn(vm, name.into());
        let writer = open_writer(&req.logs)?;
        writer.bind(iii);
        let mut log = BuildLog::new(&writer);
        let state = Arc::new(AtomicU8::new(BUILD_RUNNING));
        let image_writer = WriterSlot::default();
        let done = Mutex::new(BuildDone::default());
        let compose_state = self.compose_state_roots();
        let job = BuildJob {
            writer_claim: &writer_claim,
            worker_name: &req.worker_name,
            dir: &dir,
            source,
            base_image,
            out: &out,
            scratch: &scratch,
            tag: &tag,
            env: req.env.clone().into_iter().collect(),
            state: state.clone(),
            image_writer: &image_writer,
            done: &done,
            mounts: &mounts,
            compose_state: &compose_state,
            boundary,
        };
        let mut built = tokio::select! {
            built = job.run(&mut log) => built,
            gone = reader_gone(&writer, BUILD_KEEPALIVE) => Err(SandboxError::BuildFailed(
                format!("build cancelled: the reader of `logs` is gone ({gone})")
            )),
        };
        if built.is_err() {
            // The build VM died with the dropped run; a writer still in its
            // blocking part stops, renames nothing and removes its files.
            let written = cancel_writer(&image_writer, &state).await;
            // Unless the image was already in place: then the build is done.
            let mut done = done.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(response) = done.response.take() {
                built = Ok(response);
            } else if let (Some(Ok(build_id)), Some(base_image)) = (written, done.base_image.take())
            {
                built = Ok(WorkerBuildResponse {
                    build_id,
                    base_image,
                    built_at_ms: now_ms(),
                });
            }
        }
        match &built {
            Ok(b) => {
                tracing::info!(vm_id = %id, worker = %req.worker_name, build_id = %b.build_id, "worker build done")
            }
            Err(e) => {
                tracing::info!(vm_id = %id, worker = %req.worker_name, error = %e, "worker build failed")
            }
        }
        // Connects even if nothing was sent, so the reader still sees the close.
        let _ = writer.write(&[]).await;
        let _ = writer.close().await;
        built
    }

    /// Reserve `vm_id` for one build: S509 while another build holds it, S502
    /// while it is being destroyed.
    fn hold_build(&self, vm_id: &str) -> Result<BuildHold<'_>, SandboxError> {
        let slots = self.slots();
        if let Some(Slot::Destroying(instance)) = slots.get(vm_id) {
            return Err(SandboxError::StateBusy {
                vm_id: vm_id.to_string(),
                instance: *instance,
            });
        }
        let mut builds = self.builds();
        if builds.contains(vm_id) {
            return Err(SandboxError::BuildInProgress(vm_id.to_string()));
        }
        builds.insert(vm_id.to_string());
        Ok(BuildHold(self, vm_id.to_string()))
    }

    fn builds(&self) -> MutexGuard<'_, HashSet<String>> {
        self.builds.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Where `output_dir` is, or will be once created: its nearest existing
    /// ancestor, canonical and under the host roots, joined with the components
    /// below it, which do not exist yet. Creates nothing. S501 for a relative
    /// path, `.` or `..`, an ancestor outside the roots, an existing
    /// ancestor that is not a directory, or a path in this adapter's own state
    /// ([`refuse_adapter_state`](Self::refuse_adapter_state); checked again
    /// once the claim creates it).
    fn plan_output(&self, output_dir: &str) -> Result<PathBuf, SandboxError> {
        use std::path::Component;
        let path = Path::new(output_dir);
        if !path.is_absolute()
            || path
                .components()
                .any(|c| !matches!(c, Component::RootDir | Component::Normal(_)))
        {
            return Err(SandboxError::SourceRejected(format!(
                "output_dir {output_dir} must be an absolute path without `.` or `..`"
            )));
        }
        let mut existing = path;
        while std::fs::symlink_metadata(existing).is_err() {
            existing = existing.parent().ok_or_else(|| {
                SandboxError::SourceRejected(format!("output_dir {output_dir} has no parent"))
            })?;
        }
        let below = path
            .strip_prefix(existing)
            .expect("an ancestor is a prefix of its path");
        let existing = self.admit(existing)?;
        // Refused now, so a claim never moves the VM's record for a create
        // that must fail.
        if !existing.is_dir() {
            return Err(SandboxError::SourceRejected(
                if below.as_os_str().is_empty() {
                    format!("output_dir {output_dir} is not a directory")
                } else {
                    format!(
                        "output_dir {output_dir} cannot be created: {} is not a directory",
                        existing.display()
                    )
                },
            ));
        }
        let planned = if below.as_os_str().is_empty() {
            existing
        } else {
            existing.join(below)
        };
        self.refuse_adapter_state(&planned, &format!("output_dir {output_dir}"))?;
        Ok(planned)
    }

    /// Create the directory `plan_output` planned for `output_dir`, one
    /// component at a time from `/`, through directory handles that follow no
    /// symlink: a link put in its way since the plan stops the create, S501,
    /// instead of redirecting it outside the roots. S501 too unless it is then
    /// that very directory, under the roots.
    fn create_output(&self, planned: &Path, output_dir: &str) -> Result<PathBuf, SandboxError> {
        use nix::errno::Errno;
        use nix::fcntl::{OFlag, open, openat};
        use nix::sys::stat::{Mode, mkdirat};
        use std::path::Component;
        let refused = |e: Errno| {
            SandboxError::SourceRejected(format!("cannot create output_dir {output_dir}: {e}"))
        };
        // A handle that only walks: no read permission needed where Linux has O_PATH.
        #[cfg(any(target_os = "linux", target_os = "android"))]
        let walk = OFlag::O_PATH;
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        let walk = OFlag::O_RDONLY;
        let flags = walk | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
        let mut dir = open("/", flags, Mode::empty()).map_err(refused)?;
        // `plan_output` made `planned` absolute, without `.` or `..`.
        for component in planned.components() {
            let Component::Normal(name) = component else {
                continue;
            };
            dir = match openat(&dir, name, flags, Mode::empty()) {
                Err(Errno::ENOENT) => {
                    // 0755: no group or other write under any umask, with no
                    // window and no reopen by name.
                    match mkdirat(&dir, name, Mode::from_bits_truncate(0o755)) {
                        Ok(()) | Err(Errno::EEXIST) => {}
                        Err(e) => return Err(refused(e)),
                    }
                    openat(&dir, name, flags, Mode::empty())
                }
                opened => opened,
            }
            .map_err(refused)?;
        }
        let dir = self.admit(planned)?;
        if dir != planned || !dir.is_dir() {
            return Err(SandboxError::SourceRejected(format!(
                "output_dir {output_dir} is not a directory"
            )));
        }
        Ok(dir)
    }

    /// With a scoped token, `dir` (canonical, under the host roots, created or
    /// not yet) must not be the build directory another VM of this project
    /// recorded: a build writes there and a start boots from there only with
    /// that VM's token or the project token, so the token Compose hands one
    /// container cannot replace or boot an image another container's VM
    /// recorded. S505 otherwise, naming the record and the way out.
    ///
    /// A VM's build directory is the last one its scoped token presented, as
    /// `worker::build`'s `output_dir` or `worker::start`'s `build_dir`: another
    /// one moves it there and releases the previous one, as the VM's own
    /// `worker::destroy` would. The record, `<vm_id>/build-dir`, carries a MAC of
    /// the project token: it outlives an adapter restart, and one another project
    /// token wrote counts for nothing. Two paths name the same directory when
    /// they are equal or, both existing, share device and inode, so a second
    /// spelling (a bind mount, another case on a case-insensitive filesystem) is
    /// still the other VM's. Nothing reads a directory's name.
    ///
    /// With `create` (the request's `output_dir`, for errors), the claim creates
    /// `dir` (`create_output`), with any token: after the check, so a refused
    /// token creates nothing, and checked again once it exists, so a second
    /// spelling of a recorded directory that did not exist yet is still S505,
    /// before anything is written there. Returns the claimed directory.
    ///
    /// The claims mutex and (where supported) base directory flock cover the
    /// check, creation, and record update. Every token respects a sealed write
    /// reservation. The project token otherwise passes and records nothing.
    #[cfg(test)]
    fn claim_build_dir(
        &self,
        auth: &str,
        state_key: &str,
        dir: &Path,
        field: &str,
        create: Option<&str>,
    ) -> Result<PathBuf, SandboxError> {
        self.claim_build_dir_for(auth, state_key, dir, field, create, None)
    }

    fn claim_build_dir_for(
        &self,
        auth: &str,
        state_key: &str,
        dir: &Path,
        field: &str,
        create: Option<&str>,
        reservation: Option<&Marker>,
    ) -> Result<PathBuf, SandboxError> {
        let _claims = self.claims.lock().unwrap_or_else(PoisonError::into_inner);
        let lock = self.lock_build_dirs()?;
        let seals = self.build_exclusions_for(lock.as_ref(), state_key, reservation)?;
        seals.check(self, dir, create.is_some())?;
        self.claim_build_dir_locked(auth, state_key, dir, field, create, &seals)
    }

    fn claim_build_dir_locked(
        &self,
        auth: &str,
        state_key: &str,
        dir: &Path,
        field: &str,
        create: Option<&str>,
        seals: &mount_claims::Exclusions,
    ) -> Result<PathBuf, SandboxError> {
        let made = || match create {
            Some(output_dir) => {
                let out = self.create_output(dir, output_dir)?;
                seals.check(self, &out, false)?;
                // Again once it exists: a state folder missing at the plan
                // (`~/.iii/lib` with an embedded firmware) is matched only by
                // its place there, and another spelling of it (a bind mount,
                // another case) only by identity now.
                self.refuse_adapter_state(&out, &format!("output_dir {output_dir}"))?;
                Ok(out)
            }
            None => Ok(dir.to_path_buf()),
        };
        if self.is_project_token(auth) {
            return made();
        }
        // A scoped token that got here derives from a non-empty project token.
        let token = self.token.as_deref().unwrap_or("");
        let id = vm_id(state_key);
        // Review M2: the record goes in a proven, locked-down `<vm_id>`, by
        // descriptor; proven before the claim creates anything.
        let base = state_dir::ensure(&self.state_root, &self.base)?;
        let vm = state_dir::vm_dir_proven(&base, &self.base, &id)?;
        let mut own = self.recorded_owner(&base, token, &id, dir, field)?;
        let dir = made()?;
        if create.is_some() {
            own = self.recorded_owner(&base, token, &id, &dir, field)?;
        }
        if own.as_deref() == Some(dir.as_path()) {
            return Ok(dir);
        }
        // A first claim, a move from another directory, or a new spelling.
        store_build_dir(&vm, state_key, &dir, token)
            .and_then(|()| base.sync_all())
            .map_err(|e| {
                SandboxError::FsIo(format!("cannot record the build directory of VM {id}: {e}"))
            })?;
        Ok(dir)
    }

    /// The record of VM `id` that names `dir`, if any: S505 when the record of
    /// another VM names it (see `claim_build_dir`). Under the claims' lock.
    fn recorded_owner(
        &self,
        state: &File,
        token: &str,
        id: &str,
        dir: &Path,
        field: &str,
    ) -> Result<Option<PathBuf>, SandboxError> {
        let here = dir_identity(dir);
        let mut own = None;
        for (vm, recorded) in recorded_build_dirs(state, token)? {
            if recorded != dir && (here.is_none() || dir_identity(&recorded) != here) {
                continue;
            }
            if vm != id {
                // Review L7: host paths go to the log only.
                let text = format!(
                    "{field} is the build directory of VM {vm}, recorded in \
                     `~/.iii/sandbox/workers/{vm}/{BUILD_DIR_RECORD}`, not of VM {id}; \
                     destroy VM {vm}, or delete that record, to use it for VM {id}"
                );
                tracing::warn!(
                    dir = %dir.display(),
                    record = %self.base.join(&vm).join(BUILD_DIR_RECORD).display(),
                    "{text}"
                );
                return Err(SandboxError::BuildDirRefused(text));
            }
            own = Some(recorded);
        }
        Ok(own)
    }

    /// Spawn `cmd` as the next instance of `state_key`'s VM, its output pumped
    /// into `console.log`, and write `env_stdin` (the `--env-stdin` frame) to
    /// its stdin. `start` names the `start` call whose reservation this fills.
    /// `root_disk`: an overlay start with no build, whose data disk is
    /// `root/upper.ext4`.
    pub(crate) fn launch(
        &self,
        state_key: &str,
        cmd: Command,
        env_stdin: Vec<u8>,
        start: Option<u64>,
        root_disk: bool,
    ) -> Result<WorkerStartResponse, SandboxError> {
        self.launch_inner(state_key, cmd, env_stdin, start, None, root_disk)
    }

    fn launch_inner(
        &self,
        state_key: &str,
        cmd: Command,
        env_stdin: Vec<u8>,
        start: Option<u64>,
        writable: Option<Marker>,
        root_disk: bool,
    ) -> Result<WorkerStartResponse, SandboxError> {
        let SpawnedVm {
            vm,
            mut child,
            lifeline,
            pumps,
        } = self.spawn_instance(
            state_key,
            cmd.into(),
            start,
            writable.as_ref(),
            None,
            root_disk,
        )?;
        let writable = writable.map(Marker::spawned);
        let stdin = child.take_stdin();
        tokio::spawn(async move {
            if let Err(e) =
                crate::cli::worker_manager::libkrun::feed_env_stdin(stdin, &env_stdin).await
            {
                tracing::warn!(error = %e, "cannot send the worker environment to the VM");
            }
        });
        let instance = vm.instance;
        tokio::spawn(async move {
            let status = child.wait().await.ok();
            vm.reaped.store(true, Ordering::SeqCst);
            if writable.is_some_and(|held| !held.finish(status)) {
                tracing::error!("sealed worker wait failed; reconciliation required");
                return;
            }
            drop(lifeline);
            vm.record_exit(status, pumps).await;
        });
        Ok(WorkerStartResponse {
            vm_id: vm_id(state_key),
            instance,
        })
    }

    fn spawn_instance(
        &self,
        state_key: &str,
        cmd: Launch,
        start: Option<u64>,
        writable: Option<&Marker>,
        sealed: Option<Arc<sealed_start::Process>>,
        root_disk: bool,
    ) -> Result<SpawnedVm, SandboxError> {
        let id = vm_id(state_key);
        let dir = self.base.join(&id);
        let stored = blocking(|| self.stored_instance(&id))?;
        let cancelled = || {
            SandboxError::BootFailed(
                "worker::stop cancelled this start before its VM booted".to_string(),
            )
        };
        // Review M3: the key is ours, as `Preparing`, before `slots` is let
        // go for the flock wait, so two launches of one key cannot both
        // spawn. A launch without a reservation marks it here; on an error
        // its slot goes back as it was.
        let (ours, mut placeholder) = {
            let mut slots = self.slots();
            match (slots.get(&id), start) {
                (slot, None) => {
                    refuse_busy(&id, slot)?;
                    let instance = self.next_instance(&id, stored, slot)?;
                    let ours = self.starts.fetch_add(1, Ordering::SeqCst);
                    let prev = slots.insert(id.clone(), Slot::Preparing(instance, ours, false));
                    let placeholder = mount_claims::Placeholder {
                        owner: self,
                        vm: id.clone(),
                        start: ours,
                        prev: Some(prev),
                    };
                    (ours, Some(placeholder))
                }
                (Some(Slot::Preparing(_, held, false)), Some(start)) if *held == start => {
                    (start, None)
                }
                // `worker::stop` cancelled the reservation while the VM was being built.
                _ => return Err(cancelled()),
            }
        };
        // Serialize the key check with sealed admission across manager processes. A failed
        // close leaves the key reserved, even after this adapter restarts. The flock wait
        // leaves the runtime worker (review L6) and holds no `slots` (review M3): the
        // lock order is the flock, then `slots`, and no path takes the flock under `slots`.
        let (generation_lock, reread, vm) = blocking(|| {
            let base = state_dir::ensure(&self.state_root, &self.base)?;
            let generation_lock = lock_dir(state_dir::reopen(&base).map_err(|e| {
                SandboxError::FsIo(format!("the adapter state folder cannot be opened ({e})"))
            })?)?;
            if writable.is_some() && generation_lock.is_none() {
                return Err(SandboxError::BootFailed(
                    "sealed generation lock unavailable".into(),
                ));
            }
            mount_claims::launch_key(&self.base, &id, writable)?;
            // Rev 3.6h: `<vm_id>` proven and locked down.
            let vm = state_dir::vm_dir_proven(&base, &self.base, &id)?;
            // Review L4: and the data disk the VM boots, again under the flock.
            if root_disk {
                state_dir::overlay_upper_proven(&vm, &self.base, &id)?;
            }
            // Review M3: another adapter process on this state folder may have
            // booted the key since `stored` was read; under the flock it shows.
            let reread = read_instance(&vm).map_err(|e| {
                SandboxError::BootFailed(format!(
                    "the VM state file `~/.iii/sandbox/workers/<vm_id>/{STATE_FILE}` cannot be read ({e})"
                ))
            })?;
            Ok((generation_lock, reread, vm))
        })?;
        // Held to the insert of `Booted`.
        let mut slots = self.slots();
        // `worker::stop` cancels a `Preparing` slot while the flock is waited for.
        let reserved = match slots.get(&id) {
            Some(Slot::Preparing(instance, held, false)) if *held == ours => *instance,
            _ => return Err(cancelled()),
        };
        let instance = match (writable, start) {
            // Review M1: a start of another adapter process booted the key
            // after the reservation; the sealed run never shares its instance.
            (Some(_), _) if reread >= reserved => {
                return Err(SandboxError::StateBusy {
                    vm_id: id,
                    instance: reread,
                });
            }
            (Some(_), _) => reserved,
            (None, None) => reserved.max(self.next_instance(&id, reread, None)?),
            (None, Some(_)) => self.next_instance(&id, stored.max(reread), None)?,
        };
        let (console, lifeline, mut child) = blocking(|| spawn(&vm, state_key, instance, cmd))
            .map_err(|e| {
                tracing::warn!(path = %dir.display(), "cannot launch the VM: {e}");
                SandboxError::BootFailed(format!(
                    "cannot launch the VM in `~/.iii/sandbox/workers/<vm_id>` ({e})"
                ))
            })?;
        drop(generation_lock);
        let console = Arc::new(Mutex::new(Console {
            dir: vm,
            file: Some(console),
            len: 0,
            base: 0,
        }));
        let vm = Arc::new(Vm {
            instance,
            pid: Pid::from_raw(child.id().expect("a just-spawned child has a pid") as i32),
            started_at_ms: now_ms(),
            stopping: AtomicBool::new(false),
            reaped: AtomicBool::new(false),
            ended: watch::Sender::new(None),
            console: console.clone(),
            followers: watch::Sender::new(0),
            leased: AtomicBool::new(false),
            sealed,
        });
        let (stdout, stderr) = child.take_output().expect("output is piped");
        let pumps = [
            tokio::spawn(pump(stdout, LogStream::Stdout, console.clone())),
            tokio::spawn(pump(stderr, LogStream::Stderr, console)),
        ];
        self.preparations
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id);
        if let Some(placeholder) = placeholder.as_mut() {
            placeholder.prev = None;
        }
        slots.insert(id, Slot::Booted(vm.clone()));
        Ok(SpawnedVm {
            vm,
            child,
            lifeline,
            pumps,
        })
    }

    /// S504 for an unknown `vm_id`, S503 for another instance.
    pub fn status(&self, req: WorkerStatusRequest) -> Result<WorkerStatus, SandboxError> {
        self.authorize_vm(&req.auth, &req.vm_id)?;
        Ok(self.lookup(&req.vm_id, req.instance)?.status(&req.vm_id))
    }

    /// SIGTERM, then SIGKILL after `grace_ms`; `grace_ms: 0` kills at once.
    /// Returns the final status; an exited VM returns it as is, and one still
    /// preparing is cancelled before it boots, once its build has ended.
    pub async fn stop(&self, req: WorkerStopRequest) -> Result<WorkerStatus, SandboxError> {
        self.authorize_vm(&req.auth, &req.vm_id)?;
        // A boot still preparing is cancelled: its `start` never launches, and
        // this returns once that build has ended, so neither the start retried
        // after it nor a `destroy` writes the VM's state alongside it.
        let (cancelled, preparation) = {
            let mut slots = self.slots();
            let (start, consult) = match slots.get_mut(&req.vm_id) {
                Some(Slot::Preparing(i, start, cancelled)) if *i == req.instance => {
                    *cancelled = true;
                    (Some(*start), true)
                }
                None => (None, true),
                _ => (None, false),
            };
            let process = self
                .preparations
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(&req.vm_id)
                .filter(|(i, _)| consult && *i == req.instance)
                .map(|(_, p)| p.clone());
            (start, process)
        };
        if let Some(process) = preparation {
            process.stop();
            process.wait().await?;
            return Ok(WorkerStatus {
                vm_id: req.vm_id,
                instance: req.instance,
                state: State::Stopped,
                exit_code: None,
                signal: None,
                started_at_ms: 0,
                ended_at_ms: Some(process.terminal_time()),
                end_reason: None,
            });
        }
        if let Some(start) = cancelled {
            loop {
                let unreserved = self.unreserved.notified();
                if !matches!(self.slots().get(&req.vm_id), Some(Slot::Preparing(_, s, _)) if *s == start)
                {
                    break;
                }
                unreserved.await;
            }
            return Ok(WorkerStatus {
                vm_id: req.vm_id,
                instance: req.instance,
                state: State::Stopped,
                exit_code: None,
                signal: None,
                started_at_ms: 0,
                ended_at_ms: Some(now_ms()),
                end_reason: None,
            });
        }
        let vm = booted(&req.vm_id, self.lookup(&req.vm_id, req.instance)?)?;
        vm.stop(Duration::from_millis(req.grace_ms)).await?;
        Ok(Slot::Booted(vm).status(&req.vm_id))
    }

    /// Stream the VM's `console.log` into `req.channel` and return; a task
    /// pumps the records and closes the channel. S504 for an unknown `vm_id`.
    pub async fn logs(
        self: &Arc<Self>,
        iii: &IIIClient,
        mut req: WorkerLogsRequest,
    ) -> Result<WorkerLogsResponse, SandboxError> {
        self.authorize_vm(&req.auth, &req.vm_id)?;
        // Checked here: an error inside the task would reach no caller.
        let vm = booted(&req.vm_id, self.slot(&req.vm_id)?)?;
        let mut reply = WorkerLogsResponse::default();
        if req.from_end {
            let end = vm
                .console
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .end();
            req.cursor = Some(end);
            reply.cursor = (end > 0).then_some(end);
        }
        let probed = req.follow && vm.leased.load(Ordering::SeqCst);
        let every = self.lease_grace / LEASE_PROBES;
        let writer = open_writer(&req.channel)?;
        writer.bind(iii);
        // Written by the task below, after this handler returns: it closes it.
        writer.keep_open();
        let vms = self.clone();
        tokio::spawn(async move {
            // Connected now, not at the first record. When this adapter goes away, the engine
            // aborts a connected writer's stream, and that is how a supervisor learns its VM
            // went with it. An unattached writer would leave the reader open until the engine
            // sweeps the channel, minutes later. Bounded: `pump_logs` registers the follower a
            // lease waits for, so a stalled handshake must not hold it back past the grace. A
            // connect cut short here happens at the first record instead.
            let _ = tokio::time::timeout(every, writer.write(&[])).await;
            let channel = &writer;
            let pumped = tokio::select! {
                pumped = vms.pump_logs(&req, |record| async move {
                    let frame = serde_json::to_string(&record).map_err(|e| e.to_string())?;
                    channel
                        .send_text(&frame)
                        .await
                        .map_err(|e| e.to_string())
                }) => pumped,
                gone = reader_gone(channel, every), if probed => {
                    Err(SandboxError::FsChannelAborted(gone))
                }
            };
            if let Err(e) = pumped {
                tracing::info!(error = %e, vm_id = %req.vm_id, "worker log stream ended early");
            }
            // Connects even if nothing was sent, so the reader still sees the close.
            let _ = writer.write(&[]).await;
            let _ = writer.close().await;
        });
        Ok(reply)
    }

    /// Feed `sink` the instance's records from `req.cursor`. With `follow` it
    /// polls until the instance has exited and its log is drained; a sink error
    /// ends it too (S218). A `follow` holds the VM's lease for as long as it runs.
    pub(crate) async fn pump_logs<F, Fut>(
        &self,
        req: &WorkerLogsRequest,
        mut sink: F,
    ) -> Result<(), SandboxError>
    where
        F: FnMut(LogRecord) -> Fut,
        Fut: Future<Output = Result<(), String>>,
    {
        // Looked up before the join: only ids `vm_id()` made are in `slots`.
        let vm = booted(&req.vm_id, self.slot(&req.vm_id)?)?;
        let _follower = req.follow.then(|| Follower::new(vm.clone()));
        let path = self.base.join(&req.vm_id).join(CONSOLE_LOG);
        let mut ended = vm.ended.subscribe();
        let mut cursor = req.cursor.unwrap_or(0);
        loop {
            // Sampled before the read: the waiter records the exit after the
            // log is complete, so a read that follows it is the last one.
            let exited = ended.borrow().is_some();
            // shortcut: a blocking read, bounded by twice `CONSOLE_LOG_CAP`;
            // move it to `spawn_blocking` if the cap grows.
            match read_records(&vm.console, cursor) {
                Ok((records, next)) => {
                    cursor = next;
                    for record in records {
                        sink(record).await.map_err(SandboxError::FsChannelAborted)?;
                    }
                }
                // `destroy` removed the dir of an exited VM: nothing left to read.
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
                Err(e) => {
                    tracing::warn!(path = %path.display(), "cannot read the console log: {e}");
                    return Err(SandboxError::FsIo(format!(
                        "cannot read `~/.iii/sandbox/workers/<vm_id>/{CONSOLE_LOG}` ({e})"
                    )));
                }
            }
            if exited || !req.follow {
                return Ok(());
            }
            let _ = tokio::time::timeout(FOLLOW_POLL, ended.wait_for(Option::is_some)).await;
        }
    }

    /// Remove `state_key`'s VM state. With `prune`, all of it; without, all but
    /// the VM's data ([`remove_runtime_state`]), which a later start of the same
    /// `state_key` boots over again; its build directory is free either way.
    /// `destroyed` says whether anything went (runtime state, without `prune`);
    /// `kept` lists the data a destroy without `prune` left. S502 while it is preparing, running or
    /// being destroyed. It blocks for the removal: call it off the async runtime.
    pub fn destroy(
        &self,
        req: WorkerDestroyRequest,
    ) -> Result<WorkerDestroyResponse, SandboxError> {
        self.authorize(&req.auth, Some(&req.state_key))?;
        let id = vm_id(&req.state_key);
        let dir = self.base.join(&id);
        // The marker, not the lock, keeps a `start` out of a half-removed dir:
        // a legacy rootfs clone takes seconds to remove.
        let (prev, last) = {
            let mut slots = self.slots();
            refuse_busy(&id, slots.get(&id))?;
            // The build writes in `<vm_id>/`, so it must end first.
            if self.builds().contains(&id) {
                return Err(SandboxError::BuildInProgress(id));
            }
            let instance = slots.get(&id).map_or(0, Slot::instance);
            (
                slots.insert(id.clone(), Slot::Destroying(instance)),
                instance,
            )
        };
        // A seal owned by another manager also protects its private run state.
        // The marker keeps this process's starts out, so the flock wait does
        // not hold `slots` (review L6). Like a release, the lock does not
        // apply the host folder rules (review L7).
        let (base, generation_lock, last) = match blocking(|| {
            let base = state_dir::reach(&self.state_root, &self.base)?;
            let lock = lock_dir(state_dir::reopen(&base).map_err(|e| {
                SandboxError::FsIo(format!("the adapter state folder cannot be opened ({e})"))
            })?)?;
            mount_claims::launch_key(&self.base, &id, None)?;
            // Rev 3.6h: a VM folder is locked down before the removal; a
            // `<vm_id>` link goes itself in `remove_runtime_state`.
            if let Ok(at::Kind::Folder) = at::kind(&base, id.as_ref()) {
                state_dir::vm_dir_locked(&base, &self.base, &id)?;
            }
            // A daemon restarted since the last boot knows it only from disk:
            // read by descriptor, not under `slots` (review H1).
            let stored = stored_instance_at(&base, &id).unwrap_or_else(|e| {
                tracing::warn!(vm_id = %id, "the VM state file cannot be read ({e}); the instance floor is the one in memory");
                0
            });
            let last = last.max(stored);
            Ok((base, lock, last))
        }) {
            Ok(held) => held,
            Err(e) => {
                let mut slots = self.slots();
                match prev {
                    Some(prev) => slots.insert(id, prev),
                    None => slots.remove(&id),
                };
                return Err(e);
            }
        };
        let removed = remove_runtime_state(&base, &self.base, &id, &id, req.prune);
        drop(generation_lock);
        let mut slots = self.slots();
        slots.remove(&id);
        // Even on failure: the removal may have reached `state.json` already.
        if last > 0 {
            self.destroyed().insert(id.clone(), last);
        }
        let (destroyed, kept) = match removed {
            Ok((removed, kept)) => (removed, kept),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (false, Vec::new()),
            Err(e) => {
                // Its state is still there, so keep reporting it.
                if let Some(prev) = prev {
                    slots.insert(id, prev);
                }
                tracing::warn!(path = %dir.display(), "cannot remove the VM state: {e}");
                return Err(SandboxError::FsIo(format!(
                    "cannot remove `~/.iii/sandbox/workers/<vm_id>` ({e})"
                )));
            }
        };
        let kept: Vec<String> = kept.iter().map(|p| p.display().to_string()).collect();
        for path in &kept {
            tracing::info!(vm_id = %id, path = %path, "worker::destroy kept the VM's data");
        }
        Ok(WorkerDestroyResponse { destroyed, kept })
    }

    /// Leave `vm_id`'s VM to its lease, from now on. Nothing is told when a client
    /// dies before it opens the logs, so the grace starts here.
    fn arm_lease(&self, vm_id: &str) {
        if let Some(Slot::Booted(vm)) = self.slots().get(vm_id) {
            vm.leased.store(true, Ordering::SeqCst);
            tokio::spawn(lease(vm.clone(), vm_id.to_string(), self.lease_grace));
        }
    }

    /// The instance the next boot of `vm_id` gets: above `stored`, what its
    /// `state.json` records (read outside `slots` with `stored_instance`),
    /// the floor a destroy left, and an ended VM in `slot`, its entry in
    /// `slots`. Call it holding `slots`.
    fn next_instance(
        &self,
        vm_id: &str,
        stored: u64,
        slot: Option<&Slot>,
    ) -> Result<u64, SandboxError> {
        let floor = self.destroyed().get(vm_id).copied().unwrap_or(0);
        // A VM booted after `stored` was read is in `slots`.
        let booted = match slot {
            Some(Slot::Booted(vm)) => vm.instance,
            _ => 0,
        };
        stored
            .max(floor)
            .max(booted)
            .checked_add(1)
            .ok_or_else(|| SandboxError::BootFailed("worker instance exhausted".into()))
    }

    /// What `<vm_id>/state.json` records, 0 before the first boot. Read
    /// before `slots` is taken, by descriptor from the proven state folder:
    /// a `<vm_id>` link is refused, and a FIFO never blocks (review H1).
    fn stored_instance(&self, vm_id: &str) -> Result<u64, SandboxError> {
        let base = state_dir::ensure(&self.state_root, &self.base)?;
        if matches!(at::kind(&base, vm_id.as_ref()), Ok(at::Kind::Missing)) {
            return Ok(0);
        }
        let dir = state_dir::vm_dir_proven(&base, &self.base, vm_id)?;
        read_instance(&dir).map_err(|e| {
            tracing::warn!(path = %self.base.join(vm_id).join(STATE_FILE).display(), "{e}");
            SandboxError::BootFailed(format!(
                "the VM state file `~/.iii/sandbox/workers/<vm_id>/{STATE_FILE}` cannot be read ({e})"
            ))
        })
    }

    /// Taken only while `slots` is held, so the two locks cannot deadlock.
    fn destroyed(&self) -> MutexGuard<'_, HashMap<String, u64>> {
        self.destroyed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// `vm_id`'s entry: S504 when there is none, S503 when it is on another instance.
    fn lookup(&self, vm_id: &str, instance: u64) -> Result<Slot, SandboxError> {
        let slot = self.slot(vm_id)?;
        if slot.instance() != instance {
            return Err(SandboxError::InstanceMismatch {
                vm_id: vm_id.to_string(),
                expected: instance,
                found: slot.instance(),
            });
        }
        Ok(slot)
    }

    /// `vm_id`'s entry, whatever its instance: S504 when there is none.
    fn slot(&self, vm_id: &str) -> Result<Slot, SandboxError> {
        match self.slots().get(vm_id) {
            None => Err(SandboxError::VmNotFound(vm_id.to_string())),
            // Review L6/L(6): a destroy marks the key before its flock wait and
            // puts it back when it fails, so the VM is busy, not gone, until
            // the destroy ends.
            Some(Slot::Destroying(instance)) => Err(SandboxError::StateBusy {
                vm_id: vm_id.to_string(),
                instance: *instance,
            }),
            Some(slot) => Ok(slot.clone()),
        }
    }

    fn slots(&self) -> MutexGuard<'_, HashMap<String, Slot>> {
        // Every write under the lock is one insert or remove, so a poisoned map is consistent.
        self.slots.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Constant-time token check; no token (or an empty one) is never matched.
    fn is_project_token(&self, auth: &str) -> bool {
        let token = self.token.as_deref().unwrap_or("");
        let diff = token
            .bytes()
            .zip(auth.bytes())
            .fold(0, |d, (a, b)| d | (a ^ b));
        !token.is_empty() && token.len() == auth.len() && diff == 0
    }

    /// `auth` must be the project token or, for a call that names one, `state_key`'s scoped token.
    fn authorize(&self, auth: &str, state_key: Option<&str>) -> Result<(), SandboxError> {
        let token = self.token.as_deref().unwrap_or("");
        if self.is_project_token(auth)
            || state_key.is_some_and(|key| scoped_auth_matches(token, key, auth))
        {
            return Ok(());
        }
        Err(SandboxError::Unauthorized)
    }

    /// As `authorize`, for a call that names its VM by `vm_id`: a scoped token
    /// needs that VM's record of its state key.
    fn authorize_vm(&self, auth: &str, vm_id: &str) -> Result<(), SandboxError> {
        if self.is_project_token(auth) {
            return Ok(());
        }
        // Review L2: by descriptor from the state folder (`reach`: no mode
        // change); one that cannot be proven records no key.
        let key = state_dir::reach(&self.state_root, &self.base)
            .ok()
            .and_then(|base| stored_state_key(&base, vm_id));
        self.authorize(auth, key.as_deref())
    }

    /// `host_path`, canonicalized, if it lies under a canonicalized root.
    fn admit(&self, host_path: impl AsRef<Path>) -> Result<PathBuf, SandboxError> {
        let host_path = host_path.as_ref();
        if let Ok(path) = host_path.canonicalize()
            && self
                .roots
                .iter()
                .filter_map(|root| root.canonicalize().ok())
                .any(|root| path.starts_with(root))
        {
            return Ok(path);
        }
        if self.roots.is_empty() {
            return Err(SandboxError::SourceRejected(format!(
                "no host roots are configured (III_SANDBOX_HOST_ROOTS is empty); \
                 refusing host_path {}",
                host_path.display()
            )));
        }
        let roots: Vec<_> = self.roots.iter().map(|r| r.display().to_string()).collect();
        let roots = roots.join(", ");
        if let Err(e) = host_path.canonicalize() {
            return Err(SandboxError::SourceRejected(format!(
                "host_path {} cannot be read ({e}); it must exist under the host roots \
                 [{roots}] (III_SANDBOX_HOST_ROOTS)",
                host_path.display()
            )));
        }
        Err(SandboxError::SourceRejected(format!(
            "host_path {} is outside the host roots [{roots}] (III_SANDBOX_HOST_ROOTS)",
            host_path.display()
        )))
    }

    /// A source's `host_path`, as [`admit`](Self::admit). S501 when it is at or
    /// under Compose's state ([`in_compose_state`]), which holds the project
    /// token, unless it is a package directory Compose writes
    /// ([`is_package_dir`](Self::is_package_dir)): the source share hides `.iii`
    /// by name below its root only, and a build copies that root into the image.
    /// S501 too in this adapter's own state
    /// ([`refuse_adapter_state`](Self::refuse_adapter_state)).
    fn admit_source(&self, host_path: &str) -> Result<PathBuf, SandboxError> {
        let dir = self.admit(host_path)?;
        self.refuse_adapter_state(&dir, &format!("host_path {host_path}"))?;
        let states = self.compose_states();
        if in_compose_state(&dir, &states) && !self.is_package_dir(&dir, &states) {
            return Err(SandboxError::SourceRejected(format!(
                "host_path {host_path} resolves to {}, at or under Compose's state (`.iii`), \
                 which holds the project token: a source there must be a package directory \
                 Compose writes, <host root>/.iii/workers/<container>",
                dir.display()
            )));
        }
        if let Some(state) = state_below(&dir, &states) {
            return Err(SandboxError::SourceRejected(format!(
                "host_path {host_path} holds Compose's state at {}, which no `.iii` name \
                 hides there: the guest would see the project token",
                state.display()
            )));
        }
        Ok(dir)
    }

    /// Whether the canonical `dir` is a package directory Compose writes,
    /// `<root>/.iii/workers/<c>`: its `.iii` is, by identity, the `.iii` of a
    /// host root that is not itself in Compose's state (so a `.iii` that is a
    /// symlink, wherever it points, counts), `<c>` is one name that is not
    /// hidden, and neither `workers` nor `<c>` is a state folder under another
    /// name. Nothing above it: not `workers`, not `.iii`.
    fn is_package_dir(&self, dir: &Path, states: &[(PathBuf, (u64, u64))]) -> bool {
        use std::os::unix::fs::MetadataExt;
        let (Some(name), Some(workers)) = (dir.file_name(), dir.parent()) else {
            return false;
        };
        let Some(iii) = workers.parent() else {
            return false;
        };
        let iii = dir_identity(iii);
        let root_state = |root: &PathBuf| {
            let own = std::fs::metadata(root.join(".iii"))
                .ok()
                .filter(|m| m.is_dir())
                .map(|m| (m.dev(), m.ino()));
            own == iii
                && root
                    .canonicalize()
                    .is_ok_and(|r| !in_compose_state(&r, states))
        };
        let protected =
            |d: &Path| dir_identity(d).is_some_and(|id| states.iter().any(|(_, s)| *s == id));
        let name = name.as_encoded_bytes();
        !name.starts_with(b".")
            && !name.contains(&b'\\')
            && workers
                .file_name()
                .is_some_and(|n| n.as_encoded_bytes() == b"workers")
            && self.roots.iter().any(root_state)
            && !protected(workers)
            && !protected(dir)
    }

    /// The `mounts` of a build or a start, each `host_path` made canonical
    /// (symlinks resolved) before the roots are checked, so no link leads out of
    /// them. S001 for a list `validate_mounts` refuses, a `guest_path` at, under
    /// or above a folder the adapter mounts itself, one with a `;` (which ends an
    /// item of the guest's mount list), or any mount in the legacy rootfs mode,
    /// which does not advertise `worker.mounts`. S501 for a `host_path` that is
    /// not a directory under the host roots, or whose canonical form has a `:`
    /// (which ends the host part of `__vm-boot --mount`) or is not UTF-8. S001,
    /// for every token, for one at or under Compose's state, which holds the
    /// project token ([`in_compose_state`]): checked before it must be a
    /// directory, so `.iii/.../state.json` gets it too; and for one that holds
    /// a state folder no `.iii` name leads to ([`state_below`]). S001 too, first,
    /// for one at or under this adapter's own state, by identity, and for one
    /// that holds it where no `.iii` name hides it; and, for a writable mount,
    /// for one that holds a host root's `.iii` (made or not), Compose's state,
    /// this adapter's state or a file it loads, or a place on the way to one
    /// ([`MountGuard::writable_refusal`]): a writable share hides nothing. S001
    /// for every mount when what they are checked against cannot be read
    /// ([`mount_guard`](Self::mount_guard)). S505
    /// for a writable mount with a scoped token: only the project token makes
    /// one, so no VM can write into a build directory another VM records,
    /// before or after its start (Compose's own mount is read-only).
    fn admit_mounts(
        &self,
        auth: &str,
        mounts: &[WorkerMount],
    ) -> Result<Vec<WorkerMount>, SandboxError> {
        self.admit_mounts_in(auth, mounts, crate::cli::overlay::overlay_active())
    }

    fn admit_mounts_in(
        &self,
        auth: &str,
        mounts: &[WorkerMount],
        overlay: bool,
    ) -> Result<Vec<WorkerMount>, SandboxError> {
        if mounts.is_empty() {
            return Ok(Vec::new());
        }
        if !overlay {
            return Err(SandboxError::InvalidRequest(
                "mounts need the overlay rootfs mode; this adapter runs in the legacy mode \
                 (III_ROOTFS_MODE=legacy, or a build without an embedded iii-init), which does \
                 not advertise worker.mounts"
                    .to_string(),
            ));
        }
        if !self.is_project_token(auth)
            && let Some(index) = mounts.iter().position(|m| !m.read_only)
        {
            return Err(SandboxError::ScopeRefused(format!(
                "make a writable mount: mounts[{index}] ({} at {}) must be read_only, or the \
                 request must carry the project token",
                mounts[index].host_path, mounts[index].guest_path
            )));
        }
        validate_mounts(mounts).map_err(SandboxError::InvalidRequest)?;
        // The guest paths ride the kernel command line (III_VIRTIOFS_MOUNTS).
        let bytes = worker_mounts_cmdline_bytes(mounts.iter().map(|m| m.guest_path.as_str()));
        let budget = CMDLINE_ENV_BUDGET - CMDLINE_PLUMBING_RESERVE;
        if bytes > budget {
            return Err(SandboxError::InvalidRequest(format!(
                "mounts take up to {bytes} bytes of the VM kernel command line, over the \
                 {budget} this adapter gives them: fewer or shorter guest paths"
            )));
        }
        let states = self.compose_states();
        let guard = self.mount_guard().map_err(|e| {
            SandboxError::InvalidRequest(format!(
                "mounts: this adapter cannot read what it checks a mount against ({e}), so it \
                 admits none"
            ))
        })?;
        let mut admitted = Vec::with_capacity(mounts.len());
        for (index, mount) in mounts.iter().enumerate() {
            let guest = mount.guest_path.as_str();
            if let Some(own) = ADAPTER_GUEST_PATHS
                .iter()
                .find(|own| is_at_or_under(guest, own) || is_at_or_under(own, guest))
            {
                return Err(SandboxError::InvalidRequest(format!(
                    "mounts[{index}].guest_path {guest:?} is at, under or above {own:?}, which \
                     this adapter mounts itself"
                )));
            }
            if !cmdline_carries(guest) {
                return Err(SandboxError::InvalidRequest(format!(
                    "mounts[{index}].guest_path {guest:?} cannot reach the VM: the kernel \
                     command line carries printable ASCII only, with no '\"'"
                )));
            }
            if guest.contains(';') {
                return Err(SandboxError::InvalidRequest(format!(
                    "mounts[{index}].guest_path {guest:?} has a \";\", which this adapter \
                     cannot pass to the guest"
                )));
            }
            let refused =
                |why: String| SandboxError::SourceRejected(format!("mounts[{index}]{why}"));
            let host = self.admit(&mount.host_path).map_err(|e| match e {
                SandboxError::SourceRejected(why) => refused(format!(": {why}")),
                e => e,
            })?;
            let home = guard.home.as_deref();
            if guard.state_ids.iter().any(|id| is_in(&host, *id)) {
                let name = named(&host, None, home).map_or(String::new(), |n| format!(" ({n})"));
                return Err(SandboxError::InvalidRequest(format!(
                    "mounts[{index}].host_path {:?} is in this adapter's state{name}, its image \
                     cache, firmware and VM folders: no mount may show it. Mount a folder \
                     outside it",
                    mount.host_path
                )));
            }
            if in_compose_state(&host, &states) {
                return Err(SandboxError::InvalidRequest(format!(
                    "mounts[{index}].host_path {:?} resolves to {}, at or under Compose's \
                     state (`.iii`), which holds the project token: no mount may show it",
                    mount.host_path,
                    host.display()
                )));
            }
            if let Some(state) = state_below(&host, &states) {
                return Err(SandboxError::InvalidRequest(format!(
                    "mounts[{index}].host_path {:?} holds Compose's state at {}, which no \
                     `.iii` name hides there: no mount may show it",
                    mount.host_path,
                    state.display()
                )));
            }
            if mount.read_only
                && let Some((place, rest)) = guard.state.iter().find_map(|reach| {
                    below(&host, &reach.last)
                        .filter(|rest| !has_compose_state_part(rest))
                        .map(|rest| (&reach.last, rest))
                })
            {
                tracing::warn!(mount = %host.display(), state = %place.display(), "refused a read-only mount that shows the adapter state under another name");
                return Err(SandboxError::InvalidRequest(format!(
                    "mounts[{index}].host_path {:?}: the adapter state is reachable in this \
                     mount under another name ({}), which no `.iii` name hides: no mount may \
                     show it. Mount a folder that does not hold it",
                    mount.host_path,
                    named(place, Some(rest), home).unwrap_or_default()
                )));
            }
            if !mount.read_only
                && let Some(refusal) = guard.writable_refusal(&host)
            {
                return Err(SandboxError::InvalidRequest(format!(
                    "mounts[{index}].host_path {:?} {refusal}",
                    mount.host_path
                )));
            }
            if !host.is_dir() {
                return Err(refused(format!(
                    ".host_path {:?} is not a directory",
                    mount.host_path
                )));
            }
            let host = match host.to_str() {
                Some(host) if !host.contains(':') => host.to_string(),
                _ => {
                    return Err(refused(format!(
                        ".host_path {:?} resolves to {}, which this adapter cannot share: it \
                         must be UTF-8 with no \":\"",
                        mount.host_path,
                        host.display()
                    )));
                }
            };
            admitted.push(WorkerMount {
                host_path: host,
                guest_path: mount.guest_path.clone(),
                read_only: mount.read_only,
            });
        }
        Ok(admitted)
    }

    /// S501 when the canonical `path`, made or not, is in this adapter's own
    /// state: the base (the VM folders), `~/.iii/cache`, `~/.iii/lib`, or a
    /// file it loads. By the device and inode of an existing ancestor, or by
    /// the place of one not made yet. For a source and an output folder,
    /// which a scoped token, so a running worker, may name. Narrower than
    /// the mounts' state, all of `~/.iii`: Compose's folders there (a
    /// package directory `~/.iii/workers/<c>` of a project at `$HOME`) are
    /// for Compose's rules. Fails closed: any read error other than a
    /// missing part refuses.
    fn refuse_adapter_state(&self, path: &Path, what: &str) -> Result<(), SandboxError> {
        let unread = |e: std::io::Error| {
            SandboxError::SourceRejected(format!(
                "{what}: this adapter cannot read what it checks a path against ({e}), so it \
                 admits none"
            ))
        };
        let home = self.home.as_ref();
        let places = (home.iter())
            .flat_map(|home| [home.join(".iii/cache"), home.join(".iii/lib")])
            .chain([self.base.clone()])
            .chain(self.own_files.iter().cloned());
        for place in places {
            let place = reach(&place).map_err(unread)?;
            let id = folder_identity(&place.last).map_err(unread)?;
            if path.starts_with(&place.last) || id.is_some_and(|id| is_in(path, id)) {
                let home = home.and_then(|home| home.canonicalize().ok());
                let name =
                    named(path, None, home.as_deref()).map_or(String::new(), |n| format!(" ({n})"));
                return Err(SandboxError::SourceRejected(format!(
                    "{what} is in this adapter's state{name}, its image cache, firmware and \
                     VM folders: choose a folder outside the adapter state"
                )));
            }
        }
        Ok(())
    }

    /// What the mounts of one request are checked against, read once. It
    /// fails closed: an error other than a missing folder refuses them all.
    fn mount_guard(&self) -> std::io::Result<MountGuard> {
        let missing = |e: &std::io::Error| {
            matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            )
        };
        let mut state = Vec::new();
        if let Some(root) = self.home.as_ref().map(|home| home.join(".iii")) {
            state.push(root.clone());
            match std::fs::read_dir(&root) {
                Ok(entries) => {
                    for entry in entries {
                        let entry = entry?;
                        if entry.file_type()?.is_symlink() {
                            state.push(entry.path());
                        }
                    }
                }
                Err(e) if missing(&e) => {}
                Err(e) => return Err(e),
            }
        }
        state.push(self.base.clone());
        let state = state
            .iter()
            .map(|p| reach(p))
            .collect::<std::io::Result<Vec<_>>>()?;
        let files =
            (self.own_files.iter().map(|p| reach(p))).collect::<std::io::Result<Vec<_>>>()?;
        let ids = |reaches: &[Reach]| -> std::io::Result<Vec<(u64, u64)>> {
            let mut ids = Vec::new();
            for reach in reaches {
                ids.extend(folder_identity(&reach.last)?);
            }
            Ok(ids)
        };
        let (state_ids, file_ids) = (ids(&state)?, ids(&files)?);
        let mut compose = Vec::new();
        for root in &self.roots {
            let dir = root.join(".iii/compose");
            compose.push(reach(&root.join(".iii"))?);
            compose.push(reach(&dir)?);
            match std::fs::read_dir(&dir) {
                Ok(entries) => {
                    for entry in entries {
                        compose.push(reach(&entry?.path())?);
                    }
                }
                Err(e) if missing(&e) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(MountGuard {
            home: self.home.as_ref().and_then(|home| home.canonicalize().ok()),
            state,
            state_ids,
            files,
            file_ids,
            compose,
        })
    }

    /// Compose's state folders of every host root ([`compose_state_dirs`]).
    fn compose_states(&self) -> Vec<(PathBuf, (u64, u64))> {
        self.roots
            .iter()
            .flat_map(|root| compose_state_dirs(&root.join(".iii")))
            .collect()
    }

    /// Each host root's `.iii`, for the VM's read-only shares to hide by
    /// identity (`__vm-boot --compose-state`).
    fn compose_state_roots(&self) -> Vec<PathBuf> {
        self.roots.iter().map(|root| root.join(".iii")).collect()
    }
}

/// Whether the canonical `host` is at or under Compose's state: a part named
/// `.iii` in any case, or a folder with the identity of one of `states` (a
/// root's `.iii` or its state folders reached by a bind mount or a symlink, or
/// a name the filesystem folds to `.iii`).
fn in_compose_state(host: &Path, states: &[(PathBuf, (u64, u64))]) -> bool {
    host.ancestors().any(|dir| {
        dir.file_name()
            .is_some_and(|name| is_compose_state(name.as_encoded_bytes()))
            || dir_identity(dir).is_some_and(|id| states.iter().any(|(_, s)| *s == id))
    })
}

/// A state folder in the canonical `dir` that no `.iii` name leads to, so a
/// share of `dir` would show it under another name (`.iii` a symlink to
/// `<project>/real`): a read-only share hides `.iii` by name, a writable one
/// nothing ([`MountGuard::writable_refusal`]). A `dir` that is a state folder
/// is refused before, by [`in_compose_state`].
fn state_below<'a>(dir: &Path, states: &'a [(PathBuf, (u64, u64))]) -> Option<&'a Path> {
    states.iter().map(|(path, _)| path.as_path()).find(|path| {
        below(dir, path).is_some_and(|rest| {
            !rest
                .components()
                .any(|part| is_compose_state(part.as_os_str().as_encoded_bytes()))
        })
    })
}

/// The part of `path` below the folder `host`: by path, or where an
/// ancestor of `path` is `host` by device and inode (`host` another name of
/// it, as a bind mount). `None` when `host` is not at or above it.
fn below<'a>(host: &Path, path: &'a Path) -> Option<&'a Path> {
    use std::os::unix::fs::MetadataExt;
    if let Ok(rest) = path.strip_prefix(host) {
        return Some(rest);
    }
    let id = std::fs::metadata(host)
        .ok()
        .filter(|m| m.is_dir())
        .map(|m| (m.dev(), m.ino()))?;
    let at = path.ancestors().find(|dir| dir_identity(dir) == Some(id))?;
    path.strip_prefix(at).ok()
}

/// Where a path leads, resolved one part at a time ([`reach`]).
struct Reach {
    /// Each place the resolution passes before its end: every link, and
    /// every folder it enters. A writable mount that holds one below its root
    /// could replace it, and so change where the path leads.
    passed: Vec<PathBuf>,
    /// Where the path ends: the folder or file, or where it would be made.
    last: PathBuf,
}

/// Resolves `path` one part at a time with lstat, as the kernel does, and
/// records each place it passes ([`Reach`]). A missing part ends the walk;
/// the rest is kept as written. ELOOP after 40 links, and any error other
/// than a missing part: the caller then admits nothing.
fn reach(path: &Path) -> std::io::Result<Reach> {
    use std::path::Component;
    enum Part {
        Root,
        Up,
        Name(std::ffi::OsString),
    }
    let parts = |path: &Path| -> Vec<Part> {
        (path.components().rev())
            .filter_map(|part| match part {
                Component::RootDir => Some(Part::Root),
                Component::ParentDir => Some(Part::Up),
                Component::Normal(name) => Some(Part::Name(name.to_os_string())),
                Component::CurDir | Component::Prefix(_) => None,
            })
            .collect()
    };
    let mut todo = parts(&std::path::absolute(path)?);
    let (mut at, mut passed, mut links, mut gone) = (PathBuf::from("/"), Vec::new(), 0, false);
    while let Some(part) = todo.pop() {
        match part {
            Part::Root => at = PathBuf::from("/"),
            Part::Up => {
                at.pop();
            }
            Part::Name(name) => {
                let next = at.join(&name);
                if gone {
                    at = next;
                    continue;
                }
                match std::fs::symlink_metadata(&next) {
                    Ok(meta) if meta.file_type().is_symlink() => {
                        links += 1;
                        if links > 40 {
                            return Err(std::io::Error::from_raw_os_error(libc::ELOOP));
                        }
                        let target = std::fs::read_link(&next)?;
                        passed.push(next);
                        // Relative to the link's folder, `at`.
                        todo.extend(parts(&target));
                    }
                    Ok(meta) => {
                        gone = !meta.is_dir();
                        passed.push(next.clone());
                        at = next;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        gone = true;
                        passed.push(next.clone());
                        at = next;
                    }
                    Err(e) => return Err(e),
                }
            }
        }
    }
    Ok(Reach { passed, last: at })
}

/// The device and inode of `path` when it is a folder; `None` when it is
/// missing or not one. Any other error is returned.
fn folder_identity(path: &Path) -> std::io::Result<Option<(u64, u64)>> {
    use std::os::unix::fs::MetadataExt;
    match std::fs::metadata(path) {
        Ok(meta) => Ok(meta.is_dir().then(|| (meta.dev(), meta.ino()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Whether the canonical `host` is at or under the folder `id`.
fn is_in(host: &Path, id: (u64, u64)) -> bool {
    host.ancestors().any(|dir| dir_identity(dir) == Some(id))
}

/// Whether a part of `rest` is named `.iii`, in any case: a read-only share
/// hides what lies below it.
fn has_compose_state_part(rest: &Path) -> bool {
    rest.components()
        .any(|part| is_compose_state(part.as_os_str().as_encoded_bytes()))
}

/// How an error names `place` with no full host path: `~/<path>` under
/// `home`, else `rest`, its path in the mount; `None` with neither.
fn named(place: &Path, rest: Option<&Path>, home: Option<&Path>) -> Option<String> {
    match home.and_then(|home| place.strip_prefix(home).ok()) {
        Some(under) => Some(format!("~/{}", under.display())),
        None => rest.map(|rest| match rest.as_os_str().is_empty() {
            true => ".".to_string(),
            false => rest.display().to_string(),
        }),
    }
}

/// What the mounts of one request are checked against
/// ([`WorkerVms::mount_guard`]).
struct MountGuard {
    /// The canonical home, to name a place under it `~/...`.
    home: Option<PathBuf>,
    /// The adapter's own state: `<home>/.iii`, each symlink directly in it
    /// (its `cache` or `lib` moved elsewhere), and `base`. No mount may show
    /// it.
    state: Vec<Reach>,
    /// The device and inode of each of `state` that is a folder.
    state_ids: Vec<(u64, u64)>,
    /// The files the adapter loads ([`WorkerVmState::own_files`]): no
    /// writable mount may hold them, or lie in a folder of them.
    files: Vec<Reach>,
    file_ids: Vec<(u64, u64)>,
    /// Each host root's `.iii`, made or not, its `compose/` and each entry
    /// in that: a writable mount must not hold them.
    compose: Vec<Reach>,
}

impl MountGuard {
    /// Why a writable mount of the canonical `host` is refused, and what to
    /// do: it holds a place of `compose`, `state` or `files`, at its end, or
    /// on its way below the mount's root ([`Reach::passed`]), which the guest
    /// could make or replace; or it lies in a folder of `files`. A writable
    /// share hides nothing, so a read-only mount, or a sealed one, helps only
    /// where a `.iii` name leads to the place.
    fn writable_refusal(&self, host: &Path) -> Option<String> {
        let held = |reaches: &[Reach]| {
            reaches.iter().find_map(|reach| {
                if let Some(rest) = below(host, &reach.last) {
                    return Some((reach.last.clone(), rest.to_path_buf(), true));
                }
                reach.passed.iter().find_map(|place| {
                    below(host, place)
                        .filter(|rest| !rest.as_os_str().is_empty())
                        .map(|rest| (place.clone(), rest.to_path_buf(), false))
                })
            })
        };
        let hidden = "Mount a subfolder that holds no `.iii`, or mount it read-only";
        let shown = "Mount a folder that does not hold it";
        for (reaches, whose, read_only_helps) in [
            (&self.compose, "Compose's state", false),
            (&self.state, "this adapter's state", false),
            (&self.files, "a file this adapter loads", true),
        ] {
            let Some((place, rest, last)) = held(reaches) else {
                continue;
            };
            let what = match (last, std::fs::symlink_metadata(&place).is_ok()) {
                (true, true) => format!("holds {whose}"),
                (true, false) => format!("holds the place of {whose}, not made yet,"),
                (false, _) => format!("holds the way to {whose}"),
            };
            let advice = match (read_only_helps, has_compose_state_part(&rest)) {
                (true, _) => "Mount a folder that does not hold it, or mount it read-only",
                (false, true) => hidden,
                (false, false) => shown,
            };
            let name = named(&place, Some(&rest), self.home.as_deref()).unwrap_or_default();
            return Some(format!(
                "is writable and {what} ({name}): a writable mount hides nothing. {advice}"
            ));
        }
        self.file_ids.iter().any(|id| is_in(host, *id)).then(|| {
            "is writable and in a folder this adapter loads files from: a writable mount \
             hides nothing. Mount a folder outside it, or mount it read-only"
                .to_string()
        })
    }
}

/// Holds a `vm_id` for one build; frees it when dropped, the build cancelled or not.
struct BuildHold<'a>(&'a WorkerVms, String);

impl Drop for BuildHold<'_> {
    fn drop(&mut self) {
        self.0.builds().remove(&self.1);
    }
}

/// One `worker::build`, from its build VM to the renamed image.
struct BuildJob<'a> {
    writer_claim: &'a Arc<Marker>,
    worker_name: &'a str,
    dir: &'a Path,
    source: Source<'a>,
    /// The request's base image, over the manifest's; a binary package's.
    base_image: Option<&'a str>,
    out: &'a Path,
    scratch: &'a Path,
    /// Names the temporary image files: `<pid>-<seq>`.
    tag: &'a str,
    env: HashMap<String, String>,
    state: Arc<AtomicU8>,
    /// Where the blocking image writer runs, so a cancelled build can wait for it.
    image_writer: &'a WriterSlot,
    /// What the build did, for a caller that dropped it after the commit.
    done: &'a Mutex<BuildDone>,
    /// The request's `mounts`, admitted.
    mounts: &'a [WorkerMount],
    /// Each host root's `.iii` ([`WorkerVms::compose_state_roots`]).
    compose_state: &'a [PathBuf],
    /// A build VM, or a jail on a host with no KVM.
    boundary: jail_build::BuildBoundary,
}

/// What a build did before it may have been dropped: its base image once its
/// VM is set up, and its reply once the image is in place.
#[derive(Default)]
struct BuildDone {
    base_image: Option<BaseImageRef>,
    response: Option<WorkerBuildResponse>,
}

impl BuildJob<'_> {
    /// The jail of this build and its cgroup, the command set to enter it.
    #[cfg(target_os = "linux")]
    async fn jail_command(
        &self,
        launcher: &crate::sandbox_daemon::jail::Launcher,
    ) -> Result<(crate::cli::local_worker::BuildVm, jail_build::BuildLeaf), SandboxError> {
        let (mut vm, (vcpus, ram)) = crate::cli::local_worker::jail_build::jail_build_command(
            self.dir,
            self.source.package,
            self.source.run_override,
            self.source.executable,
            self.base_image,
            self.scratch,
            self.env.clone(),
            self.mounts,
            self.compose_state,
            launcher,
        )
        .await
        .map_err(SandboxError::BuildFailed)?;
        let leaf = jail_build::BuildLeaf::create(ram, vcpus).map_err(jail_build::no_leaf)?;
        leaf.enroll(&mut vm.command.command);
        Ok((vm, leaf))
    }

    #[cfg(not(target_os = "linux"))]
    async fn jail_command(
        &self,
        _launcher: &crate::sandbox_daemon::jail::Launcher,
    ) -> Result<(crate::cli::local_worker::BuildVm, ()), SandboxError> {
        Err(SandboxError::BuildFailed("no jail build on this OS".into()))
    }

    async fn run(self, log: &mut BuildLog<'_>) -> Result<WorkerBuildResponse, SandboxError> {
        // Rev 3.6h: a new folder (its name has this process's id), never
        // one that was there; `<vm_id>` is proven.
        std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
            .create(self.scratch)
            .map_err(|e| {
                tracing::warn!(path = %self.scratch.display(), "cannot create the build scratch: {e}");
                SandboxError::BuildFailed(format!(
                    "cannot create the build scratch in `~/.iii/sandbox/workers/<vm_id>` ({e})"
                ))
            })?;
        log.note(format!(
            "iii: building {} from {}",
            self.worker_name,
            self.dir.display()
        ))
        .await?;
        let (vm, leaf) = match &self.boundary {
            jail_build::BuildBoundary::Vm => (
                image_build_command(
                    self.dir,
                    self.source.package,
                    self.source.run_override,
                    self.source.executable,
                    self.base_image,
                    self.scratch,
                    self.env,
                    self.mounts,
                    self.compose_state,
                )
                .await
                .map_err(SandboxError::BuildFailed)?,
                None,
            ),
            jail_build::BuildBoundary::Jail(launcher) => {
                let (vm, leaf) = self.jail_command(launcher).await?;
                (vm, Some(leaf))
            }
            jail_build::BuildBoundary::Unavailable(reason) => {
                return Err(jail_build::no_boundary(reason));
            }
        };
        self.done
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .base_image = Some(BaseImageRef {
            digest: crate::cli::rootfs_cache::cached_digest(&vm.reference),
            reference: vm.reference.clone(),
        });
        let on = if leaf.is_some() { "jail" } else { "VM" };
        log.note(format!("iii: build {on} on {}", vm.reference))
            .await?;
        let status = run_build_vm(vm.command, log, self.writer_claim).await?;
        // The jail's processes are gone with its PID 1; the leaf kills strays.
        #[cfg(target_os = "linux")]
        drop(leaf);
        if !status.success() {
            let how = match (status.code(), status.signal()) {
                (Some(code), _) => format!("exited {code}"),
                (None, Some(signal)) => format!("was killed by signal {signal}"),
                _ => "ended".to_string(),
            };
            return Err(SandboxError::BuildFailed(format!(
                "the build of {} {how}; last output:\n{}",
                self.worker_name,
                log.tail()
            )));
        }
        log.note("iii: writing the image".to_string()).await?;
        let export = open_build_export(&vm.root).map_err(|e| {
            SandboxError::BuildFailed(format!("the build VM left no image root: {e}"))
        })?;
        let image = ImageWrite {
            _writer_claim: Some(self.writer_claim.clone()),
            export,
            out: self.out.to_path_buf(),
            spool: self.scratch.join("image.spool"),
            base_rootfs: vm.base_rootfs,
            tag: self.tag.to_string(),
            state: self.state.clone(),
        };
        let build_id = run_writer(self.image_writer, image).await.map_err(|e| {
            SandboxError::BuildFailed(format!(
                "cannot write the image of {} into {}: {e}",
                self.worker_name,
                self.out.display()
            ))
        })?;
        // The image is in place: the build is done whatever happens to `logs` now.
        let response = WorkerBuildResponse {
            build_id,
            base_image: self
                .done
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .base_image
                .clone()
                .expect("set once the build VM is"),
            built_at_ms: now_ms(),
        };
        self.done
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .response = Some(response.clone());
        let _ = log
            .note(format!(
                "iii: built {} into {}",
                response.build_id,
                self.out.join(IMAGE_FILE).display()
            ))
            .await;
        Ok(response)
    }
}

/// The blocking image writer of a build. Awaited where the build runs, and,
/// once the build is cancelled, before its key is freed.
type WriterSlot = tokio::sync::Mutex<Option<tokio::task::JoinHandle<Result<String, String>>>>;

/// Run `image.write()` off the runtime, its handle in `slot` until it ends.
async fn run_writer(slot: &WriterSlot, image: ImageWrite) -> Result<String, String> {
    let mut slot = slot.lock().await;
    let handle = slot.insert(tokio::task::spawn_blocking(move || image.write()));
    let written = handle.await;
    // No await between the end and here: a dropped caller leaves the handle.
    *slot = None;
    written.map_err(|e| format!("the image writer died: {e}"))?
}

/// Mark the build cancelled and wait for its writer, if one runs, to stop and
/// remove its temporary files. Returns what that writer returned: the build id
/// when it renamed the image into place before the cancel.
async fn cancel_writer(slot: &WriterSlot, state: &AtomicU8) -> Option<Result<String, String>> {
    let _ = state.compare_exchange(
        BUILD_RUNNING,
        BUILD_CANCELLED,
        Ordering::SeqCst,
        Ordering::SeqCst,
    );
    let mut slot = slot.lock().await;
    let handle = slot.as_mut()?;
    let written = handle.await;
    *slot = None;
    Some(
        written
            .map_err(|e| format!("the image writer died: {e}"))
            .and_then(|w| w),
    )
}

/// The temporary image files a build of an earlier adapter process left in
/// `out` (it died while writing): `.image.erofs.<pid>-<n>.partial` and
/// `.image.id.<pid>-<n>.partial` of another pid. This process's own may be a
/// running build's.
fn sweep_image_partials(out: &Path) {
    let Ok(entries) = std::fs::read_dir(out) else {
        return;
    };
    let mine = std::process::id().to_string();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(tag) = name.to_str().and_then(|name| {
            [IMAGE_FILE, IMAGE_ID_FILE].iter().find_map(|file| {
                name.strip_prefix(&format!(".{file}."))?
                    .strip_suffix(".partial")
            })
        }) else {
            continue;
        };
        if pid_seq(tag).is_some_and(|pid| pid != mine) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Whether no process `pid` runs (ESRCH); a pid out of range is gone.
fn pid_gone(pid: &str) -> bool {
    pid.parse::<i32>().map_or(true, |pid| {
        pid <= 0
            || nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None)
                == Err(nix::errno::Errno::ESRCH)
    })
}

/// The pid of a `<pid>-<seq>` build tag.
fn pid_seq(tag: &str) -> Option<&str> {
    let (pid, seq) = tag.split_once('-')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    (digits(pid) && digits(seq)).then_some(pid)
}

/// Spawn a build VM and stream its output into `log` until it exits. Dropped
/// early, it kills the VM.
async fn run_build_vm(
    vm: crate::cli::worker_manager::libkrun::VmCommand,
    log: &mut BuildLog<'_>,
    writer_claim: &Arc<Marker>,
) -> Result<std::process::ExitStatus, SandboxError> {
    let mut cmd = vm.command;
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // Recorded beside the writer's record (R7 soak S1).
    let spawned = crate::daemon_exit::attach_lifeline(&mut cmd).and_then(|lifeline| {
        Ok((
            lifeline,
            mount_claims::spawn_build_child(&mut cmd, writer_claim)?,
        ))
    });
    let (_lifeline, mut child) = spawned
        .map_err(|e| SandboxError::BuildFailed(format!("cannot launch the build VM: {e}")))?;
    let stdin = child.stdin.take();
    let env_stdin = vm.env_stdin;
    tokio::spawn(async move {
        if let Err(e) = crate::cli::worker_manager::libkrun::feed_env_stdin(stdin, &env_stdin).await
        {
            tracing::warn!(error = %e, "cannot send the build environment to the VM");
        }
    });
    let (lines, mut received) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(forward_lines(
        child.stdout.take().expect("stdout is piped"),
        LogStream::Stdout,
        lines.clone(),
    ));
    tokio::spawn(forward_lines(
        child.stderr.take().expect("stderr is piped"),
        LogStream::Stderr,
        lines,
    ));
    let (_cancel_on_drop, mut waiter) = mount_claims::wait_build_child(child, writer_claim);
    let status = loop {
        tokio::select! {
            Some((stream, line)) = received.recv() => log.record(stream, line).await?,
            status = &mut waiter => break status.map_err(|e| SandboxError::BuildFailed(format!("build waiter lost: {e}")))?
                .map_err(|e| SandboxError::BuildFailed(format!("cannot wait for the build VM: {e}")))?,
        }
    };
    // What the VM printed last, unless a grandchild holds the pipes open.
    tokio::time::timeout(DRAIN_GRACE, async {
        while let Some((stream, line)) = received.recv().await {
            log.record(stream, line).await?;
        }
        Ok::<_, SandboxError>(())
    })
    .await
    .unwrap_or(Ok(()))?;
    Ok(status)
}

/// Send one record per line of `out` to `lines`, as `pump` does for a VM's console.
async fn forward_lines(
    out: impl AsyncRead + Unpin,
    stream: LogStream,
    lines: tokio::sync::mpsc::UnboundedSender<(LogStream, String)>,
) {
    let mut out = BufReader::new(out);
    let mut line = Vec::new();
    loop {
        line.clear();
        match (&mut out).take(MAX_LINE).read_until(b'\n', &mut line).await {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let text = line.strip_suffix(b"\n").unwrap_or(&line);
        let text = text.strip_suffix(b"\r").unwrap_or(text);
        let text = String::from_utf8_lossy(text).into_owned();
        if lines.send((stream.clone(), text)).is_err() {
            return;
        }
    }
}

/// A build's `logs` channel: one `LogRecord` per text frame, and the last lines
/// for an S507.
struct BuildLog<'a> {
    channel: &'a OutputStream,
    cursor: u64,
    tail: VecDeque<String>,
}

impl<'a> BuildLog<'a> {
    fn new(channel: &'a OutputStream) -> Self {
        Self {
            channel,
            cursor: 0,
            tail: VecDeque::new(),
        }
    }

    /// One record; a write that fails ends the build.
    async fn record(&mut self, stream: LogStream, line: String) -> Result<(), SandboxError> {
        self.cursor += 1;
        if self.tail.len() == BUILD_TAIL_LINES {
            self.tail.pop_front();
        }
        self.tail.push_back(line.clone());
        let frame = serde_json::to_string(&LogRecord {
            stream,
            line,
            ts_ms: now_ms(),
            cursor: self.cursor,
        })
        .map_err(|e| SandboxError::BuildFailed(e.to_string()))?;
        self.channel.send_text(&frame).await.map_err(|e| {
            SandboxError::BuildFailed(format!(
                "build cancelled: its output cannot reach `logs` ({e})"
            ))
        })
    }

    /// A line of the adapter's own, on stderr.
    async fn note(&mut self, line: String) -> Result<(), SandboxError> {
        self.record(LogStream::Stderr, line).await
    }

    fn tail(&self) -> String {
        self.tail.iter().cloned().collect::<Vec<_>>().join("\n")
    }
}

/// The blocking part of a build: the exported root into an image in `out`.
struct ImageWrite {
    // A detached blocking writer still excludes sealed exports after cancellation.
    _writer_claim: Option<Arc<Marker>>,
    /// The tar the build VM exported.
    export: File,
    out: PathBuf,
    spool: PathBuf,
    base_rootfs: PathBuf,
    tag: String,
    state: Arc<AtomicU8>,
}

impl ImageWrite {
    /// Write `image.erofs` and `image.id` as temporary files, then put them in
    /// place: the previous `image.id` goes, the image is renamed in, and its id
    /// last ([`swap_image`], [`commit_image_id`]). A build cancelled before that
    /// leaves the previous pair; returns the build id.
    fn write(self) -> Result<String, String> {
        let tmp_image = self.out.join(format!(".{IMAGE_FILE}.{}.partial", self.tag));
        let tmp_id = self
            .out
            .join(format!(".{IMAGE_ID_FILE}.{}.partial", self.tag));
        let _tmp = [
            RemoveOnDrop(tmp_image.clone()),
            RemoveOnDrop(tmp_id.clone()),
        ];
        // The run reads the base image's env from here: the host's copy, not
        // whatever the build left at that path.
        let config =
            oci::read_rootfs_file_no_follow(&self.base_rootfs, Path::new(".oci-config.json"));
        let extra: Vec<crate::cli::erofs::ImageFile<'_>> = config
            .ok()
            .map(|data| crate::cli::erofs::ImageFile {
                path: ".oci-config.json",
                data,
                mode: 0o644,
            })
            .into_iter()
            .collect();
        let state = &self.state;
        let cancelled = || state.load(Ordering::SeqCst) == BUILD_CANCELLED;
        crate::cli::erofs::build_erofs_from_tar(
            self.export,
            &tmp_image,
            &self.spool,
            &extra,
            &cancelled,
        )?;
        // The image's bytes reach the disk before a rename can publish them.
        File::open(&tmp_image)
            .and_then(|image| image.sync_all())
            .map_err(|e| format!("flush the image: {e}"))?;
        let build_id =
            sha256_file(&tmp_image, &cancelled).map_err(|e| format!("hash the image: {e}"))?;
        write_new_file(&tmp_id, format!("{build_id}\n").as_bytes())
            .map_err(|e| format!("{}: {e}", tmp_id.display()))?;
        // Past this point the build is no longer cancelled.
        if state
            .compare_exchange(
                BUILD_RUNNING,
                BUILD_COMMITTED,
                Ordering::SeqCst,
                Ordering::SeqCst,
            )
            .is_err()
        {
            return Err("cancelled".to_string());
        }
        swap_image(&self.out, &tmp_image)?;
        // A crash here leaves the new image without an id: S508 until a rebuild.
        commit_image_id(&self.out, &tmp_id)?;
        Ok(build_id)
    }
}

/// The first of the two steps that put a written image in place: remove
/// `out/image.id`, flush that removal to disk, rename `image` to
/// `out/image.erofs`, and flush that too. Until [`commit_image_id`] renames the
/// new id in, `out` holds an image and no id, which a start refuses with S508: a
/// crash, a failed flush or a failed rename between the two steps leaves a
/// rebuild to do, never the new image under the previous build's id. One
/// writer per `output_dir` at a time is assumed: two builds of one VM are S509,
/// and nothing serializes two VMs sharing a directory (README, Known limits).
fn swap_image(out: &Path, image: &Path) -> Result<(), String> {
    match std::fs::remove_file(out.join(IMAGE_ID_FILE)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            return Err(format!("remove the previous image.id: {e}"));
        }
        _ => {}
    }
    sync_dir(out).map_err(|e| format!("flush {}: {e}", out.display()))?;
    std::fs::rename(image, out.join(IMAGE_FILE))
        .map_err(|e| format!("rename the image into place: {e}"))?;
    // So the id's rename can never reach the disk without the image's.
    sync_dir(out).map_err(|e| format!("flush {}: {e}", out.display()))
}

/// The second step after [`swap_image`]: rename the image's id into place. The
/// build is done then, so a failed last flush is not an error.
fn commit_image_id(out: &Path, id: &Path) -> Result<(), String> {
    std::fs::rename(id, out.join(IMAGE_ID_FILE))
        .map_err(|e| format!("rename image.id into place: {e}"))?;
    let _ = sync_dir(out);
    Ok(())
}

/// Flush the entries of `dir` (a create, rename or removal in it) to disk. A
/// filesystem that cannot flush a directory ([`flush_unsupported`]) gets a
/// warning, not an error, as 0.4.0 did: the order of the operations still
/// holds against a crash of this process, only not against a power failure.
fn sync_dir(dir: &Path) -> io::Result<()> {
    match File::open(dir)?.sync_all() {
        Err(e) if flush_unsupported(&e) => {
            tracing::warn!(dir = %dir.display(), error = %e, "this filesystem cannot flush a directory; going on without");
            Ok(())
        }
        flushed => flushed,
    }
}

/// EINVAL, ENOTSUP (EOPNOTSUPP) and EBADF from a directory's fsync: what
/// filesystems that do not flush directories answer (some network and
/// FAT-family volumes; `F_FULLFSYNC` on macOS).
fn flush_unsupported(e: &io::Error) -> bool {
    e.raw_os_error().is_some_and(|code| {
        [libc::EINVAL, libc::ENOTSUP, libc::EOPNOTSUPP, libc::EBADF].contains(&code)
    })
}

/// `sha256:<hex>` of a file's bytes; an error once `cancelled` returns true.
fn sha256_file(path: &Path, cancelled: &dyn Fn() -> bool) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        if cancelled() {
            return Err(io::Error::other("cancelled"));
        }
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("sha256:{}", hex::encode(hasher.finalize())))
}

/// Create `path` (it must not exist), write `data` and flush it to disk.
fn write_new_file(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)?;
    file.write_all(data)?;
    file.sync_all()
}

/// The build id `dir/image.id` records, trimmed; `None` when it is missing,
/// not a regular file, or not a short line of text.
fn read_image_id(dir: &Path) -> Option<String> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir.join(IMAGE_ID_FILE))
        .ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut id = String::new();
    file.take(256).read_to_string(&mut id).ok()?;
    let id = id.trim();
    (!id.is_empty()).then(|| id.to_string())
}

/// Removes a file or a directory tree when dropped, if it is still there.
struct RemoveOnDrop(PathBuf);

/// Remove `path` now, a directory tree or a file (a symlink itself, never its
/// target); a path already gone is no error.
fn remove_entry(path: &Path) -> io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        // A jail build's upper can hold folders of mode 000.
        let _ = crate::sandbox_daemon::overlay::remove_tree(&self.0);
    }
}

/// Removes the entry it names in its folder, by descriptor, when dropped
/// (review M3): a build's scratch in its proven `<vm_id>`.
struct RemoveIn(File, std::ffi::OsString);

impl Drop for RemoveIn {
    fn drop(&mut self) {
        if let Err(e) = crate::sandbox_daemon::overlay::remove_tree_at(&self.0, &self.1) {
            tracing::warn!(name = ?self.1, "cannot remove a build scratch: {e}");
        }
    }
}

/// Remove the scratch dirs (`build-<pid>-<seq>`) that a build of an earlier
/// adapter process, no longer running, left in `vm`, the proven `<vm_id>`;
/// this process's own builds remove theirs. Nothing else matches: not the `build-mode` seal,
/// nor a folder of another owner. By descriptor, following no link (review M3).
fn sweep_build_scratch(vm: &File) {
    let mine = std::process::id().to_string();
    let Ok(names) = at::names(vm) else {
        return;
    };
    let euid = unsafe { libc::geteuid() };
    for name in names {
        // Another adapter process's build runs while that process lives.
        let stale = name
            .to_str()
            .and_then(|name| name.strip_prefix(BUILD_SCRATCH_PREFIX))
            .and_then(pid_seq)
            .is_some_and(|pid| pid != mine && pid_gone(pid));
        let ours = || {
            nix::sys::stat::fstatat(
                vm,
                name.as_os_str(),
                nix::fcntl::AtFlags::AT_SYMLINK_NOFOLLOW,
            )
            .is_ok_and(|st| {
                nix::sys::stat::SFlag::from_bits_truncate(st.st_mode)
                    & nix::sys::stat::SFlag::S_IFMT
                    == nix::sys::stat::SFlag::S_IFDIR
                    && st.st_uid == euid
            })
        };
        if stale
            && ours()
            && let Err(e) = crate::sandbox_daemon::overlay::remove_tree_at(vm, &name)
        {
            tracing::warn!(name = ?name, "cannot remove a stale build scratch: {e}");
        }
    }
}

/// Make `vm_dir` a VM that boots builds; returns its data disk and the lines to
/// log. The first time, marked by the seal `<vm_id>/build-mode`, it keeps what
/// an earlier adapter left: a 0.26 overlay disk `root/upper.ext4` moves to
/// `upper.ext4.pre-build`, and a legacy rootfs clone `root/` to
/// `root.pre-build/`, with a fresh `root/` in its place. The data disk is
/// `<vm_id>/upper.ext4`, outside `root/` (the guest's share), and outlives
/// every build; only `worker::destroy` removes it.
///
/// Rev 3.6g: `dir` is `vm_dir` open (`state_dir::vm_dir_proven`); every step is
/// relative to it and follows no link. A `build-mode` or `upper.ext4` that
/// is not a regular file fails the start, and what it names is not touched.
fn adopt_build_mode(dir: &File, vm_dir: &Path, worker: &str) -> io::Result<(PathBuf, Vec<String>)> {
    use nix::fcntl::OFlag;
    let mut notes = Vec::new();
    match at::kind(dir, BUILD_MODE_SEAL.as_ref())? {
        at::Kind::File => {}
        at::Kind::Missing => {
            let (kept, root_moved) = keep_pre_build(dir, vm_dir, worker)?;
            if root_moved {
                // The guest's share: 0755 under any umask (Rev 3.6h, review H1).
                at::new_folder(dir, "root", 0o755)?;
            }
            notes = kept;
            let seal: File = nix::fcntl::openat(
                dir,
                BUILD_MODE_SEAL,
                OFlag::O_WRONLY
                    | OFlag::O_CREAT
                    | OFlag::O_EXCL
                    | OFlag::O_NOFOLLOW
                    | OFlag::O_CLOEXEC,
                nix::sys::stat::Mode::from_bits_truncate(0o600),
            )?
            .into();
            (&seal).write_all(b"1\n")?;
            seal.sync_all()?;
        }
        _ => return Err(io::Error::other("build-mode is not a regular file")),
    }
    Ok((ensure_upper_at(dir, vm_dir)?, notes))
}

/// `crate::cli::upper::ensure_upper_ext4` relative to the open `vm_dir`
/// (Rev 3.6g): an `upper.ext4` that is not a regular file fails, never
/// followed or replaced; a new one is made 0600 and moved in without replace.
fn ensure_upper_at(dir: &File, vm_dir: &Path) -> io::Result<PathBuf> {
    use crate::cli::upper::UPPER_NAME;
    use nix::fcntl::OFlag;
    let upper = std::ffi::OsStr::new(UPPER_NAME);
    match at::kind(dir, upper)? {
        at::Kind::File => return Ok(vm_dir.join(UPPER_NAME)),
        at::Kind::Missing => {}
        _ => return Err(io::Error::other("upper.ext4 is not a regular file")),
    }
    let tmp = format!("{UPPER_NAME}.{}.partial", std::process::id());
    at::remove(dir, tmp.as_ref())?;
    let out: File = nix::fcntl::openat(
        dir,
        tmp.as_str(),
        OFlag::O_WRONLY | OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
        nix::sys::stat::Mode::from_bits_truncate(0o600),
    )?
    .into();
    let moved = crate::cli::upper::write_golden_into(out)
        .and_then(|()| at::move_new(dir, tmp.as_ref(), dir, UPPER_NAME));
    if let Err(e) = moved {
        let _ = at::remove(dir, tmp.as_ref());
        // Another start of this VM made it first: a regular file is its disk.
        if e.raw_os_error() != Some(libc::EEXIST)
            || !matches!(at::kind(dir, upper)?, at::Kind::File)
        {
            return Err(e);
        }
    }
    Ok(vm_dir.join(UPPER_NAME))
}

/// Move the data an earlier adapter kept in `vm_dir/root/` beside it: a 0.26
/// overlay disk `root/upper.ext4` to `upper.ext4.pre-build`, a legacy rootfs
/// clone `root/` to `root.pre-build/` (or the first free `.<n>` of each).
/// `dir` is `vm_dir` open; no link is followed (`at`). Returns the lines to
/// log, and whether `root/` itself moved.
fn keep_pre_build(dir: &File, vm_dir: &Path, worker: &str) -> io::Result<(Vec<String>, bool)> {
    let mut notes = Vec::new();
    // A `root` that is a link or cannot be opened holds nothing to keep.
    let Ok(root) = at::folder(dir, "root".as_ref()) else {
        return Ok((notes, false));
    };
    let upper = std::ffi::OsStr::new(crate::cli::upper::UPPER_NAME);
    if matches!(at::kind(&root, upper)?, at::Kind::File) {
        let kept = at::move_to_unused(&root, upper, dir, PRE_BUILD_DISK)?;
        tracing::info!(path = %vm_dir.join(&kept).display(), "kept the pre-build data disk");
        notes.push(format!(
            "{worker}: kept the pre-build data disk at `~/.iii/sandbox/workers/<vm_id>/{kept}`"
        ));
    }
    // A legacy rootfs clone; an overlay trampoline has no `/bin` or `/usr`.
    let mut root_moved = false;
    for d in ["bin", "usr"] {
        root_moved |= !matches!(at::kind(&root, d.as_ref())?, at::Kind::Missing);
    }
    if root_moved {
        let kept = at::move_to_unused(dir, "root".as_ref(), dir, PRE_BUILD_ROOT)?;
        tracing::info!(path = %vm_dir.join(&kept).display(), "kept the pre-build root");
        notes.push(format!(
            "{worker}: kept the pre-build data disk at `~/.iii/sandbox/workers/<vm_id>/{kept}`"
        ));
    }
    Ok((notes, root_moved))
}

/// What `worker::destroy` without `prune` removes from `vm_dir`: the VM's
/// runtime state (`root/`, the console log, `state.json`, the state-key file,
/// build scratch) and its `build-dir` record, which frees its build directory.
/// What stays is the VM's data, the data disk `upper.ext4`, the pre-build
/// copies (`upper.ext4.pre-build[.<n>]`, `root.pre-build[.<n>]`) and a
/// replaced root (`root.replaced[.<n>]`, review H1), with the seal
/// `build-mode`: a later start with `build` boots over the same data disk.
/// Every destroy first moves the disk of a start without `build`
/// (`root/upper.ext4`, a 0.26 disk among them) or a legacy rootfs clone
/// (`root/`) to the next free pre-build name, sealed VM or not, so no destroy
/// without `prune` ever deletes what a guest wrote; a later start without
/// `build` begins with a new disk. A VM without data goes whole. Returns
/// whether runtime state went (`false` for a VM that is gone, or holds data
/// only), and the data paths kept.
fn remove_runtime_state(
    base: &File,
    shown: &Path,
    id: &str,
    worker: &str,
    prune: bool,
) -> io::Result<(bool, Vec<PathBuf>)> {
    // Review H1: by descriptor from the proven state folder. A `<vm_id>`
    // link goes itself, never its target.
    let name = std::ffi::OsStr::new(id);
    match at::kind(base, name)? {
        at::Kind::Missing => return Ok((false, Vec::new())),
        at::Kind::Link => {
            at::remove(base, name)?;
            return Ok((true, Vec::new()));
        }
        at::Kind::File | at::Kind::Other => {
            return Err(io::Error::from_raw_os_error(libc::ENOTDIR));
        }
        at::Kind::Folder => {}
    }
    let dir = at::folder(base, name)?;
    let vm_dir = shown.join(id);
    if prune {
        at::remove(base, name)?;
        return Ok((true, Vec::new()));
    }
    let sealed = !matches!(at::kind(&dir, BUILD_MODE_SEAL.as_ref())?, at::Kind::Missing);
    let mut removed = false;
    for note in keep_pre_build(&dir, &vm_dir, worker)?.0 {
        tracing::info!("{note}");
    }
    let mut kept = Vec::new();
    for entry in at::names(&dir)? {
        let name = entry.to_str().unwrap_or("");
        if is_vm_data(name) {
            kept.push(vm_dir.join(&entry));
        } else if name != BUILD_MODE_SEAL {
            at::remove(&dir, &entry)?;
            removed = true;
        }
    }
    if kept.is_empty() {
        at::remove(base, std::ffi::OsStr::new(id))?;
        return Ok((true, kept));
    }
    if !sealed {
        // What moved out of `root/` is pre-build data now: no start moves it again.
        let seal: File = nix::fcntl::openat(
            &dir,
            BUILD_MODE_SEAL,
            nix::fcntl::OFlag::O_WRONLY
                | nix::fcntl::OFlag::O_CREAT
                | nix::fcntl::OFlag::O_EXCL
                | nix::fcntl::OFlag::O_NOFOLLOW
                | nix::fcntl::OFlag::O_CLOEXEC,
            nix::sys::stat::Mode::from_bits_truncate(0o600),
        )?
        .into();
        (&seal).write_all(b"1\n")?;
        seal.sync_all()?;
    }
    kept.sort();
    Ok((removed, kept))
}

/// A name in `<vm_id>/` that holds the VM's data: `upper.ext4`, the
/// pre-build copies `upper.ext4.pre-build[.<n>]` and `root.pre-build[.<n>]`,
/// and a replaced root `root.replaced[.<n>]`.
fn is_vm_data(name: &str) -> bool {
    name == crate::cli::upper::UPPER_NAME
        || [PRE_BUILD_DISK, PRE_BUILD_ROOT, ROOT_REPLACED]
            .iter()
            .any(|kept| {
                name == *kept
                    || name
                        .strip_prefix(kept)
                        .and_then(|rest| rest.strip_prefix('.'))
                        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            })
}

/// `error`, followed by the paths a migration kept: a boot that fails after
/// `adopt_build_mode` must still tell where the old disk went, as no later
/// start will.
fn with_notes(error: String, notes: &[String]) -> String {
    if notes.is_empty() {
        return error;
    }
    format!("{error} ({})", notes.join("; "))
}

/// macOS, design 3.5 check 6: why the adapter state folders of this user
/// (`~/.iii/sandbox/workers`, as [`WorkerVms::from_env`] places them) fail
/// the owner, mode and ACL rules that each start applies
/// (`state_dir::ensure`, the same walk, so the same refusal), then the
/// group rule of `$HOME` and `~/.iii` that sealed staging applies
/// ([`home_folders`]); `None` when they pass. Like a start, it makes the
/// adapter's own folders when they are missing. A unit test reaches a real home only through
/// [`TEST_STATE_HOME`] (else `None`).
#[cfg(sealed_hvf)]
pub(crate) fn home_state_refusal() -> Option<String> {
    #[cfg(not(test))]
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/tmp"));
    #[cfg(test)]
    let home = TEST_STATE_HOME.with(|home| home.borrow().clone())?;
    let root = home.join(".iii/sandbox");
    if let Err(e) = state_dir::ensure(&root, &root.join("workers")) {
        return Some(with_docs(&e, e.code()));
    }
    // `$HOME` and `~/.iii` also take the group rule of sealed staging.
    // S300, as a start gives any `home_folders` error (`sandbox::create`).
    home_folders(&home.join(".iii"))
        .err()
        .map(|e| with_docs(&e, SandboxErrorCode::S300))
}

/// A refusal as a reason of `adapter::info`: its text, then the docs link of
/// its S-code, as the same refusal on a start shows it.
#[cfg(any(sealed_hvf, test))]
fn with_docs(text: &dyn std::fmt::Display, code: SandboxErrorCode) -> String {
    format!("{text} ({})", code.docs_url())
}

#[cfg(all(test, sealed_hvf))]
thread_local! {
    /// The home of [`home_state_refusal`] in this test thread.
    pub(crate) static TEST_STATE_HOME: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

/// Whether a sealed start finds a backend on this host: a sealed VM, else a jail.
pub fn sealed_backend_supported() -> bool {
    sealed_start::supported()
}

/// Why a sealed start finds no backend on this host, one line per cause
/// (`vm: `, `jail: `, `cgroup: `); `None` when it finds one.
pub fn sealed_backend_unavailable() -> Option<Vec<String>> {
    sealed_start::unavailable()
}

/// From one check of the host: [`sealed_backend_unavailable`], and when a
/// sealed start runs in the jail, why not in a VM (the VM's first failed
/// check, as its `vm: ` line would give it).
pub fn sealed_backend_reasons() -> (Option<Vec<String>>, Option<String>) {
    sealed_start::unavailable_and_vm()
}

/// Stable per `state_key`: the first 32 hex chars of its SHA-256.
pub fn vm_id(state_key: &str) -> String {
    hex::encode(Sha256::digest(state_key))[..32].to_string()
}

/// A request's source. `package` is the manifest name of a bundle or a binary
/// package; `executable`, set for a binary package only, its program relative
/// to `host_path`.
#[derive(Clone, Copy)]
struct Source<'a> {
    host_path: &'a str,
    package: Option<&'a str>,
    run_override: Option<&'a str>,
    executable: Option<&'a str>,
}

impl<'a> Source<'a> {
    fn of(source: &'a WorkerSource) -> Self {
        match source {
            WorkerSource::Bundle { package, host_path } => Self {
                host_path,
                package: Some(package),
                run_override: None,
                executable: None,
            },
            WorkerSource::Local {
                host_path,
                run_override,
            } => Self {
                host_path,
                package: None,
                run_override: run_override.as_deref(),
                executable: None,
            },
            WorkerSource::Binary {
                package,
                host_path,
                executable,
            } => Self {
                host_path,
                package: Some(package),
                run_override: None,
                executable: Some(executable),
            },
        }
    }

    /// The checks of the source in `dir`, its admitted `host_path`: S501 when
    /// it fails them. `need_base_image: false` lets a local worker's manifest
    /// leave its base image out (a build that names one, a start of a build).
    fn validate(&self, dir: &Path, need_base_image: bool) -> Result<(), SandboxError> {
        match (self.package, self.executable) {
            (Some(package), Some(executable)) => {
                validate_binary(dir, package, executable).map(drop)
            }
            _ => validate_source_with(dir, self.package, self.run_override, need_base_image)
                .map(drop),
        }
        .map_err(SandboxError::SourceRejected)
    }
}

/// The base image a build request names, trimmed: S001 when it is not a
/// plausible OCI image reference, or when a binary package's build names none.
fn build_base_image(base_image: Option<&str>, binary: bool) -> Result<Option<&str>, SandboxError> {
    match base_image.map(str::trim) {
        Some(image) if crate::cli::project::is_plausible_image_ref(image) => Ok(Some(image)),
        Some(image) => Err(SandboxError::InvalidRequest(format!(
            "base_image {image:?} is not a plausible OCI image reference"
        ))),
        None if binary => Err(SandboxError::InvalidRequest(
            "a binary source needs base_image: its package names no base image".to_string(),
        )),
        None => Ok(None),
    }
}

/// The VM of `slot`; S502 while there is no process yet, and Compose retries.
fn booted(vm_id: &str, slot: Slot) -> Result<Arc<Vm>, SandboxError> {
    match slot {
        Slot::Booted(vm) => Ok(vm),
        Slot::Preparing(instance, ..) | Slot::Destroying(instance) => {
            Err(SandboxError::StateBusy {
                vm_id: vm_id.to_string(),
                instance,
            })
        }
    }
}

/// S502 while `slot` is preparing or running.
fn refuse_busy(vm_id: &str, slot: Option<&Slot>) -> Result<(), SandboxError> {
    match slot {
        Some(slot) if slot.busy() => Err(SandboxError::StateBusy {
            vm_id: vm_id.to_string(),
            instance: slot.instance(),
        }),
        _ => Ok(()),
    }
}

/// One following `worker::logs` stream of a VM, for as long as it lives.
struct Follower(Arc<Vm>);

impl Follower {
    fn new(vm: Arc<Vm>) -> Self {
        vm.followers.send_modify(|n| *n += 1);
        Self(vm)
    }
}

impl Drop for Follower {
    fn drop(&mut self) {
        self.0.followers.send_modify(|n| *n -= 1);
    }
}

/// Stops `vm` once `grace` passes with nothing following it, however that came
/// about: a client that never opened the logs, or the last stream's end. A VM
/// that exited ends this.
async fn lease(vm: Arc<Vm>, vm_id: String, grace: Duration) {
    let mut followers = vm.followers.subscribe();
    let mut ended = vm.ended.subscribe();
    loop {
        tokio::select! {
            _ = ended.wait_for(Option::is_some) => return,
            _ = followers.wait_for(|n| *n > 0) => {}
            () = tokio::time::sleep(grace) => break,
        }
        tokio::select! {
            _ = ended.wait_for(Option::is_some) => return,
            _ = followers.wait_for(|n| *n == 0) => {}
        }
    }
    tracing::warn!(%vm_id, instance = vm.instance, ?grace, "no client follows this worker VM; stopping it");
    if let Err(e) = vm.stop(LEASE_STOP_GRACE).await {
        tracing::error!(error = %e, "leased worker stop failed");
    }
}

/// Resolves once a frame cannot reach `channel`'s reader. The engine closes a writer's
/// socket when its reader leaves, but a writer never reads that socket and a quiet
/// guest gives it nothing to fail on, so this writes a byte. Readers take records from text
/// frames only. The write after the one that meets the closed socket is the one that fails.
async fn reader_gone(channel: &OutputStream, every: Duration) -> String {
    loop {
        tokio::time::sleep(every).await;
        if let Err(e) = channel.write(&[0]).await {
            return e.to_string();
        }
    }
}

/// Drops `start`'s `Preparing` entry if it never launched (an error, a
/// cancel, or the call was dropped), so the key stays startable.
struct Unreserve<'a>(&'a WorkerVms, &'a str, u64);

impl Drop for Unreserve<'_> {
    fn drop(&mut self) {
        let mut slots = self.0.slots();
        if matches!(slots.get(self.1), Some(Slot::Preparing(_, start, _)) if *start == self.2) {
            slots.remove(self.1);
        }
        drop(slots);
        self.0.unreserved.notify_waiters();
    }
}

impl Slot {
    fn instance(&self) -> u64 {
        match self {
            Slot::Preparing(instance, ..) | Slot::Destroying(instance) => *instance,
            Slot::Booted(vm) => vm.instance,
        }
    }

    fn busy(&self) -> bool {
        match self {
            Slot::Preparing(..) | Slot::Destroying(_) => true,
            Slot::Booted(vm) => vm.ended.borrow().is_none(),
        }
    }

    fn status(&self, vm_id: &str) -> WorkerStatus {
        let (state, ended, started_at_ms, end_reason) = match self {
            // Nothing has started yet. `lookup` never hands out `Destroying`.
            Slot::Preparing(..) | Slot::Destroying(_) => (State::Preparing, None, 0, None),
            Slot::Booted(vm) => {
                let ended = *vm.ended.borrow();
                let state = match ended {
                    None if vm.sealed.as_ref().is_some_and(|p| !p.ready()) => State::Preparing,
                    None => State::Running,
                    Some(_) if vm.stopping.load(Ordering::SeqCst) => State::Stopped,
                    Some(_) => State::Exited,
                };
                // Only once ended: a sealed run's typed end (the memory watchdog's).
                let end_reason = ended
                    .and(vm.sealed.as_ref())
                    .and_then(|process| process.end_reason());
                (state, ended, vm.started_at_ms, end_reason)
            }
        };
        WorkerStatus {
            vm_id: vm_id.to_string(),
            instance: self.instance(),
            state,
            exit_code: ended.and_then(|e| e.exit_code),
            signal: ended.and_then(|e| e.signal),
            started_at_ms,
            ended_at_ms: ended.map(|e| e.at_ms),
            end_reason,
        }
    }
}

impl Vm {
    async fn record_exit(
        &self,
        status: Option<std::process::ExitStatus>,
        pumps: [tokio::task::JoinHandle<()>; 2],
    ) {
        let _ = tokio::time::timeout(DRAIN_GRACE, futures::future::join_all(pumps)).await;
        self.publish_exit(status);
    }

    fn publish_exit(&self, status: Option<std::process::ExitStatus>) {
        self.ended.send_replace(Some(Ended {
            exit_code: status.and_then(|s| s.code()),
            signal: status.and_then(|s| s.signal()),
            at_ms: now_ms(),
        }));
    }

    /// Signal the VM unless it was reaped already, since its pid may name another process by then.
    fn signal(&self, signal: Signal) {
        if !self.reaped.load(Ordering::SeqCst) {
            let _ = kill(self.pid, signal);
        }
    }

    /// SIGTERM, then SIGKILL after `grace`; a zero `grace` kills at once. Returns once
    /// the exit is recorded. A VM that already exited is left as it is.
    async fn stop(&self, grace: Duration) -> Result<(), SandboxError> {
        // Exit status is not the operational result of a sealed generation.
        if let Some(sealed) = &self.sealed {
            self.stopping.store(true, Ordering::SeqCst);
            sealed.stop();
            return sealed.wait().await;
        }
        if self.ended.borrow().is_some() {
            return Ok(());
        }
        self.stopping.store(true, Ordering::SeqCst);
        let mut ended = self.ended.subscribe();
        let gone = !grace.is_zero() && {
            self.signal(Signal::SIGTERM);
            tokio::time::timeout(grace, ended.wait_for(Option::is_some))
                .await
                .is_ok()
        };
        if !gone {
            self.signal(Signal::SIGKILL);
            let _ = ended.wait_for(Option::is_some).await;
        }
        Ok(())
    }
}

/// As `stored_instance`, from the proven state folder `base` (review H1): no
/// link at any level, no FIFO, a regular file of at most 4 KiB.
fn stored_instance_at(base: &File, id: &str) -> io::Result<u64> {
    match at::folder(base, id.as_ref()) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(0),
        dir => read_instance(&dir?),
    }
}

/// The instance `state.json` in the VM folder `dir` records, 0 when there
/// is none: a regular file (never a link or a FIFO) of at most 4 KiB.
fn read_instance(dir: &File) -> io::Result<u64> {
    let file = match at::regular_file(dir, STATE_FILE.as_ref()) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
        file => file?,
    };
    let mut data = Vec::new();
    file.take(4096).read_to_end(&mut data)?;
    Ok(serde_json::from_slice::<StateFile>(&data)?.instance)
}

/// Replace `state.json` in the VM folder `dir` with one recording
/// `instance`. Written to a new temp file and renamed over it, so a crash or
/// a full disk mid-write leaves the previous file whole: a truncated one
/// failed every later start.
fn store_instance(dir: &File, instance: u64) -> io::Result<()> {
    at::replace_file(
        dir,
        STATE_FILE,
        &serde_json::to_vec(&StateFile { instance })?,
    )
}

/// Record `state_key` in the VM folder `dir`, where `stored_state_key` reads
/// it: a new file (review M1), never one a link or a hard link names.
fn store_state_key(dir: &File, state_key: &str) -> io::Result<()> {
    at::fresh_file(dir, STATE_KEY_FILE, 0o600)?.write_all(state_key.as_bytes())
}

/// The state key `<vm_id>/` records in the proven state folder `base`, if any.
/// `vm_id` is whatever the caller sent, not yet authorized, and
/// `<vm_id>/root/` is the guest's: only an id `vm_id()` could have made is
/// opened. Review L2: by descriptor, no link at any level, a regular file of
/// at most 64 KiB, and only a key whose `vm_id` is `id`.
fn stored_state_key(base: &File, id: &str) -> Option<String> {
    if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let dir = at::folder(base, id.as_ref()).ok()?;
    let file = at::regular_file(&dir, STATE_KEY_FILE.as_ref()).ok()?;
    let mut state_key = String::new();
    file.take(STATE_KEY_LIMIT + 1)
        .read_to_string(&mut state_key)
        .ok()?;
    (state_key.len() as u64 <= STATE_KEY_LIMIT && vm_id(&state_key) == id).then_some(state_key)
}

/// The largest `<vm_id>/state_key` read.
const STATE_KEY_LIMIT: u64 = 64 * 1024;

/// A `<vm_id>/build-dir` record: the build directory of the VM of `state_key`.
#[derive(Serialize, Deserialize)]
struct BuildDirRecord {
    state_key: String,
    dir: PathBuf,
    /// Hex HMAC-SHA256 keyed by the project token, see `build_dir_mac`.
    mac: String,
}

/// The MAC of a `build-dir` record: over [`BUILD_DIR_DOMAIN`], the state key's
/// length and bytes, then the directory's bytes.
fn build_dir_mac(token: &str, state_key: &str, dir: &Path) -> Hmac<Sha256> {
    // HMAC takes a key of any length; only fixed-size MACs can refuse one.
    let mut mac =
        Hmac::<Sha256>::new_from_slice(token.as_bytes()).expect("HMAC accepts a key of any length");
    mac.update(BUILD_DIR_DOMAIN);
    mac.update(&(state_key.len() as u64).to_be_bytes());
    mac.update(state_key.as_bytes());
    mac.update(dir.as_os_str().as_encoded_bytes());
    mac
}

/// The build directory `<base>/<id>/build-dir` records, when the record is whole,
/// names a state key whose `vm_id` is `id`, and carries `token`'s MAC. As in
/// `stored_state_key`, only an id `vm_id()` could have made reaches the path.
#[cfg(test)]
fn read_build_dir(base: &Path, id: &str, token: &str) -> Option<PathBuf> {
    let base = at::folder(&File::open(base.parent()?).ok()?, base.file_name()?).ok()?;
    let vm = at::folder(&base, id.as_ref()).ok()?;
    match build_dir_record_at(&vm, id, token) {
        Ok(Some((dir, true))) => Some(dir),
        _ => None,
    }
}

/// The `build-dir` record in `vm`, the open `<id>` folder: the directory it
/// names, and whether `id` and `token` prove it. `None` for a missing
/// record; an error for one that cannot be read (no regular file of at most
/// 64 KiB, or no record), as then no directory is known.
fn build_dir_record_at(vm: &File, id: &str, token: &str) -> io::Result<Option<(PathBuf, bool)>> {
    let file = match at::regular_file(vm, BUILD_DIR_RECORD.as_ref()) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        file => file?,
    };
    if file.metadata()?.len() > 64 * 1024 {
        return Err(io::Error::other("an oversized record"));
    }
    let record: BuildDirRecord = serde_json::from_reader(file.take(64 * 1024))
        .map_err(|_| io::Error::other("an unreadable record"))?;
    let proven = !token.is_empty()
        && id.len() == 32
        && id.bytes().all(|b| b.is_ascii_hexdigit())
        && vm_id(&record.state_key) == id
        && hex::decode(&record.mac).is_ok_and(|tag| {
            build_dir_mac(token, &record.state_key, &record.dir)
                .verify_slice(&tag)
                .is_ok()
        });
    Ok(Some((record.dir, proven)))
}

/// Record `dir` as the build directory of `state_key`'s VM in `build-dir` of
/// `vm`, its proven `<vm_id>`: a temp file flushed and renamed over the record,
/// and the folder flushed, so a crash or a power failure leaves the previous
/// record or this one, whole.
fn store_build_dir(vm: &File, state_key: &str, dir: &Path, token: &str) -> io::Result<()> {
    let record = BuildDirRecord {
        state_key: state_key.to_string(),
        dir: dir.to_path_buf(),
        mac: hex::encode(build_dir_mac(token, state_key, dir).finalize().into_bytes()),
    };
    // A directory whose path is not UTF-8 fails here, and is never claimed.
    let data = serde_json::to_vec(&record)?;
    at::replace_file(vm, BUILD_DIR_RECORD, &data)
}

/// Every build directory a VM of `token`'s project recorded under `base`, with
/// its VM: the records `token` proves. A record that cannot be read or
/// proven is skipped.
fn recorded_build_dirs(state: &File, token: &str) -> Result<Vec<(String, PathBuf)>, SandboxError> {
    Ok(build_dir_records(state, token, false)?
        .into_iter()
        .filter_map(|(id, dir, proven)| proven.then_some((id, dir)))
        .collect())
}

/// Review C14: every build directory recorded under `base`, to reserve, with
/// its VM and whether `token` proves its record. A record of an earlier
/// session (Compose mints a token per session) or a forged one still
/// reserves its directory: a reservation only refuses more. A record that
/// cannot be read is S216: no directory is known. An unproven one that
/// names no absolute path is a hint of nothing (round 2): it is left out.
fn reserved_build_dirs(
    state: &File,
    token: &str,
) -> Result<Vec<(String, PathBuf, bool)>, SandboxError> {
    let mut dirs = build_dir_records(state, token, true)?;
    dirs.retain(|(_, dir, proven)| *proven || dir.is_absolute());
    if let Some((id, _, _)) = dirs.iter().find(|(_, dir, _)| !dir.is_absolute()) {
        return Err(unreadable_record(id));
    }
    Ok(dirs)
}

/// Every `build-dir` record in `state`, the proven adapter state folder,
/// that can be read, with its VM and whether `token` proves it. `strict`: a
/// listing or a record that cannot be read fails (S216), and the entries
/// are bounded; else it is skipped.
fn build_dir_records(
    state: &File,
    token: &str,
    strict: bool,
) -> Result<Vec<(String, PathBuf, bool)>, SandboxError> {
    let unavailable = || SandboxError::FsIo("cannot verify build directory records".into());
    // Review L3: every `<id>` and record by descriptor from the state folder.
    let flags =
        nix::fcntl::OFlag::O_RDONLY | nix::fcntl::OFlag::O_DIRECTORY | nix::fcntl::OFlag::O_CLOEXEC;
    let mut listing = nix::dir::Dir::openat(state, ".", flags, nix::sys::stat::Mode::empty())
        .map_err(|_| unavailable())?;
    let mut dirs = Vec::new();
    for (index, entry) in listing.iter().enumerate() {
        if strict && index >= mount_claims::STATE_ENTRY_LIMIT {
            return Err(mount_claims::state_limit(
                "entries in the adapter state directory",
                "STATE_ENTRY_LIMIT",
                mount_claims::STATE_ENTRY_LIMIT,
            ));
        }
        let entry = entry.map_err(|_| unavailable())?;
        let Some(id) = entry
            .file_name()
            .to_str()
            .ok()
            .filter(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        else {
            continue;
        };
        // No link, no file: a folder, or nothing proven.
        let found =
            at::folder(state, id.as_ref()).and_then(|vm| build_dir_record_at(&vm, id, token));
        match found {
            Ok(Some((dir, proven))) => dirs.push((id.to_owned(), dir, proven)),
            // A `<id>` removed since the listing holds no record.
            Ok(None) => (),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(_) if strict => return Err(unreadable_record(id)),
            Err(_) => (),
        }
    }
    Ok(dirs)
}

/// Round 3: S216 for the `build-dir` record of VM `id`, named by its id so
/// that the user knows which one to remove; no host path.
fn unreadable_record(id: &str) -> SandboxError {
    SandboxError::FsIo(format!(
        "cannot verify the build directory record of VM {id} \
         (`~/.iii/sandbox/workers/{id}/{BUILD_DIR_RECORD}`); destroy VM {id}, or delete that \
         record"
    ))
}
/// A directory's identity, device and inode, when `path` is a directory now
/// (not through a final symlink): two spellings of one directory share it.
fn dir_identity(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(path)
        .ok()
        .filter(|m| m.is_dir())
        .map(|m| (m.dev(), m.ino()))
}

/// Exclusive, blocking lock over the `build-dir` records of `base`, across
/// threads and processes: an flock on the `base` directory itself, so no lock
/// file outlives the last VM. Released when the handle drops or the process
/// exits. `None` where the filesystem cannot lock a directory
/// ([`lock_unsupported`], NFS among them): a warning, once, and the claims are
/// then serialized within this adapter process only, by its mutex.
/// Runs `f`, which may block on file system walks (the write-claim audits).
/// On a multi-thread runtime the worker first hands its other tasks to
/// another thread. On a current-thread runtime (the private manager), where
/// `block_in_place` cannot run, or with no runtime, `f` runs inline.
fn blocking<T>(f: impl FnOnce() -> T) -> T {
    use tokio::runtime::{Handle, RuntimeFlavor};
    match Handle::try_current() {
        Ok(h) if h.runtime_flavor() == RuntimeFlavor::MultiThread => tokio::task::block_in_place(f),
        _ => f(),
    }
}

impl WorkerVmState {
    /// The flock on the adapter state folder that `state_dir::ensure` proved
    /// private (Rev 3.6d), on the descriptor of that proof.
    fn lock_build_dirs(&self) -> Result<Option<File>, SandboxError> {
        lock_dir(state_dir::ensure(&self.state_root, &self.base)?)
    }
}

/// The flock on `dir`, a proven adapter state folder. Each call needs its own
/// open of the folder: an flock belongs to the open, not to the descriptor.
fn lock_dir(dir: File) -> Result<Option<File>, SandboxError> {
    static WARNED: AtomicBool = AtomicBool::new(false);
    match dir.lock() {
        Ok(()) => Ok(Some(dir)),
        Err(e) if lock_unsupported(&e) => {
            if !WARNED.swap(true, Ordering::SeqCst) {
                tracing::warn!(error = %e, "this filesystem cannot lock a directory; build-dir claims are serialized within this adapter process only");
            }
            Ok(None)
        }
        Err(e) => Err(SandboxError::FsIo(format!(
            "the adapter state folder cannot be locked ({e})"
        ))),
    }
}

/// ENOLCK, EBADF, ENOTSUP (EOPNOTSUPP) and EINVAL from an flock on a
/// directory: what filesystems that cannot lock one answer (NFS emulates
/// flock with POSIX locks, which a directory cannot hold).
fn lock_unsupported(e: &io::Error) -> bool {
    e.raw_os_error().is_some_and(|code| {
        [
            libc::ENOLCK,
            libc::EBADF,
            libc::ENOTSUP,
            libc::EOPNOTSUPP,
            libc::EINVAL,
        ]
        .contains(&code)
    })
}

/// Record `state_key` and `instance`, truncate `console.log` and spawn `cmd`
/// with piped stdin (the env frame) and output, and a lifeline.
fn spawn(
    vm: &File,
    state_key: &str,
    instance: u64,
    launch: Launch,
) -> io::Result<(File, Lifeline, VmChild)> {
    // New files (review M1): no descriptor from before writes them.
    let console = at::fresh_file(vm, CONSOLE_LOG, 0o600)?;
    store_state_key(vm, state_key)?;
    store_instance(vm, instance)?;
    #[cfg_attr(not(sealed_hvf), allow(clippy::infallible_destructuring_match))]
    let mut cmd = match launch {
        Launch::Command(cmd) => cmd,
        // Pipes, lifeline and descriptor lock are the clean spawn's own.
        #[cfg(sealed_hvf)]
        Launch::Clean(clean) => {
            let (lifeline, child) = sealed_start::spawn_boot(clean)?;
            return Ok((console, lifeline, VmChild::Clean(child)));
        }
    };
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let lifeline = crate::daemon_exit::attach_lifeline(&mut cmd)?;
    let spawned = {
        // P40 (macOS): no daemon spawn between a sealed descriptor's
        // creation and its FD_CLOEXEC.
        #[cfg(target_os = "macos")]
        let _fds = crate::sealed::platform::fd_lock();
        cmd.spawn()
    };
    Ok((console, lifeline, VmChild::Plain(spawned?)))
}

/// A VM's `console.log`, rotated to `console.log.1` past `CONSOLE_LOG_CAP`.
///
/// A log offset counts every byte this instance logged, across rotations: the
/// current file holds the offsets from `base` on, the rotated one those below.
struct Console {
    /// The proven VM folder: every open and the rotation go through it
    /// (review L5), never by path.
    dir: File,
    file: Option<File>,
    len: u64,
    base: u64,
}

impl Console {
    /// The log offset after the last record: `append` writes whole lines under this lock.
    fn end(&self) -> u64 {
        self.base + self.len
    }

    /// Append one `{stream, line, ts_ms}` JSON line.
    fn append(&mut self, stream: &LogStream, line: &[u8]) -> io::Result<()> {
        let mut record = serde_json::to_vec(&serde_json::json!({
            "stream": stream,
            "line": String::from_utf8_lossy(line),
            "ts_ms": now_ms(),
        }))?;
        record.push(b'\n');
        self.file
            .as_mut()
            .ok_or_else(|| io::Error::other("console writer closed"))?
            .write_all(&record)?;
        self.len += record.len() as u64;
        if self.len > CONSOLE_LOG_CAP {
            nix::fcntl::renameat(&self.dir, CONSOLE_LOG, &self.dir, CONSOLE_LOG_OLD)?;
            self.file = Some(at::fresh_file(&self.dir, CONSOLE_LOG, 0o600)?);
            self.base += self.len;
            self.len = 0;
        }
        Ok(())
    }
}

/// Copy one output stream into `console.log`, a record per line. It keeps
/// reading after a write error, so a full disk cannot stall the VM on a full pipe.
async fn pump(out: impl AsyncRead + Unpin, stream: LogStream, console: Arc<Mutex<Console>>) {
    let mut out = BufReader::new(out);
    let mut line = Vec::new();
    let mut warned = false;
    loop {
        line.clear();
        match (&mut out).take(MAX_LINE).read_until(b'\n', &mut line).await {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let text = line.strip_suffix(b"\n").unwrap_or(&line);
        let text = text.strip_suffix(b"\r").unwrap_or(text);
        let written = console
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .append(&stream, text);
        if let Err(e) = written
            && !warned
        {
            warned = true;
            tracing::warn!(error = %e, "cannot write the worker VM's console.log; dropping its output");
        }
    }
}

/// What `Console::append` writes, minus the cursor.
#[derive(Deserialize)]
struct Entry {
    stream: LogStream,
    line: String,
    ts_ms: u64,
}

/// The records from log offset `from` on (see `Console`), and the offset after
/// the last whole line read. Offsets survive a rotation: a cursor into the
/// rotated file reads its rest, then the new file. A cursor past the end is
/// another instance's, so it reads from the oldest record kept. A partial last
/// line waits for its newline; a line that does not parse is skipped.
fn read_records(console: &Mutex<Console>, from: u64) -> io::Result<(Vec<LogRecord>, u64)> {
    // Opened under the lock, so no rotation falls between the opens and `base`.
    let (rotated, current, base) = {
        let console = console.lock().unwrap_or_else(PoisonError::into_inner);
        let rotated = (console.base > 0)
            .then(|| at::regular_file(&console.dir, CONSOLE_LOG_OLD.as_ref()))
            .transpose()?;
        let current = at::regular_file(&console.dir, CONSOLE_LOG.as_ref())?;
        (rotated, current, console.base)
    };
    let mut from = if from > base + current.metadata()?.len() {
        0
    } else {
        from
    };
    let mut records = Vec::new();
    if let Some(rotated) = rotated
        && from < base
    {
        let start = base.saturating_sub(rotated.metadata()?.len());
        read_lines(rotated, start, from.max(start), &mut records)?;
        // Nothing more is written to a rotated file: its rest is done.
        from = base;
    }
    let end = read_lines(current, base, from.max(base), &mut records)?;
    Ok((records, end))
}

/// Append to `records` the whole lines of `file`, which holds the log offsets
/// from `start` on, from offset `from`; returns the offset after the last one.
fn read_lines(
    mut file: File,
    start: u64,
    from: u64,
    records: &mut Vec<LogRecord>,
) -> io::Result<u64> {
    file.seek(SeekFrom::Start(from - start))?;
    // Bounded: `Console` rotates the file past `CONSOLE_LOG_CAP`.
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    let mut end = from;
    for raw in bytes.split_inclusive(|&b| b == b'\n') {
        if !raw.ends_with(b"\n") {
            break;
        }
        end += raw.len() as u64;
        if let Ok(Entry {
            stream,
            line,
            ts_ms,
        }) = serde_json::from_slice(raw)
        {
            records.push(LogRecord {
                stream,
                line,
                ts_ms,
                cursor: end,
            });
        }
    }
    Ok(end)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Opens a forwarded write ref as the stream this adapter writes (0.27: a
/// write ref deserializes to an `OutputStream`).
fn open_writer(r: &iii_sdk::protocol::StreamChannelRef) -> Result<OutputStream, SandboxError> {
    serde_json::to_value(r)
        .and_then(serde_json::from_value)
        .map_err(|e| SandboxError::InvalidRequest(format!("stream ref: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::scoped_auth_token;
    use futures::StreamExt;
    use iii_sdk::protocol::{ChannelDirection, StreamChannelRef};
    use tokio::sync::{Notify, mpsc};
    use tokio_tungstenite::tungstenite::Message;

    fn vms(t: &Path, token: Option<&str>, roots: Vec<PathBuf>) -> WorkerVms {
        WorkerVms::new(t.join("workers"), token.map(str::to_string), roots)
    }

    /// Smoke case a69: a folder refusal that `adapter::info` gives keeps the
    /// docs link of its S-code after the remedy, the link of the start's own
    /// refusal.
    #[test]
    fn an_info_refusal_ends_with_its_docs_link() {
        let refusal = SandboxError::StateFolderRefused("x".into());
        let text = "`~/.iii` is writable by a group that other users share; run `chmod g-w ~/.iii`";
        assert_eq!(
            with_docs(&text, refusal.code()),
            format!(
                "{text} ({})",
                refusal.to_payload()["docs_url"].as_str().unwrap()
            )
        );
        assert_eq!(
            with_docs(&text, SandboxErrorCode::S300),
            format!("{text} (https://iii.dev/docs/creating-workers/sandboxes#S300)")
        );
    }

    fn local(host_path: &Path) -> WorkerSource {
        WorkerSource::Local {
            host_path: host_path.display().to_string(),
            run_override: None,
        }
    }

    async fn prepare_err(vms: &WorkerVms, auth: &str, source: WorkerSource) -> SandboxError {
        vms.prepare(WorkerPrepareRequest {
            auth: auth.to_string(),
            source,
            state_key: None,
        })
        .await
        .expect_err("prepare must be refused")
    }

    /// The pid of a process that has ended.
    fn dead_pid() -> u32 {
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        pid
    }

    /// `store_build_dir` in `<base>/<id>`, made if missing.
    fn record_build_dir(base: &Path, id: &str, key: &str, dir: &Path, token: &str) {
        state_dir::private_dirs(&base.join(id)).unwrap();
        store_build_dir(&File::open(base.join(id)).unwrap(), key, dir, token).unwrap();
    }

    fn sh(script: &str) -> tokio::process::Command {
        let mut cmd = tokio::process::Command::new("sh");
        cmd.args(["-c", script]);
        cmd
    }

    fn code<T: std::fmt::Debug>(result: Result<T, SandboxError>) -> &'static str {
        result.expect_err("must be refused").code().as_str()
    }

    fn start_req(auth: &str, state_key: &str, source: WorkerSource) -> WorkerStartRequest {
        WorkerStartRequest {
            auth: auth.to_string(),
            state_key: state_key.to_string(),
            worker_name: "w".to_string(),
            source,
            env: Default::default(),
            engine_url: "ws://127.0.0.1:49134".to_string(),
            build: None,
            mounts: Vec::new(),
        }
    }

    fn status_req(auth: &str, vm_id: &str, instance: u64) -> WorkerStatusRequest {
        WorkerStatusRequest {
            auth: auth.to_string(),
            vm_id: vm_id.to_string(),
            instance,
        }
    }

    fn stop_req(auth: &str, vm_id: &str, instance: u64, grace_ms: u64) -> WorkerStopRequest {
        WorkerStopRequest {
            auth: auth.to_string(),
            vm_id: vm_id.to_string(),
            instance,
            grace_ms,
        }
    }

    fn logs_req(auth: &str, vm_id: &str, follow: bool) -> WorkerLogsRequest {
        WorkerLogsRequest {
            auth: auth.to_string(),
            vm_id: vm_id.to_string(),
            cursor: None,
            follow,
            channel: StreamChannelRef {
                channel_id: "c".to_string(),
                access_key: "k".to_string(),
                direction: ChannelDirection::Write,
            },
            from_end: false,
        }
    }

    /// What `pump_logs` sends for `req`.
    async fn pumped(vms: &WorkerVms, req: &WorkerLogsRequest) -> Vec<LogRecord> {
        let sent = std::cell::RefCell::new(Vec::new());
        vms.pump_logs(req, |record| {
            sent.borrow_mut().push(record);
            async { Ok(()) }
        })
        .await
        .unwrap();
        sent.into_inner()
    }

    fn lines(records: &[LogRecord]) -> Vec<&str> {
        records.iter().map(|r| r.line.as_str()).collect()
    }

    /// A destroy with `prune`: all the VM's state goes, as before contract 1.4.
    fn destroy_req(auth: &str, state_key: &str) -> WorkerDestroyRequest {
        WorkerDestroyRequest {
            auth: auth.to_string(),
            state_key: state_key.to_string(),
            prune: true,
        }
    }

    /// A destroy without `prune`: the VM's data stays.
    fn keep_req(auth: &str, state_key: &str) -> WorkerDestroyRequest {
        WorkerDestroyRequest {
            prune: false,
            ..destroy_req(auth, state_key)
        }
    }

    async fn wait_ended(vms: &WorkerVms, vm_id: &str, instance: u64) -> WorkerStatus {
        for _ in 0..200 {
            let status = vms.status(status_req("t", vm_id, instance)).unwrap();
            if status.ended_at_ms.is_some() {
                return status;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("VM {vm_id} did not exit within 10 s");
    }

    async fn wait_ended_within(vms: &WorkerVms, vm_id: &str, within: Duration) -> WorkerStatus {
        tokio::time::timeout(within, async {
            loop {
                let status = vms.status(status_req("t", vm_id, 1)).unwrap();
                if status.ended_at_ms.is_some() {
                    return status;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("the VM outlived its bound")
    }

    /// The first `console.log` record whose line is `line`.
    async fn wait_record(dir: &Path, line: &str) -> serde_json::Value {
        for _ in 0..200 {
            let text = std::fs::read_to_string(dir.join("console.log")).unwrap_or_default();
            if let Some(record) = text
                .lines()
                .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
                .find(|r| r["line"] == line)
            {
                return record;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("no {line:?} record in {}", dir.display());
    }

    #[tokio::test]
    async fn worker_ops_answer_s505_without_the_token() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let iii = iii_sdk::IIIClient::new("ws://127.0.0.1:9");
        // An adapter started without a token (or with an empty one) must refuse
        // an empty `auth` too, which the length and byte checks alone would pass.
        for (token, auth) in [(None, "u"), (Some("t"), "u"), (None, ""), (Some(""), "")] {
            let vms = Arc::new(vms(t, token, vec![t.into()]));
            let err = prepare_err(&vms, auth, local(t)).await;
            assert_eq!(err.code().as_str(), "S505", "{err}");

            // A known VM: without the token, a stale instance is S505, not S503.
            let known = vms
                .launch("k", sh("exit 0"), Vec::new(), None, false)
                .unwrap()
                .vm_id;
            assert_eq!(
                code(vms.start(start_req(auth, "k", local(t))).await),
                "S505"
            );
            for vm_id in ["unknown", known.as_str()] {
                assert_eq!(code(vms.status(status_req(auth, vm_id, 9))), "S505");
                assert_eq!(code(vms.stop(stop_req(auth, vm_id, 9, 0)).await), "S505");
                assert_eq!(
                    code(vms.logs(&iii, logs_req(auth, vm_id, true)).await),
                    "S505"
                );
            }
            assert_eq!(code(vms.destroy(destroy_req(auth, "k"))), "S505");
        }
    }

    #[tokio::test]
    async fn start_status_stop_destroy_cycle() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let vms = vms(t, Some("t"), vec![]);
        let started = vms
            .launch("k", sh("echo hi; sleep 30"), Vec::new(), None, false)
            .unwrap();
        let id = started.vm_id;
        assert_eq!((id.as_str(), started.instance), (vm_id("k").as_str(), 1));

        let status = vms.status(status_req("t", &id, 1)).unwrap();
        assert!(matches!(status.state, State::Running), "{status:?}");
        assert_eq!(status.instance, 1);
        let dir = t.join("workers").join(&id);
        assert_eq!(wait_record(&dir, "hi").await["stream"], "stdout");

        let status = vms.stop(stop_req("t", &id, 1, 2000)).await.unwrap();
        assert!(matches!(status.state, State::Stopped), "{status:?}");
        assert_eq!(status.signal, Some(15), "{status:?}");

        assert!(vms.destroy(destroy_req("t", "k")).unwrap().destroyed);
        assert!(!dir.exists());
    }

    /// Review L4: an overlay start with no build checks its data disk
    /// `root/upper.ext4` again under the flock: a link put there after the
    /// start's checks boots nothing; a disk with a lax mode is set to 0600.
    #[tokio::test]
    async fn the_launch_checks_the_root_disk_again() {
        use std::os::unix::fs::PermissionsExt;
        let t = state_dir::private_tempdir();
        let vms = vms(t.path(), Some("t"), vec![]);
        let root = vms.base.join(vm_id("k")).join("root");
        state_dir::private_dirs(&root).unwrap();
        let outside = t.path().join("outside");
        std::fs::write(&outside, "disk").unwrap();
        std::os::unix::fs::symlink(&outside, root.join("upper.ext4")).unwrap();
        let refused = vms.launch("k", sh("exit 0"), Vec::new(), None, true);
        assert_eq!(code(refused), "S300");
        assert!(vms.slots().get(&vm_id("k")).is_none());
        std::fs::remove_file(root.join("upper.ext4")).unwrap();
        std::fs::write(root.join("upper.ext4"), "disk").unwrap();
        std::fs::set_permissions(
            root.join("upper.ext4"),
            std::fs::Permissions::from_mode(0o644),
        )
        .unwrap();
        let id = vms
            .launch("k", sh("exit 0"), Vec::new(), None, true)
            .unwrap()
            .vm_id;
        let disk = std::fs::metadata(root.join("upper.ext4")).unwrap();
        assert_eq!(disk.permissions().mode() & 0o7777, 0o600);
        wait_ended(&vms, &id, 1).await;
    }

    /// Review L7: a folder at the temp name of a replaced file is named in
    /// the error.
    #[test]
    fn a_replace_names_a_folder_at_its_temp_name() {
        let t = state_dir::private_tempdir();
        std::fs::create_dir(t.path().join(format!("{STATE_FILE}.tmp"))).unwrap();
        let dir = File::open(t.path()).unwrap();
        let e = at::replace_file(&dir, STATE_FILE, b"1").unwrap_err();
        assert!(
            e.to_string().contains(&format!("`{STATE_FILE}.tmp`")),
            "{e}"
        );
    }

    /// A stop delayed past a destroy and a new boot must not reach that boot,
    /// even when the destroying daemon never booted the VM itself.
    #[tokio::test]
    async fn instance_survives_a_destroy() {
        let t = state_dir::private_tempdir();
        let first = vms(t.path(), Some("t"), vec![]);
        let id = first
            .launch("k", sh("exit 0"), Vec::new(), None, false)
            .unwrap()
            .vm_id;
        wait_ended(&first, &id, 1).await;
        drop(first);

        let vms = vms(t.path(), Some("t"), vec![]);
        assert!(vms.destroy(destroy_req("t", "k")).unwrap().destroyed);
        assert!(!t.path().join("workers").join(&id).exists());
        let again = vms
            .launch("k", sh("sleep 30"), Vec::new(), None, false)
            .unwrap();
        assert_eq!(again.instance, 2);
        assert_eq!(code(vms.stop(stop_req("t", &id, 1, 0)).await), "S503");
        vms.stop(stop_req("t", &id, 2, 0)).await.unwrap();
    }

    #[tokio::test]
    async fn instance_survives_an_adapter_restart() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let first = vms(t, Some("t"), vec![]);
        let id = first
            .launch("k", sh("sleep 30"), Vec::new(), None, false)
            .unwrap()
            .vm_id;
        first.stop(stop_req("t", &id, 1, 0)).await.unwrap();
        drop(first);

        let vms = vms(t, Some("t"), vec![]);
        assert_eq!(
            vms.launch("k", sh("exit 0"), Vec::new(), None, false)
                .unwrap()
                .instance,
            2
        );
        assert_eq!(code(vms.status(status_req("t", &id, 1))), "S503");
    }

    #[tokio::test]
    async fn stop_escalates_to_sigkill_after_grace() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let vms = vms(t, Some("t"), vec![]);
        let id = vms
            .launch(
                "k",
                sh("trap '' TERM; echo ready; sleep 30"),
                Vec::new(),
                None,
                false,
            )
            .unwrap()
            .vm_id;
        // The trap is set once `ready` is out.
        wait_record(&t.join("workers").join(&id), "ready").await;

        let begun = std::time::Instant::now();
        let status = vms.stop(stop_req("t", &id, 1, 300)).await.unwrap();
        assert!(begun.elapsed() < Duration::from_secs(5));
        assert!(matches!(status.state, State::Stopped), "{status:?}");
        assert_eq!(status.signal, Some(9), "{status:?}");
    }

    #[tokio::test]
    async fn a_running_vm_refuses_start_and_destroy() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let vms = vms(t, Some("t"), vec![t.into()]);
        let id = vms
            .launch("k", sh("sleep 30"), Vec::new(), None, false)
            .unwrap()
            .vm_id;

        let busy = vms
            .launch("k", sh("exit 0"), Vec::new(), None, false)
            .unwrap_err();
        assert_eq!(busy.code().as_str(), "S502");
        assert_eq!(
            busy.to_payload()["fix"],
            serde_json::json!({"vm_id": id, "instance": 1})
        );
        assert_eq!(code(vms.start(start_req("t", "k", local(t))).await), "S502");
        assert_eq!(code(vms.destroy(destroy_req("t", "k"))), "S502");

        vms.stop(stop_req("t", &id, 1, 0)).await.unwrap();
    }

    /// Compose's S502 stop-and-retry against a start still preparing (one whose
    /// caller is gone): the stop cancels it and returns only once its build
    /// has ended, so the retry never builds into the same state alongside it.
    #[tokio::test]
    async fn stop_cancels_a_start_still_preparing() {
        let t = state_dir::private_tempdir();
        let vms = vms(t.path(), Some("t"), vec![]);
        let id = vm_id("k");
        // Start call 7, still building.
        vms.slots().insert(id.clone(), Slot::Preparing(1, 7, false));
        let build = Unreserve(&vms, &id, 7);
        assert_eq!(
            code(vms.launch("k", sh("exit 0"), Vec::new(), None, false)),
            "S502"
        );

        let stop = vms.stop(stop_req("t", &id, 1, 0));
        tokio::pin!(stop);
        let early = tokio::time::timeout(Duration::from_millis(200), &mut stop).await;
        assert!(early.is_err(), "stop returned while the build still ran");
        // Meanwhile neither a retry nor a destroy touches the state.
        assert_eq!(
            code(vms.launch("k", sh("exit 0"), Vec::new(), None, false)),
            "S502"
        );
        assert_eq!(code(vms.destroy(destroy_req("t", "k"))), "S502");

        // The cancelled build ends without a VM.
        let cancelled = vms.launch("k", sh("sleep 30"), Vec::new(), Some(7), false);
        assert_eq!(code(cancelled), "S300");
        drop(build);
        let stopped = stop.await.unwrap();
        assert!(matches!(stopped.state, State::Stopped), "{stopped:?}");
        assert_eq!(stopped.instance, 1);

        let retried = vms
            .launch("k", sh("sleep 30"), Vec::new(), None, false)
            .unwrap();
        assert_eq!(retried.instance, 1);
        vms.stop(stop_req("t", &id, 1, 0)).await.unwrap();
    }

    #[tokio::test]
    async fn a_vm_being_destroyed_is_busy_to_every_call() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let vms = vms(t, Some("t"), vec![t.into()]);
        let id = vm_id("k");
        vms.slots().insert(id.clone(), Slot::Destroying(1));

        assert_eq!(
            code(vms.launch("k", sh("exit 0"), Vec::new(), None, false)),
            "S502"
        );
        assert_eq!(code(vms.start(start_req("t", "k", local(t))).await), "S502");
        assert_eq!(code(vms.destroy(destroy_req("t", "k"))), "S502");
        assert_eq!(code(vms.status(status_req("t", &id, 1))), "S502");
        assert_eq!(code(vms.stop(stop_req("t", &id, 1, 0)).await), "S502");
    }

    /// Review H1: a destroy never follows a `<vm_id>` link: the link goes,
    /// and the folder it names keeps every file and byte, with `prune` or
    /// without. Only the pass without `prune` fails on the old code: its
    /// `remove_dir_all` already removed a link itself.
    #[test]
    fn a_destroy_removes_a_vm_link_and_not_its_target() {
        for prune in [false, true] {
            let t = state_dir::private_tempdir();
            let vms = vms(t.path(), Some("t"), vec![]);
            let outside = t.path().join("outside");
            std::fs::create_dir_all(outside.join("root/bin")).unwrap();
            for (name, body) in [
                ("console.log", "not the VM's"),
                ("state.json", r#"{"instance":3}"#),
                ("root/upper.ext4", "data"),
                ("upper.ext4", "disk"),
            ] {
                std::fs::write(outside.join(name), body).unwrap();
            }
            let before = at::tests::listing(&outside);
            state_dir::private_dirs(&vms.base).unwrap();
            let link = vms.base.join(vm_id("k"));
            std::os::unix::fs::symlink(&outside, &link).unwrap();
            let reply = vms
                .destroy(WorkerDestroyRequest {
                    auth: "t".into(),
                    state_key: "k".into(),
                    prune,
                })
                .unwrap();
            assert!(reply.destroyed && reply.kept.is_empty(), "{reply:?}");
            assert!(std::fs::symlink_metadata(&link).is_err());
            assert_eq!(at::tests::listing(&outside), before, "prune {prune}");
        }
    }

    /// Review H1: no link inside `<vm_id>` is followed either: a `root`
    /// link (whose target has `upper.ext4` and `bin`, the old pre-build
    /// cases) and an `upper.ext4` link in a real `root` go themselves, and
    /// their targets keep every file and byte. It passes on the code before
    /// this change too (H1 already opened `root` with O_NOFOLLOW): it pins
    /// that behaviour.
    #[test]
    fn a_destroy_follows_no_link_inside_the_vm_folder() {
        for prune in [false, true] {
            let t = state_dir::private_tempdir();
            let vms = vms(t.path(), Some("t"), vec![]);
            let outside = t.path().join("outside");
            std::fs::create_dir_all(outside.join("bin")).unwrap();
            std::fs::write(outside.join("upper.ext4"), "disk").unwrap();
            std::fs::write(outside.join("bin/sh"), "binary").unwrap();
            let before = at::tests::listing(&outside);
            for (key, inner) in [("a", "root"), ("b", "root/upper.ext4")] {
                let dir = vms.base.join(vm_id(key));
                state_dir::private_dirs(&dir.join("root")).unwrap();
                if inner == "root" {
                    std::fs::remove_dir(dir.join("root")).unwrap();
                    std::os::unix::fs::symlink(&outside, dir.join("root")).unwrap();
                } else {
                    std::os::unix::fs::symlink(outside.join("upper.ext4"), dir.join(inner))
                        .unwrap();
                }
                std::fs::write(dir.join("console.log"), "log").unwrap();
                let reply = vms
                    .destroy(WorkerDestroyRequest {
                        auth: "t".into(),
                        state_key: key.into(),
                        prune,
                    })
                    .unwrap();
                assert!(reply.destroyed && reply.kept.is_empty(), "{reply:?}");
                assert!(std::fs::symlink_metadata(&dir).is_err(), "{key}");
                assert_eq!(at::tests::listing(&outside), before, "{key} prune {prune}");
            }
        }
    }

    /// Review: a FIFO named `state.json` does not block a start, which
    /// reads it before `slots` by descriptor with O_NONBLOCK, and refuses
    /// it; `slots` stays free.
    #[test]
    fn a_fifo_state_file_does_not_block_a_start() {
        let t = state_dir::private_tempdir();
        let vms = Arc::new(vms(t.path(), Some("t"), vec![]));
        let dir = vms.base.join(vm_id("k"));
        state_dir::private_dirs(&dir).unwrap();
        nix::unistd::mkfifo(&dir.join(STATE_FILE), nix::sys::stat::Mode::S_IRWXU).unwrap();
        let (done, wait) = std::sync::mpsc::channel();
        let run = vms.clone();
        std::thread::spawn(move || {
            let _ = done.send(
                run.launch("k", sh("exit 0"), Vec::new(), None, false)
                    .map(|_| ())
                    .map_err(|e| e.to_string()),
            );
        });
        let refused = wait
            .recv_timeout(Duration::from_secs(10))
            .expect("the start blocked on a FIFO");
        let refused = refused.unwrap_err();
        // Rev 3.6h: the proof of the VM folder refuses it, before any read.
        assert!(
            refused.ends_with("`state.json` is not a regular file; check and remove it"),
            "{refused}"
        );
        assert!(vms.slots().is_empty());
    }

    /// Review H1: a FIFO named `state.json` does not block a destroy, which
    /// reads the instance with O_NONBLOCK and only from a regular file.
    #[test]
    fn a_fifo_state_file_does_not_block_a_destroy() {
        let t = state_dir::private_tempdir();
        let vms = Arc::new(vms(t.path(), Some("t"), vec![]));
        let dir = vms.base.join(vm_id("k"));
        state_dir::private_dirs(&dir).unwrap();
        nix::unistd::mkfifo(&dir.join(STATE_FILE), nix::sys::stat::Mode::S_IRWXU).unwrap();
        let (done, wait) = std::sync::mpsc::channel();
        let run = vms.clone();
        std::thread::spawn(move || {
            let _ = done.send(run.destroy(destroy_req("t", "k")).map(|r| r.destroyed));
        });
        let destroyed = wait
            .recv_timeout(Duration::from_secs(10))
            .expect("the destroy blocked on a FIFO");
        assert!(destroyed.unwrap());
        assert!(std::fs::symlink_metadata(&dir).is_err());
    }

    /// Review H1: a destroy skips only the host folder rule. A state folder
    /// that others can write is refused (S300), and nothing in it goes.
    #[test]
    fn a_destroy_in_an_open_state_folder_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let t = state_dir::private_tempdir();
        let vms = vms(t.path(), Some("t"), vec![]);
        let dir = vms.base.join(vm_id("k"));
        state_dir::private_dirs(&dir).unwrap();
        std::fs::write(dir.join("console.log"), "log").unwrap();
        std::fs::set_permissions(&vms.base, std::fs::Permissions::from_mode(0o777)).unwrap();
        assert_eq!(code(vms.destroy(destroy_req("t", "k"))), "S300");
        assert!(dir.join("console.log").exists());
        std::fs::set_permissions(&vms.base, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(vms.destroy(destroy_req("t", "k")).unwrap().destroyed);
    }

    #[tokio::test]
    async fn a_failed_destroy_keeps_the_exited_vm() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let vms = vms(t, Some("t"), vec![]);
        let id = vms
            .launch("k", sh("exit 7"), Vec::new(), None, false)
            .unwrap()
            .vm_id;
        wait_ended(&vms, &id, 1).await;
        // A file where the base dir was: ENOTDIR, which root cannot bypass.
        // The walk proves the folder before it makes one: a refusal (S300).
        let base = t.join("workers");
        std::fs::rename(&base, t.join("moved")).unwrap();
        std::fs::write(&base, "").unwrap();

        assert_eq!(code(vms.destroy(destroy_req("t", "k"))), "S300");
        let status = vms.status(status_req("t", &id, 1)).unwrap();
        assert_eq!(status.exit_code, Some(7), "{status:?}");
    }

    /// Review L6: a destroy waits for the state folder lock without `slots`,
    /// so the runtime's other users of `slots` do not wait with it.
    #[test]
    fn a_destroy_waits_for_the_lock_without_holding_slots() {
        let t = state_dir::private_tempdir();
        let vms = vms(t.path(), Some("t"), vec![]);
        let id = vm_id("k");
        std::thread::scope(|s| {
            // Inside the scope: a failed assert drops it, so the destroy ends.
            let held = state_dir::ensure(&vms.state_root, &vms.base).unwrap();
            held.lock().unwrap();
            let run = s.spawn(|| vms.destroy(destroy_req("t", "k")));
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            loop {
                if let Ok(slots) = vms.slots.try_lock()
                    && matches!(slots.get(&id), Some(Slot::Destroying(_)))
                {
                    break;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "destroy held `slots` while it waited for the lock"
                );
                std::thread::yield_now();
            }
            std::thread::sleep(Duration::from_millis(50));
            assert!(vms.slots.try_lock().is_ok());
            assert!(!run.is_finished());
            drop(held);
            assert!(!run.join().unwrap().unwrap().destroyed);
        });
        assert!(!vms.slots().contains_key(&id));
    }

    /// Review M3: a start waits for the state folder lock without `slots`:
    /// its key shows as preparing and `slots` stays free. A stop in that
    /// wait cancels the start, and the key goes back as it was.
    #[test]
    fn a_start_waits_for_the_lock_without_holding_slots() {
        let t = state_dir::private_tempdir();
        let vms = vms(t.path(), Some("t"), vec![]);
        let id = vm_id("k");
        for cancel in [true, false] {
            std::thread::scope(|s| {
                // Inside the scope: a failed assert drops it, so the start ends.
                let held = state_dir::ensure(&vms.state_root, &vms.base).unwrap();
                held.lock().unwrap();
                let run = s.spawn(|| {
                    let rt = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .unwrap();
                    rt.block_on(async {
                        vms.launch("k", sh("exit 0"), Vec::new(), None, false)
                            .map(|r| r.instance)
                    })
                });
                let deadline = std::time::Instant::now() + Duration::from_secs(5);
                loop {
                    if let Ok(mut slots) = vms.slots.try_lock()
                        && let Some(Slot::Preparing(1, _, cancelled)) = slots.get_mut(&id)
                    {
                        // As `worker::stop` does.
                        *cancelled = cancel;
                        break;
                    }
                    assert!(
                        std::time::Instant::now() < deadline,
                        "the start held `slots` while it waited for the lock"
                    );
                    std::thread::yield_now();
                }
                std::thread::sleep(Duration::from_millis(50));
                assert!(vms.slots.try_lock().is_ok());
                assert!(!run.is_finished());
                drop(held);
                let started = run.join().unwrap();
                if cancel {
                    let e = started.unwrap_err().to_string();
                    assert!(e.contains("worker::stop cancelled this start"), "{e}");
                    assert!(!vms.slots().contains_key(&id));
                } else {
                    assert_eq!(started.unwrap(), 1);
                    assert!(matches!(vms.slots().get(&id), Some(Slot::Booted(_))));
                }
            });
        }
    }

    /// Review M3: two adapter processes (two `WorkerVms` on one state folder)
    /// that start one key together both read no instance before the flock;
    /// the second reads the first's again under the flock and boots the next.
    #[test]
    fn two_adapters_never_boot_one_instance_twice() {
        let t = state_dir::private_tempdir();
        let (a, b) = (
            vms(t.path(), Some("t"), vec![]),
            vms(t.path(), Some("t"), vec![]),
        );
        let id = vm_id("k");
        let launch = |vms: &WorkerVms| {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            rt.block_on(async {
                vms.launch("k", sh("exit 0"), Vec::new(), None, false)
                    .map(|r| r.instance)
            })
        };
        let instances = std::thread::scope(|s| {
            let held = state_dir::ensure(&a.state_root, &a.base).unwrap();
            held.lock().unwrap();
            let runs = [s.spawn(|| launch(&a)), s.spawn(|| launch(&b))];
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            // Both read the instance before the flock, and wait for it.
            while ![&a, &b]
                .iter()
                .all(|v| matches!(v.slots().get(&id), Some(Slot::Preparing(1, ..))))
            {
                assert!(
                    std::time::Instant::now() < deadline,
                    "no start waits for the lock"
                );
                std::thread::yield_now();
            }
            drop(held);
            runs.map(|r| r.join().unwrap().unwrap())
        });
        let mut instances = instances.to_vec();
        instances.sort();
        assert_eq!(instances, [1, 2]);
    }

    /// `remove_dir_all` stops at the first entry it cannot remove, possibly
    /// after `state.json`: the next boot must still follow the old one.
    #[tokio::test]
    async fn a_partly_failed_destroy_keeps_the_instance_order() {
        use std::os::unix::fs::PermissionsExt;
        let t = state_dir::private_tempdir();
        let vms = vms(t.path(), Some("t"), vec![]);
        let id = vms
            .launch("k", sh("exit 0"), Vec::new(), None, false)
            .unwrap()
            .vm_id;
        wait_ended(&vms, &id, 1).await;
        // A non-empty read-only dir in the guest's share: unremovable unless root.
        let stuck = t.path().join("workers").join(&id).join("root").join("ro");
        std::fs::create_dir_all(&stuck).unwrap();
        std::fs::write(stuck.join("f"), "").unwrap();
        std::fs::set_permissions(&stuck, std::fs::Permissions::from_mode(0o555)).unwrap();

        let destroyed = vms.destroy(destroy_req("t", "k"));
        if stuck.exists() {
            assert_eq!(code(destroyed), "S216");
            std::fs::set_permissions(&stuck, std::fs::Permissions::from_mode(0o755)).unwrap();
            std::fs::remove_dir_all(&stuck).unwrap();
        }
        let again = vms
            .launch("k", sh("exit 0"), Vec::new(), None, false)
            .unwrap();
        assert_eq!(again.instance, 2);
    }

    #[tokio::test]
    async fn unknown_vm_is_s504() {
        let t = state_dir::private_tempdir();
        let vms = Arc::new(vms(t.path(), Some("t"), vec![]));
        let iii = iii_sdk::IIIClient::new("ws://127.0.0.1:9");
        assert_eq!(code(vms.status(status_req("t", "nope", 1))), "S504");
        assert_eq!(code(vms.stop(stop_req("t", "nope", 1, 0)).await), "S504");
        assert_eq!(
            code(vms.logs(&iii, logs_req("t", "nope", false)).await),
            "S504"
        );
    }

    #[tokio::test]
    async fn exit_code_is_recorded() {
        let t = state_dir::private_tempdir();
        let vms = vms(t.path(), Some("t"), vec![]);
        let id = vms
            .launch("k", sh("exit 7"), Vec::new(), None, false)
            .unwrap()
            .vm_id;
        let status = wait_ended(&vms, &id, 1).await;
        assert!(matches!(status.state, State::Exited), "{status:?}");
        assert_eq!((status.exit_code, status.signal), (Some(7), None));
    }

    #[tokio::test]
    async fn a_rejected_source_is_s501_and_leaves_the_key_startable() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let empty = t.join("empty");
        std::fs::create_dir(&empty).unwrap();
        let vms = vms(t, Some("t"), vec![t.into()]);
        for _ in 0..2 {
            assert_eq!(
                code(vms.start(start_req("t", "k", local(&empty))).await),
                "S501"
            );
        }
    }

    #[tokio::test]
    async fn launch_refuses_a_symlinked_console_log() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let dir = t.join("workers").join(vm_id("k"));
        state_dir::private_dirs(&dir).unwrap();
        std::fs::write(t.join("target"), "keep").unwrap();
        std::os::unix::fs::symlink(t.join("target"), dir.join("console.log")).unwrap();

        let vms = vms(t, Some("t"), vec![]);
        assert_eq!(
            code(vms.launch("k", sh("echo pwned"), Vec::new(), None, false)),
            "S300"
        );
        assert_eq!(std::fs::read_to_string(t.join("target")).unwrap(), "keep");
    }

    /// Rev 3.6h: a VM folder an older adapter left under umask 002 (0775,
    /// files 0664) with clean entries is locked down, and the start works.
    #[tokio::test]
    async fn a_legacy_group_writable_vm_folder_is_locked_down_and_starts() {
        use std::os::unix::fs::PermissionsExt;
        let t = state_dir::private_tempdir();
        let vms = vms(t.path(), Some("t"), vec![]);
        let dir = vms.base.join(vm_id("k"));
        state_dir::private_dirs(&dir).unwrap();
        std::fs::write(dir.join(STATE_FILE), r#"{"instance":3}"#).unwrap();
        std::fs::write(dir.join(STATE_KEY_FILE), "k").unwrap();
        std::fs::write(dir.join(CONSOLE_LOG), "old log").unwrap();
        for (path, mode) in [
            (dir.clone(), 0o775),
            (dir.join(STATE_FILE), 0o664),
            (dir.join(STATE_KEY_FILE), 0o664),
            (dir.join(CONSOLE_LOG), 0o664),
        ] {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
        }
        let started = vms
            .launch("k", sh("exit 0"), Vec::new(), None, false)
            .unwrap();
        assert_eq!(started.instance, 4);
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o7777;
        assert_eq!(mode(&dir), 0o700);
        for file in [STATE_FILE, STATE_KEY_FILE, CONSOLE_LOG] {
            assert_eq!(mode(&dir.join(file)), 0o600, "{file}");
        }
        wait_ended(&vms, &started.vm_id, 4).await;
    }

    /// `state.json` is replaced, never rewritten in place: a write cut short
    /// must leave the previous instance readable, not an empty file.
    #[tokio::test]
    async fn state_json_is_replaced_not_rewritten_in_place() {
        let t = state_dir::private_tempdir();
        let vms = vms(t.path(), Some("t"), vec![]);
        let id = vms
            .launch("k", sh("exit 0"), Vec::new(), None, false)
            .unwrap()
            .vm_id;
        wait_ended(&vms, &id, 1).await;
        let dir = t.path().join("workers").join(&id);
        // The old inode: an in-place rewrite would show through it. (A hard
        // link is refused since Rev 3.6h.)
        let old = File::open(dir.join(STATE_FILE)).unwrap();
        // A temp file left by a crash mid-write must not block the next boot.
        std::fs::write(dir.join("state.json.tmp"), r#"{"inst"#).unwrap();

        let again = vms
            .launch("k", sh("exit 0"), Vec::new(), None, false)
            .unwrap();
        assert_eq!(again.instance, 2);
        assert_eq!(read_instance(&File::open(&dir).unwrap()).unwrap(), 2);
        let old: StateFile = serde_json::from_reader(old).unwrap();
        assert_eq!(old.instance, 1);
        assert!(!dir.join("state.json.tmp").exists());
    }

    #[tokio::test]
    async fn console_log_rotates_past_the_cap() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let vms = vms(t, Some("t"), vec![]);
        let id = vms
            .launch(
                "k",
                sh(r#"yes "$(printf %01000d 0)" | head -n 11000"#),
                Vec::new(),
                None,
                false,
            )
            .unwrap()
            .vm_id;
        wait_ended(&vms, &id, 1).await;

        let dir = t.join("workers").join(&id);
        assert!(dir.join("console.log.1").exists());
        let len = std::fs::metadata(dir.join("console.log")).unwrap().len();
        assert!(len < CONSOLE_LOG_CAP, "{len}");
    }

    #[tokio::test]
    async fn host_paths_outside_the_roots_answer_s501() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        std::os::unix::fs::symlink("/etc", t.join("esc")).unwrap();
        let t_str = t.display().to_string();
        let cases = [
            (vec![t.to_path_buf()], PathBuf::from("/etc"), t_str.as_str()),
            (vec![t.to_path_buf()], t.join("../etc"), &t_str),
            (vec![t.to_path_buf()], t.join("esc"), &t_str),
            (vec![], t.to_path_buf(), "no host roots are configured"),
        ];
        for (roots, host_path, needle) in cases {
            let err = prepare_err(&vms(t, Some("t"), roots), "t", local(&host_path)).await;
            let msg = err.to_string();
            assert_eq!(err.code().as_str(), "S501", "{msg}");
            assert!(msg.contains("III_SANDBOX_HOST_ROOTS"), "{msg}");
            assert!(msg.contains(needle), "{msg}");
        }
    }

    #[tokio::test]
    async fn a_missing_host_path_says_so_not_outside_the_roots() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let err = prepare_err(
            &vms(t, Some("t"), vec![t.into()]),
            "t",
            local(&t.join("gone")),
        )
        .await;
        let msg = err.to_string();
        assert_eq!(err.code().as_str(), "S501", "{msg}");
        assert!(msg.contains("cannot be read"), "{msg}");
        assert!(!msg.contains("is outside"), "{msg}");
    }

    #[test]
    fn host_roots_accept_a_path_under_a_symlinked_root() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        std::fs::create_dir_all(t.join("real/w")).unwrap();
        std::os::unix::fs::symlink(t.join("real"), t.join("link")).unwrap();
        let vms = vms(t, Some("t"), vec![t.join("link")]);
        for path in [t.join("real/w"), t.join("link/w")] {
            assert!(vms.admit(path.display().to_string()).is_ok(), "{path:?}");
        }

        // macOS: /tmp is a symlink to /private/tmp.
        #[cfg(target_os = "macos")]
        {
            let tmp = tempfile::tempdir_in("/tmp").unwrap();
            std::fs::create_dir(tmp.path().join("w")).unwrap();
            let vms = WorkerVms::new(t.join("workers"), None, vec![tmp.path().into()]);
            let path = tmp.path().join("w").display().to_string();
            assert!(vms.admit(&path).is_ok(), "{path}");
        }
    }

    fn mount(host: &Path, guest: &str) -> WorkerMount {
        WorkerMount {
            host_path: host.display().to_string(),
            guest_path: guest.to_string(),
            read_only: true,
        }
    }

    /// `worker.mounts`: each host path made canonical before the roots are
    /// checked, so a link cannot lead out of them.
    #[test]
    fn mounts_are_admitted_canonical_and_under_the_roots() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let project = t.join("project");
        let clients = project.join("worker-clients");
        std::fs::create_dir_all(&clients).unwrap();
        std::fs::create_dir_all(t.join("outside")).unwrap();
        std::os::unix::fs::symlink(&clients, project.join("in")).unwrap();
        std::os::unix::fs::symlink(t.join("outside"), project.join("out")).unwrap();
        std::fs::write(project.join("file"), "x").unwrap();
        std::fs::create_dir_all(project.join("a:b")).unwrap();
        let vms = vms(t, Some("t"), vec![project.clone()]);
        let admit = |mounts: &[WorkerMount]| vms.admit_mounts_in("t", mounts, true);
        let canonical = clients.canonicalize().unwrap().display().to_string();

        assert_eq!(admit(&[]).unwrap(), []);
        for host in [clients.clone(), project.join("in")] {
            let admitted = admit(&[mount(&host, "/worker-clients")]).unwrap();
            assert_eq!(admitted[0].host_path, canonical, "{host:?}");
            assert_eq!(admitted[0].guest_path, "/worker-clients");
            assert!(admitted[0].read_only);
        }
        let writable = WorkerMount {
            read_only: false,
            ..mount(&clients, "/data")
        };
        assert!(!admit(&[writable]).unwrap()[0].read_only);

        for (host, why) in [
            (project.join("out"), "outside the host roots"),
            (t.join("outside"), "outside the host roots"),
            (project.join("missing"), "cannot be read"),
            (project.join("file"), "is not a directory"),
            (project.join("a:b"), "cannot share"),
        ] {
            let err = admit(&[mount(&host, "/worker-clients")]).unwrap_err();
            assert_eq!(err.code().as_str(), "S501", "{host:?}: {err}");
            let err = err.to_string();
            assert!(err.contains("mounts[0]") && err.contains(why), "{err}");
        }
    }

    /// S001: the contract's rules, the folders the adapter mounts itself, and
    /// any mount in the legacy mode. Checked before any host path.
    #[test]
    fn mounts_the_adapter_cannot_serve_are_s001() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let vms = vms(t, Some("t"), vec![t.into()]);
        let missing = t.join("missing");
        // A folder beside `base` (`t/workers`), which no mount may hold.
        let src = t.join("src");
        std::fs::create_dir(&src).unwrap();
        let refused = |mounts: &[WorkerMount], overlay: bool| {
            let err = vms.admit_mounts_in("t", mounts, overlay).unwrap_err();
            assert_eq!(err.code().as_str(), "S001", "{err}");
            err.to_string()
        };
        let err = refused(&[mount(Path::new("/p/../etc"), "/w")], true);
        assert!(err.contains("mounts[0].host_path"), "{err}");
        let err = refused(&[mount(&missing, "/etc/x")], true);
        assert!(err.contains("which a mount may not hide"), "{err}");
        let err = refused(&[mount(&missing, "/a"), mount(&missing, "/a/b")], true);
        assert!(err.contains("overlap"), "{err}");
        for guest in [
            "/mnt",
            "/mnt/host-src",
            "/mnt/host-src/x",
            "/opt",
            "/opt/iii",
            "/opt/iii/x",
        ] {
            let err = refused(&[mount(&missing, guest)], true);
            assert!(err.contains("which this adapter mounts itself"), "{err}");
        }
        let err = refused(&[mount(&missing, "/a;b")], true);
        assert!(err.contains("cannot pass to the guest"), "{err}");
        let err = refused(&[mount(&src, "/worker-clients")], false);
        assert!(err.contains("legacy mode"), "{err}");
        assert_eq!(vms.admit_mounts_in("t", &[], false).unwrap(), []);
        // Beside the adapter's folders, not at, under or above them.
        for guest in ["/mnt/data", "/opt/tools", "/optional", "/worker-clients"] {
            assert!(
                vms.admit_mounts_in("t", &[mount(&src, guest)], true)
                    .is_ok(),
                "{guest}"
            );
        }
    }

    /// A start with a mount it refuses boots nothing and creates nothing.
    #[tokio::test]
    async fn a_start_with_a_refused_mount_creates_nothing() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let worker = t.join("w");
        std::fs::create_dir(&worker).unwrap();
        let vms = vms(t, Some("t"), vec![worker.clone()]);
        let req = WorkerStartRequest {
            mounts: vec![mount(t, "/worker-clients")],
            ..start_req("t", "k", local(&worker))
        };
        let err = vms.start(req).await.unwrap_err();
        // Outside the roots, or no mount at all in the legacy mode.
        let want = if crate::cli::overlay::overlay_active() {
            "S501"
        } else {
            "S001"
        };
        assert_eq!(err.code().as_str(), want, "{err}");
        assert!(!t.join("workers").exists());
    }

    /// The boot opens an admitted mount's host path with no symlink in any
    /// part: a symlink swapped in after the admission, in the last part or a
    /// parent, out of the host roots, fails it, and names the symlink.
    #[test]
    fn a_symlink_swapped_in_after_the_admission_fails_the_boot() {
        use crate::cli::vm_boot::{build_virtiofs_mount_plan, worker_share};

        let t = state_dir::private_tempdir();
        let t = t.path().canonicalize().unwrap();
        let project = t.join("project");
        std::fs::create_dir_all(project.join("a/clients")).unwrap();
        std::fs::create_dir_all(t.join("outside/clients")).unwrap();
        let vms = vms(&t, Some("t"), vec![project.clone()]);
        let swap = |path: &Path, to: &Path| {
            std::fs::rename(path, path.with_extension("real")).unwrap();
            std::os::unix::fs::symlink(to, path).unwrap();
        };
        let undo = |path: &Path| {
            std::fs::remove_file(path).unwrap();
            std::fs::rename(path.with_extension("real"), path).unwrap();
        };
        for read_only in [false, true] {
            let asked = WorkerMount {
                read_only,
                ..mount(&project.join("a/clients"), "/worker-clients")
            };
            let admitted = vms.admit_mounts_in("t", &[asked], true).unwrap();
            // As `__vm-boot` gets it from `build_vm_command`.
            let boot = || {
                let spec = vec![format!(
                    "{}:{}",
                    admitted[0].host_path, admitted[0].guest_path
                )];
                let plan = if read_only {
                    build_virtiofs_mount_plan(&[], &[], &spec)
                } else {
                    build_virtiofs_mount_plan(&[], &spec, &[])
                };
                worker_share(&plan.unwrap().entries[0], &Default::default()).map(drop)
            };
            boot().unwrap();
            for (swapped, to) in [
                (project.join("a/clients"), t.join("outside/clients")),
                (project.join("a"), t.join("outside")),
            ] {
                swap(&swapped, &to);
                let err = boot().expect_err("a symlink swapped in");
                undo(&swapped);
                assert!(
                    err.contains(&format!("{} is a symlink", swapped.display())),
                    "read_only={read_only}: {err}"
                );
            }
            boot().unwrap();
        }
    }

    #[tokio::test]
    async fn a_bundle_naming_another_package_is_s501() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let bundle = t.join("bundle");
        std::fs::create_dir(&bundle).unwrap();
        std::fs::write(
            bundle.join("iii.worker.yaml"),
            "name: other\nscripts:\n  start: node bundle.js\n",
        )
        .unwrap();
        let source = WorkerSource::Bundle {
            package: "probe".to_string(),
            host_path: bundle.display().to_string(),
        };

        let err = prepare_err(&vms(t, Some("t"), vec![t.into()]), "t", source).await;
        assert_eq!(err.code().as_str(), "S501", "{err}");
        assert!(err.to_string().contains("\"probe\""), "{err}");
    }

    #[test]
    fn records_resume_from_a_cursor() {
        let t = state_dir::private_tempdir();
        let text = concat!(
            r#"{"stream":"stdout","line":"a","ts_ms":1}"#,
            "\n",
            r#"{"stream":"stderr","line":"b","ts_ms":2}"#,
            "\n",
            r#"{"stream":"stdout","line":"c","ts_ms":3}"#,
            "\n",
        );
        // An earlier instance's rotated file is not this one's.
        std::fs::write(t.path().join(CONSOLE_LOG_OLD), record("stale")).unwrap();
        let console = console_over(t.path(), "", text);
        let len = text.len() as u64;

        let (all, end) = read_records(&console, 0).unwrap();
        assert_eq!(lines(&all), ["a", "b", "c"]);
        assert_eq!(all[1].ts_ms, 2);
        assert!(matches!(all[1].stream, LogStream::Stderr));
        assert!(all.windows(2).all(|w| w[0].cursor < w[1].cursor));
        assert_eq!((all[2].cursor, end), (len, len));

        let (rest, _) = read_records(&console, all[0].cursor).unwrap();
        assert_eq!(lines(&rest), ["b", "c"]);
        assert!(read_records(&console, len).unwrap().0.is_empty());

        // A cursor past the end is another instance's: read from the start.
        let (other, _) = read_records(&console, len + 1).unwrap();
        assert_eq!(lines(&other), ["a", "b", "c"]);
    }

    #[test]
    fn a_partial_last_line_is_left_for_the_next_read() {
        let t = state_dir::private_tempdir();
        let whole = r#"{"stream":"stdout","line":"a","ts_ms":1}"#;
        let console = console_over(t.path(), "", &format!("{whole}\n{{\"stream\":\"std"));

        let (recs, end) = read_records(&console, 0).unwrap();
        assert_eq!(lines(&recs), ["a"]);
        assert_eq!(end, whole.len() as u64 + 1);
    }

    /// One `console.log` line holding `line`.
    fn record(line: &str) -> String {
        let record = serde_json::json!({"stream": "stdout", "line": line, "ts_ms": 1});
        format!("{record}\n")
    }

    /// A `Console` over `dir` that rotated out `rotated` (never, when empty)
    /// and holds `current` now.
    fn console_over(dir: &Path, rotated: &str, current: &str) -> Mutex<Console> {
        if !rotated.is_empty() {
            std::fs::write(dir.join(CONSOLE_LOG_OLD), rotated).unwrap();
        }
        std::fs::write(dir.join(CONSOLE_LOG), current).unwrap();
        Mutex::new(Console {
            dir: File::open(dir).unwrap(),
            file: Some(File::open(dir.join(CONSOLE_LOG)).unwrap()),
            len: current.len() as u64,
            base: rotated.len() as u64,
        })
    }

    /// A cursor into the rotated file reads its rest, then the new file, even
    /// once the new file has grown past the cursor's position in the old one.
    #[test]
    fn a_cursor_survives_a_rotation() {
        let t = state_dir::private_tempdir();
        let old = ["a", "b", "c"].map(record).concat();
        let new = ["d", "e", "f", "g", "h"].map(record).concat();
        let console = console_over(t.path(), &old, &new);

        let (all, end) = read_records(&console, 0).unwrap();
        assert_eq!(lines(&all), ["a", "b", "c", "d", "e", "f", "g", "h"]);
        assert!(all.windows(2).all(|w| w[0].cursor < w[1].cursor));
        assert_eq!(end, (old.len() + new.len()) as u64);

        let (rest, _) = read_records(&console, all[0].cursor).unwrap();
        assert_eq!(lines(&rest), ["b", "c", "d", "e", "f", "g", "h"]);
        let (rest, _) = read_records(&console, all[2].cursor).unwrap();
        assert_eq!(lines(&rest), ["d", "e", "f", "g", "h"]);
        assert!(read_records(&console, end).unwrap().0.is_empty());
        // Another instance's cursor reads from the oldest record kept.
        assert_eq!(read_records(&console, end + 1).unwrap().0.len(), 8);
    }

    /// Through `Console::append`: a reader a whole rotation behind still gets
    /// every record after its cursor, in order.
    #[test]
    fn a_reader_behind_a_rotation_loses_no_record() {
        let t = state_dir::private_tempdir();
        let vm = t.path().join("vm");
        std::fs::create_dir(&vm).unwrap();
        let dir = File::open(&vm).unwrap();
        let console = Mutex::new(Console {
            file: Some(at::fresh_file(&dir, CONSOLE_LOG, 0o600).unwrap()),
            dir,
            len: 0,
            base: 0,
        });
        let append = |line: &str| {
            let mut console = console.lock().unwrap();
            console.append(&LogStream::Stdout, line.as_bytes()).unwrap();
        };
        append("first");
        let (_, cursor) = read_records(&console, 0).unwrap();
        // Review L5: the folder moves and a link takes its name; the rotation
        // and the reads stay in the folder the console was opened on.
        let moved = t.path().join("moved");
        let other = t.path().join("other");
        std::fs::rename(&vm, &moved).unwrap();
        std::fs::create_dir(&other).unwrap();
        std::os::unix::fs::symlink(&other, &vm).unwrap();
        // About 11.5 MB: past CONSOLE_LOG_CAP once.
        let filler = "x".repeat(1000);
        let n = 11_000;
        for i in 0..n {
            append(&format!("{i} {filler}"));
        }
        assert!(console.lock().unwrap().base > 0, "the log did not rotate");

        let (recs, _) = read_records(&console, cursor).unwrap();
        assert_eq!(recs.len(), n);
        assert!(recs[0].line.starts_with("0 "));
        assert!(recs[n - 1].line.starts_with(&format!("{} ", n - 1)));
        assert!(moved.join(CONSOLE_LOG).is_file() && moved.join(CONSOLE_LOG_OLD).is_file());
        assert_eq!(std::fs::read_dir(&other).unwrap().count(), 0);
    }

    #[tokio::test]
    async fn follow_streams_until_the_instance_ends() {
        let t = state_dir::private_tempdir();
        let vms = vms(t.path(), Some("t"), vec![]);
        let id = vms
            .launch(
                "k",
                sh("echo a; sleep 0.3; echo b >&2"),
                Vec::new(),
                None,
                false,
            )
            .unwrap()
            .vm_id;

        let recs = pumped(&vms, &logs_req("t", &id, true)).await;
        assert_eq!(lines(&recs), ["a", "b"]);
        let streams: Vec<_> = recs.iter().map(|r| format!("{:?}", r.stream)).collect();
        assert_eq!(streams, ["Stdout", "Stderr"]);
        let status = vms.status(status_req("t", &id, 1)).unwrap();
        assert!(status.ended_at_ms.is_some(), "{status:?}");
    }

    #[tokio::test]
    async fn follow_on_an_exited_instance_drains_and_returns() {
        let t = state_dir::private_tempdir();
        let vms = vms(t.path(), Some("t"), vec![]);
        let id = vms
            .launch("k", sh("echo a"), Vec::new(), None, false)
            .unwrap()
            .vm_id;
        let status = wait_ended(&vms, &id, 1).await;
        assert!(matches!(status.state, State::Exited), "{status:?}");

        let req = logs_req("t", &id, true);
        let recs = tokio::time::timeout(Duration::from_secs(2), pumped(&vms, &req))
            .await
            .expect("follow on an exited instance must return");
        assert_eq!(lines(&recs), ["a"]);
    }

    /// The env reaches `__vm-boot` on stdin, never argv (MOT-5492).
    #[tokio::test]
    async fn launch_writes_the_env_frame_to_the_vm_stdin() {
        let t = state_dir::private_tempdir();
        let vms = vms(t.path(), Some("t"), vec![]);
        let env = vec![("API_KEY".to_string(), "sk-secret".to_string())];
        let frame = iii_supervisor::env_channel::encode_frame(&env).unwrap();
        // Drops the 4-byte length prefix; ends only at EOF, so the pipe was closed.
        let id = vms
            .launch("k", sh("tail -c +5; echo"), frame, None, false)
            .unwrap()
            .vm_id;
        wait_ended(&vms, &id, 1).await;
        let recs = pumped(&vms, &logs_req("t", &id, false)).await;
        assert_eq!(lines(&recs), [r#"[["API_KEY","sk-secret"]]"#]);
    }

    #[tokio::test]
    async fn a_pump_resumes_after_the_cursor_and_ends_without_follow() {
        let t = state_dir::private_tempdir();
        let vms = vms(t.path(), Some("t"), vec![]);
        let id = vms
            .launch("k", sh("echo a; echo b; sleep 30"), Vec::new(), None, false)
            .unwrap()
            .vm_id;
        wait_record(&t.path().join("workers").join(&id), "b").await;

        let all = pumped(&vms, &logs_req("t", &id, false)).await;
        assert_eq!(lines(&all), ["a", "b"]);
        let mut req = logs_req("t", &id, false);
        req.cursor = Some(all[0].cursor);
        assert_eq!(lines(&pumped(&vms, &req).await), ["b"]);

        vms.stop(stop_req("t", &id, 1, 0)).await.unwrap();
    }

    #[tokio::test]
    async fn a_sink_error_ends_the_pump() {
        let t = state_dir::private_tempdir();
        let vms = vms(t.path(), Some("t"), vec![]);
        let id = vms
            .launch("k", sh("echo a; sleep 30"), Vec::new(), None, false)
            .unwrap()
            .vm_id;
        wait_record(&t.path().join("workers").join(&id), "a").await;

        let ended = vms
            .pump_logs(&logs_req("t", &id, true), |_| async {
                Err("channel closed".to_string())
            })
            .await;
        assert_eq!(code(ended), "S218");

        vms.stop(stop_req("t", &id, 1, 0)).await.unwrap();
    }

    #[tokio::test]
    async fn a_scoped_token_controls_its_vm_and_no_other() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let vms = Arc::new(vms(t, Some("t"), vec![t.into()]));
        let iii = IIIClient::new("ws://127.0.0.1:9");
        let mine = vms
            .launch("mine", sh("sleep 30"), Vec::new(), None, false)
            .unwrap()
            .vm_id;
        let other = vms
            .launch("other", sh("sleep 30"), Vec::new(), None, false)
            .unwrap()
            .vm_id;
        let token = scoped_auth_token("t", "mine");

        assert_eq!(code(vms.status(status_req(&token, &other, 1))), "S505");
        assert_eq!(code(vms.stop(stop_req(&token, &other, 1, 0)).await), "S505");
        assert_eq!(
            code(vms.logs(&iii, logs_req(&token, &other, false)).await),
            "S505"
        );
        assert_eq!(
            code(vms.start(start_req(&token, "other", local(t))).await),
            "S505"
        );
        assert_eq!(code(vms.destroy(destroy_req(&token, "other"))), "S505");

        // S502, not S505: it got past the token.
        assert_eq!(
            code(vms.start(start_req(&token, "mine", local(t))).await),
            "S502"
        );
        assert_eq!(code(vms.destroy(destroy_req(&token, "mine"))), "S502");
        let status = vms.status(status_req(&token, &mine, 1)).unwrap();
        assert!(matches!(status.state, State::Running), "{status:?}");
        vms.logs(&iii, logs_req(&token, &mine, false))
            .await
            .unwrap();
        let stopped = vms.stop(stop_req(&token, &mine, 1, 0)).await.unwrap();
        assert!(matches!(stopped.state, State::Stopped), "{stopped:?}");
        assert!(vms.destroy(destroy_req(&token, "mine")).unwrap().destroyed);

        // The project token still opens every VM.
        let status = vms.status(status_req("t", &other, 1)).unwrap();
        assert!(matches!(status.state, State::Running), "{status:?}");
        vms.stop(stop_req("t", &other, 1, 0)).await.unwrap();
    }

    /// An empty project token's MAC anyone can compute.
    #[tokio::test]
    async fn no_token_derives_from_an_absent_or_empty_project_token() {
        let t = state_dir::private_tempdir();
        for token in [None, Some("")] {
            let vms = vms(t.path(), token, vec![t.path().into()]);
            let id = vms
                .launch("k", sh("exit 0"), Vec::new(), None, false)
                .unwrap()
                .vm_id;
            let forged = scoped_auth_token("", "k");
            assert_eq!(code(vms.status(status_req(&forged, &id, 1))), "S505");
            assert_eq!(code(vms.destroy(destroy_req(&forged, "k"))), "S505");
            assert_eq!(code(vms.status(status_req("", &id, 1))), "S505");
        }
    }

    #[tokio::test]
    async fn a_scoped_prepare_needs_its_own_state_key() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let empty = t.join("empty");
        std::fs::create_dir(&empty).unwrap();
        let vms = vms(t, Some("t"), vec![t.into()]);
        let prepare = |auth: String, state_key: Option<&str>| {
            vms.prepare(WorkerPrepareRequest {
                auth,
                source: local(&empty),
                state_key: state_key.map(str::to_string),
            })
        };
        let token = scoped_auth_token("t", "k");
        assert_eq!(code(prepare(token.clone(), None).await), "S505");
        assert_eq!(code(prepare(token.clone(), Some("other")).await), "S505");
        assert_eq!(code(prepare(String::new(), Some("k")).await), "S505");
        // S501, not S505: it got past the token, to the empty source.
        assert_eq!(code(prepare(token, Some("k")).await), "S501");
        assert_eq!(code(prepare("t".to_string(), None).await), "S501");
        assert_eq!(code(prepare("t".to_string(), Some("k")).await), "S501");
    }

    /// `status`, `stop` and `logs` name the VM by `vm_id`, so only the record
    /// `launch` wrote ties a scoped token to it.
    #[tokio::test]
    async fn a_scoped_token_without_the_vms_record_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let t = state_dir::private_tempdir();
        let vms = vms(t.path(), Some("t"), vec![]);
        let id = vms
            .launch("k", sh("exit 0"), Vec::new(), None, false)
            .unwrap()
            .vm_id;
        wait_ended(&vms, &id, 1).await;
        let token = scoped_auth_token("t", "k");
        vms.status(status_req(&token, &id, 1)).unwrap();

        let record = t.path().join("workers").join(&id).join(STATE_KEY_FILE);
        let mode = std::fs::metadata(&record).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        std::fs::remove_file(&record).unwrap();
        assert_eq!(code(vms.status(status_req(&token, &id, 1))), "S505");
        // The project token needs no record.
        vms.status(status_req("t", &id, 1)).unwrap();
    }

    /// `vm_id` reaches a path before anything authorized the caller, and `root/`
    /// is the guest's: nothing planted there may open a call, or even be read.
    #[tokio::test]
    async fn a_scoped_token_reads_no_record_outside_a_vms_own_dir() {
        let t = state_dir::private_tempdir();
        let vms = vms(t.path(), Some("t"), vec![]);
        let share = t.path().join("workers").join(vm_id("k")).join("root");
        std::fs::create_dir_all(&share).unwrap();
        std::fs::write(share.join(STATE_KEY_FILE), "k").unwrap();
        let token = scoped_auth_token("t", "k");
        let planted = format!("{}/root", vm_id("k"));
        assert_eq!(code(vms.status(status_req(&token, &planted, 1))), "S505");
    }

    /// A stand-in for the engine's channel endpoint. It passes on what each writer
    /// sends, and when notified closes the writer's socket, as the engine does
    /// once the reader has left.
    async fn channel_engine() -> (IIIClient, mpsc::UnboundedReceiver<Message>, Arc<Notify>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let iii = IIIClient::new(&format!("ws://{}", listener.local_addr().unwrap()));
        let (frames, received) = mpsc::unbounded_channel();
        let leave = Arc::new(Notify::new());
        let left = leave.clone();
        tokio::spawn(async move {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
                loop {
                    tokio::select! {
                        frame = ws.next() => match frame {
                            Some(Ok(frame)) => { let _ = frames.send(frame); }
                            _ => break,
                        },
                        () = left.notified() => {
                            let _ = ws.close(None).await;
                            break;
                        }
                    }
                }
            }
        });
        (iii, received, leave)
    }

    async fn next_frame(frames: &mut mpsc::UnboundedReceiver<Message>) -> Message {
        tokio::time::timeout(Duration::from_secs(10), frames.recv())
            .await
            .expect("no frame within 10 s")
            .expect("the engine stand-in ended")
    }

    /// The next `LogRecord` frame, skipping any other.
    async fn next_record(frames: &mut mpsc::UnboundedReceiver<Message>) -> LogRecord {
        loop {
            if let Message::Text(text) = next_frame(frames).await {
                return serde_json::from_str(&text).unwrap();
            }
        }
    }

    /// `sh` that prints `before`, waits for `go` to exist, then prints `after`
    /// and stays up, so a test decides what the log holds when it asks.
    fn gated(t: &Path, before: &str, after: &str) -> (tokio::process::Command, PathBuf) {
        let go = t.join("go");
        let script = format!(
            "{before}; while [ ! -e {go} ]; do sleep 0.02; done; echo {after}; sleep 30",
            go = go.display()
        );
        (sh(&script), go)
    }

    /// A follower's writer connects before the VM prints anything. The engine ends a connected
    /// writer's stream when this adapter goes away, and a supervisor waits on that end.
    #[tokio::test]
    async fn a_quiet_vm_connects_its_followers_writer_at_once() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let vms = Arc::new(vms(t, Some("t"), vec![]));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let iii = IIIClient::new(&format!("ws://{}", listener.local_addr().unwrap()));
        let id = vms
            .launch("k", sh("sleep 30"), Vec::new(), None, false)
            .unwrap()
            .vm_id;
        vms.logs(&iii, logs_req("t", &id, true)).await.unwrap();
        let connected = tokio::time::timeout(Duration::from_secs(5), listener.accept()).await;
        vms.stop(stop_req("t", &id, 1, 0)).await.unwrap();
        assert!(
            connected.is_ok(),
            "the writer waited for a record to connect"
        );
    }

    /// A stalled channel handshake does not hold the follower back: a VM's lease waits for
    /// the follower, not for the engine to answer the upgrade.
    #[tokio::test]
    async fn a_stalled_channel_handshake_does_not_hold_the_follower_back() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let mut vms = vms(t, Some("t"), vec![]);
        vms.lease_grace = Duration::from_millis(900);
        let vms = Arc::new(vms);
        // Takes connections into its backlog and never answers the upgrade.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let iii = IIIClient::new(&format!("ws://{}", listener.local_addr().unwrap()));
        let id = vms
            .launch("k", sh("sleep 30"), Vec::new(), None, false)
            .unwrap()
            .vm_id;
        vms.logs(&iii, logs_req("t", &id, true)).await.unwrap();
        let Some(Slot::Booted(vm)) = vms.slots().get(&id).cloned() else {
            panic!("{id} is not booted");
        };
        tokio::time::sleep(Duration::from_millis(500)).await;
        let following = *vm.followers.borrow();
        vms.stop(stop_req("t", &id, 1, 0)).await.unwrap();
        assert_eq!(
            following, 1,
            "the stalled connect kept the follower from registering"
        );
    }

    #[tokio::test]
    async fn from_end_starts_after_the_last_record_and_names_it() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let vms = Arc::new(vms(t, Some("t"), vec![]));
        let (iii, mut frames, _) = channel_engine().await;
        let (cmd, go) = gated(t, "echo old", "new");
        let id = vms.launch("k", cmd, Vec::new(), None, false).unwrap().vm_id;
        let dir = t.join("workers").join(&id);
        wait_record(&dir, "old").await;
        let old = pumped(&vms, &logs_req("t", &id, false)).await;

        let mut req = logs_req("t", &id, true);
        req.from_end = true;
        // Ignored: honoured, it would replay the old record.
        req.cursor = Some(0);
        let reply = vms.logs(&iii, req).await.unwrap();
        assert_eq!(reply.cursor, Some(old[0].cursor));

        std::fs::write(&go, "").unwrap();
        let first = next_record(&mut frames).await;
        assert_eq!(first.line, "new", "the old record was replayed");

        // A stream reopened at the reply's cursor neither replays nor skips.
        let mut reopened = logs_req("t", &id, false);
        reopened.cursor = reply.cursor;
        assert_eq!(lines(&pumped(&vms, &reopened).await), ["new"]);

        vms.stop(stop_req("t", &id, 1, 0)).await.unwrap();
    }

    /// An empty log has no last record, and what comes next is the stream's first.
    #[tokio::test]
    async fn from_end_on_an_empty_log_names_nothing_and_loses_nothing() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let vms = Arc::new(vms(t, Some("t"), vec![]));
        let (iii, mut frames, _) = channel_engine().await;
        let (cmd, go) = gated(t, ":", "first");
        let id = vms.launch("k", cmd, Vec::new(), None, false).unwrap().vm_id;

        let mut req = logs_req("t", &id, true);
        req.from_end = true;
        let reply = vms.logs(&iii, req).await.unwrap();
        assert_eq!(reply.cursor, None);
        assert_eq!(serde_json::to_value(&reply).unwrap(), serde_json::json!({}));

        std::fs::write(&go, "").unwrap();
        assert_eq!(next_record(&mut frames).await.line, "first");
        vms.stop(stop_req("t", &id, 1, 0)).await.unwrap();
    }

    /// Past a rotation the end still counts every byte, so it names the same
    /// record `read_records` does.
    #[test]
    fn the_end_of_a_rotated_log_is_a_read_cursor() {
        let t = state_dir::private_tempdir();
        let console = console_over(t.path(), &record("a"), &record("b"));
        let (all, _) = read_records(&console, 0).unwrap();
        let end = console.lock().unwrap().end();
        assert_eq!(end, all[1].cursor);
        assert!(read_records(&console, end).unwrap().0.is_empty());
    }

    #[tokio::test]
    async fn without_from_end_the_stream_honours_the_cursor_and_names_nothing() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let vms = Arc::new(vms(t, Some("t"), vec![]));
        let (iii, mut frames, _) = channel_engine().await;
        let id = vms
            .launch("k", sh("echo a; echo b; sleep 30"), Vec::new(), None, false)
            .unwrap()
            .vm_id;
        wait_record(&t.join("workers").join(&id), "b").await;

        let reply = vms.logs(&iii, logs_req("t", &id, true)).await.unwrap();
        assert_eq!(reply.cursor, None);
        assert_eq!(next_record(&mut frames).await.line, "a");
        vms.stop(stop_req("t", &id, 1, 0)).await.unwrap();
    }

    /// A VM with a lease of `grace` that `arm_lease` has not armed yet.
    fn launched(t: &Path, script: &str, grace: Duration) -> (Arc<WorkerVms>, String) {
        let mut vms = vms(t, Some("t"), vec![]);
        vms.lease_grace = grace;
        let id = vms
            .launch("k", sh(script), Vec::new(), None, false)
            .unwrap()
            .vm_id;
        (Arc::new(vms), id)
    }

    /// A VM left to its lease, with `grace`.
    fn leased(t: &Path, script: &str, grace: Duration) -> (Arc<WorkerVms>, String) {
        let (vms, id) = launched(t, script, grace);
        vms.arm_lease(&id);
        (vms, id)
    }

    fn booted_vm(vms: &WorkerVms, id: &str) -> Arc<Vm> {
        let Some(Slot::Booted(vm)) = vms.slots().get(id).cloned() else {
            panic!("{id} is not booted");
        };
        vm
    }

    /// Waits until `n` streams follow `vm`.
    async fn followed_by(vm: &Vm, n: usize) {
        let mut followers = vm.followers.subscribe();
        tokio::time::timeout(Duration::from_secs(10), followers.wait_for(|f| *f == n))
            .await
            .expect("the followers did not reach their count")
            .unwrap();
    }

    /// Follows the VM, sinking records without fail, for `held`.
    async fn follow_for(vms: &WorkerVms, id: &str, held: Duration) {
        let req = logs_req("t", id, true);
        let pump = vms.pump_logs(&req, |_| async { Ok(()) });
        let _ = tokio::time::timeout(held, pump).await;
    }

    #[tokio::test]
    async fn a_lease_stops_a_vm_nothing_follows() {
        let t = state_dir::private_tempdir();
        let (vms, id) = leased(t.path(), "sleep 30", Duration::from_millis(200));
        let status = wait_ended(&vms, &id, 1).await;
        assert!(matches!(status.state, State::Stopped), "{status:?}");
        assert_eq!(status.signal, Some(15), "{status:?}");
    }

    /// A guest that ignores SIGTERM cannot outlive its lease. The lease is
    /// armed once the guest is `ready`: a grace that ended before the `trap`
    /// ran would stop it with SIGTERM.
    #[tokio::test]
    async fn a_lease_kills_a_vm_that_ignores_its_stop() {
        let t = state_dir::private_tempdir();
        let (vms, id) = launched(
            t.path(),
            "trap '' TERM; echo ready; sleep 60",
            Duration::from_millis(200),
        );
        wait_record(&t.path().join("workers").join(&id), "ready").await;
        vms.arm_lease(&id);
        let status = wait_ended_within(&vms, &id, LEASE_STOP_GRACE + Duration::from_secs(10)).await;
        assert!(matches!(status.state, State::Stopped), "{status:?}");
        assert_eq!(status.signal, Some(9), "{status:?}");
    }

    #[tokio::test]
    async fn a_follower_holds_a_lease_and_its_end_starts_the_grace() {
        let t = state_dir::private_tempdir();
        let (vms, id) = leased(t.path(), "sleep 30", Duration::from_millis(300));
        follow_for(&vms, &id, Duration::from_millis(1000)).await;
        let status = vms.status(status_req("t", &id, 1)).unwrap();
        assert!(matches!(status.state, State::Running), "{status:?}");

        let status = wait_ended(&vms, &id, 1).await;
        assert!(matches!(status.state, State::Stopped), "{status:?}");
    }

    /// The last of several followers ending is what starts the grace.
    #[tokio::test]
    async fn a_lease_waits_for_the_last_follower() {
        let t = state_dir::private_tempdir();
        let (vms, id) = leased(t.path(), "sleep 30", Duration::from_millis(300));
        tokio::join!(
            follow_for(&vms, &id, Duration::from_millis(100)),
            follow_for(&vms, &id, Duration::from_millis(1000)),
        );
        let status = vms.status(status_req("t", &id, 1)).unwrap();
        assert!(matches!(status.state, State::Running), "{status:?}");
        vms.stop(stop_req("t", &id, 1, 0)).await.unwrap();
    }

    #[tokio::test]
    async fn a_reattach_within_the_grace_keeps_the_vm() {
        let t = state_dir::private_tempdir();
        let (vms, id) = leased(t.path(), "sleep 30", Duration::from_millis(1000));
        follow_for(&vms, &id, Duration::from_millis(100)).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        // Well past the grace of the first follower's end.
        follow_for(&vms, &id, Duration::from_millis(1500)).await;
        let status = vms.status(status_req("t", &id, 1)).unwrap();
        assert!(matches!(status.state, State::Running), "{status:?}");
        vms.stop(stop_req("t", &id, 1, 0)).await.unwrap();
    }

    #[tokio::test]
    async fn a_failing_sink_counts_as_a_gone_follower() {
        let t = state_dir::private_tempdir();
        let (vms, id) = leased(t.path(), "echo a; sleep 30", Duration::from_millis(300));
        wait_record(&t.path().join("workers").join(&id), "a").await;
        let ended = vms
            .pump_logs(&logs_req("t", &id, true), |_| async {
                Err("channel closed".to_string())
            })
            .await;
        assert_eq!(code(ended), "S218");
        let status = wait_ended(&vms, &id, 1).await;
        assert!(matches!(status.state, State::Stopped), "{status:?}");
    }

    /// The case the lease exists for: the client was killed while the guest has
    /// nothing to say, so no record ever fails to send. The engine closes the
    /// writer's socket, and only a write can find out.
    #[tokio::test]
    async fn a_quiet_follower_whose_reader_left_counts_as_gone() {
        let t = state_dir::private_tempdir();
        let (vms, id) = launched(t.path(), "sleep 30", Duration::from_millis(900));
        let vm = booted_vm(&vms, &id);
        // Held until the stream follows: the grace cannot end during the setup.
        let held = Follower::new(vm.clone());
        vms.arm_lease(&id);
        let (iii, mut frames, reader_left) = channel_engine().await;
        vms.logs(&iii, logs_req("t", &id, true)).await.unwrap();
        followed_by(&vm, 2).await;
        drop(held);

        // Connected, and past the grace: the probes reach a live reader.
        next_frame(&mut frames).await;
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let status = vms.status(status_req("t", &id, 1)).unwrap();
        assert!(matches!(status.state, State::Running), "{status:?}");

        reader_left.notify_one();
        let status = wait_ended(&vms, &id, 1).await;
        assert!(matches!(status.state, State::Stopped), "{status:?}");
    }

    /// Only records reach a stream of a VM without a lease, whatever it waits for.
    #[tokio::test]
    async fn a_vm_without_a_lease_is_left_alone() {
        let t = state_dir::private_tempdir();
        let mut vms = vms(t.path(), Some("t"), vec![]);
        vms.lease_grace = Duration::from_millis(100);
        let vms = Arc::new(vms);
        let id = vms
            .launch("k", sh("sleep 30"), Vec::new(), None, false)
            .unwrap()
            .vm_id;
        let (iii, mut frames, reader_left) = channel_engine().await;
        vms.logs(&iii, logs_req("t", &id, true)).await.unwrap();

        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(frames.try_recv().is_err(), "a frame reached the reader");
        reader_left.notify_one();
        tokio::time::sleep(Duration::from_millis(300)).await;
        let status = vms.status(status_req("t", &id, 1)).unwrap();
        assert!(matches!(status.state, State::Running), "{status:?}");
        vms.stop(stop_req("t", &id, 1, 0)).await.unwrap();
    }

    /// An exit that needed no lease reads as the guest's own. The lease is
    /// armed once the exit is seen, as a start arms it for a guest that
    /// exits at once: a grace that ended before a slow exit would stop it.
    #[tokio::test]
    async fn a_lease_leaves_an_exited_vm_alone() {
        let t = state_dir::private_tempdir();
        let grace = Duration::from_millis(100);
        let (vms, id) = launched(t.path(), "exit 3", grace);
        let status = wait_ended(&vms, &id, 1).await;
        assert!(matches!(status.state, State::Exited), "{status:?}");
        vms.arm_lease(&id);
        // Well past the grace: a lease that stops an exited VM has done so.
        tokio::time::sleep(grace * 10).await;
        let status = vms.status(status_req("t", &id, 1)).unwrap();
        assert!(matches!(status.state, State::Exited), "{status:?}");
        assert_eq!(status.exit_code, Some(3), "{status:?}");
    }

    fn adopt(vm_dir: &Path) -> io::Result<(PathBuf, Vec<String>)> {
        adopt_build_mode(&File::open(vm_dir)?, vm_dir, "w")
    }

    /// Rev 3.6g: a start follows no link at `<vm_id>`, nor at `build-mode`
    /// or `upper.ext4` inside it. Each fails, and its target keeps every
    /// file and byte.
    #[tokio::test]
    async fn a_start_follows_no_link_in_the_vm_folder() {
        let t = state_dir::private_tempdir();
        let vms = vms(t.path(), Some("t"), vec![]);
        let outside = t.path().join("outside");
        std::fs::create_dir_all(outside.join("root")).unwrap();
        std::fs::write(outside.join("file"), "keep").unwrap();
        let before = at::tests::listing(&outside);
        state_dir::private_dirs(&vms.base).unwrap();
        let link = vms.base.join(vm_id("k"));
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        assert_eq!(
            code(vms.launch("k", sh("exit 0"), Vec::new(), None, false)),
            "S300"
        );
        assert_eq!(at::tests::listing(&outside), before);
        std::fs::remove_file(&link).unwrap();

        let vm_dir = t.path().join("vm");
        state_dir::private_dirs(&vm_dir).unwrap();
        std::os::unix::fs::symlink(outside.join("file"), vm_dir.join(BUILD_MODE_SEAL)).unwrap();
        let e = adopt(&vm_dir).unwrap_err();
        assert_eq!(e.to_string(), "build-mode is not a regular file");
        std::fs::remove_file(vm_dir.join(BUILD_MODE_SEAL)).unwrap();
        std::fs::write(vm_dir.join(BUILD_MODE_SEAL), "1\n").unwrap();
        let upper = vm_dir.join(crate::cli::upper::UPPER_NAME);
        std::os::unix::fs::symlink(outside.join("file"), &upper).unwrap();
        let e = adopt(&vm_dir).unwrap_err();
        assert_eq!(e.to_string(), "upper.ext4 is not a regular file");
        assert!(std::fs::symlink_metadata(&upper).unwrap().is_symlink());
        assert_eq!(at::tests::listing(&outside), before);

        // A filesystem without the no-replace flag still gets its data disk.
        std::fs::remove_file(&upper).unwrap();
        at::tests::NO_FLAG.with(|f| f.set(Some(libc::EINVAL)));
        let made = adopt(&vm_dir);
        at::tests::NO_FLAG.with(|f| f.set(None));
        assert_eq!(made.unwrap().0, upper);
        assert!(std::fs::symlink_metadata(&upper).unwrap().is_file());
        let mut names: Vec<_> = std::fs::read_dir(&vm_dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        names.sort();
        assert_eq!(names, [BUILD_MODE_SEAL, crate::cli::upper::UPPER_NAME]);
    }

    /// A 0.26 overlay VM dir: its disk in the trampoline `root/`.
    #[test]
    fn a_pre_build_overlay_disk_is_kept_beside_root() {
        let t = state_dir::private_tempdir();
        let vm_dir = t.path().join("vm");
        std::fs::create_dir_all(vm_dir.join("root/runtime")).unwrap();
        std::fs::write(vm_dir.join("root/upper.ext4"), "0.26 data").unwrap();

        let (upper, notes) = adopt(&vm_dir).unwrap();

        let kept = vm_dir.join(PRE_BUILD_DISK);
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), "0.26 data");
        // Review L3: the note names a template, never the host path.
        assert_eq!(
            notes,
            [format!(
                "w: kept the pre-build data disk at `~/.iii/sandbox/workers/<vm_id>/{PRE_BUILD_DISK}`"
            )]
        );
        assert_eq!(upper, vm_dir.join("upper.ext4"));
        assert!(upper.is_file() && !vm_dir.join("root/upper.ext4").exists());
        // The trampoline stays: it is no rootfs.
        assert!(vm_dir.join("root/runtime").is_dir());
        assert!(!vm_dir.join(PRE_BUILD_ROOT).exists());
        assert!(vm_dir.join(BUILD_MODE_SEAL).is_file());
        // 0600: no proof makes it again (M4).
        let seal_mode = std::os::unix::fs::PermissionsExt::mode(
            &std::fs::metadata(vm_dir.join(BUILD_MODE_SEAL))
                .unwrap()
                .permissions(),
        );
        assert_eq!(seal_mode & 0o7777, 0o600);
        assert!(!vm_dir.join("root").join(BUILD_MODE_SEAL).exists());

        // Sealed: the next start keeps the data disk and moves nothing.
        std::fs::write(vm_dir.join("root/upper.ext4"), "planted").unwrap();
        let len = std::fs::metadata(&upper).unwrap().len();
        let (again, notes) = adopt(&vm_dir).unwrap();
        assert_eq!((again, notes.len()), (upper.clone(), 0));
        assert_eq!(std::fs::metadata(&upper).unwrap().len(), len);
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), "0.26 data");
    }

    /// A legacy VM dir: `root/` is the rootfs clone holding the guest's data.
    #[test]
    fn a_legacy_rootfs_clone_is_kept_as_root_pre_build() {
        let t = state_dir::private_tempdir();
        let vm_dir = t.path().join("vm");
        for dir in ["root/bin", "root/usr/lib", "root/var/lib/app"] {
            std::fs::create_dir_all(vm_dir.join(dir)).unwrap();
        }
        std::fs::write(vm_dir.join("root/var/lib/app/db"), "rows").unwrap();

        let (upper, notes) = adopt(&vm_dir).unwrap();

        let kept = vm_dir.join(PRE_BUILD_ROOT);
        assert_eq!(
            std::fs::read_to_string(kept.join("var/lib/app/db")).unwrap(),
            "rows"
        );
        assert_eq!(
            notes,
            [format!(
                "w: kept the pre-build data disk at `~/.iii/sandbox/workers/<vm_id>/{PRE_BUILD_ROOT}`"
            )]
        );
        let root: Vec<_> = std::fs::read_dir(vm_dir.join("root")).unwrap().collect();
        assert!(root.is_empty(), "root/ is not fresh");
        assert!(upper.is_file() && vm_dir.join(BUILD_MODE_SEAL).is_file());
    }

    /// A name already taken is never overwritten.
    #[test]
    fn a_kept_disk_never_replaces_another() {
        let t = state_dir::private_tempdir();
        let vm_dir = t.path().join("vm");
        std::fs::create_dir_all(vm_dir.join("root")).unwrap();
        std::fs::write(vm_dir.join(PRE_BUILD_DISK), "older").unwrap();
        std::fs::write(vm_dir.join("root/upper.ext4"), "newer").unwrap();
        let (_, notes) = adopt(&vm_dir).unwrap();
        assert_eq!(
            std::fs::read_to_string(vm_dir.join(PRE_BUILD_DISK)).unwrap(),
            "older"
        );
        let second = vm_dir.join(format!("{PRE_BUILD_DISK}.1"));
        assert_eq!(std::fs::read_to_string(&second).unwrap(), "newer");
        assert!(
            notes[0].ends_with(&format!("/{PRE_BUILD_DISK}.1`")),
            "{notes:?}"
        );
    }

    fn build_ref(dir: &Path, build_id: &str) -> WorkerBuildRef {
        WorkerBuildRef {
            build_id: build_id.to_string(),
            build_dir: dir.display().to_string(),
        }
    }

    #[test]
    fn a_start_of_a_build_checks_image_id_and_refuses_with_s508() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let vms = vms(t, Some("t"), vec![t.into()]);
        let dir = t.join(".build/w");
        std::fs::create_dir_all(&dir).unwrap();
        let id = format!("sha256:{}", "a".repeat(64));

        // No image.id at all.
        assert_eq!(
            code(vms.admit_build("t", "k", &build_ref(&dir, &id))),
            "S508"
        );
        std::fs::write(dir.join(IMAGE_FILE), "image").unwrap();
        assert_eq!(
            code(vms.admit_build("t", "k", &build_ref(&dir, &id))),
            "S508"
        );
        // Another build's id.
        std::fs::write(
            dir.join(IMAGE_ID_FILE),
            format!("sha256:{}\n", "b".repeat(64)),
        )
        .unwrap();
        let err = vms
            .admit_build("t", "k", &build_ref(&dir, &id))
            .unwrap_err();
        assert_eq!(err.code().as_str(), "S508");
        assert!(err.to_string().contains(&"b".repeat(64)), "{err}");
        // A planted symlink is no id.
        std::fs::remove_file(dir.join(IMAGE_ID_FILE)).unwrap();
        let elsewhere = t.join("id");
        std::fs::write(&elsewhere, &id).unwrap();
        std::os::unix::fs::symlink(&elsewhere, dir.join(IMAGE_ID_FILE)).unwrap();
        assert_eq!(
            code(vms.admit_build("t", "k", &build_ref(&dir, &id))),
            "S508"
        );
        std::fs::remove_file(dir.join(IMAGE_ID_FILE)).unwrap();
        // The matching id, but no image.
        std::fs::write(dir.join(IMAGE_ID_FILE), format!("{id}\n")).unwrap();
        std::fs::remove_file(dir.join(IMAGE_FILE)).unwrap();
        assert_eq!(
            code(vms.admit_build("t", "k", &build_ref(&dir, &id))),
            "S508"
        );
        std::fs::write(dir.join(IMAGE_FILE), "image").unwrap();
        let image = vms.admit_build("t", "k", &build_ref(&dir, &id)).unwrap();
        assert_eq!(image, dir.canonicalize().unwrap().join(IMAGE_FILE));
        // Outside the host roots it is S501, before any id is read.
        let outside = vms_without_roots(t);
        assert_eq!(
            code(outside.admit_build("t", "k", &build_ref(&dir, &id))),
            "S501"
        );
    }

    fn vms_without_roots(t: &Path) -> WorkerVms {
        vms(t, Some("t"), vec![t.join("elsewhere")])
    }

    #[test]
    fn one_build_per_state_key_and_no_destroy_under_it() {
        let t = state_dir::private_tempdir();
        let vms = vms(t.path(), Some("t"), vec![]);
        let id = vm_id("k");
        let held = vms.hold_build(&id).unwrap();
        assert_eq!(code(vms.hold_build(&id).map(drop)), "S509");
        assert_eq!(code(vms.destroy(destroy_req("t", "k"))), "S509");
        // Another key builds alongside.
        let other = vms.hold_build(&vm_id("other")).unwrap();
        drop(held);
        let again = vms.hold_build(&id).unwrap();
        drop((again, other));
        assert!(!vms.destroy(destroy_req("t", "k")).unwrap().destroyed);
    }

    /// `plan_output` creates nothing and refuses what is not a directory under
    /// the roots; `create_output` creates the planned directory, and refuses
    /// one a link redirected since.
    #[test]
    fn an_output_dir_is_planned_under_the_host_roots_and_created_after() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let project = t.join("project");
        std::fs::create_dir(&project).unwrap();
        std::fs::create_dir(t.join("elsewhere")).unwrap();
        std::fs::write(project.join("file"), "").unwrap();
        let vms = vms(t, Some("t"), vec![project.clone()]);
        let out = project.join(".build/w");
        let planned = vms.plan_output(&out.display().to_string()).unwrap();
        assert_eq!(planned, project.canonicalize().unwrap().join(".build/w"));
        assert!(!project.join(".build").exists(), "a plan creates nothing");
        let got = vms.create_output(&planned, "w").unwrap();
        assert_eq!(got, out.canonicalize().unwrap());
        assert_eq!(vms.plan_output(&out.display().to_string()).unwrap(), got);
        for refused in [
            t.join("elsewhere/.build/w").display().to_string(),
            "relative/.build/w".to_string(),
            format!("{}/../escape", project.display()),
            project.join("file").display().to_string(),
            project.join("file/w").display().to_string(),
        ] {
            assert_eq!(code(vms.plan_output(&refused)), "S501", "{refused}");
        }
        assert!(!t.join("elsewhere/.build").exists() && !t.join("escape").exists());
        // A link put in the planned path between the plan and the create.
        let planned = vms
            .plan_output(&project.join("late/w").display().to_string())
            .unwrap();
        std::os::unix::fs::symlink(t.join("elsewhere"), project.join("late")).unwrap();
        assert_eq!(code(vms.create_output(&planned, "late/w")), "S501");
        assert!(
            !t.join("elsewhere/w").exists(),
            "the create follows no link, so nothing appears outside the roots"
        );
    }

    fn claim(vms: &WorkerVms, auth: &str, key: &str, dir: &Path) -> Result<(), SandboxError> {
        vms.claim_build_dir(auth, key, dir, "output_dir", None)
            .map(drop)
    }

    /// `<t>/project/build/<name>` for each name, created and canonical.
    fn build_dirs<const N: usize>(t: &Path, names: [&str; N]) -> [PathBuf; N] {
        names.map(|name| {
            let dir = t.join("project/build").join(name);
            std::fs::create_dir_all(&dir).unwrap();
            dir.canonicalize().unwrap()
        })
    }

    fn record_of(t: &Path, key: &str) -> PathBuf {
        t.join("workers").join(vm_id(key)).join(BUILD_DIR_RECORD)
    }

    /// A guest path rides the kernel command line: one it cannot carry, or a
    /// list over the share of it the mounts get, is S001 at the request, not
    /// a failed boot.
    #[test]
    fn mounts_the_kernel_command_line_cannot_carry_are_s001() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let vms = vms(t, Some("t"), vec![t.into()]);
        // A folder beside `base` (`t/workers`), which no mount may hold.
        let src = t.join("src");
        std::fs::create_dir(&src).unwrap();
        let admit = |guests: &[String]| {
            let mounts: Vec<_> = guests.iter().map(|g| mount(&src, g)).collect();
            vms.admit_mounts_in("t", &mounts, true)
        };
        for guest in ["/données", "/a\"b", "/a\tb", "/a\u{7f}b"] {
            let err = admit(&[guest.to_string()]).unwrap_err();
            assert_eq!(err.code().as_str(), "S001", "{guest:?}: {err}");
            assert!(err.to_string().contains("command line"), "{err}");
        }
        admit(&["/a b".to_string()]).unwrap();

        // 200-byte guest paths: 50 fit, 60 do not.
        let long = |n: usize| -> Vec<String> {
            (0..n)
                .map(|i| format!("/m{i:03}/{}", "x".repeat(194)))
                .collect()
        };
        assert_eq!(admit(&long(50)).unwrap().len(), 50);
        let err = admit(&long(60)).unwrap_err();
        assert_eq!(err.code().as_str(), "S001", "{err}");
        assert!(err.to_string().contains("kernel command line"), "{err}");
        // What the mounts may take leaves the rest of the budget to iii's own
        // pairs: the boot's check passes on a list admission accepts.
        let guests = long(50);
        let bytes = worker_mounts_cmdline_bytes(guests.iter().map(String::as_str));
        assert!(bytes + CMDLINE_PLUMBING_RESERVE <= CMDLINE_ENV_BUDGET);
    }

    /// Only the project token makes a writable mount: a scoped token's is
    /// S505, wherever it points, so no VM writes into a build directory another
    /// VM records, before or after. A scoped read-only mount passes, also over
    /// another VM's build directory, and so does the project token's writable.
    #[test]
    fn a_scoped_token_makes_read_only_mounts_only() {
        let t = state_dir::private_tempdir();
        let t = t.path().canonicalize().unwrap();
        let [dir_b] = build_dirs(&t, ["b"]);
        std::fs::create_dir_all(t.join("project/shared")).unwrap();
        let [a, b] = ["a", "b"].map(|key| scoped_auth_token("t", key));
        let vms = vms(&t, Some("t"), vec![t.clone()]);
        claim(&vms, &b, "b", &dir_b).unwrap();
        let mounts = |writable: &Path| {
            vec![
                mount(&t.join("project/shared"), "/clients"),
                WorkerMount {
                    read_only: false,
                    ..mount(writable, "/data")
                },
            ]
        };
        for host in [t.join("project/shared"), dir_b.clone(), t.join("project")] {
            for auth in [&a, &b] {
                let err = vms.admit_mounts_in(auth, &mounts(&host), true).unwrap_err();
                assert_eq!(err.code().as_str(), "S505", "{host:?}: {err}");
                let message = err.to_string();
                assert!(message.contains("mounts[1]"), "{message}");
                assert!(message.contains("project token"), "{message}");
                let read_only = [mount(&host, "/data")];
                vms.admit_mounts_in(auth, &read_only, true).unwrap();
            }
            let admitted = vms.admit_mounts_in("t", &mounts(&host), true).unwrap();
            assert!(!admitted[1].read_only, "{host:?}");
        }
    }

    /// No mount shows Compose's state, which holds the project token: S001 for
    /// every token, read-only or writable, at or under `.iii` in any case, a
    /// file in it, a symlink to it, and a root's `.iii` under another name. A
    /// folder beside it passes, and so does the project above it, whose
    /// read-only share hides `.iii`.
    #[test]
    fn no_mount_shows_compose_state() {
        let t = state_dir::private_tempdir();
        let t = t.path().canonicalize().unwrap();
        let project = t.join("project");
        let state = project.join(".iii/compose/default");
        std::fs::create_dir_all(&state).unwrap();
        std::fs::write(state.join("state.json"), "{}").unwrap();
        std::fs::create_dir_all(project.join("worker-clients")).unwrap();
        // A separate folder on a case-sensitive filesystem, `.iii` elsewhere.
        std::fs::create_dir_all(project.join(".III/compose")).unwrap();
        std::os::unix::fs::symlink(&state, project.join("link")).unwrap();
        // A root whose `.iii` is a symlink: no part of the target is `.iii`.
        let other = t.join("other");
        std::fs::create_dir_all(other.join("real/compose/default")).unwrap();
        std::os::unix::fs::symlink(other.join("real"), other.join(".iii")).unwrap();
        let vms = vms(&t, Some("t"), vec![project.clone(), other.clone()]);
        let scoped = scoped_auth_token("t", "k");

        for host in [
            state.clone(),
            project.join(".iii"),
            state.join("state.json"),
            project.join(".III"),
            project.join(".III/compose"),
            project.join("link"),
            other.join("real"),
            other.join("real/compose/default"),
        ] {
            for (auth, read_only) in [("t", true), ("t", false), (scoped.as_str(), true)] {
                let mounts = [WorkerMount {
                    read_only,
                    ..mount(&host, "/data")
                }];
                let err = vms.admit_mounts_in(auth, &mounts, true).unwrap_err();
                assert_eq!(err.code().as_str(), "S001", "{host:?}: {err}");
                let err = err.to_string();
                assert!(
                    err.contains("mounts[0]") && err.contains("Compose's state"),
                    "{err}"
                );
            }
        }
        for host in [project.join("worker-clients"), project.clone()] {
            for auth in ["t", scoped.as_str()] {
                let admitted = vms.admit_mounts_in(auth, &[mount(&host, "/data")], true);
                assert!(admitted.is_ok(), "{host:?}: {admitted:?}");
            }
        }
    }

    /// The tree of the source tests: a project with Compose's state and a
    /// package in `.iii/workers/pkg`, and a root whose `.iii` is a symlink.
    fn compose_project(t: &Path) -> (PathBuf, PathBuf) {
        let project = t.join("project");
        let state = project.join(".iii/compose/default");
        std::fs::create_dir_all(&state).unwrap();
        std::fs::write(state.join("state.json"), "{}").unwrap();
        binary_package(&project.join(".iii/workers/pkg"));
        std::os::unix::fs::symlink(project.join(".iii"), project.join("link")).unwrap();
        let other = t.join("other");
        std::fs::create_dir_all(other.join("real/compose/default")).unwrap();
        binary_package(&other.join("real/workers/pkg"));
        std::os::unix::fs::symlink(other.join("real"), other.join(".iii")).unwrap();
        (project, other)
    }

    /// No source at or under Compose's state, which holds the project token:
    /// S501, but for a package directory Compose writes, `<root>/.iii/workers/<c>`,
    /// also through a root's symlinked `.iii`. Nothing above, below or beside
    /// that place passes, nor the package cache under `~/.iii`.
    #[test]
    fn a_source_in_compose_state_is_s501() {
        let t = state_dir::private_tempdir();
        let t = t.path().canonicalize().unwrap();
        let (project, other) = compose_project(&t);
        let iii = project.join(".iii");
        std::fs::create_dir_all(project.join(".III/workers/pkg")).unwrap();
        std::fs::create_dir_all(project.join(".III/compose/default")).unwrap();
        std::fs::create_dir_all(iii.join("workers/.hidden")).unwrap();
        std::fs::create_dir_all(iii.join("workers/a\\b")).unwrap();
        binary_package(&project.join("sub/.iii/workers/pkg"));
        // The default package cache, a host root under `~/.iii`.
        let cache = t.join("home/.iii/compose/packages");
        binary_package(&cache.join("pkg"));
        binary_package(&cache.join(".iii/workers/pkg"));
        let roots = vec![project.clone(), other.clone(), cache.clone()];
        let vms = vms(&t, Some("t"), roots);
        let admit = |host: &Path| vms.admit_source(&host.display().to_string());

        for host in [
            iii.clone(),
            iii.join("compose"),
            iii.join("compose/default"),
            iii.join("workers"),
            iii.join("workers/.hidden"),
            iii.join("workers/a\\b"),
            iii.join("workers/pkg/bin"),
            project.join(".III"),
            project.join(".III/compose/default"),
            project.join("link"),
            project.join("link/compose/default"),
            project.join("sub/.iii/workers/pkg"),
            other.join("real"),
            other.join("real/compose/default"),
            other.join("real/workers"),
            cache.join("pkg"),
            cache.join(".iii/workers/pkg"),
        ] {
            let err = admit(&host).unwrap_err();
            assert_eq!(err.code().as_str(), "S501", "{host:?}: {err}");
            assert!(err.to_string().contains("Compose's state"), "{err}");
        }
        for host in [
            iii.join("workers/pkg"),
            project.join("link/workers/pkg"),
            other.join(".iii/workers/pkg"),
            project.join("sub"),
        ] {
            let admitted = admit(&host).unwrap();
            assert_eq!(admitted, host.canonicalize().unwrap(), "{host:?}");
        }
        // `.III` is `.iii` itself where the filesystem folds case (macOS).
        let folds = dir_identity(&project.join(".III")) == dir_identity(&iii);
        let cased = admit(&project.join(".III/workers/pkg"));
        assert_eq!(cased.is_ok(), folds, "{cased:?}");
        // A package directory, or its `workers`, that is a root's `.iii` by
        // identity (a bind mount, which a test cannot make) is not one.
        let package = iii.join("workers/pkg");
        let states = vms.compose_states();
        assert!(vms.is_package_dir(&package, &states));
        for alias in [&package, &iii.join("workers")] {
            let states = [
                states.clone(),
                vec![(alias.clone(), dir_identity(alias).unwrap())],
            ]
            .concat();
            assert!(!vms.is_package_dir(&package, &states), "{alias:?}");
        }
    }

    /// `.iii` a symlink into the project, `storage/state`: the package
    /// directory passes, matched by the identity of its root's `.iii`, and
    /// nothing at or under the state does.
    #[test]
    fn a_package_dir_behind_a_symlinked_iii_passes() {
        let t = state_dir::private_tempdir();
        let t = t.path().canonicalize().unwrap();
        let p = t.join("p");
        let state = p.join("storage/state");
        std::fs::create_dir_all(state.join("compose/default")).unwrap();
        binary_package(&state.join("workers/pkg"));
        std::os::unix::fs::symlink(&state, p.join(".iii")).unwrap();
        let vms = vms(&t, Some("t"), vec![p.clone()]);
        let source = |host: &Path| vms.admit_source(&host.display().to_string());

        for host in [p.join(".iii/workers/pkg"), state.join("workers/pkg")] {
            assert_eq!(
                source(&host).unwrap(),
                state.join("workers/pkg"),
                "{host:?}"
            );
        }
        for host in [
            state.clone(),
            state.join("workers"),
            state.join("compose/default"),
        ] {
            let err = source(&host).unwrap_err();
            assert_eq!(err.code().as_str(), "S501", "{host:?}: {err}");
            assert!(err.to_string().contains("at or under"), "{err}");
        }
    }

    /// Compose's state under another name in a folder: `.iii` a symlink into
    /// the project (`storage/state`), its `compose` a symlink out of `.iii`
    /// (`cstate`), or a namespace folder one (`nsdata`). No mount or source
    /// shows it, at, under or above it. A plain project, its `.iii` a folder,
    /// passes as a whole.
    #[test]
    fn state_reached_by_another_name_is_refused() {
        let t = state_dir::private_tempdir();
        let t = t.path().canonicalize().unwrap();
        let p = t.join("p");
        let state = p.join("storage/state");
        std::fs::create_dir_all(state.join("compose/default")).unwrap();
        std::fs::write(state.join("compose/default/state.json"), "{}").unwrap();
        std::os::unix::fs::symlink(&state, p.join(".iii")).unwrap();
        std::fs::create_dir_all(p.join("worker-clients")).unwrap();
        let q = t.join("q");
        std::fs::create_dir_all(q.join(".iii")).unwrap();
        std::fs::create_dir_all(q.join("cstate/default")).unwrap();
        std::fs::write(q.join("cstate/default/state.json"), "{}").unwrap();
        std::os::unix::fs::symlink(q.join("cstate"), q.join(".iii/compose")).unwrap();
        let n = t.join("n");
        std::fs::create_dir_all(n.join(".iii/compose")).unwrap();
        std::fs::create_dir_all(n.join("nsdata")).unwrap();
        std::fs::write(n.join("nsdata/state.json"), "{}").unwrap();
        std::os::unix::fs::symlink(n.join("nsdata"), n.join(".iii/compose/default")).unwrap();
        let plain = t.join("plain");
        std::fs::create_dir_all(plain.join(".iii/compose/default")).unwrap();
        std::fs::write(plain.join(".iii/compose/default/state.json"), "{}").unwrap();
        let roots = vec![p.clone(), q.clone(), n.clone(), plain.clone()];
        let vms = vms(&t, Some("t"), roots);
        let scoped = scoped_auth_token("t", "k");
        let source = |host: &Path| vms.admit_source(&host.display().to_string());
        let mount = |host: &Path| vms.admit_mounts_in(&scoped, &[mount(host, "/data")], true);

        for host in [p.clone(), p.join("storage"), q.clone(), n.clone()] {
            let err = source(&host).unwrap_err();
            assert_eq!(err.code().as_str(), "S501", "{host:?}: {err}");
            assert!(err.to_string().contains("holds Compose's state"), "{err}");
            let err = mount(&host).unwrap_err();
            assert_eq!(err.code().as_str(), "S001", "{host:?}: {err}");
            assert!(err.to_string().contains("holds Compose's state"), "{err}");
        }
        for host in [q.join("cstate"), q.join("cstate/default"), n.join("nsdata")] {
            let err = source(&host).unwrap_err();
            assert_eq!(err.code().as_str(), "S501", "{host:?}: {err}");
            let err = mount(&host).unwrap_err();
            assert_eq!(err.code().as_str(), "S001", "{host:?}: {err}");
            assert!(err.to_string().contains("at or under"), "{err}");
        }
        mount(&p.join("worker-clients")).unwrap();
        assert_eq!(source(&plain).unwrap(), plain);
        mount(&plain).unwrap();
    }

    /// A writable share hides nothing, so a writable mount is S001 when it
    /// holds Compose's state through a `.iii` name, a root's `.iii` that is a
    /// symlink out of it or dangles (the guest could replace it), the target
    /// of a dangling one, or a root whose `.iii` is not made yet. The advice
    /// names read-only and sealed mounts only where a `.iii` name hides the
    /// place. The roots mount read-only, and a writable folder in them passes.
    #[test]
    fn a_writable_mount_holds_no_compose_state() {
        let t = tempfile::tempdir().unwrap();
        let t = t.path().canonicalize().unwrap();
        let project = t.join("project");
        std::fs::create_dir_all(project.join(".iii/compose/default")).unwrap();
        std::fs::write(project.join(".iii/compose/default/state.json"), "{}").unwrap();
        // `.iii` a symlink out of the root, one that dangles, and none yet.
        let (linked, dangling, bare) = (t.join("linked"), t.join("dangling"), t.join("bare"));
        std::fs::create_dir_all(t.join("elsewhere/compose/default")).unwrap();
        for root in [&project, &linked, &dangling, &bare] {
            std::fs::create_dir_all(root.join("data")).unwrap();
        }
        std::os::unix::fs::symlink(t.join("elsewhere"), linked.join(".iii")).unwrap();
        // Its target, not made, in a folder of another root.
        let other = t.join("other");
        std::fs::create_dir_all(other.join("later")).unwrap();
        std::fs::create_dir_all(other.join(".iii")).unwrap();
        std::os::unix::fs::symlink(other.join("later/state"), dangling.join(".iii")).unwrap();
        let roots = vec![
            project.clone(),
            linked.clone(),
            dangling.clone(),
            bare.clone(),
            other.clone(),
        ];
        let vms = vms(&t, Some("t"), roots);
        let admit = |host: &Path, read_only| {
            let mounts = [WorkerMount {
                read_only,
                ..mount(host, "/data")
            }];
            vms.admit_mounts_in("t", &mounts, true)
        };

        let hidden = "Mount a subfolder that holds no `.iii`, or mount it read-only";
        let shown = "Mount a folder that does not hold it";
        for (host, why, advice) in [
            (&project, "holds Compose's state (.iii)", hidden),
            (&linked, "holds the way to Compose's state (.iii)", hidden),
            (&dangling, "holds the way to Compose's state (.iii)", hidden),
            (
                &other.join("later"),
                "holds the place of Compose's state, not made yet, (state)",
                shown,
            ),
            (
                &bare,
                "holds the place of Compose's state, not made yet, (.iii)",
                hidden,
            ),
        ] {
            let err = admit(host, false).unwrap_err();
            assert_eq!(err.code().as_str(), "S001", "{host:?}: {err}");
            let err = err.to_string();
            for part in ["mounts[0]", "is writable and", why, advice] {
                assert!(err.contains(part), "{host:?} {part}: {err}");
            }
            // No host path after the mount's own.
            let tail = err.splitn(3, '"').nth(2).unwrap_or(&err);
            assert!(!tail.contains(&t.display().to_string()), "{err}");
        }
        for root in [&project, &linked, &dangling, &bare] {
            admit(root, true).unwrap();
            admit(&root.join("data"), false).unwrap();
        }
    }

    /// No mount shows this adapter's own state, and no writable mount holds a
    /// file it loads. Every mount is S001 at or under the state, by
    /// identity, first: through `~/.iii` (here a symlink to `disk/store`), by
    /// the target's own name, in a `cache` that is a symlink out of a real
    /// `~/.iii`, in that `~/.iii`, and in `base`. A read-only mount is S001
    /// where it holds the state under another name. A writable one is S001
    /// where it holds the state, its place when not made yet, or a link or
    /// folder on the way to it (one link in a parent of the target here), and
    /// where it holds a file the adapter loads, or lies in a folder of them.
    /// More than 40 links, or a `~/.iii` the adapter cannot read, refuse every
    /// mount. A `..` in a link's target is followed, not matched as written.
    #[test]
    fn no_mount_shows_the_adapter_state() {
        let t = tempfile::tempdir().unwrap();
        let t = t.path().canonicalize().unwrap();
        let (home, disk, real) = (t.join("home"), t.join("disk"), t.join("real"));
        for dir in [
            "home",
            "disk/store/cache",
            "real/.iii",
            "ext/iii-cache",
            "opt/lib",
            "fwdir/sub",
            "dang",
            "later",
            "fresh",
            "work",
            "workers/vm",
            "parents/home",
            "safe/c/iii",
            "w",
            "dotted/home/x",
            "dotted/store",
            "deep/links/41",
        ] {
            std::fs::create_dir_all(t.join(dir)).unwrap();
        }
        std::fs::write(t.join("opt/lib/fw.so"), "").unwrap();
        let symlink = |to: &str, at: &str| std::os::unix::fs::symlink(t.join(to), t.join(at));
        symlink("disk/store", "home/.iii").unwrap();
        symlink("ext/iii-cache", "real/.iii/cache").unwrap();
        symlink("later/iii", "dang/.iii").unwrap();
        // `~/.iii` -> safe/a/iii, where `safe/a` -> w/b -> safe/c.
        symlink("safe/a/iii", "parents/home/.iii").unwrap();
        symlink("w/b", "safe/a").unwrap();
        symlink("safe/c", "w/b").unwrap();
        std::os::unix::fs::symlink("x/../../store", t.join("dotted/home/.iii")).unwrap();
        // A `base` behind 42 links: the kernel never reads it here, the check does.
        symlink("deep/links/0", "deep/base").unwrap();
        for i in 0..41 {
            symlink(&format!("deep/links/{}", i + 1), &format!("deep/links/{i}")).unwrap();
        }
        let with_home = |home: &str| {
            WorkerVms::new(t.join("workers"), Some("t".into()), vec![t.clone()])
                .with_home(t.join(home))
        };
        let mut vms = with_home("home");
        vms.own_files = vec![t.join("opt/lib/fw.so"), t.join("fwdir")];
        let (plain, dang, fresh) = (with_home("real"), with_home("dang"), with_home("fresh"));
        let (parents, dotted) = (with_home("parents/home"), with_home("dotted/home"));
        let deep = WorkerVms::new(t.join("deep/base"), Some("t".into()), vec![t.clone()]);
        let base_only = WorkerVms::new(t.join("workers"), Some("t".into()), vec![t.clone()]);
        let admit = |vms: &WorkerVms, host: &Path, read_only| {
            let mounts = [WorkerMount {
                read_only,
                ..mount(host, "/data")
            }];
            vms.admit_mounts_in("t", &mounts, true)
        };

        let in_state = "is in this adapter's state";
        let outside = "Mount a folder outside it";
        let unhidden = "is reachable in this mount under another name";
        let hidden = "Mount a subfolder that holds no `.iii`, or mount it read-only";
        let shown = "Mount a folder that does not hold it";
        let ro = "Mount a folder that does not hold it, or mount it read-only";
        #[rustfmt::skip]
        let refused: &[(&WorkerVms, PathBuf, bool, &[&str])] = &[
            (&vms, home.join(".iii/cache"), true, &[in_state, outside]),
            (&vms, disk.join("store/cache"), true, &[in_state, outside]),
            (&vms, disk.join("store"), false, &[in_state, outside]),
            (&plain, t.join("ext/iii-cache"), true, &[in_state, outside]),
            (&plain, t.join("ext/iii-cache"), false, &[in_state, outside]),
            (&plain, real.join(".iii"), true, &[in_state, "(~/.iii)", outside]),
            (&base_only, t.join("workers/vm"), true, &[in_state, outside]),
            (&vms, disk.clone(), true, &[unhidden, "(store)", shown]),
            (&plain, t.join("ext"), true, &[unhidden, "(iii-cache)", shown]),
            (&dang, t.join("later"), true, &[unhidden, "(iii)", shown]),
            (&base_only, t.clone(), true, &[unhidden, "(workers)", shown]),
            (&vms, home.clone(), false, &["holds the way to this adapter's state (~/.iii)", hidden]),
            (&vms, disk.clone(), false, &["holds this adapter's state (store)", shown]),
            (&plain, real.clone(), false, &["holds this adapter's state (~/.iii)", hidden]),
            (&plain, t.join("ext"), false, &["holds this adapter's state (iii-cache)", shown]),
            (&dang, t.join("later"), false, &["holds the place of this adapter's state, not made yet, (iii)", shown]),
            (&fresh, t.join("fresh"), false, &["holds the place of this adapter's state, not made yet, (~/.iii)", hidden]),
            (&parents, t.join("w"), false, &["holds the way to this adapter's state (b)", shown]),
            (&vms, t.join("opt"), false, &["holds a file this adapter loads (lib/fw.so)", ro]),
            (&vms, t.join("fwdir/sub"), false, &["in a folder this adapter loads files from"]),
            (&base_only, t.clone(), false, &["holds the place of Compose's state, not made yet, (.iii)", hidden]),
            (&deep, t.join("work"), true, &["cannot read what it checks a mount against"]),
        ];
        for (vms, host, read_only, parts) in refused {
            let err = admit(vms, host, *read_only).unwrap_err();
            assert_eq!(err.code().as_str(), "S001", "{host:?}: {err}");
            let err = err.to_string();
            for part in *parts {
                assert!(err.contains(part), "{host:?} {part}: {err}");
            }
            // No host path after the mount's own.
            let tail = err.splitn(3, '"').nth(2).unwrap_or(&err);
            assert!(!tail.contains(&t.display().to_string()), "{err}");
        }
        for (vms, host, read_only) in [
            (&vms, home.clone(), true),
            (&plain, real.clone(), true),
            (&parents, t.join("w"), true),
            (&vms, t.join("opt"), true),
            (&vms, t.join("fwdir/sub"), true),
            (&dotted, t.join("dotted/home/x"), false),
        ] {
            let admitted = admit(vms, &host, read_only);
            assert!(admitted.is_ok(), "{host:?}: {admitted:?}");
        }
        for vms in [&vms, &plain, &dang, &fresh, &parents, &dotted, &base_only] {
            for read_only in [true, false] {
                admit(vms, &t.join("work"), read_only).unwrap();
            }
        }
    }

    /// A source or an output folder, which a scoped token, so a running
    /// worker, may name, is S501 in this adapter's own state: the image cache
    /// (also by its target, when `~/.iii/cache` is a symlink), the firmware
    /// folder, the VM folders, made or not, and under a `~/.iii` not made
    /// yet. Compose's folders in `~/.iii` are not that state: a package
    /// directory `~/.iii/workers/<c>` of a project at `$HOME` passes, and a
    /// source in the package cache stays Compose's refusal.
    #[test]
    fn no_source_or_output_dir_is_in_the_adapter_state() {
        let t = tempfile::tempdir().unwrap();
        let t = t.path().canonicalize().unwrap();
        let home = t.join("home");
        let packages = home.join(".iii/compose/packages");
        for dir in [
            "home/.iii/lib",
            "project/store/slug/rootfs",
            "project/out",
            "project/initdir",
            "fresh",
        ] {
            std::fs::create_dir_all(t.join(dir)).unwrap();
        }
        std::os::unix::fs::symlink(t.join("project/store"), home.join(".iii/cache")).unwrap();
        binary_package(&home.join(".iii/workers/pkg"));
        binary_package(&packages.join("pkg"));
        let roots = vec![
            t.join("project"),
            home.clone(),
            packages.clone(),
            t.join("fresh"),
        ];
        let base = home.join(".iii/sandbox/workers");
        let mut vms =
            WorkerVms::new(base.clone(), Some("t".into()), roots.clone()).with_home(home.clone());
        // A folder the adapter loads from, and the place of a file not made yet.
        vms.own_files = vec![t.join("project/initdir"), t.join("project/later/fw.so")];
        let vms = vms;
        let fresh = WorkerVms::new(
            t.join("fresh/.iii/sandbox/workers"),
            Some("t".into()),
            roots,
        )
        .with_home(t.join("fresh"));
        let check = |err: SandboxError| {
            assert_eq!(err.code().as_str(), "S501", "{err}");
            let err = err.to_string();
            assert!(err.contains("is in this adapter's state"), "{err}");
            assert!(
                err.contains("choose a folder outside the adapter state"),
                "{err}"
            );
            // After the name given, no host path.
            let tail = err
                .split_once(" is in ")
                .map_or(err.as_str(), |(_, tail)| tail);
            assert!(!tail.contains(&t.display().to_string()), "{err}");
        };
        for source in [
            home.join(".iii/cache/slug"),
            t.join("project/store/slug"),
            home.join(".iii/lib"),
            t.join("project/initdir"),
        ] {
            check(vms.admit_source(&source.display().to_string()).unwrap_err());
        }
        for (vms, out) in [
            (&vms, home.join(".iii/cache/slug")),
            (&vms, t.join("project/store/slug/new")),
            (&vms, home.join(".iii/lib/new")),
            (&vms, base.join("vm")),
            (&vms, t.join("project/initdir/out")),
            (&vms, t.join("project/later/fw.so")),
            (&fresh, t.join("fresh/.iii/cache/slug")),
        ] {
            check(vms.plan_output(&out.display().to_string()).unwrap_err());
        }
        for source in [t.join("project"), home.join(".iii/workers/pkg")] {
            assert_eq!(
                vms.admit_source(&source.display().to_string()).unwrap(),
                source
            );
        }
        let cached = vms.admit_source(&packages.join("pkg").display().to_string());
        let cached = cached.unwrap_err().to_string();
        assert!(
            cached.contains("Compose's state") && !cached.contains("adapter"),
            "{cached}"
        );
        for vms in [&vms, &fresh] {
            let out = t.join("project/out/image");
            assert_eq!(vms.plan_output(&out.display().to_string()).unwrap(), out);
        }
    }

    /// An `output_dir` is checked again once the claim creates it: a state
    /// folder missing at the plan (`~/.iii/lib` with an embedded firmware)
    /// that is the new folder under another name by then is S501, before a
    /// build writes there. Here `~/.iii/lib` appears as a link to it; a bind
    /// mount or another case on APFS is the same, matched by identity.
    #[test]
    fn an_output_dir_is_checked_again_once_made() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let t = t.path().canonicalize().unwrap();
        let home = t.join("home");
        std::fs::create_dir_all(home.join(".iii")).unwrap();
        std::fs::create_dir_all(t.join("project")).unwrap();
        // Explicit modes: a test that runs the passthrough's FUSE `init` in
        // this process leaves umask 0, and the state walk refuses o+w.
        for dir in [t.clone(), home.clone(), home.join(".iii")] {
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let vms = WorkerVms::new(
            home.join(".iii/sandbox/workers"),
            Some("t".into()),
            vec![t.join("project")],
        )
        .with_home(home.clone());
        let out = t.join("project/out/w").display().to_string();
        let planned = vms.plan_output(&out).unwrap();
        std::os::unix::fs::symlink(t.join("project/out"), home.join(".iii/lib")).unwrap();
        let err = vms
            .claim_build_dir("t", "k", &planned, "output_dir", Some(&out))
            .unwrap_err();
        assert_eq!(err.code().as_str(), "S501", "{err}");
        assert!(
            err.to_string().contains("is in this adapter's state"),
            "{err}"
        );
        // A folder outside the state is claimed.
        let other = t.join("project/other/w").display().to_string();
        let planned = vms.plan_output(&other).unwrap();
        let claimed = vms.claim_build_dir("t", "k", &planned, "output_dir", Some(&other));
        assert_eq!(claimed.unwrap(), planned);
    }

    /// A `~/.iii` the adapter cannot list refuses every mount, source and
    /// output folder: no error counts as a missing state. Root lists it
    /// anyway, so it skips there.
    #[test]
    fn an_unreadable_adapter_state_refuses_every_path() {
        use std::os::unix::fs::PermissionsExt;
        // SAFETY: no failure mode.
        if unsafe { libc::geteuid() } == 0 {
            eprintln!("[skip] root reads any folder");
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let t = t.path().canonicalize().unwrap();
        std::fs::create_dir_all(t.join("home/.iii")).unwrap();
        std::fs::create_dir_all(t.join("work")).unwrap();
        struct Restore(PathBuf);
        impl Drop for Restore {
            fn drop(&mut self) {
                let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o700));
            }
        }
        let state = t.join("home/.iii");
        std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o000)).unwrap();
        let restore = Restore(state);
        let vms = vms(&t, Some("t"), vec![t.clone()]).with_home(t.join("home"));
        let err = vms
            .admit_mounts_in("t", &[mount(&t.join("work"), "/data")], true)
            .unwrap_err();
        let work = t.join("work").display().to_string();
        let source = vms.admit_source(&work).unwrap_err();
        let output = vms.plan_output(&format!("{work}/out")).unwrap_err();
        drop(restore);
        assert_eq!(err.code().as_str(), "S001", "{err}");
        for err in [err, source, output] {
            assert!(
                err.to_string().contains("cannot read what it checks"),
                "{err}"
            );
        }
    }

    /// A folder holds a path also under another name of one of the path's
    /// ancestors (a bind mount; here a symlink, which is not made canonical).
    #[test]
    fn below_matches_an_ancestor_by_identity() {
        let t = tempfile::tempdir().unwrap();
        let t = t.path().canonicalize().unwrap();
        std::fs::create_dir_all(t.join("home/.iii")).unwrap();
        std::fs::create_dir_all(t.join("other")).unwrap();
        std::os::unix::fs::symlink(t.join("home"), t.join("alias")).unwrap();
        let state = t.join("home/.iii/cache");
        assert_eq!(
            below(&t.join("alias"), &state),
            Some(Path::new(".iii/cache"))
        );
        assert_eq!(
            below(&t.join("home"), &state),
            Some(Path::new(".iii/cache"))
        );
        assert_eq!(below(&t.join("other"), &state), None);
        // Named by its path in the mount, not `?`, when matched so.
        let rest = below(&t.join("alias"), &state);
        assert_eq!(named(&state, rest, None).as_deref(), Some(".iii/cache"));
    }

    /// A place is named `~/<path>` under the home, else by its path in the
    /// mount; with neither, not at all.
    #[test]
    fn a_place_is_named_without_its_host_path() {
        let (home, seen) = (Path::new("/h"), Path::new("/h/data/iii-state"));
        let rest = Some(Path::new("iii-state"));
        assert_eq!(
            named(seen, rest, Some(home)).as_deref(),
            Some("~/data/iii-state")
        );
        assert_eq!(named(seen, rest, None).as_deref(), Some("iii-state"));
        assert_eq!(
            named(seen, rest, Some(Path::new("/x"))).as_deref(),
            Some("iii-state")
        );
        assert_eq!(named(seen, None, Some(Path::new("/x"))), None);
    }

    /// The source check holds in `worker::prepare`, `worker::start` and
    /// `worker::build`, for every source kind and for the project token as for
    /// a scoped one; the package directory passes it.
    #[tokio::test]
    async fn prepare_start_and_build_refuse_a_source_in_compose_state() {
        let t = state_dir::private_tempdir();
        let t = t.path().canonicalize().unwrap();
        let (project, _) = compose_project(&t);
        let vms = vms(&t, Some("t"), vec![project.clone()]);
        let iii = IIIClient::new("ws://127.0.0.1:9");
        let in_state = |err: &SandboxError| {
            err.code().as_str() == "S501" && err.to_string().contains("Compose's state")
        };
        let binary = |dir: &Path| WorkerSource::Binary {
            package: "pkg".to_string(),
            host_path: dir.display().to_string(),
            executable: "bin/worker".to_string(),
        };
        let bundle = |dir: &Path| WorkerSource::Bundle {
            package: "pkg".to_string(),
            host_path: dir.display().to_string(),
        };
        let scoped = scoped_auth_token("t", "k");
        for (dir, refused) in [
            (project.join(".iii"), true),
            (project.join(".iii/compose/default"), true),
            (project.join(".iii/workers/pkg"), false),
        ] {
            for auth in ["t", scoped.as_str()] {
                for source in [local(&dir), bundle(&dir)] {
                    let err = vms
                        .prepare(WorkerPrepareRequest {
                            auth: auth.to_string(),
                            source,
                            state_key: Some("k".to_string()),
                        })
                        .await
                        .unwrap_err();
                    assert_eq!(in_state(&err), refused, "prepare {dir:?}: {err}");
                }
                for source in [local(&dir), bundle(&dir), binary(&dir)] {
                    let req = WorkerStartRequest {
                        build: Some(build_ref(&t.join("out"), "b")),
                        ..start_req(auth, "k", source)
                    };
                    let err = vms.start(req).await.unwrap_err();
                    assert_eq!(in_state(&err), refused, "start {dir:?}: {err}");
                }
                if !crate::cli::overlay::overlay_active() {
                    continue;
                }
                let err = vms
                    .build(
                        &iii,
                        WorkerBuildRequest {
                            auth: auth.to_string(),
                            state_key: "k".to_string(),
                            worker_name: "w".to_string(),
                            source: binary(&dir),
                            output_dir: t.join("missing/out").display().to_string(),
                            env: Default::default(),
                            logs: StreamChannelRef {
                                channel_id: "c".to_string(),
                                access_key: "k".to_string(),
                                direction: ChannelDirection::Write,
                            },
                            base_image: Some("docker.io/iiidev/python:latest".to_string()),
                            mounts: Vec::new(),
                        },
                    )
                    .await
                    .unwrap_err();
                assert_eq!(in_state(&err), refused, "build {dir:?}: {err}");
            }
        }
    }

    /// A scoped token never takes a directory another VM of the project
    /// recorded: S505, naming the record (no host path) and the way out. The project token is
    /// never checked and records nothing.
    #[test]
    fn a_scoped_token_never_takes_a_dir_another_vm_recorded() {
        use std::os::unix::fs::PermissionsExt;
        let t = state_dir::private_tempdir();
        let t = t.path();
        let [dir_a, dir_b, dir_c] = build_dirs(t, ["a", "b", "c"]);
        let [a, b, c, d, f] = ["a", "b", "c", "d", "f"].map(|key| scoped_auth_token("t", key));
        let first = vms(t, Some("t"), vec![t.into()]);

        claim(&first, &a, "a", &dir_a).unwrap();
        claim(&first, &b, "b", &dir_b).unwrap();
        claim(&first, &a, "a", &dir_a).unwrap();
        let err = claim(&first, &a, "a", &dir_b).unwrap_err();
        assert_eq!(err.code().as_str(), "S505", "{err}");
        let message = err.to_string();
        for part in [
            vm_id("b"),
            format!("`~/.iii/sandbox/workers/{}/{BUILD_DIR_RECORD}`", vm_id("b")),
            "destroy VM".to_string(),
            "delete that record".to_string(),
        ] {
            assert!(message.contains(&part), "{part}: {message}");
        }
        // Review L7: no host path.
        assert!(!message.contains(&t.display().to_string()), "{message}");
        // C, which has recorded nothing, cannot take B's either.
        assert_eq!(code(claim(&first, &c, "c", &dir_b)), "S505");
        // The project token goes anywhere and records nothing.
        claim(&first, "t", "a", &dir_b).unwrap();
        claim(&first, "t", "c", &dir_c).unwrap();
        assert!(!record_of(t, "c").exists());

        // The records outlive the adapter process, private.
        let again = vms(t, Some("t"), vec![t.into()]);
        assert_eq!(code(claim(&again, &a, "a", &dir_b)), "S505");
        let mode = std::fs::metadata(record_of(t, "a"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);

        // A destroyed VM's directory is free again.
        assert!(again.destroy(destroy_req("t", "b")).unwrap().destroyed);
        claim(&again, &d, "d", &dir_b).unwrap();

        // A record the project token did not sign counts for nothing: under a
        // new token nobody holds a directory, and a forged record holds none.
        let rotated = vms(t, Some("u"), vec![t.into()]);
        claim(&rotated, &scoped_auth_token("u", "c"), "c", &dir_a).unwrap();
        record_build_dir(&t.join("workers"), &vm_id("e"), "e", &dir_c, "not-t");
        claim(&again, &f, "f", &dir_c).unwrap();
    }

    /// Another directory moves the VM there and frees the one it leaves, even
    /// when that one stays on disk (Compose moved the container's build
    /// directory and kept the old one).
    #[test]
    fn a_vm_moves_to_another_dir_and_releases_the_old_one() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let [old, new] = build_dirs(t, ["old", "new"]);
        let (a, b) = (scoped_auth_token("t", "a"), scoped_auth_token("t", "b"));
        let vms = vms(t, Some("t"), vec![t.into()]);
        claim(&vms, &a, "a", &old).unwrap();
        claim(&vms, &a, "a", &new).unwrap();
        assert!(old.is_dir());
        assert_eq!(
            read_build_dir(&t.join("workers"), &vm_id("a"), "t"),
            Some(new.clone())
        );
        claim(&vms, &b, "b", &old).unwrap();
        assert_eq!(code(claim(&vms, &a, "a", &old)), "S505");
        claim(&vms, &a, "a", &new).unwrap();
    }

    /// A second spelling of one directory, same device and inode, is still the
    /// VM's that recorded it; the VM itself is recorded again under its own.
    #[cfg(target_os = "linux")]
    #[test]
    fn another_spelling_of_a_recorded_dir_is_still_that_vms() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let [dir_b] = build_dirs(t, ["b"]);
        let alias = PathBuf::from(format!("/proc/self/root{}", dir_b.display()));
        assert_ne!(alias, dir_b);
        let base = t.join("workers");
        record_build_dir(&base, &vm_id("b"), "b", &alias, "t");
        let vms = vms(t, Some("t"), vec![t.into()]);
        let a = scoped_auth_token("t", "a");
        assert_eq!(code(claim(&vms, &a, "a", &dir_b)), "S505");
        let b = scoped_auth_token("t", "b");
        claim(&vms, &b, "b", &dir_b).unwrap();
        assert_eq!(read_build_dir(&base, &vm_id("b"), "t"), Some(dir_b.clone()));
        assert_eq!(code(claim(&vms, &a, "a", &alias)), "S505");
    }

    /// A record that names a directory not created yet, under another spelling
    /// (a bind mount): the build that creates it under its own spelling is
    /// still S505, checked once it exists, and records nothing.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_created_output_dir_is_checked_again_once_it_exists() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let [build] = build_dirs(t, [""]);
        let new = build.join("new");
        let alias = PathBuf::from(format!("/proc/self/root{}", new.display()));
        let vms = vms(t, Some("t"), vec![t.into()]);
        let a = scoped_auth_token("t", "a");
        claim(&vms, &a, "a", &alias).unwrap();
        assert!(!new.exists());
        let b = scoped_auth_token("t", "b");
        let refused = vms.claim_build_dir(&b, "b", &new, "output_dir", Some("new"));
        // Review L7: no host path in the text.
        let text = refused.as_ref().unwrap_err().to_string();
        assert!(!text.contains(&t.display().to_string()), "{text}");
        assert!(text.contains("~/.iii/sandbox/workers/"), "{text}");
        assert_eq!(code(refused), "S505");
        let base = t.join("workers");
        assert_eq!(read_build_dir(&base, &vm_id("b"), "t"), None);
        assert_eq!(read_build_dir(&base, &vm_id("a"), "t"), Some(alias));
        // Its own VM creates it and keeps its record.
        std::fs::remove_dir(&new).unwrap();
        let got = vms.claim_build_dir(&a, "a", &new, "output_dir", Some("new"));
        assert_eq!(got.unwrap(), new);
        assert_eq!(read_build_dir(&base, &vm_id("a"), "t"), Some(new));
    }

    /// A record counts only in its own VM's dir, and only as a regular file: a
    /// valid record copied into another VM's dir, or a `build-dir` that is a
    /// symlink to one, holds nothing. A claim of that VM refuses the link
    /// (Rev 3.6h, review M2) and leaves its target as it was.
    #[test]
    fn a_transplanted_or_linked_record_counts_for_nothing() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let [dir_a, dir_b, dir_c, dir_x] = build_dirs(t, ["a", "b", "c", "x"]);
        let [a, b, c, d] = ["a", "b", "c", "d"].map(|key| scoped_auth_token("t", key));
        let vms = vms(t, Some("t"), vec![t.into()]);
        let base = t.join("workers");

        claim(&vms, &b, "b", &dir_b).unwrap();
        std::fs::create_dir_all(base.join(vm_id("a"))).unwrap();
        std::fs::copy(record_of(t, "b"), record_of(t, "a")).unwrap();
        assert_eq!(read_build_dir(&base, &vm_id("a"), "t"), None);
        // Read as VM a's, the copy would refuse B its own directory.
        claim(&vms, &b, "b", &dir_b).unwrap();
        assert_eq!(code(claim(&vms, &a, "a", &dir_b)), "S505");
        claim(&vms, &a, "a", &dir_a).unwrap();

        // C's record, valid, moved out and linked back.
        record_build_dir(&base, &vm_id("c"), "c", &dir_c, "t");
        let target = t.join("elsewhere-record");
        std::fs::rename(record_of(t, "c"), &target).unwrap();
        std::os::unix::fs::symlink(&target, record_of(t, "c")).unwrap();
        let kept = std::fs::read(&target).unwrap();
        assert_eq!(read_build_dir(&base, &vm_id("c"), "t"), None);
        claim(&vms, &d, "d", &dir_c).unwrap();
        assert_eq!(code(claim(&vms, &c, "c", &dir_x)), "S300");
        assert_eq!(std::fs::read(&target).unwrap(), kept);
        std::fs::remove_file(record_of(t, "c")).unwrap();
        claim(&vms, &c, "c", &dir_x).unwrap();
        let record = std::fs::symlink_metadata(record_of(t, "c")).unwrap();
        assert!(record.is_file(), "{record:?}");
        assert_eq!(std::fs::read(&target).unwrap(), kept);
        assert_eq!(read_build_dir(&base, &vm_id("c"), "t"), Some(dir_x));
    }

    /// Review L3: the records are read by descriptor. A `<vm_id>` that is a
    /// link to a folder with a valid record holds nothing, and fails a read
    /// that needs evidence; a real folder's record counts.
    #[test]
    fn a_linked_vm_folder_holds_no_recorded_build_dir() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let [dir_e] = build_dirs(t, ["e"]);
        let base = t.join("workers");
        record_build_dir(&base, &vm_id("e"), "e", &dir_e, "t");
        let own = vec![(vm_id("e"), dir_e.clone())];
        let state = File::open(&base).unwrap();
        assert_eq!(recorded_build_dirs(&state, "t").unwrap(), own);
        let reserved = vec![(vm_id("e"), dir_e.clone(), true)];
        assert_eq!(reserved_build_dirs(&state, "t").unwrap(), reserved);
        let aside = t.join("aside");
        std::fs::rename(base.join(vm_id("e")), &aside).unwrap();
        std::os::unix::fs::symlink(&aside, base.join(vm_id("e"))).unwrap();
        assert!(recorded_build_dirs(&state, "t").unwrap().is_empty());
        assert!(reserved_build_dirs(&state, "t").is_err());
        assert_eq!(read_build_dir(&base, &vm_id("e"), "t"), None);
    }

    /// Review M2: a `<vm_id>` that is a link refuses a scoped claim before the
    /// claim makes the output folder, and its target stays as it was.
    #[test]
    fn a_linked_vm_folder_refuses_a_scoped_claim_before_any_write() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let vms = vms(t, Some("t"), vec![t.into()]);
        let target = t.join("target");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("keep"), "kept").unwrap();
        let base = state_dir::ensure(&vms.state_root, &vms.base).unwrap();
        drop(base);
        std::os::unix::fs::symlink(&target, t.join("workers").join(vm_id("k"))).unwrap();
        let out = t.join("out");
        let scoped = scoped_auth_token("t", "k");
        let got = vms.claim_build_dir(&scoped, "k", &out, "output_dir", Some("out"));
        assert_eq!(code(got), "S300");
        assert!(!out.exists(), "the claim made the output folder");
        let names: Vec<_> = std::fs::read_dir(&target)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["keep"]);
        assert_eq!(std::fs::read(target.join("keep")).unwrap(), b"kept");
    }

    /// Review L2: a VM's recorded state key counts only when it is the key of
    /// that VM, read by descriptor: a key copied from another VM, a link and
    /// an oversized file authorize nothing.
    #[test]
    fn only_a_vms_own_recorded_key_authorizes_it() {
        let t = state_dir::private_tempdir();
        let vms = vms(t.path(), Some("t"), vec![]);
        let a = vm_id("a");
        let dir = vms.base.join(&a);
        state_dir::private_dirs(&dir).unwrap();
        let scoped_b = scoped_auth_token("t", "b");
        let scoped_a = scoped_auth_token("t", "a");
        std::fs::write(dir.join(STATE_KEY_FILE), "a").unwrap();
        vms.authorize_vm(&scoped_a, &a).unwrap();
        // VM b's key in VM a's folder.
        std::fs::write(dir.join(STATE_KEY_FILE), "b").unwrap();
        assert!(matches!(
            vms.authorize_vm(&scoped_b, &a),
            Err(SandboxError::Unauthorized)
        ));
        let outside = t.path().join("key");
        std::fs::write(&outside, "a").unwrap();
        std::fs::remove_file(dir.join(STATE_KEY_FILE)).unwrap();
        std::os::unix::fs::symlink(&outside, dir.join(STATE_KEY_FILE)).unwrap();
        assert!(matches!(
            vms.authorize_vm(&scoped_a, &a),
            Err(SandboxError::Unauthorized)
        ));
        std::fs::remove_file(dir.join(STATE_KEY_FILE)).unwrap();
        std::fs::write(dir.join(STATE_KEY_FILE), vec![b'a'; 64 * 1024 + 1]).unwrap();
        assert!(stored_state_key(&File::open(&vms.base).unwrap(), &a).is_none());
    }

    /// A scoped `worker::destroy` deletes its own VM's record only: another
    /// VM's directory stays out of reach.
    #[test]
    fn a_scoped_destroy_frees_only_its_own_dir() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let [dir_a, dir_b] = build_dirs(t, ["a", "b"]);
        let (a, b) = (scoped_auth_token("t", "a"), scoped_auth_token("t", "b"));
        let vms = vms(t, Some("t"), vec![t.into()]);
        claim(&vms, &a, "a", &dir_a).unwrap();
        claim(&vms, &b, "b", &dir_b).unwrap();
        assert!(vms.destroy(destroy_req(&a, "a")).unwrap().destroyed);
        assert!(!record_of(t, "a").exists());
        assert_eq!(code(claim(&vms, &a, "a", &dir_b)), "S505");
        claim(&vms, &a, "a", &dir_a).unwrap();
        // Nothing of the claims, lock included, outlives the last VM.
        for key in ["a", "b"] {
            assert!(vms.destroy(destroy_req("t", key)).unwrap().destroyed);
        }
        assert_eq!(std::fs::read_dir(t.join("workers")).unwrap().count(), 0);
    }

    /// Two VMs claim one directory at once, through two adapters on one base
    /// (two processes' worth: separate mutexes, one flock): one gets it, the
    /// other S505, every time.
    #[test]
    fn two_claims_of_one_dir_at_once_give_it_to_one_vm() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let first = vms(t, Some("t"), vec![t.into()]);
        let second = vms(t, Some("t"), vec![t.into()]);
        for round in 0..25 {
            let [dir] = build_dirs(t, [&format!("race-{round}")]);
            let keys = [format!("x{round}"), format!("y{round}")];
            let barrier = std::sync::Barrier::new(2);
            let results: Vec<_> = std::thread::scope(|scope| {
                let racers: Vec<_> = [&first, &second]
                    .into_iter()
                    .zip(&keys)
                    .map(|(vms, key)| {
                        let (barrier, dir) = (&barrier, &dir);
                        scope.spawn(move || {
                            let token = scoped_auth_token("t", key);
                            barrier.wait();
                            claim(vms, &token, key, dir)
                        })
                    })
                    .collect();
                racers.into_iter().map(|r| r.join().unwrap()).collect()
            });
            let won = results.iter().filter(|r| r.is_ok()).count();
            assert_eq!(won, 1, "round {round}: {results:?}");
            for lost in results.iter().filter_map(|r| r.as_ref().err()) {
                assert_eq!(lost.code().as_str(), "S505", "round {round}: {lost}");
            }
        }
    }

    /// `worker::start` takes `build_dir` through the same claim, before it
    /// reads image.id: another VM's image is S505, whatever the id, and so is
    /// any other path to it (a symlink, `..`).
    #[test]
    fn a_scoped_start_boots_no_other_vms_build_dir() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let vms = vms(t, Some("t"), vec![t.into()]);
        let [dir_a, dir_b] = build_dirs(t, ["a", "b"]);
        let id = format!("sha256:{}", "a".repeat(64));
        std::fs::write(dir_b.join(IMAGE_FILE), "image").unwrap();
        std::fs::write(dir_b.join(IMAGE_ID_FILE), format!("{id}\n")).unwrap();
        let link = t.join("link-to-b");
        std::os::unix::fs::symlink(&dir_b, &link).unwrap();
        let dotdot = PathBuf::from(format!("{}/../b", dir_a.display()));
        let (a, b) = (scoped_auth_token("t", "a"), scoped_auth_token("t", "b"));

        vms.admit_build(&b, "b", &build_ref(&dir_b, &id)).unwrap();
        for path in [&dir_b, &link, &dotdot] {
            assert_eq!(
                code(vms.admit_build(&a, "a", &build_ref(path, &id))),
                "S505"
            );
        }
        assert_eq!(
            code(vms.admit_build(&a, "a", &build_ref(&dir_b, "sha256:00"))),
            "S505"
        );
        // S508, not S505: its own directory got past the claim.
        assert_eq!(
            code(vms.admit_build(&a, "a", &build_ref(&dir_a, &id))),
            "S508"
        );
        // The project token boots any directory under the roots, as before.
        vms.admit_build("t", "a", &build_ref(&dir_b, &id)).unwrap();
    }

    /// `worker::build` claims `output_dir` under its key's hold, before it
    /// creates it or reads the source: a refused token creates nothing, by any
    /// path to the other VM's directory, even one that is gone from disk.
    #[tokio::test]
    async fn a_scoped_build_writes_no_other_vms_build_dir() {
        if !crate::cli::overlay::overlay_active() {
            eprintln!("[skip] a build needs the overlay rootfs (an embedded iii-init)");
            return;
        }
        let t = state_dir::private_tempdir();
        let t = t.path();
        let empty = t.join("empty");
        std::fs::create_dir(&empty).unwrap();
        let vms = vms(t, Some("t"), vec![t.into()]);
        let iii = IIIClient::new("ws://127.0.0.1:9");
        let build = |auth: &str, state_key: &str, out: &Path| {
            vms.build(
                &iii,
                WorkerBuildRequest {
                    auth: auth.to_string(),
                    state_key: state_key.to_string(),
                    worker_name: "w".to_string(),
                    source: local(&empty),
                    output_dir: out.display().to_string(),
                    env: Default::default(),
                    logs: StreamChannelRef {
                        channel_id: "c".to_string(),
                        access_key: "k".to_string(),
                        direction: ChannelDirection::Write,
                    },
                    base_image: None,
                    mounts: Vec::new(),
                },
            )
        };
        let (out_a, out_b) = (t.join("project/a"), t.join("project/b"));
        let link = t.join("project/link-to-b");
        let (a, b) = (scoped_auth_token("t", "a"), scoped_auth_token("t", "b"));
        // S501, not S505: past the claim, to the empty source.
        assert_eq!(code(build(&b, "b", &out_b).await), "S501");
        std::os::unix::fs::symlink(&out_b, &link).unwrap();
        assert_eq!(code(build(&a, "a", &out_b).await), "S505");
        assert_eq!(code(build(&a, "a", &link).await), "S505");
        // `..` is refused before any claim.
        let dotdot = PathBuf::from(format!("{}/../b", out_a.display()));
        assert_eq!(code(build(&a, "a", &dotdot).await), "S501");
        assert!(!out_a.exists());
        assert_eq!(std::fs::read_dir(&out_b).unwrap().count(), 0);
        // B's directory, deleted, is still B's: A gets S505 and creates nothing.
        std::fs::remove_dir(&out_b).unwrap();
        assert_eq!(code(build(&a, "a", &out_b).await), "S505");
        assert!(!out_b.exists());
        assert_eq!(code(build(&a, "a", &out_a).await), "S501");
        assert!(out_a.is_dir());
        // Under a file it cannot be created: refused at the plan, A keeps its record.
        std::fs::write(t.join("project/file"), "").unwrap();
        assert_eq!(
            code(build(&a, "a", &t.join("project/file/w")).await),
            "S501"
        );
        let own = read_build_dir(&t.join("workers"), &vm_id("a"), "t");
        assert_eq!(own, Some(out_a.canonicalize().unwrap()));
        assert_eq!(code(build("t", "a", &out_b).await), "S501");
    }

    /// A VM dir as a VM that booted builds leaves it, the earlier adapter's
    /// disks kept beside it, and its runtime state.
    fn vm_with_data(t: &Path, vms: &WorkerVms, key: &str) -> PathBuf {
        let vm = t.join("workers").join(vm_id(key));
        // The adapter's folders as it makes them, under any umask.
        state_dir::private_dirs(&vm).unwrap();
        std::fs::create_dir_all(vm.join("root/opt/iii")).unwrap();
        std::fs::create_dir_all(vm.join("root.pre-build/bin")).unwrap();
        std::fs::create_dir_all(vm.join("build-1-2/root")).unwrap();
        for (name, body) in [
            ("upper.ext4", "data"),
            ("upper.ext4.pre-build", "0.26 disk"),
            ("upper.ext4.pre-build.1", "older 0.26 disk"),
            ("build-mode", "1\n"),
            ("console.log", "log"),
            ("console.log.1", "old log"),
            ("state.json", r#"{"instance":3}"#),
            ("state_key", key),
            ("root/opt/iii/run.sh", "script"),
        ] {
            std::fs::write(vm.join(name), body).unwrap();
        }
        let dir = t.join("project/build").join(key);
        std::fs::create_dir_all(&dir).unwrap();
        claim(
            vms,
            &scoped_auth_token("t", key),
            key,
            &dir.canonicalize().unwrap(),
        )
        .unwrap();
        vm
    }

    fn names_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// Without `prune`, destroy removes the runtime state and the build-dir
    /// record, and keeps the data: the data disk, the earlier adapter's disks
    /// and the seal. The next start of the key boots over the same disk, and
    /// the build directory is free.
    #[test]
    fn a_destroy_without_prune_keeps_the_data_for_the_next_start() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let vms = vms(t, Some("t"), vec![t.into()]);
        let vm = vm_with_data(t, &vms, "k");
        let outside = t.join("outside");
        std::fs::write(&outside, "keep me").unwrap();
        std::os::unix::fs::symlink(&outside, vm.join("planted")).unwrap();

        let reply = vms.destroy(keep_req("t", "k")).unwrap();
        assert!(reply.destroyed);
        assert_eq!(
            reply.kept,
            [
                "root.pre-build",
                "upper.ext4",
                "upper.ext4.pre-build",
                "upper.ext4.pre-build.1"
            ]
            .map(|name| vm.join(name).display().to_string())
        );
        assert_eq!(
            names_in(&vm),
            [
                "build-mode",
                "root.pre-build",
                "upper.ext4",
                "upper.ext4.pre-build",
                "upper.ext4.pre-build.1"
            ]
        );
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), "keep me");
        assert!(vm.join("root.pre-build/bin").is_dir());

        // The next start: the seal stands, nothing moves, the same disk.
        let (upper, notes) = adopt(&vm).unwrap();
        assert_eq!(upper, vm.join("upper.ext4"));
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(std::fs::read_to_string(&upper).unwrap(), "data");
        // The build directory is free.
        let dir = t.join("project/build/k").canonicalize().unwrap();
        claim(&vms, &scoped_auth_token("t", "other"), "other", &dir).unwrap();
        // A second destroy finds data only: it keeps it, removes nothing, and
        // says what it kept.
        let reply = vms.destroy(keep_req("t", "k")).unwrap();
        assert!(!reply.destroyed);
        assert_eq!(reply.kept.len(), 4, "{:?}", reply.kept);
        assert!(vm.join("upper.ext4").is_file());
    }

    /// Review H1: a start makes a `root` that the next start keeps, under
    /// umask 002 and 000: the trampoline `root_proven` makes, and a legacy
    /// clone (`clone_root`, as the start makes it) of a base rootfs whose
    /// top folder the umask left 0775 or 0777.
    #[test]
    fn a_started_root_is_kept_by_the_next_start_under_any_umask() {
        // The umask is the whole process's: no other test may run meanwhile.
        if !crate::cli::test_support::alone(&format!(
            "{}::a_started_root_is_kept_by_the_next_start_under_any_umask",
            module_path!()
        )) {
            return;
        }
        use std::os::unix::fs::PermissionsExt;
        struct Umask(libc::mode_t);
        impl Drop for Umask {
            fn drop(&mut self) {
                unsafe { libc::umask(self.0) };
            }
        }
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o7777;
        // `mode_t` is a u16 on macOS.
        for mask in [0o002_u32, 0o000] {
            let _prior = Umask(unsafe { libc::umask(mask as libc::mode_t) });
            let t = state_dir::private_tempdir();
            let vms = vms(t.path(), Some("t"), vec![]);
            let base_rootfs = t.path().join("base");
            std::fs::create_dir_all(base_rootfs.join("bin")).unwrap();
            std::fs::write(base_rootfs.join("bin/sh"), "sh").unwrap();
            assert_eq!(mode(&base_rootfs), 0o777 & !mask);
            let id = vm_id("k");
            let start = || {
                let base = state_dir::ensure(&vms.state_root, &vms.base).unwrap();
                let vm = state_dir::vm_dir_proven(&base, &vms.base, &id).unwrap();
                state_dir::root_proven(&vm, &vms.base, &id, true).unwrap()
            };
            assert_eq!(start(), None);
            let root = vms.base.join(&id).join("root");
            assert_eq!(mode(&root), 0o755, "umask {mask:o}");
            assert_eq!(start(), None, "umask {mask:o}");
            // The legacy start removes the empty `root` and clones over it.
            std::fs::remove_dir_all(&root).unwrap();
            crate::cli::rootfs::clone_root(&base_rootfs, &root).unwrap();
            assert_eq!(mode(&root), 0o755, "umask {mask:o}");
            assert_eq!(start(), None, "umask {mask:o}");
            assert!(root.join("bin/sh").is_file());
        }
    }

    /// Review H1: a replaced root is the VM's data: a destroy without `prune`
    /// keeps every `root.replaced[.<n>]`, one with `prune` removes them.
    #[test]
    fn a_destroy_keeps_a_replaced_root_unless_pruned() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let vms = vms(t, Some("t"), vec![t.into()]);
        let vm = vms.base.join(vm_id("k"));
        state_dir::private_dirs(&vm).unwrap();
        for d in ["root.replaced/bin", "root.replaced.1/usr", "root"] {
            std::fs::create_dir_all(vm.join(d)).unwrap();
        }
        let reply = vms.destroy(keep_req("t", "k")).unwrap();
        assert!(reply.destroyed);
        assert_eq!(
            reply.kept,
            ["root.replaced", "root.replaced.1"].map(|n| vm.join(n).display().to_string())
        );
        assert!(vm.join("root.replaced/bin").is_dir() && vm.join("root.replaced.1/usr").is_dir());
        assert!(vms.destroy(destroy_req("t", "k")).unwrap().destroyed);
        assert!(!vm.exists());
    }

    /// With `prune`, destroy leaves nothing, the data and the record included.
    #[test]
    fn a_destroy_with_prune_leaves_nothing() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let vms = vms(t, Some("t"), vec![t.into()]);
        let vm = vm_with_data(t, &vms, "k");
        let reply = vms.destroy(destroy_req("t", "k")).unwrap();
        assert!(reply.destroyed && reply.kept.is_empty(), "{reply:?}");
        assert!(!vm.exists());
        assert_eq!(std::fs::read_dir(t.join("workers")).unwrap().count(), 0);
        assert!(!vms.destroy(destroy_req("t", "k")).unwrap().destroyed);
        assert!(!vms.destroy(keep_req("t", "k")).unwrap().destroyed);
    }

    /// A VM with no data goes whole without `prune` too, seal included; a VM an
    /// earlier adapter ran keeps its disk as a pre-build copy, as its first
    /// build start would have.
    #[tokio::test]
    async fn a_destroy_without_prune_keeps_only_what_holds_data() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let vms = vms(t, Some("t"), vec![t.into()]);
        let id = vms
            .launch("empty", sh("exit 0"), Vec::new(), None, false)
            .unwrap()
            .vm_id;
        wait_ended(&vms, &id, 1).await;
        assert!(vms.destroy(keep_req("t", "empty")).unwrap().destroyed);
        assert!(!t.join("workers").join(&id).exists());
        // The same key boots on, as after a destroy with prune.
        let again = vms
            .launch("empty", sh("exit 0"), Vec::new(), None, false)
            .unwrap();
        assert_eq!(again.instance, 2);
        wait_ended(&vms, &again.vm_id, 2).await;

        // A 0.26 overlay VM: its disk is `root/upper.ext4`, no seal yet.
        let old = t.join("workers").join(vm_id("old"));
        std::fs::create_dir_all(old.join("root")).unwrap();
        std::fs::write(old.join("root/upper.ext4"), "0.26 data").unwrap();
        std::fs::write(old.join("console.log"), "log").unwrap();
        assert!(vms.destroy(keep_req("t", "old")).unwrap().destroyed);
        assert_eq!(names_in(&old), ["build-mode", "upper.ext4.pre-build"]);
        assert_eq!(
            std::fs::read_to_string(old.join("upper.ext4.pre-build")).unwrap(),
            "0.26 data"
        );
        // A legacy rootfs clone: `root/` is the data.
        let legacy = t.join("workers").join(vm_id("legacy"));
        std::fs::create_dir_all(legacy.join("root/bin")).unwrap();
        std::fs::write(legacy.join("root/bin/x"), "x").unwrap();
        // Nothing but data there: the clone moves aside, and no runtime state goes.
        assert!(!vms.destroy(keep_req("t", "legacy")).unwrap().destroyed);
        assert_eq!(names_in(&legacy), ["build-mode", "root.pre-build"]);
        assert!(legacy.join("root.pre-build/bin/x").is_file());
    }

    /// A binary package: `bin/worker`, executable, and optionally a manifest.
    fn binary_package(dir: &Path) -> WorkerSource {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        let exe = dir.join("bin/worker");
        std::fs::write(&exe, "#!/bin/sh\necho hi\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        WorkerSource::Binary {
            package: "pkg".to_string(),
            host_path: dir.display().to_string(),
            executable: "bin/worker".to_string(),
        }
    }

    /// The executable must be a relative path of plain components naming an
    /// executable regular file inside the package, through no symlink; a
    /// manifest is optional, and one the package ships passes the bundle gates.
    #[test]
    fn a_binary_package_runs_its_executable_and_nothing_else() {
        use std::os::unix::fs::PermissionsExt;
        let t = state_dir::private_tempdir();
        let pkg = t.path().join("pkg");
        binary_package(&pkg);
        let project = validate_binary(&pkg, "pkg", "bin/worker").unwrap();
        assert_eq!(project.run_cmd, "exec '/workspace/bin/worker'");
        assert_eq!(
            (project.setup_cmd.as_str(), project.install_cmd.as_str()),
            ("", "")
        );
        assert!(project.env.is_empty() && project.base_image.is_none());
        let run = crate::cli::local_worker::build_image_run_script(&project, true);
        let last = run.lines().last().unwrap();
        assert!(
            last.starts_with("exec /bin/sh -c ") && last.contains("/workspace/bin/worker"),
            "{run}"
        );
        assert!(run.contains("code from the build image"), "{run}");
        let build =
            crate::cli::local_worker::build_image_script(&project, true, Some("bin/worker"), "");
        assert!(build.contains("--exclude=.iii"), "{build}");
        assert!(
            build.contains("[ ! -x '/workspace/bin/worker' ]"),
            "{build}"
        );

        std::fs::write(pkg.join("data"), "").unwrap();
        std::fs::set_permissions(pkg.join("data"), std::fs::Permissions::from_mode(0o644)).unwrap();
        std::os::unix::fs::symlink("bin/worker", pkg.join("link")).unwrap();
        // Only the root's `init.krun` is the guest init's.
        for init in ["init.krun", "bin/init.krun"] {
            std::fs::copy(pkg.join("bin/worker"), pkg.join(init)).unwrap();
        }
        validate_binary(&pkg, "pkg", "bin/init.krun").unwrap();
        let outside = t.path().join("outside");
        std::fs::write(&outside, "").unwrap();
        std::fs::set_permissions(&outside, std::fs::Permissions::from_mode(0o755)).unwrap();
        for (refused, why) in [
            ("", "relative path"),
            ("/bin/sh", "relative path"),
            ("../outside", "relative path"),
            ("./bin/worker", "relative path"),
            ("bin/./worker", "relative path"),
            ("bin//worker", "relative path"),
            ("bin/worker/", "relative path"),
            ("init.krun", "guest init"),
            ("bin/missing", "cannot be read"),
            ("bin", "not a regular file"),
            ("data", "not executable"),
            ("link", "symlink"),
        ] {
            let err = validate_binary(&pkg, "pkg", refused)
                .err()
                .expect("refused");
            assert!(err.contains(why), "{refused:?}: {err}");
        }

        // A manifest: its install and env, under the bundle gates.
        std::fs::write(
            pkg.join("iii.worker.yaml"),
            "name: pkg\nscripts:\n  install: \"echo installed\"\nenv:\n  MODE: vm\n",
        )
        .unwrap();
        let project = validate_binary(&pkg, "pkg", "bin/worker").unwrap();
        assert_eq!(project.install_cmd, "echo installed");
        assert_eq!(project.env.get("MODE").map(String::as_str), Some("vm"));
        let err = validate_binary(&pkg, "other", "bin/worker")
            .err()
            .expect("refused");
        assert!(err.contains("manifest"), "{err}");
        std::fs::write(
            pkg.join("iii.worker.yaml"),
            "name: pkg\nscripts:\n  setup: \"x\"\n",
        )
        .unwrap();
        assert!(validate_binary(&pkg, "pkg", "bin/worker").is_err());
        // A base image it names passes the bundle gate, though the build's request names it.
        for (image, ok) in [("oven/bun:1", true), ("\"not an image\"", false)] {
            std::fs::write(
                pkg.join("iii.worker.yaml"),
                format!("name: pkg\nruntime:\n  base_image: {image}\n"),
            )
            .unwrap();
            let got = validate_binary(&pkg, "pkg", "bin/worker");
            assert_eq!(got.is_ok(), ok, "{image}: {:?}", got.err());
        }
    }

    /// A build's base image: trimmed, a plausible reference, and required for a
    /// binary package; S001 otherwise.
    #[test]
    fn a_builds_base_image_is_checked_and_required_for_a_binary() {
        assert_eq!(build_base_image(None, false).unwrap(), None);
        assert_eq!(
            build_base_image(Some(" docker.io/iiidev/python:latest "), true).unwrap(),
            Some("docker.io/iiidev/python:latest")
        );
        assert_eq!(code(build_base_image(None, true)), "S001");
        assert_eq!(code(build_base_image(Some(""), false)), "S001");
        assert_eq!(
            code(build_base_image(Some("no spaces allowed"), false)),
            "S001"
        );
    }

    /// A binary package runs only from a build: prepare, and a start without
    /// `build`, are S501 before anything is read.
    #[tokio::test]
    async fn a_binary_package_is_neither_prepared_nor_started_without_a_build() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let vms = vms(t, Some("t"), vec![t.into()]);
        let source = binary_package(&t.join("pkg"));
        let err = vms
            .prepare(WorkerPrepareRequest {
                auth: "t".to_string(),
                source: source.clone(),
                state_key: None,
            })
            .await
            .unwrap_err();
        assert_eq!(err.code().as_str(), "S501", "{err}");
        assert!(err.to_string().contains("boots only a build"), "{err}");
        let err = vms.start(start_req("t", "k", source)).await.unwrap_err();
        assert_eq!(err.code().as_str(), "S501", "{err}");
        assert!(err.to_string().contains("boots only a build"), "{err}");
    }

    /// `worker::build` of a binary package without a base image is S001 before
    /// anything is created; with one, the build goes on to the package checks.
    #[tokio::test]
    async fn a_binary_build_needs_a_base_image() {
        if !crate::cli::overlay::overlay_active() {
            eprintln!("[skip] a build needs the overlay rootfs (an embedded iii-init)");
            return;
        }
        let t = state_dir::private_tempdir();
        let t = t.path();
        let vms = vms(t, Some("t"), vec![t.into()]);
        let iii = IIIClient::new("ws://127.0.0.1:9");
        let pkg = t.join("pkg");
        binary_package(&pkg);
        let build = |executable: &str, base_image: Option<&str>| {
            vms.build(
                &iii,
                WorkerBuildRequest {
                    auth: "t".to_string(),
                    state_key: "k".to_string(),
                    worker_name: "w".to_string(),
                    source: WorkerSource::Binary {
                        package: "pkg".to_string(),
                        host_path: pkg.display().to_string(),
                        executable: executable.to_string(),
                    },
                    output_dir: t.join("out").display().to_string(),
                    env: Default::default(),
                    logs: StreamChannelRef {
                        channel_id: "c".to_string(),
                        access_key: "k".to_string(),
                        direction: ChannelDirection::Write,
                    },
                    base_image: base_image.map(str::to_string),
                    mounts: Vec::new(),
                },
            )
        };
        let err = build("bin/worker", None).await.unwrap_err();
        assert_eq!(err.code().as_str(), "S001", "{err}");
        assert!(err.to_string().contains("needs base_image"), "{err}");
        assert!(!t.join("out").exists());
        let err = build("bin/missing", Some("docker.io/iiidev/python:latest"))
            .await
            .unwrap_err();
        assert_eq!(err.code().as_str(), "S501", "{err}");
        assert!(err.to_string().contains("bin/missing"), "{err}");
    }

    /// A base image named by the request, or a start of a build, lets a local
    /// worker's manifest leave `runtime.base_image` out; nothing else does.
    #[test]
    fn a_local_manifest_needs_no_base_image_when_the_request_names_one() {
        let t = state_dir::private_tempdir();
        let dir = t.path().join("w");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("iii.worker.yaml"),
            "name: w\nruntime:\n  kind: python\nscripts:\n  install: \"\"\n  start: \"python main.py\"\n",
        )
        .unwrap();
        let err = validate_source(&dir, None, None).err().expect("refused");
        assert!(err.contains("runtime.base_image"), "{err}");
        let (project, _) = validate_source_with(&dir, None, None, false).unwrap();
        assert_eq!(project.base_image, None);
    }

    /// A start without `build` boots on `root/upper.ext4`, a new disk once a
    /// destroy kept the previous one: a second destroy without `prune` moves it
    /// to the next pre-build name and lists it, never deletes it.
    #[tokio::test]
    async fn a_second_destroy_keeps_what_a_start_without_build_wrote() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let vms = vms(t, Some("t"), vec![t.into()]);
        let vm = vm_with_data(t, &vms, "k");
        assert!(vms.destroy(keep_req("t", "k")).unwrap().destroyed);

        let disk = vm.join("root").join(crate::cli::upper::UPPER_NAME);
        let script = format!(
            "mkdir -p '{}' && echo guest-wrote > '{}'",
            vm.join("root").display(),
            disk.display()
        );
        let started = vms
            .launch("k", sh(&script), Vec::new(), None, false)
            .unwrap();
        wait_ended(&vms, &started.vm_id, started.instance).await;
        assert!(disk.is_file());

        let reply = vms.destroy(keep_req("t", "k")).unwrap();
        assert!(reply.destroyed);
        // `upper.ext4.pre-build` and `.1` were taken already.
        let moved = vm.join("upper.ext4.pre-build.2");
        assert!(
            reply.kept.contains(&moved.display().to_string()),
            "{:?}",
            reply.kept
        );
        assert_eq!(std::fs::read_to_string(&moved).unwrap(), "guest-wrote\n");
        assert!(!vm.join("root").exists());
        assert_eq!(
            std::fs::read_to_string(vm.join("upper.ext4")).unwrap(),
            "data"
        );
    }

    /// In the legacy mode every start clones a rootfs into `root/`: each
    /// destroy without `prune` moves the clone it finds to the next pre-build
    /// name, so no clone is ever deleted.
    #[test]
    fn a_destroy_without_prune_in_legacy_mode_keeps_every_clone() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let vms = vms(t, Some("t"), vec![t.into()]);
        let vm = t.join("workers").join(vm_id("legacy"));
        // The adapter's folders as it makes them, under any umask.
        state_dir::private_dirs(&vm).unwrap();
        let clone = |body: &str| {
            std::fs::create_dir_all(vm.join("root/bin")).unwrap();
            std::fs::write(vm.join("root/bin/data"), body).unwrap();
            std::fs::write(vm.join("console.log"), "log").unwrap();
        };
        clone("first");
        let reply = vms.destroy(keep_req("t", "legacy")).unwrap();
        assert_eq!(
            reply.kept,
            [vm.join("root.pre-build").display().to_string()]
        );
        clone("second");
        let reply = vms.destroy(keep_req("t", "legacy")).unwrap();
        assert!(reply.destroyed);
        assert_eq!(
            reply.kept,
            ["root.pre-build", "root.pre-build.1"].map(|n| vm.join(n).display().to_string())
        );
        for (name, body) in [("root.pre-build", "first"), ("root.pre-build.1", "second")] {
            let data = std::fs::read_to_string(vm.join(name).join("bin/data")).unwrap();
            assert_eq!(data, body);
        }
    }

    /// A start reserves its VM before it claims the build directory: one that
    /// meets a destroy gets S502 and leaves no `build-dir` record behind.
    #[tokio::test]
    async fn a_start_during_a_destroy_records_no_build_dir() {
        if !crate::cli::overlay::overlay_active() {
            eprintln!("[skip] a start of a build needs the overlay rootfs (an embedded iii-init)");
            return;
        }
        let t = state_dir::private_tempdir();
        let t = t.path();
        let vms = vms(t, Some("t"), vec![t.into()]);
        let [dir] = build_dirs(t, ["b"]);
        let id = format!("sha256:{}", "a".repeat(64));
        std::fs::write(dir.join(IMAGE_FILE), "image").unwrap();
        std::fs::write(dir.join(IMAGE_ID_FILE), format!("{id}\n")).unwrap();
        vms.slots().insert(vm_id("b"), Slot::Destroying(1));
        let req = WorkerStartRequest {
            build: Some(build_ref(&dir, &id)),
            ..start_req(&scoped_auth_token("t", "b"), "b", local(t))
        };
        assert_eq!(code(vms.start(req).await), "S502");
        assert!(!record_of(t, "b").exists());
    }

    /// An executable reached through a symlinked directory, inside the package
    /// or out of it, or under `.iii` in any case, is S501 material.
    #[test]
    fn an_executable_through_a_linked_dir_or_under_iii_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let t = state_dir::private_tempdir();
        let pkg = t.path().join("pkg");
        binary_package(&pkg);
        let outside = t.path().join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::copy(pkg.join("bin/worker"), outside.join("worker")).unwrap();
        std::fs::set_permissions(
            outside.join("worker"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        std::os::unix::fs::symlink(pkg.join("bin"), pkg.join("inner")).unwrap();
        std::os::unix::fs::symlink(&outside, pkg.join("out")).unwrap();
        for (refused, why) in [
            ("inner/worker", "symlink"),
            ("out/worker", "symlink"),
            (".iii/worker", "under `.iii`"),
            ("bin/.III/worker", "under `.iii`"),
            (".Iii", "under `.iii`"),
        ] {
            let err = validate_binary(&pkg, "pkg", refused)
                .err()
                .expect("refused");
            assert!(err.contains(why), "{refused:?}: {err}");
        }
        validate_binary(&pkg, "pkg", "bin/worker").unwrap();
    }

    /// A binary package's manifest is read as a bundle's: never through a
    /// symlink, and never past 64 KiB.
    #[test]
    fn a_binary_manifest_is_a_small_regular_file() {
        let t = state_dir::private_tempdir();
        let pkg = t.path().join("pkg");
        binary_package(&pkg);
        let elsewhere = t.path().join("manifest.yaml");
        std::fs::write(&elsewhere, "name: pkg\n").unwrap();
        std::os::unix::fs::symlink(&elsewhere, pkg.join("iii.worker.yaml")).unwrap();
        let err = validate_binary(&pkg, "pkg", "bin/worker")
            .err()
            .expect("a linked manifest");
        assert!(err.contains("manifest"), "{err}");
        std::fs::remove_file(pkg.join("iii.worker.yaml")).unwrap();
        let big = format!("name: pkg\n#{}\n", "x".repeat(64 * 1024));
        std::fs::write(pkg.join("iii.worker.yaml"), big).unwrap();
        let err = validate_binary(&pkg, "pkg", "bin/worker")
            .err()
            .expect("an oversize manifest");
        assert!(err.contains("manifest"), "{err}");
    }

    /// A binary source outside a build is refused before its `host_path` is
    /// read: missing, or outside the host roots, it still gets that S501.
    #[tokio::test]
    async fn a_binary_outside_a_build_is_refused_before_its_path_is_read() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let vms = vms_without_roots(t);
        let real = t.join("pkg");
        binary_package(&real);
        for host_path in [real.clone(), t.join("missing")] {
            let source = WorkerSource::Binary {
                package: "pkg".to_string(),
                host_path: host_path.display().to_string(),
                executable: "bin/worker".to_string(),
            };
            let err = vms
                .prepare(WorkerPrepareRequest {
                    auth: "t".to_string(),
                    source: source.clone(),
                    state_key: None,
                })
                .await
                .unwrap_err();
            assert_eq!(err.code().as_str(), "S501", "{err}");
            assert!(err.to_string().contains("boots only a build"), "{err}");
            let err = vms.start(start_req("t", "k", source)).await.unwrap_err();
            assert_eq!(err.code().as_str(), "S501", "{err}");
            assert!(err.to_string().contains("boots only a build"), "{err}");
        }
    }

    /// What iii-init's export writes: "./" and a file.
    fn export_tar(path: &Path, content: &str) {
        let header = |kind, mode, size| {
            let mut h = tar::Header::new_gnu();
            h.set_entry_type(kind);
            h.set_mode(mode);
            h.set_uid(0);
            h.set_gid(0);
            h.set_mtime(0);
            h.set_size(size);
            h
        };
        let mut tar = tar::Builder::new(File::create(path).unwrap());
        let mut h = header(tar::EntryType::Directory, 0o755, 0);
        tar.append_data(&mut h, "./", io::empty()).unwrap();
        let mut h = header(tar::EntryType::Regular, 0o644, content.len() as u64);
        tar.append_data(&mut h, "version", content.as_bytes())
            .unwrap();
        tar.finish().unwrap();
    }

    fn image_write(t: &Path, content: &str, state: u8) -> (ImageWrite, Arc<AtomicU8>) {
        let tar = t.join(format!("root-{content}.tar"));
        export_tar(&tar, content);
        let export = File::open(&tar).unwrap();
        let base = t.join("base");
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(
            base.join(".oci-config.json"),
            r#"{"config":{"Env":["A=1"]}}"#,
        )
        .unwrap();
        let out = t.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let state = Arc::new(AtomicU8::new(state));
        let write = ImageWrite {
            _writer_claim: None,
            export,
            out,
            spool: t.join("spool"),
            base_rootfs: base,
            tag: content.to_string(),
            state: state.clone(),
        };
        (write, state)
    }

    #[test]
    fn an_image_lands_with_its_id_and_a_cancelled_one_leaves_the_previous_pair() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let (write, state) = image_write(t, "v1", BUILD_RUNNING);
        let id = write.write().unwrap();
        let out = t.join("out");
        let image = std::fs::read(out.join(IMAGE_FILE)).unwrap();
        assert_eq!(
            id,
            format!("sha256:{}", hex::encode(Sha256::digest(&image)))
        );
        assert_eq!(read_image_id(&out), Some(id.clone()));
        assert_eq!(state.load(Ordering::SeqCst), BUILD_COMMITTED);
        let reader = crate::cli::erofs::reader::read_file_from_erofs;
        assert_eq!(reader(&out.join(IMAGE_FILE), "/version").unwrap(), b"v1");
        assert_eq!(
            reader(&out.join(IMAGE_FILE), "/.oci-config.json").unwrap(),
            br#"{"config":{"Env":["A=1"]}}"#
        );

        // Cancelled before the renames: the previous pair stays, no temp file.
        let (write, _) = image_write(t, "v2", BUILD_CANCELLED);
        assert!(write.write().is_err());
        assert_eq!(std::fs::read(out.join(IMAGE_FILE)).unwrap(), image);
        assert_eq!(read_image_id(&out), Some(id));
        let names: Vec<_> = std::fs::read_dir(&out)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(!t.join("spool").exists());
    }

    /// A crash between the two renames, simulated by running the first step
    /// alone: the new image is in place without an id, so a start of the
    /// previous build or of the new one is S508, until a rebuild completes.
    #[test]
    fn a_crash_between_the_renames_leaves_no_id_and_a_start_gets_s508() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let (write, _) = image_write(t, "v1", BUILD_RUNNING);
        let previous = write.write().unwrap();
        let out = t.join("out");
        let vms = vms(t, Some("t"), vec![t.into()]);
        vms.admit_build("t", "k", &build_ref(&out, &previous))
            .unwrap();

        // The next build's two temporary files, its first step, and the crash.
        let image = out.join(format!(".{IMAGE_FILE}.v2.partial"));
        let id = out.join(format!(".{IMAGE_ID_FILE}.v2.partial"));
        std::fs::write(&image, "v2").unwrap();
        let next = format!("sha256:{}", hex::encode(Sha256::digest(b"v2")));
        std::fs::write(&id, format!("{next}\n")).unwrap();
        swap_image(&out, &image).unwrap();

        assert_eq!(std::fs::read(out.join(IMAGE_FILE)).unwrap(), b"v2");
        assert_eq!(read_image_id(&out), None);
        for build_id in [&previous, &next] {
            let err = vms
                .admit_build("t", "k", &build_ref(&out, build_id))
                .unwrap_err();
            assert_eq!(err.code().as_str(), "S508", "{err}");
            assert!(err.to_string().contains("is missing; build again"), "{err}");
        }

        // A rebuild puts a whole pair back.
        let (write, _) = image_write(t, "v3", BUILD_RUNNING);
        let rebuilt = write.write().unwrap();
        vms.admit_build("t", "k", &build_ref(&out, &rebuilt))
            .unwrap();
        assert_eq!(
            code(vms.admit_build("t", "k", &build_ref(&out, &previous))),
            "S508"
        );
    }

    /// A filesystem that cannot flush a directory gets a warning, not a failed
    /// build; an I/O error is still an error.
    #[test]
    fn a_directory_flush_the_filesystem_refuses_is_a_warning() {
        for unsupported in [libc::EINVAL, libc::ENOTSUP, libc::EOPNOTSUPP, libc::EBADF] {
            assert!(flush_unsupported(&io::Error::from_raw_os_error(
                unsupported
            )));
        }
        for failed in [libc::EIO, libc::ENOSPC, libc::EACCES] {
            assert!(!flush_unsupported(&io::Error::from_raw_os_error(failed)));
        }
    }

    /// The claims' file system walks leave the runtime: on a multi-thread
    /// runtime with one worker, a ticker task keeps running while `blocking`
    /// sleeps; on a current-thread runtime it runs inline, with no panic.
    #[test]
    fn blocking_work_hands_off_the_runtime_worker() {
        use std::sync::atomic::AtomicUsize;
        let multi = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let ticks = Arc::new(AtomicUsize::new(0));
        let counted = ticks.clone();
        multi.block_on(async move {
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                    counted.fetch_add(1, Ordering::SeqCst);
                }
            });
            tokio::spawn(async { blocking(|| std::thread::sleep(Duration::from_millis(300))) })
                .await
                .unwrap();
        });
        assert!(ticks.load(Ordering::SeqCst) >= 5, "{ticks:?}");
        let current = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        assert_eq!(current.block_on(async { blocking(|| 7) }), 7);
        assert_eq!(blocking(|| 8), 8);
    }

    /// A filesystem that cannot lock a directory (NFS) leaves the claims to the
    /// in-process mutex instead of failing them; other errors still fail.
    #[test]
    fn a_directory_lock_the_filesystem_refuses_falls_back_to_the_mutex() {
        for unsupported in [
            libc::ENOLCK,
            libc::EBADF,
            libc::ENOTSUP,
            libc::EOPNOTSUPP,
            libc::EINVAL,
        ] {
            assert!(lock_unsupported(&io::Error::from_raw_os_error(unsupported)));
        }
        for failed in [libc::EIO, libc::EACCES, libc::EINTR] {
            assert!(!lock_unsupported(&io::Error::from_raw_os_error(failed)));
        }
    }

    /// The build's run is dropped once its image is renamed into place, before
    /// it saw its writer end: the cancel gets the writer's build id, so the
    /// build reports the image it installed.
    #[tokio::test]
    async fn a_build_dropped_after_its_commit_still_has_its_build_id() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let (write, state) = image_write(t, "v1", BUILD_RUNNING);
        let slot = WriterSlot::default();
        let id_file = t.join("out").join(IMAGE_ID_FILE);
        // One poll puts the writer in its slot and leaves the run waiting on it.
        let mut run = Box::pin(run_writer(&slot, write));
        let first = std::future::poll_fn(|cx| std::task::Poll::Ready(run.as_mut().poll(cx))).await;
        assert!(
            first.is_pending(),
            "the writer ended within one poll: {first:?}"
        );
        // The writer commits while the run is never polled again, as when the
        // build's caller left: then the run goes. The writer flushes the image
        // and the directory, which a loaded disk can take a while to do.
        let deadline = std::time::Instant::now() + Duration::from_secs(120);
        while !id_file.exists() && std::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        drop(run);
        let written = cancel_writer(&slot, &state).await;
        assert!(id_file.exists(), "the writer never committed: {written:?}");
        assert_eq!(state.load(Ordering::SeqCst), BUILD_COMMITTED);
        let id = written.expect("the writer was still in its slot").unwrap();
        assert_eq!(read_image_id(&t.join("out")), Some(id));
    }

    #[test]
    fn only_an_earlier_processs_build_scratch_is_swept() {
        let t = state_dir::private_tempdir();
        let mine = t.path().join(format!("build-{}-0", std::process::id()));
        let stale = t.path().join(format!("build-{}-0", dead_pid()));
        // pid 1 runs: as another adapter's live build, it stays.
        let live = t.path().join("build-1-0");
        let root = t.path().join("root");
        let other = t.path().join("build-cache");
        for dir in [&mine, &stale, &live, &root, &other] {
            std::fs::create_dir_all(dir).unwrap();
        }
        // The seal shares the prefix and is no scratch dir.
        std::fs::write(t.path().join(BUILD_MODE_SEAL), "1\n").unwrap();
        std::fs::write(t.path().join("build-2-0"), "a file").unwrap();
        sweep_build_scratch(&File::open(t.path()).unwrap());
        assert!(mine.is_dir() && root.is_dir() && other.is_dir() && !stale.exists());
        assert!(live.is_dir());
        assert!(t.path().join(BUILD_MODE_SEAL).is_file());
        assert!(t.path().join("build-2-0").is_file());
    }

    /// Review M3: a stale scratch with links, a closed folder and a read-only
    /// folder in it goes whole; a stale name that is a link stays. What the
    /// links name keeps its modes and contents.
    #[test]
    fn a_stale_scratch_goes_and_no_link_in_it_is_followed() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o7777;
        let set = |p: &Path, m: u32| {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
        };
        let t = state_dir::private_tempdir();
        let target = t.path().join("target");
        std::fs::create_dir_all(target.join("inner")).unwrap();
        std::fs::write(target.join("inner/f"), "kept").unwrap();
        set(&target.join("inner"), 0o555);
        set(&target, 0o750);
        let vm = t.path().join("vm");
        let stale = vm.join(format!("build-{}-0", dead_pid()));
        std::fs::create_dir_all(stale.join("closed/deep")).unwrap();
        std::fs::create_dir_all(stale.join("ro")).unwrap();
        std::os::unix::fs::symlink(&target, stale.join("link")).unwrap();
        std::os::unix::fs::symlink(target.join("inner"), stale.join("ro/link")).unwrap();
        let linked = vm.join(format!("build-{}-1", dead_pid()));
        std::os::unix::fs::symlink(&target, &linked).unwrap();
        set(&stale.join("ro"), 0o555);
        set(&stale.join("closed"), 0o000);

        sweep_build_scratch(&File::open(&vm).unwrap());
        assert!(
            std::fs::symlink_metadata(&stale).is_err(),
            "the scratch stays"
        );
        assert!(std::fs::symlink_metadata(&linked).unwrap().is_symlink());
        assert_eq!((mode(&target), mode(&target.join("inner"))), (0o750, 0o555));
        assert_eq!(std::fs::read(target.join("inner/f")).unwrap(), b"kept");
        set(&target.join("inner"), 0o755);
    }

    /// A build whose adapter died while writing left its temporary image in the
    /// project; the next build removes it, and only it.
    #[test]
    fn the_next_build_sweeps_an_earlier_processs_partial_image() {
        let t = state_dir::private_tempdir();
        let mine = format!("{}-3", std::process::id());
        let names = [
            ".image.erofs.1-0.partial".to_string(),
            ".image.id.1-0.partial".to_string(),
            format!(".image.erofs.{mine}.partial"),
            format!(".image.id.{mine}.partial"),
            ".image.erofs.x-0.partial".to_string(),
            "image.erofs".to_string(),
            "image.id".to_string(),
            "build.json".to_string(),
        ];
        for name in &names {
            std::fs::write(t.path().join(name), "x").unwrap();
        }
        sweep_image_partials(t.path());
        for name in &names {
            let gone = name.contains(".1-0.");
            assert_eq!(!t.path().join(name).exists(), gone, "{name}");
        }
    }

    /// What `export_tar` writes, with `files` files of `size` bytes each.
    fn big_export_tar(path: &Path, files: usize, size: usize) {
        let mut tar = tar::Builder::new(File::create(path).unwrap());
        let data = vec![7u8; size];
        for i in 0..files {
            let mut h = tar::Header::new_gnu();
            h.set_entry_type(tar::EntryType::Regular);
            h.set_mode(0o644);
            h.set_uid(0);
            h.set_gid(0);
            h.set_mtime(0);
            h.set_size(size as u64);
            tar.append_data(&mut h, format!("blob-{i}"), &data[..])
                .unwrap();
        }
        tar.finish().unwrap();
    }

    /// The build's run is dropped (its reader left) while its image is being
    /// written: the cancel waits for the writer, which stops and removes its
    /// temporary files, so nothing is left once the key is free, and the
    /// previous pair stays.
    #[tokio::test]
    async fn a_build_cancelled_while_writing_its_image_waits_for_the_writer() {
        let t = state_dir::private_tempdir();
        let t = t.path();
        let (write, _) = image_write(t, "v1", BUILD_RUNNING);
        let id = write.write().unwrap();
        let out = t.join("out");
        let image = std::fs::read(out.join(IMAGE_FILE)).unwrap();

        let (mut write, state) = image_write(t, "v2", BUILD_RUNNING);
        let tar = t.join("big.tar");
        big_export_tar(&tar, 8, 4 << 20);
        write.export = File::open(&tar).unwrap();
        let slot = WriterSlot::default();
        let partial = out.join(format!(".{IMAGE_FILE}.v2.partial"));
        let writing = async {
            while !partial.exists() {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        };
        tokio::select! {
            done = run_writer(&slot, write) => panic!("the image was written before the cancel: {done:?}"),
            () = writing => {}
        }
        let written = cancel_writer(&slot, &state).await;
        assert!(matches!(written, Some(Err(_))), "{written:?}");

        assert_eq!(state.load(Ordering::SeqCst), BUILD_CANCELLED);
        let mut left: Vec<_> = std::fs::read_dir(&out)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, [IMAGE_FILE, IMAGE_ID_FILE]);
        assert_eq!(std::fs::read(out.join(IMAGE_FILE)).unwrap(), image);
        assert_eq!(read_image_id(&out), Some(id));
        assert!(!t.join("spool").exists());
    }

    #[test]
    fn vm_id_is_stable_and_32_hex() {
        assert_eq!(vm_id("a"), vm_id("a"));
        assert_eq!(vm_id("a").len(), 32);
        assert!(vm_id("a").bytes().all(|b| b.is_ascii_hexdigit()));
        assert_ne!(vm_id("a"), vm_id("b"));
    }
}

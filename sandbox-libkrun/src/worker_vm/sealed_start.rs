// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Private direct routes. The capability is deliberately not registered. A run has one
//! reservation, one trusted boot child and one private control stream, never a reconnect.

use super::*;
use crate::sealed::{
    boot_plan::BootPlan,
    handoff,
    mounts::{
        BootFileGrants, MountAuthority, MountError, PinnedMountSet, PinnedSource, ProjectMountRoot,
    },
    supervisor::Supervisor,
};
use crate::wire::{
    SealBoundary, SealRun, WorkerSealBreach, WorkerSealEventsRequest, WorkerSealEventsResponse,
    WorkerStartSealedRequest, WorkerStartSealedResponse,
};
use std::os::unix::fs::DirBuilderExt;
use tokio::sync::broadcast;
use tokio::time::{Instant, timeout_at};

#[cfg(target_os = "linux")]
mod folder;
#[cfg(all(
    test,
    target_os = "linux",
    any(
        all(target_arch = "x86_64", feature = "integration-vm"),
        all(target_arch = "aarch64", feature = "integration-jail")
    )
))]
mod platform_tests;
mod process;
pub(super) use process::Process;
#[cfg(all(test, target_os = "linux"))]
mod tests;

const START_LIMIT: Duration = Duration::from_secs(30);
use crate::sealed::control::EXACT_FILES_NEED_VM;

fn boot_error(e: impl std::fmt::Display) -> SandboxError {
    SandboxError::BootFailed(e.to_string())
}
/// The jail's own refusal of a raw file grant keeps the manager's S305;
/// every other backend failure is a boot failure.
fn start_error(e: crate::sealed::supervisor::Error) -> SandboxError {
    use crate::sealed::control::{Error, StartupFailure};
    match e {
        crate::sealed::supervisor::Error::Control(Error::Startup(
            StartupFailure::ExactFilesNeedVm,
        )) => SandboxError::BoundaryUnavailable(EXACT_FILES_NEED_VM.into()),
        crate::sealed::supervisor::Error::Control(Error::Startup(
            StartupFailure::GuestCommandLine,
        )) => SandboxError::BoundaryUnavailable(crate::sealed::control::GUEST_COMMAND_LINE.into()),
        e => boot_error(e),
    }
}
/// Exact file grants the jail takes: regular files, read-only or read-write
/// (Linux). The file-grant check already refuses every directory grant
/// other than the provisioned read folder (S305, on every boundary); this
/// gate is the second check.
fn jail_mediates(mounts: &[crate::wire::SealMount]) -> bool {
    cfg!(target_os = "linux")
        && mounts
            .iter()
            .all(|m| m.kind == crate::wire::SealMountKind::File)
}

/// The run's folders and exact files. Folders are every directory mount,
/// only when all are read-only and `provider` can lease them; otherwise every
/// mount stays a file grant, and the file-grant check refuses the directories
/// as before (a writable folder is S305).
fn admitted_mounts(
    mounts: &[crate::wire::SealMount],
    provider: bool,
) -> (Vec<&crate::wire::SealMount>, Vec<crate::wire::SealMount>) {
    use crate::wire::SealMountKind::Directory;
    let folders: Vec<_> = mounts.iter().filter(|m| m.kind == Directory).collect();
    if folders.is_empty() || !provider || folders.iter().any(|m| !m.read_only) {
        return (vec![], mounts.to_vec());
    }
    let files = mounts
        .iter()
        .filter(|m| m.kind != Directory)
        .cloned()
        .collect();
    (folders, files)
}
/// The VM mediates every exact host file; the jail mediates regular files,
/// read-only or read-write, through the same lane. Defense in depth: the
/// file-grant check already refused the rest. Never fall back.
fn takes_files(
    selected: SealBoundary,
    files: &[crate::wire::SealMount],
) -> Result<(), SandboxError> {
    if files.is_empty()
        || selected == SealBoundary::Vm
        || (selected == SealBoundary::Jail && jail_mediates(files))
    {
        return Ok(());
    }
    Err(SandboxError::BoundaryUnavailable(
        EXACT_FILES_NEED_VM.into(),
    ))
}

fn closed() -> SandboxError {
    boot_error("no live confirmed seal for this run")
}

fn select() -> Result<SealBoundary, SandboxError> {
    #[cfg(target_os = "linux")]
    {
        if crate::cli::sealed_vm::supported() {
            return Ok(SealBoundary::Vm);
        }
        if crate::cli::sealed_jail::supported() {
            return Ok(SealBoundary::Jail);
        }
    }
    Err(SandboxError::BoundaryUnavailable(
        "no supported sealed worker backend".into(),
    ))
}

fn boot_command(ends: handoff::BootEndpoints) -> io::Result<Command> {
    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.env_clear().arg("__sealed-boot");
    let (control, mounts) = ends.attach_to_boot(&mut cmd)?;
    cmd.arg("--control-fd")
        .arg(control.to_string())
        .arg("--mounts-fd")
        .arg(mounts.to_string());
    Ok(cmd)
}

/// Authority retained in the trusted waiter, never serialized into the plan.
enum Pins {
    #[cfg(target_os = "linux")]
    Released,
    Direct(PinnedMountSet),
    #[cfg(target_os = "linux")]
    Exact(crate::sealed::mounts::mediated::EligibleFiles),
}
impl std::ops::Deref for Pins {
    type Target = PinnedMountSet;
    fn deref(&self) -> &Self::Target {
        match self {
            #[cfg(target_os = "linux")]
            Self::Released => unreachable!("released pins"),
            Self::Direct(p) => p,
            #[cfg(target_os = "linux")]
            Self::Exact(e) => e.pins(),
        }
    }
}
struct LaunchGrants {
    pins: Pins,
    #[cfg(target_os = "linux")]
    exact: Option<Arc<crate::sealed::exact_file::Owner>>,
    /// Every folder lease, in plan order.
    #[cfg(target_os = "linux")]
    folders: Vec<folder::VerifiedFolder>,
}
#[cfg(target_os = "linux")]
impl Drop for LaunchGrants {
    fn drop(&mut self) {
        // Runtime shutdown is not a receipt. Keep the placement pinned during the
        // last-resort join, off the executor. The generation marker stays retained.
        if let Some(owner) = self.exact.take() {
            let pins = std::mem::replace(&mut self.pins, Pins::Released);
            let cleanup = move || {
                let _ = owner.revoke();
                let _ = owner.drain();
                drop(pins);
            };
            std::thread::spawn(cleanup);
        }
    }
}

/// One mediated grant of a run, as its revoke order sees it.
#[cfg(target_os = "linux")]
trait RunGrant {
    /// Unordered: end it at once, without waiting.
    fn end_now(&self);
    /// Ordered: revoke it and wait for its service. `true` once drained.
    fn revoke_and_wait(&mut self) -> impl Future<Output = bool> + Send;
}
#[cfg(target_os = "linux")]
impl RunGrant for Arc<crate::sealed::exact_file::Owner> {
    fn end_now(&self) {
        let _ = self.revoke();
    }
    async fn revoke_and_wait(&mut self) -> bool {
        let owner = self.clone();
        tokio::task::spawn_blocking(move || owner.revoke().and(owner.drain()))
            .await
            .is_ok_and(|r| r.is_ok())
    }
}
#[cfg(target_os = "linux")]
impl RunGrant for folder::VerifiedFolder {
    fn end_now(&self) {
        let _ = folder::VerifiedFolder::invalidate(self);
    }
    async fn revoke_and_wait(&mut self) -> bool {
        folder::VerifiedFolder::drain(self).await.is_ok()
    }
}
/// After the guest ended: the exact owner, then each folder lease in index
/// order. Every step is attempted; drained only if all are. A drained owner
/// is released, so a retained set never drains it twice.
#[cfg(target_os = "linux")]
async fn drain_in_order<E: RunGrant + Send, F: RunGrant + Send>(
    exact: &mut Option<E>,
    folders: &mut [F],
) -> bool {
    let mut drained = true;
    if let Some(owner) = exact.as_mut() {
        if owner.revoke_and_wait().await {
            exact.take();
        } else {
            drained = false;
        }
    }
    for folder in folders {
        drained &= folder.revoke_and_wait().await;
    }
    drained
}
/// Provider loss, escalation or a VM stop: every grant ends at once.
#[cfg(target_os = "linux")]
fn invalidate_all<E: RunGrant, F: RunGrant>(exact: Option<&E>, folders: &[F]) {
    if let Some(owner) = exact {
        owner.end_now();
    }
    for folder in folders {
        folder.end_now();
    }
}

/// A grant that records each step in a shared log, for order tests.
#[cfg(all(test, target_os = "linux"))]
struct LoggedGrant {
    name: String,
    drains: bool,
    log: Arc<Mutex<Vec<String>>>,
}
#[cfg(all(test, target_os = "linux"))]
impl LoggedGrant {
    fn new(name: impl Into<String>, drains: bool, log: &Arc<Mutex<Vec<String>>>) -> Self {
        Self {
            name: name.into(),
            drains,
            log: log.clone(),
        }
    }
    fn record(&self, step: &str) {
        self.log
            .lock()
            .unwrap()
            .push(format!("{step} {}", self.name));
    }
}
#[cfg(all(test, target_os = "linux"))]
impl RunGrant for LoggedGrant {
    fn end_now(&self) {
        self.record("end");
    }
    async fn revoke_and_wait(&mut self) -> bool {
        self.record("drain");
        self.drains
    }
}

impl LaunchGrants {
    async fn drain(&mut self) -> bool {
        #[cfg(target_os = "linux")]
        return drain_in_order(&mut self.exact, &mut self.folders).await;
        #[cfg(not(target_os = "linux"))]
        true
    }
    #[cfg(target_os = "linux")]
    fn invalidate(&self) {
        invalidate_all(self.exact.as_ref(), &self.folders);
    }
    fn folder_slots(&self) -> Vec<crate::sealed::boot_plan::FolderSlot> {
        #[cfg(target_os = "linux")]
        return self
            .folders
            .iter()
            .map(|f| crate::sealed::boot_plan::FolderSlot {
                guest_path: f.guest_path.clone(),
            })
            .collect();
        #[cfg(not(target_os = "linux"))]
        vec![]
    }
    /// F6, on one fresh socket: `FRV2` with every folder, then `EFM1` with
    /// the exact files. A run with neither sends `MFD1` alone.
    fn send(
        &self,
        socket: std::os::unix::net::UnixDatagram,
        run: &SealRun,
        exact: Option<(
            &[crate::sealed::boot_plan::ExactSlot],
            &handoff::exact::Channels,
        )>,
    ) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        if !self.folders.is_empty() || exact.is_some() {
            match &self.folders[..] {
                [] => (),
                // TODO(integration): `send_all` for any K.
                [one] => one.send(socket.try_clone()?, run)?,
                all => folder::VerifiedFolder::send_all(all, &socket, run)?,
            }
            if let Some((slots, channels)) = exact {
                handoff::exact::send(&socket, run, slots, channels)?;
            }
            return Ok(());
        }
        #[cfg(not(target_os = "linux"))]
        let _ = (run, exact);
        handoff::send_mounts(socket, &self.pins)
    }
}

impl WorkerVms {
    #[allow(dead_code)] // Direct adapter route; registration is separate.
    pub(crate) async fn start_sealed(
        &self,
        req: WorkerStartSealedRequest,
    ) -> Result<WorkerStartSealedResponse, SandboxError> {
        self.start_sealed_with(req, select, boot_command).await
    }

    #[cfg(target_os = "linux")]
    pub(crate) async fn private_folder_session(
        &self,
        req: WorkerStartSealedRequest,
        label: &Path,
        parent: tokio::net::UnixStream,
        output: tokio::net::UnixStream,
    ) -> io::Result<()> {
        self.authorize(&req.auth, Some(&req.state_key))
            .map_err(io::Error::other)?;
        if !matches!(&req.seal.mounts[..], [m] if m.read_only && m.kind == crate::wire::SealMountKind::Directory && label.as_os_str() == std::ffi::OsStr::new(&m.host_path))
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        self.private_folder_exchange(req, parent, output, select, boot_command)
            .await
    }

    async fn start_sealed_with(
        &self,
        req: WorkerStartSealedRequest,
        select: impl FnOnce() -> Result<SealBoundary, SandboxError> + Send + 'static,
        command: impl FnOnce(handoff::BootEndpoints) -> io::Result<Command> + Send + 'static,
    ) -> Result<WorkerStartSealedResponse, SandboxError> {
        self.tracked_start(req, select, command).1.await
    }

    pub(crate) fn tracked_start<S, C>(
        &self,
        req: WorkerStartSealedRequest,
        select: S,
        command: C,
    ) -> (
        Arc<Process>,
        impl Future<Output = Result<WorkerStartSealedResponse, SandboxError>>
        + Send
        + 'static
        + use<S, C>,
    )
    where
        S: FnOnce() -> Result<SealBoundary, SandboxError> + Send + 'static,
        C: FnOnce(handoff::BootEndpoints) -> io::Result<Command> + Send + 'static,
    {
        let (process, waiter) = Process::new();
        let manager = WorkerVms {
            state: self.state.clone(),
            shutdown_on_drop: false,
        };
        let owner = process.clone();
        let task = tokio::spawn(async move {
            manager
                .launch_sealed(req, select, command, owner, waiter)
                .await
        });
        struct Cancel(Option<Arc<Process>>);
        impl Drop for Cancel {
            fn drop(&mut self) {
                if let Some(p) = self.0.take() {
                    p.stop();
                }
            }
        }
        let mut guard = Cancel(Some(process.clone()));
        (process, async move {
            let result = task.await.map_err(boot_error)?;
            guard.0.take();
            result
        })
    }

    async fn launch_sealed(
        &self,
        req: WorkerStartSealedRequest,
        select: impl FnOnce() -> Result<SealBoundary, SandboxError> + Send + 'static,
        command: impl FnOnce(handoff::BootEndpoints) -> io::Result<Command> + Send + 'static,
        process: Arc<Process>,
        waiter: process::Waiter,
    ) -> Result<WorkerStartSealedResponse, SandboxError> {
        let mut unallocated = Some(waiter.finished.clone());
        let result = self
            .launch_owned(req, select, command, process, waiter, &mut unallocated)
            .await;
        if let Some(done) = unallocated {
            done.send_replace(Some(Ok(())));
        }
        result
    }

    async fn launch_owned(
        &self,
        req: WorkerStartSealedRequest,
        select: impl FnOnce() -> Result<SealBoundary, SandboxError> + Send + 'static,
        command: impl FnOnce(handoff::BootEndpoints) -> io::Result<Command> + Send + 'static,
        process: Arc<Process>,
        waiter: process::Waiter,
        unallocated: &mut Option<watch::Sender<process::Completion>>,
    ) -> Result<WorkerStartSealedResponse, SandboxError> {
        #[cfg(target_os = "linux")]
        let mut waiter = waiter;
        macro_rules! attempting {
            ($code:ident) => {
                #[cfg(target_os = "linux")]
                process.mark_start(crate::sealed::start_failure::StartCode::$code);
            };
        }
        process.check_start()?;
        attempting!(Authorization);
        self.authorize(&req.auth, Some(&req.state_key))?;
        attempting!(ManagerRequest);
        req.validate().map_err(SandboxError::InvalidRequest)?;
        let leased = !self.is_project_token(&req.auth);
        let authority = if leased {
            MountAuthority::Scoped
        } else {
            MountAuthority::Project
        };
        let mounts = req.seal.mounts.as_slice();
        // Before any pin, reservation or process: a second check after Compose.
        attempting!(FileGrant);
        if !crate::sealed::caps::within(mounts) {
            return Err(SandboxError::BoundaryUnavailable(
                crate::sealed::caps::SEAL_MOUNT_CAPS.into(),
            ));
        }
        // Folders are every directory mount, only when all are read-only and
        // a provider can lease them. Any other directory set goes to the
        // unchanged file-grant checks, which refuse it (S305).
        let (folders, files) = admitted_mounts(mounts, self.has_folder_provider());
        // A read lease reserves the key, never a host write footprint. The
        // exact files pass the unchanged file-grant checks.
        let grants = BootFileGrants::check(&files, authority).map_err(|e| match e {
            MountError::Scope => SandboxError::ScopeRefused("grant writable sealed mounts".into()),
            _ => SandboxError::BoundaryUnavailable(e.to_string()),
        })?;
        attempting!(SourceAdmission);
        let source = Source::of(&req.source);
        if source.executable.is_some() && req.build.is_none() {
            return Err(SandboxError::SourceRejected(BINARY_NEEDS_A_BUILD.into()));
        }
        let dir = self.admit_source(source.host_path)?;
        attempting!(BuildAdmission);
        if req.build.is_some() && !crate::cli::overlay::overlay_active() {
            return Err(boot_error(LEGACY_NO_BUILD));
        }
        // With folders, the boundary is selected only after every lease.
        let mut selector = Some(select);
        let selected = if folders.is_empty() {
            attempting!(BoundarySelection);
            let selected = selector.take().unwrap()()?;
            takes_files(selected, &files)?;
            Some(selected)
        } else {
            None
        };
        attempting!(SourceAdmission);
        let (source_fd, pins) = self.pin_grants(grants, &dir, !mounts.is_empty(), &process)?;
        let labels: Vec<_> = files.iter().map(|m| PathBuf::from(&m.host_path)).collect();
        let evidence = match &pins {
            Pins::Direct(p) => mount_claims::ReservationPins::Direct(p),
            #[cfg(target_os = "linux")]
            Pins::Exact(e) => mount_claims::ReservationPins::Eligible(e),
            #[cfg(target_os = "linux")]
            Pins::Released => unreachable!(),
        };
        attempting!(GenerationReservation);
        let reservation = self.reserve_sealed_generation(
            &req.auth,
            &req.state_key,
            evidence,
            &labels,
            Some(process.clone()),
        )?;
        let finished = unallocated.take().expect("single preparation owner");
        reservation.marker().retain();
        let run = SealRun {
            vm_id: vm_id(&req.state_key),
            instance: reservation.instance(),
            seal_id: req.seal.seal_id.clone(),
        };
        let mut grants = LaunchGrants {
            pins,
            #[cfg(target_os = "linux")]
            exact: None,
            #[cfg(target_os = "linux")]
            folders: Vec::new(),
        };
        // An abandoned task is not evidence that staging stopped writing.
        let mut scratch = PathBuf::new();
        #[cfg(target_os = "linux")]
        let mut admission_uncertain = false;
        #[cfg(not(target_os = "linux"))]
        let admission_uncertain = false;
        let prepared = async {
            process.check_start()?;
            #[cfg(target_os = "linux")]
            if !folders.is_empty() {
                attempting!(FolderEnrollment);
                grants.folders = self
                    .verify_folders(run.clone(), &folders, &mut admission_uncertain, &process)
                    .await?;
                admission_uncertain = false;
                let healths = grants
                    .folders
                    .iter_mut()
                    .map(|f| f.watch(&run))
                    .collect::<Result<Vec<_>, _>>()?;
                process.watch_folders(&healths)?;
            }
            let selected = match selected {
                Some(b) => b,
                None => {
                    attempting!(BoundarySelection);
                    let selected = selector.take().unwrap()()?;
                    takes_files(selected, &files)?;
                    selected
                }
            };
            process.check_start()?;
            let image = req
                .build
                .as_ref()
                .map(|build| {
                    attempting!(BuildAdmission);
                    self.admit_build_for(
                        &req.auth,
                        &req.state_key,
                        build,
                        Some(reservation.marker()),
                    )
                })
                .transpose()?;
            attempting!(Staging);
            let path = self
                .base
                .canonicalize()
                .map_err(boot_error)?
                .join(format!(".sealed-stage-{}", uuid::Uuid::new_v4()));
            std::fs::DirBuilder::new()
                .mode(0o700)
                .create(&path)
                .map_err(boot_error)?;
            scratch = path;
            #[cfg(test)]
            {
                let gate = process
                    .staging_gate
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .take();
                if let Some((entered, release)) = gate {
                    let _ = entered.send(());
                    release.await.map_err(boot_error)?;
                }
            }
            process.check_start()?;
            let workload = crate::sealed::staging::prepare(
                &req,
                source_fd,
                image.as_deref(),
                &scratch,
                selected,
            )
            .await?;
            process.check_start()?;
            #[cfg(target_os = "linux")]
            waiter.arm_filtered_jail(
                selected,
                !grants.folders.is_empty() || matches!(grants.pins, Pins::Exact(_)),
                &workload.scratch,
                &run,
            )?;
            #[allow(unused_mut)]
            let mut plan = BootPlan {
                run: run.clone(),
                selected,
                network: req.seal.network.clone(),
                workload,
                hidden_dirs: grants.pins.hidden_directories().collect(),
                folders: grants.folder_slots(),
                mediated_files: Vec::new(),
            };
            attempting!(PrivateHandoff);
            #[cfg(target_os = "linux")]
            let exact_channels = if let Pins::Exact(eligible) = &grants.pins {
                plan.mediated_files = eligible
                    .pins()
                    .mounts()
                    .iter()
                    .map(|p| crate::sealed::boot_plan::ExactSlot {
                        guest_path: p.guest_path.clone(),
                        read_only: p.mode == iii_filesystem::GrantMode::ReadOnly,
                    })
                    .collect();
                let generation =
                    handoff::exact::generation(&run, &plan.mediated_files).map_err(boot_error)?;
                let files = eligible
                    .slots()
                    .map(|(_, mode, fd)| Ok((fd.try_clone()?, mode)))
                    .collect::<io::Result<Vec<_>>>()
                    .map_err(boot_error)?;
                let (owner, channels) =
                    crate::sealed::exact_file::Owner::new(generation, files).map_err(boot_error)?;
                let ordered = waiter.order_exact(&owner)?;
                grants.exact = Some(Arc::new(owner));
                process.watch_exact(grants.exact.as_ref().unwrap(), ordered)?;
                Some(channels)
            } else {
                None
            };
            let input = plan.encode_frame().map_err(boot_error)?;
            let (parent, ends) = handoff::private_pair().map_err(boot_error)?;
            let mut cmd = command(ends).map_err(boot_error)?;
            cmd.kill_on_drop(true);
            // Bounded packets on a fresh empty socket, in the plan's order. Queue them
            // before spawn, never let a child pick a label/fd, and keep the admission
            // evidence until reap.
            parent.mounts.set_nonblocking(true).map_err(boot_error)?;
            #[cfg(target_os = "linux")]
            let exact = exact_channels
                .as_ref()
                .map(|ch| (&plan.mediated_files[..], ch));
            #[cfg(not(target_os = "linux"))]
            let exact = None;
            grants
                .send(parent.mounts, &run, exact)
                .map_err(boot_error)?;
            parent.control.set_nonblocking(true).map_err(boot_error)?;
            let io = tokio::net::UnixStream::from_std(parent.control).map_err(boot_error)?;
            process.check_start()?;
            attempting!(ProcessSpawn);
            let spawned = reservation.spawn_sealed(cmd, process.clone())?;
            Ok::<_, SandboxError>((spawned, selected, io, input))
        }
        .await;
        let (spawned, selected, io, input) = match prepared {
            Ok(v) => v,
            Err(e) => {
                let provider_lost = !process.provider_live();
                let drained = grants.drain().await;
                let scratch_clean = remove_entry(&scratch).is_ok();
                if drained {
                    drop(grants);
                } else {
                    process.retain(grants);
                }
                let clean = !admission_uncertain
                    && drained
                    && scratch_clean
                    && reservation.marker().release().is_ok();
                drop(reservation);
                finished.send_replace(Some(if !clean {
                    Err("sealed-stop/preparation-unconfirmed")
                } else if provider_lost {
                    Err("sealed-stop/provider-lost")
                } else {
                    Ok(())
                }));
                return Err(e);
            }
        };
        drop(finished);
        let marker = reservation.into_marker();
        let vm = spawned.vm.clone();
        let (stdin, teardown) =
            process::supervise_child(spawned, marker, waiter, grants, RemoveOnDrop(scratch));
        let deadline = Instant::now() + START_LIMIT;
        // No single cause until the handshake produces a typed failure.
        attempting!(Unclassified);
        let supervisor_error = |e| {
            #[cfg(target_os = "linux")]
            process.record_supervisor_error(&e);
            start_error(e)
        };
        let ready = Supervisor::start(
            io,
            run.clone(),
            selected,
            deadline,
            teardown,
            self.seal_notices.clone(),
        );
        let handshake = async {
            let ((), supervisor) = tokio::try_join!(
                async {
                    crate::cli::worker_manager::libkrun::feed_env_stdin(stdin, &input)
                        .await
                        .inspect_err(|_| {
                            attempting!(PrivateHandoff);
                        })
                        .map_err(boot_error)
                },
                async { ready.await.map_err(supervisor_error) }
            )?;
            let receipt = supervisor
                .confirm(&run, selected)
                .await
                .map_err(supervisor_error)?;
            process.publish(supervisor)?;
            Ok(receipt)
        };
        let result = tokio::select! {
            biased;
            _ = process.cancelled() => Err(process.interrupted_start()),
            result = timeout_at(deadline, handshake) => result.map_err(|_| {
                attempting!(Unclassified);
                boot_error("sealed readiness timed out")
            }).and_then(|r| r),
        };
        if result.is_err() {
            process.stop();
            process.wait().await?;
        } else if leased {
            vm.leased.store(true, Ordering::SeqCst);
            tokio::spawn(lease(vm, run.vm_id, self.lease_grace));
        }
        result
    }

    fn has_folder_provider(&self) -> bool {
        #[cfg(target_os = "linux")]
        return self.folder_provider.is_some();
        #[cfg(not(target_os = "linux"))]
        false
    }

    /// Every folder lease of the run, in plan order. None is watched yet.
    #[cfg(target_os = "linux")]
    async fn verify_folders(
        &self,
        run: SealRun,
        folders: &[&crate::wire::SealMount],
        uncertain: &mut bool,
        process: &Process,
    ) -> Result<Vec<folder::VerifiedFolder>, SandboxError> {
        match folders {
            // TODO(integration): `verify_read_folders` for any K.
            [one] => Ok(vec![
                self.verify_read_folder(run, one, uncertain, process)
                    .await?,
            ]),
            all => self.verify_read_folders(run, all, uncertain, process).await,
        }
    }

    fn pin_grants(
        &self,
        grants: BootFileGrants<'_>,
        source: &Path,
        has_mounts: bool,
        _process: &Process,
    ) -> Result<(PinnedSource, Pins), SandboxError> {
        let denied = |e: MountError| SandboxError::SourceRejected(e.to_string());
        let roots =
            ProjectMountRoot::for_source(&self.roots, source, has_mounts).map_err(denied)?;
        std::fs::create_dir_all(&self.base).map_err(boot_error)?;
        let base = self.base.canonicalize().map_err(boot_error)?;
        let state = File::open(base).map_err(boot_error)?;
        let source = roots.pin_source(source, &state).map_err(denied)?;
        let root = roots.selected();
        #[cfg(target_os = "linux")]
        let (files, authority) = {
            _process.mark_start(crate::sealed::start_failure::StartCode::FileGrant);
            grants.declarations()
        };
        // Both sealed boundaries mediate every exact file, also when a run
        // with folders selects its boundary later.
        #[cfg(target_os = "linux")]
        if !files.is_empty() {
            // F10b: the exact files' own project, never the source root.
            let exact_root = self
                .exact_root
                .as_deref()
                .or(self.roots.first().map(PathBuf::as_path))
                .ok_or_else(|| denied(MountError::OutsideRoot))?;
            let root = ProjectMountRoot::open(exact_root).map_err(denied)?;
            let placement = self
                .project_placement
                .as_ref()
                .ok_or_else(|| denied(MountError::IneligiblePlacement))?;
            let home = dirs::home_dir().ok_or_else(|| denied(MountError::StateUnavailable))?;
            let mut other = vec![File::open(&home).map_err(boot_error)?];
            for path in [home.join(".iii"), home.join(".iii/cache")] {
                match File::open(path) {
                    Ok(fd) => other.push(fd),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                    Err(e) => return Err(boot_error(e)),
                }
            }
            let token = self.token.as_deref().ok_or(SandboxError::Unauthorized)?;
            for (_, dir) in recorded_build_dirs(&self.base, token, true)? {
                other.push(File::open(dir).map_err(boot_error)?);
            }
            // TODO(integration): A's descriptor budget (a pin and an owner copy per file):
            // crate::sealed::exact_file::reserve_descriptors(files.len())
            //     .map_err(|e| SandboxError::BoundaryUnavailable(e.to_string()))?;
            let eligible = crate::sealed::mounts::mediated::EligibleFiles::admit(
                &root,
                Some(placement),
                files,
                authority,
                &state,
                &other,
            )
            .map_err(denied)?;
            return Ok((source, Pins::Exact(eligible)));
        }
        Ok((
            source,
            Pins::Direct(grants.pin(root, &[state]).map_err(denied)?),
        ))
    }

    #[allow(dead_code)] // Direct adapter route; no recovery of seals from disk.
    pub(crate) async fn seal_events(
        &self,
        req: WorkerSealEventsRequest,
    ) -> Result<WorkerSealEventsResponse, SandboxError> {
        self.authorize(&req.auth, Some(&req.state_key))?;
        if vm_id(&req.state_key) != req.run.vm_id {
            return Err(SandboxError::Unauthorized);
        }
        let vm = booted(
            &req.run.vm_id,
            self.lookup(&req.run.vm_id, req.run.instance.get())?,
        )?;
        let process = vm.sealed.as_ref().ok_or_else(closed)?;
        let supervisor = process.live()?;
        let page = supervisor.events(&req).await.map_err(boot_error)?;
        // A racing stop invalidates even a query which was already in flight.
        process.live()?;
        Ok(page)
    }

    #[allow(dead_code)] // Hints for the eventual daemon binding, not readiness evidence.
    pub(crate) fn subscribe_seal_breaches(&self) -> broadcast::Receiver<WorkerSealBreach> {
        self.seal_notices.subscribe()
    }
}

impl Drop for WorkerVms {
    fn drop(&mut self) {
        if !self.shutdown_on_drop {
            return;
        }
        self.shutting_down.store(true, Ordering::Release);
        let slots = self.slots();
        for (_, process) in self
            .preparations
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
        {
            process.stop();
        }
        for slot in slots.values() {
            if let Slot::Booted(vm) = slot
                && let Some(process) = &vm.sealed
            {
                process.stop();
            }
        }
    }
}

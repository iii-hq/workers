// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Private direct routes. The capability is deliberately not registered. A run has one
//! reservation, one trusted boot child and one private control stream, never a reconnect.

use super::*;
use crate::sealed::{
    boot_plan::BootPlan,
    handoff,
    mounts::{BootFileGrants, MountAuthority, MountError, PinnedMountSet, ProjectMountRoot},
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
    any(feature = "integration-vm", feature = "integration-jail")
))]
mod platform_tests;
mod process;
pub(super) use process::Process;
#[cfg(all(test, target_os = "linux"))]
mod tests;

const START_LIMIT: Duration = Duration::from_secs(30);

fn boot_error(e: impl std::fmt::Display) -> SandboxError {
    SandboxError::BootFailed(e.to_string())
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
struct LaunchGrants {
    pins: PinnedMountSet,
    #[cfg(target_os = "linux")]
    folder: Option<folder::VerifiedFolder>,
}
impl LaunchGrants {
    fn guest_path(&self) -> Option<String> {
        #[cfg(target_os = "linux")]
        if let Some(folder) = &self.folder {
            return Some(folder.guest_path.clone());
        }
        None
    }
    fn send(&self, socket: std::os::unix::net::UnixDatagram, _run: &SealRun) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        if let Some(folder) = &self.folder {
            return folder.send(socket, _run);
        }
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
        select: impl FnOnce() -> Result<SealBoundary, SandboxError>,
        command: impl FnOnce(handoff::BootEndpoints) -> io::Result<Command>,
    ) -> Result<WorkerStartSealedResponse, SandboxError> {
        self.tracked_start(req, select, command).1.await
    }

    pub(crate) fn tracked_start<'a>(
        &'a self,
        req: WorkerStartSealedRequest,
        select: impl FnOnce() -> Result<SealBoundary, SandboxError> + 'a,
        command: impl FnOnce(handoff::BootEndpoints) -> io::Result<Command> + 'a,
    ) -> (
        Arc<Process>,
        impl Future<Output = Result<WorkerStartSealedResponse, SandboxError>> + 'a,
    ) {
        let (process, waiter) = Process::new();
        (
            process.clone(),
            self.launch_sealed(req, select, command, process, waiter),
        )
    }

    async fn launch_sealed(
        &self,
        req: WorkerStartSealedRequest,
        select: impl FnOnce() -> Result<SealBoundary, SandboxError>,
        command: impl FnOnce(handoff::BootEndpoints) -> io::Result<Command>,
        process: Arc<Process>,
        waiter: process::Waiter,
    ) -> Result<WorkerStartSealedResponse, SandboxError> {
        self.authorize(&req.auth, Some(&req.state_key))?;
        req.validate().map_err(SandboxError::InvalidRequest)?;
        let leased = !self.is_project_token(&req.auth);
        let authority = if leased {
            MountAuthority::Scoped
        } else {
            MountAuthority::Project
        };
        let mounts = req.seal.mounts.as_slice();
        #[cfg(target_os = "linux")]
        let folder = match mounts {
            [m] if m.kind == crate::wire::SealMountKind::Directory
                && m.read_only
                && self.folder_provider.is_some() =>
            {
                Some(m)
            }
            _ => None,
        };
        #[cfg(not(target_os = "linux"))]
        let folder: Option<&crate::wire::SealMount> = None;
        // A read lease reserves the key, never a host write footprint. All other
        // mount profiles must pass the unchanged file-grant checks.
        let files = if folder.is_some() { &[][..] } else { mounts };
        let grants = BootFileGrants::check(files, authority).map_err(|e| match e {
            MountError::Scope => SandboxError::ScopeRefused("grant writable sealed mounts".into()),
            _ => SandboxError::BoundaryUnavailable(e.to_string()),
        })?;
        let source = Source::of(&req.source);
        if source.executable.is_some() && req.build.is_none() {
            return Err(SandboxError::SourceRejected(BINARY_NEEDS_A_BUILD.into()));
        }
        let dir = self.admit_source(source.host_path)?;
        if req.build.is_some() && !crate::cli::overlay::overlay_active() {
            return Err(boot_error(LEGACY_NO_BUILD));
        }
        let reserve = || {
            let pins = self.pin_grants(grants, &dir)?;
            let labels: Vec<_> = files.iter().map(|m| PathBuf::from(&m.host_path)).collect();
            let reservation =
                self.reserve_sealed_writes(&req.auth, &req.state_key, &pins, &labels)?;
            let run = SealRun {
                vm_id: vm_id(&req.state_key),
                instance: reservation.instance(),
                seal_id: req.seal.seal_id.clone(),
            };
            Ok::<_, SandboxError>((pins, reservation, run))
        };
        let (grants, reservation, run, selected) = match folder {
            #[cfg(target_os = "linux")]
            Some(mount) => {
                let (pins, reservation, run) = reserve()?;
                let folder = self.verify_read_folder(run.clone(), mount).await?;
                process.watch_folder(&folder.health)?;
                (
                    LaunchGrants {
                        pins,
                        folder: Some(folder),
                    },
                    reservation,
                    run,
                    select()?,
                )
            }
            _ => {
                let selected = select()?;
                let (pins, reservation, run) = reserve()?;
                (
                    LaunchGrants {
                        pins,
                        #[cfg(target_os = "linux")]
                        folder: None,
                    },
                    reservation,
                    run,
                    selected,
                )
            }
        };
        let image = req
            .build
            .as_ref()
            .map(|build| {
                self.admit_build_for(&req.auth, &req.state_key, build, Some(reservation.marker()))
            })
            .transpose()?;
        source.validate(&dir, image.is_none())?;
        let path = self
            .base
            .canonicalize()
            .map_err(boot_error)?
            .join(format!(".sealed-stage-{}", uuid::Uuid::new_v4()));
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .map_err(boot_error)?;
        let scratch = RemoveOnDrop(path);
        let workload =
            crate::sealed::staging::prepare(&req, &dir, image.as_deref(), &scratch.0, selected)
                .await?;
        #[cfg(target_os = "linux")]
        let waiter =
            waiter.arm_filtered_jail(selected, grants.folder.is_some(), &workload.scratch, &run)?;
        let plan = BootPlan {
            run: run.clone(),
            selected,
            network: req.seal.network,
            workload,
            hidden_dirs: grants.pins.hidden_directories().collect(),
            filtered_guest_path: grants.guest_path(),
        };
        let input = plan.encode_frame().map_err(boot_error)?;
        let (parent, ends) = handoff::private_pair().map_err(boot_error)?;
        let mut cmd = command(ends).map_err(boot_error)?;
        cmd.kill_on_drop(true);
        // One bounded packet on a fresh empty socket. Queue it before spawn, never
        // let a child pick a label/fd, and keep the admission evidence until reap.
        parent.mounts.set_nonblocking(true).map_err(boot_error)?;
        grants.send(parent.mounts, &run).map_err(boot_error)?;
        parent.control.set_nonblocking(true).map_err(boot_error)?;
        let io = tokio::net::UnixStream::from_std(parent.control).map_err(boot_error)?;
        let (spawned, marker) = reservation.spawn_sealed(cmd, process.clone())?;
        let vm = spawned.vm.clone();
        let (stdin, teardown) = process::supervise_child(spawned, marker, waiter, grants, scratch);
        let deadline = Instant::now() + START_LIMIT;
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
                        .map_err(boot_error)
                },
                async { ready.await.map_err(boot_error) }
            )?;
            let receipt = supervisor
                .confirm(&run, selected)
                .await
                .map_err(boot_error)?;
            process.publish(supervisor)?;
            Ok(receipt)
        };
        let result = tokio::select! {
            biased;
            _ = process.cancelled() => Err(closed()),
            result = timeout_at(deadline, handshake) => result.map_err(|_| boot_error("sealed readiness timed out")).and_then(|r| r),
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

    fn pin_grants(
        &self,
        grants: BootFileGrants<'_>,
        source: &Path,
    ) -> Result<PinnedMountSet, SandboxError> {
        // The descriptor resolver inventories one project root. Do not silently use
        // an incomplete reserved-state inventory for grants across several roots.
        let root = match self.roots.as_slice() {
            [root] => root,
            roots if grants.is_empty() => roots
                .iter()
                .find(|r| source.starts_with(r))
                .ok_or_else(|| SandboxError::SourceRejected("no sealed project root".into()))?,
            _ => {
                return Err(SandboxError::BoundaryUnavailable(
                    "sealed grants require one unambiguous project root".into(),
                ));
            }
        };
        let denied = |e: MountError| SandboxError::SourceRejected(e.to_string());
        let root = ProjectMountRoot::open(root).map_err(denied)?;
        std::fs::create_dir_all(&self.base).map_err(boot_error)?;
        let base = self.base.canonicalize().map_err(boot_error)?;
        if source.starts_with(&base)
            || base.strip_prefix(source).is_ok_and(|p| {
                !p.components()
                    .any(|c| is_compose_state(c.as_os_str().as_encoded_bytes()))
            })
        {
            return Err(SandboxError::SourceRejected(
                "source overlaps manager state".into(),
            ));
        }
        let state = File::open(base).map_err(boot_error)?;
        grants.pin(&root, &[state]).map_err(denied)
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
        for slot in self
            .slots
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
        {
            if let Slot::Booted(vm) = slot
                && let Some(process) = &vm.sealed
            {
                process.stop();
            }
        }
    }
}

// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Manager-only authority. Neither directory pin enters the boot descriptor manifest.

use super::*;
use crate::folder_host::{
    PinId,
    client::{ConfirmedRead, Enrollment},
};
use crate::wire::{SealMount, SealMountKind};
use nix::fcntl::{OFlag, OpenHow, ResolveFlag, openat2};
use std::os::fd::AsRawFd;
use std::path::Component;
use tokio::io::unix::AsyncFd;

struct FolderPins {
    project: File,
    folder: File,
}
fn pin_error() -> SandboxError {
    SandboxError::BoundaryUnavailable("live-dir-v1: cannot verify project and folder pins".into())
}
fn ordinary(c: Component<'_>) -> bool {
    matches!(c, Component::Normal(n) if !is_compose_state(n.as_encoded_bytes()))
}
fn how(flags: OFlag) -> OpenHow {
    OpenHow::new()
        .flags(flags | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC)
        .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS)
}
impl FolderPins {
    fn project(path: &Path, flags: OFlag) -> io::Result<File> {
        let relative = path
            .strip_prefix("/")
            .map_err(|_| io::ErrorKind::InvalidInput)?;
        if relative.as_os_str().is_empty() || !relative.components().all(ordinary) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let slash = File::open("/")?;
        Ok(openat2(&slash, relative, how(flags))?.into())
    }
    fn open(project: &Path, label: &Path) -> Result<Self, SandboxError> {
        let name = label.file_name().ok_or_else(pin_error)?;
        if project.join(name).as_os_str() != label.as_os_str() || !ordinary(Component::Normal(name))
        {
            return Err(pin_error());
        }
        let project = Self::project(project, OFlag::O_PATH).map_err(|_| pin_error())?;
        let folder = openat2(&project, name, how(OFlag::O_PATH))
            .map_err(|_| pin_error())?
            .into();
        Ok(Self { project, folder })
    }
    fn id(file: &File) -> io::Result<PinId> {
        if !file.metadata()?.is_dir() {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        PinId::from_pin(file)
    }
}

/// Non-consuming liveness evidence, not ownership or authority. The epoll
/// descriptor becomes readable on control input/EOF or view failure, never on
/// an ordinary response to a guest read. No lease or directory can be recovered from it.
pub(super) struct Health(AsyncFd<File>);
impl Health {
    pub(super) fn live(&self) -> bool {
        let mut event = libc::pollfd {
            fd: self.0.get_ref().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one initialized descriptor; zero timeout cannot block.
        unsafe { libc::poll(&mut event, 1, 0) == 0 }
    }
    pub(super) async fn lost(&self) {
        let _ = self.0.readable().await;
    }
}

#[must_use]
pub(super) struct VerifiedFolder {
    grant: Option<(ConfirmedRead, FolderPins)>,
    health: Option<Arc<Health>>,
    pub(super) guest_path: String,
}
impl VerifiedFolder {
    /// The loss signal of this folder's lease. The caller registers every
    /// folder's health with the process (`Process::watch_folders`).
    pub(super) fn watch(&mut self, run: &SealRun) -> Result<Arc<Health>, SandboxError> {
        let (lease, _) = self.grant.as_ref().ok_or_else(closed)?;
        lease.endpoint_for(run).map_err(boot_error)?;
        let signal = lease.loss_signal().map_err(boot_error)?;
        // SAFETY: the owned epoll descriptor remains live until deregistration.
        let health = Arc::new(Health(
            unsafe { AsyncFd::register(signal) }.map_err(boot_error)?,
        ));
        self.health = Some(health.clone());
        Ok(health)
    }
    pub(super) fn send(
        &self,
        socket: std::os::unix::net::UnixDatagram,
        run: &SealRun,
    ) -> io::Result<()> {
        let (lease, _) = self.grant.as_ref().ok_or(io::ErrorKind::NotConnected)?;
        handoff::filtered::send(&socket, run, &[(&self.guest_path, lease)])
    }
    /// F6: every folder's endpoint in one `FRV2` datagram, in plan order.
    #[allow(dead_code)] // TODO(B): replaces `send`.
    pub(super) fn send_all(
        folders: &[VerifiedFolder],
        socket: &std::os::unix::net::UnixDatagram,
        run: &SealRun,
    ) -> io::Result<()> {
        let plan = folders
            .iter()
            .map(|f| {
                let (lease, _) = f.grant.as_ref().ok_or(io::ErrorKind::NotConnected)?;
                Ok((f.guest_path.as_str(), lease))
            })
            .collect::<io::Result<Vec<_>>>()?;
        handoff::filtered::send(socket, run, &plan)
    }
    pub(super) fn invalidate(&self) -> io::Result<()> {
        self.grant
            .as_ref()
            .ok_or(io::ErrorKind::NotConnected)?
            .0
            .invalidate()
    }
    pub(super) async fn drain(&mut self) -> io::Result<()> {
        self.grant
            .as_mut()
            .ok_or(io::ErrorKind::NotConnected)?
            .0
            .revoke()
            .await?;
        // The issuer has been positively waited. Dropping pins now cannot block on it.
        drop(self.grant.take());
        Ok(())
    }
}
impl Drop for VerifiedFolder {
    fn drop(&mut self) {
        if let Some((lease, pins)) = self.grant.take() {
            // Revocation on cancellation is synchronous. Waiting for an issuer that
            // failed its handshake/drain is not: never run its blocking Drop on Tokio.
            let _ = lease.invalidate();
            let cleanup = move || {
                drop(lease);
                drop(pins);
            };
            if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                runtime.spawn_blocking(cleanup);
            } else {
                std::thread::spawn(cleanup);
            }
        }
    }
}

/// The run's directory grants are exactly `labels`, in order, each read-only.
fn granted_in_order(folders: &[SealMount], labels: &[PathBuf]) -> bool {
    folders.len() == labels.len()
        && folders.iter().zip(labels).all(|(m, label)| {
            m.read_only && label.as_os_str() == std::ffi::OsStr::new(&m.host_path)
        })
}

impl WorkerVms {
    pub(crate) fn with_exact_project(mut self, project: File) -> io::Result<Self> {
        let [root] = self.roots.as_slice() else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        let expected = FolderPins::project(root, OFlag::O_PATH)?;
        if FolderPins::id(&expected)? != FolderPins::id(&project)? {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        self.project_placement = Some(project);
        Ok(self)
    }

    /// F10b: the exact project `root`, held as `project`, apart from the
    /// source root. Requires the identity of `project` to equal that of `root`.
    pub(crate) fn with_exact_placement(mut self, project: File, root: PathBuf) -> io::Result<Self> {
        let expected = FolderPins::project(&root, OFlag::O_PATH)?;
        if FolderPins::id(&expected)? != FolderPins::id(&project)? {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        self.project_placement = Some(project);
        self.exact_root = Some(root);
        Ok(self)
    }

    /// F12: one run with the publisher folders `labels`, in order, and any
    /// exact files of the mediated lane.
    pub(crate) async fn private_grants_session(
        &self,
        req: WorkerStartSealedRequest,
        labels: &[PathBuf],
        parent: tokio::net::UnixStream,
        output: tokio::net::UnixStream,
    ) -> io::Result<()> {
        self.authorize(&req.auth, Some(&req.state_key))
            .map_err(io::Error::other)?;
        let (folders, files): (Vec<_>, Vec<_>) = req
            .seal
            .mounts
            .iter()
            .cloned()
            .partition(|m| m.kind == SealMountKind::Directory);
        if !granted_in_order(&folders, labels) || req.seal.mounts.is_empty() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        // The folders view serves every folder on either boundary; the jail
        // takes the files only when it mediates each one.
        let mediated = super::jail_mediates(&files);
        self.private_folder_exchange(
            req,
            parent,
            output,
            move || match select()? {
                SealBoundary::Vm => Ok(SealBoundary::Vm),
                SealBoundary::Jail if mediated => Ok(SealBoundary::Jail),
                _ => Err(SandboxError::BoundaryUnavailable(
                    super::EXACT_FILES_NEED_VM.into(),
                )),
            },
            boot_command,
        )
        .await
    }

    pub(crate) async fn private_exact_session(
        &self,
        req: WorkerStartSealedRequest,
        parent: tokio::net::UnixStream,
        output: tokio::net::UnixStream,
    ) -> io::Result<()> {
        let mediated = super::jail_mediates(&req.seal.mounts);
        self.private_folder_exchange(
            req,
            parent,
            output,
            move || match select()? {
                SealBoundary::Vm => Ok(SealBoundary::Vm),
                SealBoundary::Jail if mediated => Ok(SealBoundary::Jail),
                _ => Err(SandboxError::BoundaryUnavailable(
                    super::EXACT_FILES_NEED_VM.into(),
                )),
            },
            boot_command,
        )
        .await
    }

    /// Explicit trusted deployment only, before accepting requests. `self` must be the
    /// sandbox adapter executable with its `__folder-host` mode. Never call from worker
    /// request parsing or autodetect a provider. Deploy in one private provisioned root.
    pub(crate) fn with_mounted_publisher(mut self) -> io::Result<(Self, PathBuf)> {
        let [project] = self.roots.as_slice() else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        let pin = FolderPins::project(project, OFlag::O_RDONLY)?;
        let (provider, name) = Enrollment::deploy(&pin)?;
        let label = project.join(name);
        self.folder_provider = Some(provider);
        Ok((self, label))
    }
    /// F12: `count` publisher folders for one run, their labels in order.
    /// The publisher serves one folder; a run of more is refused until the
    /// folder backend serves several.
    pub(crate) fn with_mounted_publishers(self, count: usize) -> io::Result<(Self, Vec<PathBuf>)> {
        match count {
            0 => Ok((self, Vec::new())),
            1 => self
                .with_mounted_publisher()
                .map(|(vms, label)| (vms, vec![label])),
            _ => Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "the folder host serves one read folder per run",
            )),
        }
    }
    #[cfg(test)]
    pub(crate) fn with_folder_provider(mut self, provider: Enrollment) -> Self {
        self.folder_provider = Some(provider);
        self
    }
    /// Every folder of one run, in plan order, from the one deployment, all
    /// or none. None is watched yet. The publisher serves one folder; more
    /// are refused (boundary unavailable) until the folder backend serves
    /// several.
    #[allow(dead_code)] // TODO(B): replaces `verify_read_folder`.
    pub(super) async fn verify_read_folders(
        &self,
        run: SealRun,
        mounts: &[&SealMount],
        uncertain: &mut bool,
        process: &Process,
    ) -> Result<Vec<VerifiedFolder>, SandboxError> {
        *uncertain = false;
        match mounts {
            [] => Ok(Vec::new()),
            [mount] => Ok(vec![
                self.verify_read_folder(run, mount, uncertain, process)
                    .await?,
            ]),
            _ => Err(SandboxError::BoundaryUnavailable(
                MountError::DirectoryAuthorityUnavailable.to_string(),
            )),
        }
    }
    pub(super) async fn verify_read_folder(
        &self,
        run: SealRun,
        mount: &SealMount,
        uncertain: &mut bool,
        process: &Process,
    ) -> Result<VerifiedFolder, SandboxError> {
        let unavailable = || {
            SandboxError::BoundaryUnavailable(MountError::DirectoryAuthorityUnavailable.to_string())
        };
        let provider = self.folder_provider.as_ref().ok_or_else(unavailable)?;
        let [project] = self.roots.as_slice() else {
            return Err(pin_error());
        };
        let label = PathBuf::from(&mount.host_path);
        let project = project.clone();
        let guest_path = mount.guest_path.clone();
        let deployed = provider.claim().map_err(|_| unavailable())?;
        let cancel = match deployed.cancellation() {
            Ok(cancel) => cancel,
            Err(_) => {
                let _ = tokio::task::spawn_blocking(move || drop(deployed)).await;
                return Err(unavailable());
            }
        };
        let attempted = Arc::new(AtomicBool::new(false));
        let sent = attempted.clone();
        let mut task = tokio::task::spawn_blocking(move || {
            if !deployed.matches_name(Path::new(label.file_name().ok_or_else(pin_error)?)) {
                return Err(pin_error());
            }
            let pins = FolderPins::open(&project, &label)?;
            let project = FolderPins::id(&pins.project).map_err(|_| pin_error())?;
            let folder = FolderPins::id(&pins.folder).map_err(|_| pin_error())?;
            sent.store(true, Ordering::Release);
            let lease = deployed
                .obtain(run.clone(), project, folder)
                .map_err(|e| SandboxError::BoundaryUnavailable(e.to_string()))?;
            Ok(VerifiedFolder {
                grant: Some((lease, pins)),
                health: None,
                guest_path,
            })
        });
        let result = tokio::select! {
            result = &mut task => { if matches!(result, Ok(Ok(_))) { cancel.disarm(); } result }
            _ = async { tokio::select! { _ = process.cancelled() => (), _ = tokio::time::sleep(START_LIMIT) => () } } => {
                process.stop();
                drop(cancel);
                task.await
            }
        };
        *uncertain = attempted.load(Ordering::Acquire);
        result.map_err(|_| unavailable())?
    }
}

#[cfg(test)]
mod tests;

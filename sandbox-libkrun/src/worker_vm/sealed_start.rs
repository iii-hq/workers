// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Direct routes of `worker.seal`: `worker::start-sealed` and `worker::seal-events`. A run
//! has one reservation, one trusted boot child and one private control stream, never a
//! reconnect. Every run the route starts is leased; a private manager session instead ends
//! with its own socket.

use super::mount_claims::ended;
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
use tokio::sync::broadcast;
use tokio::time::{Instant, timeout_at};

// Folder and exact-file admission (R10), macOS too (R8, agent C1).
#[cfg(sealed_hvf)]
mod boot_child;
#[cfg(any(target_os = "linux", sealed_hvf))]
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
#[cfg(any(target_os = "linux", sealed_hvf))]
mod proxy;
#[cfg(sealed_hvf)]
pub(super) use boot_child::{BootChild, CleanLaunch, spawn as spawn_boot};

/// What starts the boot owner. macOS: a clean spawn of this build, resumed
/// only when its cdhash equals the daemon's (`boot_child`, M1). Elsewhere
/// a `Command`.
#[cfg(sealed_hvf)]
pub(super) type BootLaunch = CleanLaunch;
#[cfg(not(sealed_hvf))]
pub(super) type BootLaunch = Command;
pub(super) use process::Process;
#[cfg(all(test, target_os = "linux"))]
mod tests;

const START_LIMIT: Duration = Duration::from_secs(30);
use crate::sealed::control::EXACT_FILES_NEED_VM;

fn boot_error(e: impl std::fmt::Display) -> SandboxError {
    SandboxError::BootFailed(e.to_string())
}
/// `exact_file::lock_databases`, off the executor (it reads every file). A
/// database that cannot be locked refuses the start. So does a writable file
/// that lost its name since its pin: SQLite deletes its journal at a commit,
/// and the guest would undo that commit from the pinned one. The check is
/// after the locks: from then on, no host SQLite commits.
#[cfg(any(target_os = "linux", sealed_hvf))]
async fn lock_databases(
    files: Vec<(File, iii_filesystem::GrantMode)>,
    slots: &[crate::sealed::boot_plan::ExactSlot],
    mounts: &[crate::wire::SealMount],
) -> Result<
    (
        Vec<(File, iii_filesystem::GrantMode)>,
        Vec<crate::sealed::exact_file::HostLock>,
    ),
    SandboxError,
> {
    use crate::sealed::exact_file::{in_use, lock_databases};
    let guests: Vec<_> = slots.iter().map(|s| s.guest_path.clone()).collect();
    let hosts: Vec<_> = guests
        .iter()
        .map(|guest| {
            let mount = mounts.iter().find(|m| m.guest_path == *guest);
            mount.map_or(guest, |m| &m.host_path).clone()
        })
        .collect();
    let refused = SandboxError::SourceRejected;
    tokio::task::spawn_blocking(move || {
        let locks = lock_databases(&files, &guests).map_err(|(i, e)| {
            let path = &hosts[i];
            refused(if in_use(&e) {
                format!(
                    "exact file {path} is an SQLite database in use on the host, by another \
                     program or another sealed worker: close it there, then start this worker again"
                )
            } else {
                format!("exact file {path}: cannot read it or take SQLite's lock on it: {e}")
            })
        })?;
        for ((file, mode), path) in files.iter().zip(&hosts) {
            if *mode == iii_filesystem::GrantMode::ReadOnly {
                continue;
            }
            match names(Path::new(path), file) {
                Ok(true) => {}
                Ok(false) => {
                    return Err(refused(format!(
                        "exact file {path} was deleted or replaced on the host during this start: \
                         close the program that uses it, make sure that the file exists, then \
                         start this worker again"
                    )));
                }
                Err(e) => return Err(refused(format!("exact file {path}: cannot check it: {e}"))),
            }
        }
        Ok((files, locks))
    })
    .await
    .map_err(boot_error)?
}

/// Whether `path` is still a name of the pinned file. The pin keeps its
/// identity from a second use, also when the file has no name left.
#[cfg(any(target_os = "linux", sealed_hvf))]
fn names(path: &Path, pin: &File) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let pin = pin.metadata()?;
    match std::fs::symlink_metadata(path) {
        Ok(m) => Ok((m.dev(), m.ino()) == (pin.dev(), pin.ino())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}
/// The jail's own refusal of a raw file grant keeps the manager's S305; a
/// failed group drop gets the preflight's S300 text; every other backend
/// failure is a boot failure. Any failure drops the signed door's cached
/// readiness and the jail's cached probe: a boot owner's door refusal is
/// seen by the next readiness and the next `adapter::info`.
fn start_error(e: crate::sealed::supervisor::Error) -> SandboxError {
    use crate::sealed::control::{Error, StartupFailure};
    #[cfg(target_os = "linux")]
    crate::sealed::door::forget_readiness();
    crate::sandbox_daemon::jail::forget_probe();
    match e {
        #[cfg(target_os = "linux")]
        crate::sealed::supervisor::Error::Control(Error::Startup(StartupFailure::GroupsDrop)) => {
            boot_error(crate::cli::sealed_jail::groups::launch_failure())
        }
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
/// (Linux). Every directory is a folder of the run's proxy, so the file
/// grants hold no directory; this gate is the second check.
fn jail_mediates(mounts: &[crate::wire::SealMount]) -> bool {
    cfg!(target_os = "linux")
        && mounts
            .iter()
            .all(|m| m.kind == crate::wire::SealMountKind::File)
}

/// The run's folders and exact files (R7 rev 3): every directory mount is
/// a folder of the run's proxy, read-only or writable, in mount order; every
/// other mount is an exact file. No count cap: the host is the limit.
fn admitted_mounts(
    mounts: &[crate::wire::SealMount],
) -> (Vec<&crate::wire::SealMount>, Vec<crate::wire::SealMount>) {
    use crate::wire::SealMountKind::Directory;
    let (folders, files): (Vec<_>, Vec<_>) = mounts.iter().partition(|m| m.kind == Directory);
    (folders, files.into_iter().cloned().collect())
}
/// Each folder's slot in the plan, in mount order, in its own mode.
/// B3: no folder or exact file of the run is, or is inside, the pinned
/// `package` (a package source's folder and `.iii/workers`); the proxy
/// hides it. Nothing to check for any other source.
#[cfg(any(target_os = "linux", sealed_hvf))]
fn outside_package(
    admitted: Option<&mut proxy::AdmittedFolders>,
    pins: &Pins,
    package: &[crate::sealed::mounts::ObjectIdentity],
) -> Result<(), SandboxError> {
    if package.is_empty() {
        return Ok(());
    }
    if let Some(admitted) = admitted {
        admitted.reserve_package(package)?;
    }
    if let Pins::Exact(eligible) = pins
        && eligible
            .chains()
            .iter()
            .any(|chain| chain.iter().any(|id| package.contains(id)))
    {
        return Err(SandboxError::SourceRejected(
            "an exact file grant is inside the worker's package".into(),
        ));
    }
    Ok(())
}

fn folder_slots(folders: &[&crate::wire::SealMount]) -> Vec<crate::sealed::boot_plan::FolderSlot> {
    folders
        .iter()
        .map(|m| crate::sealed::boot_plan::FolderSlot {
            guest_path: m.guest_path.clone(),
            read_only: m.read_only,
        })
        .collect()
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

/// Why neither backend runs here: each one's first failed check, and the
/// delegated cgroup's error when it is missing (both need it).
#[derive(Debug, Default, PartialEq, Eq)]
struct Missing {
    vm: String,
    jail: String,
    cgroup: Option<String>,
}

/// The backend a sealed start selects. With the jail, `vm` is the VM's
/// first failed check: why the run is not in a VM
/// (`adapter::info.seal_vm_unavailable`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Backend {
    selected: SealBoundary,
    vm: Option<String>,
}

/// The VM, else the jail.
#[cfg(target_os = "linux")]
fn backend() -> Result<Backend, Missing> {
    backend_from(
        crate::cli::sealed_vm::unavailable(),
        crate::cli::sealed_jail::unavailable,
        || {
            crate::sealed::cgroup::delegated()
                .err()
                .map(|e| e.to_string())
        },
    )
}

/// macOS on Apple Silicon: the VM on Hypervisor.framework, the one sealed
/// boundary there. `vm`: the first failed check of `sealed_vm::unavailable`.
#[cfg(sealed_hvf)]
fn backend() -> Result<Backend, Missing> {
    vm_only(crate::cli::sealed_vm::unavailable())
}

/// [`backend`] on a host with no jail and no delegated cgroup: the VM when
/// its first failed check is `None`, else that check and `jail: needs Linux`.
#[cfg(any(sealed_hvf, all(test, target_os = "linux")))]
fn vm_only(vm: Option<String>) -> Result<Backend, Missing> {
    backend_from(vm, || Some("needs Linux".into()), || None)
}

/// [`backend`] from the VM's first failed check (`None`: it runs), and the
/// jail's and the delegated cgroup's checks, each run only when needed.
#[cfg(any(target_os = "linux", sealed_hvf))]
fn backend_from(
    vm: Option<String>,
    jail: impl FnOnce() -> Option<String>,
    cgroup: impl FnOnce() -> Option<String>,
) -> Result<Backend, Missing> {
    let Some(vm) = vm else {
        return Ok(Backend {
            selected: SealBoundary::Vm,
            vm: None,
        });
    };
    let Some(jail) = jail() else {
        return Ok(Backend {
            selected: SealBoundary::Jail,
            vm: Some(vm),
        });
    };
    Err(Missing {
        vm,
        jail,
        cgroup: cgroup(),
    })
}
/// No sealed backend: the VM needs KVM on Linux or Hypervisor.framework on
/// Apple Silicon (this adapter's macOS microVMs), the jail needs Linux.
#[cfg(not(any(target_os = "linux", sealed_hvf)))]
fn backend() -> Result<Backend, Missing> {
    Err(Missing {
        vm: if cfg!(target_os = "macos") {
            "needs Apple Silicon"
        } else {
            "needs Linux or a Mac with Apple Silicon"
        }
        .into(),
        jail: "needs Linux".into(),
        cgroup: None,
    })
}

const MODE_OFF: &str = "worker.seal needs the overlay rootfs mode: III_ROOTFS_MODE turns it off";
const NO_INIT: &str =
    "worker.seal needs the overlay rootfs mode: this build has no embedded iii-init";

/// `adapter::info.seal_unavailable` and the start's refusal, one line per
/// cause: the rootfs mode (a sealed start stages in the overlay mode only),
/// then `vm: `, `jail: ` and `cgroup: `. A backend that fails only on the
/// delegated cgroup points at the `cgroup` line. Empty = nothing stops it.
fn reasons(mode_off: bool, no_init: bool, backend: Option<&Missing>) -> Vec<String> {
    let mut lines: Vec<String> = [(mode_off, MODE_OFF), (no_init, NO_INIT)]
        .into_iter()
        .filter(|&(missing, _)| missing)
        .map(|(_, line)| line.to_string())
        .collect();
    if let Some(m) = backend {
        for (name, why) in [("vm", &m.vm), ("jail", &m.jail)] {
            lines.push(if Some(why) == m.cgroup.as_ref() {
                format!("{name}: needs the delegated cgroup (see cgroup)")
            } else {
                format!("{name}: {why}")
            });
        }
        lines.extend(m.cgroup.as_ref().map(|e| format!("cgroup: {e}")));
    }
    lines
}

/// The one source for `adapter::info` and a sealed start: the backend, or
/// every reason why not.
fn readiness() -> Result<Backend, Vec<String>> {
    let backend = backend();
    let why = reasons(
        !crate::cli::overlay::overlay_enabled(),
        !iii_filesystem::init::has_init(),
        backend.as_ref().err(),
    );
    match backend {
        Ok(selected) if why.is_empty() => Ok(selected),
        _ => Err(why),
    }
}

fn select() -> Result<SealBoundary, SandboxError> {
    readiness().map(|backend| backend.selected).map_err(|why| {
        SandboxError::BoundaryUnavailable(format!(
            "no supported sealed worker backend: {}",
            why.join("; ")
        ))
    })
}

/// The jail launcher refuses supplementary groups it cannot drop: name them
/// before any admission, pin or spawn. `host`: the host's backend (`readiness`, as
/// `select`), since the run's selection comes after admission.
#[cfg(target_os = "linux")]
fn jail_groups(
    host: Option<SealBoundary>,
    refusal: impl FnOnce() -> Option<String>,
) -> Result<(), SandboxError> {
    if host == Some(SealBoundary::Jail)
        && let Some(why) = refusal()
    {
        return Err(boot_error(why));
    }
    Ok(())
}

/// Lib tests run on any host: there a test sets the host's backend.
#[cfg(all(test, target_os = "linux"))]
static TEST_HOST: std::sync::Mutex<Option<SealBoundary>> = std::sync::Mutex::new(None);

#[cfg(target_os = "linux")]
fn host_backend() -> Option<SealBoundary> {
    #[cfg(test)]
    if let Some(host) = *TEST_HOST.lock().unwrap() {
        return Some(host);
    }
    readiness().ok().map(|backend| backend.selected)
}

/// `adapter::info` advertises `worker.seal` exactly where this selects a backend.
pub(super) fn supported() -> bool {
    select().is_ok()
}

/// Why `select` refuses here; `None` when it selects a backend.
pub(super) fn unavailable() -> Option<Vec<String>> {
    readiness().err()
}

/// From one readiness: [`unavailable`], and when `select` takes the jail,
/// why not the VM (the text of its `vm: ` line, which `unavailable` would
/// give without the jail).
pub(super) fn unavailable_and_vm() -> (Option<Vec<String>>, Option<String>) {
    split(readiness())
}

fn split(readiness: Result<Backend, Vec<String>>) -> (Option<Vec<String>>, Option<String>) {
    match readiness {
        Ok(backend) => (None, backend.vm),
        Err(why) => (Some(why), None),
    }
}

fn boot_command(ends: handoff::BootEndpoints) -> io::Result<BootLaunch> {
    #[cfg(target_os = "linux")]
    let dev_key = crate::sealed::door::dev_key_env();
    #[cfg(not(target_os = "linux"))]
    let dev_key = None;
    boot_command_with(ends, dev_key)
}

/// macOS: a clean spawn of this build with an empty environment; in test
/// and dev builds the P42 watchdog knob passes on.
#[cfg(sealed_hvf)]
fn boot_command_with(
    ends: handoff::BootEndpoints,
    dev_key: Option<(&'static str, std::ffi::OsString)>,
) -> io::Result<BootLaunch> {
    let mut env: Vec<(std::ffi::OsString, std::ffi::OsString)> = dev_key
        .into_iter()
        .map(|(key, value)| (key.into(), value))
        .collect();
    #[cfg(debug_assertions)]
    if let Some(mib) = std::env::var_os(crate::sealed::limits::OVERHEAD_ENV) {
        env.push((crate::sealed::limits::OVERHEAD_ENV.into(), mib));
    }
    Ok(CleanLaunch { ends, env })
}

/// [`boot_command`] with the dev key variable to pass (`None`: none).
#[cfg(not(sealed_hvf))]
fn boot_command_with(
    ends: handoff::BootEndpoints,
    dev_key: Option<(&'static str, std::ffi::OsString)>,
) -> io::Result<Command> {
    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.env_clear().arg("__sealed-boot");
    let (control, mounts) = ends.attach_to_boot(&mut cmd)?;
    cmd.arg("--control-fd")
        .arg(control.to_string())
        .arg("--mounts-fd")
        .arg(mounts.to_string());
    // The signed door: the daemon's one `vmm` image (its pages are shared by
    // every VMM), and in a dev build the dev key the daemon signs with.
    #[cfg(target_os = "linux")]
    crate::sealed::door::attach_vmm_image(cmd.as_std_mut());
    if let Some((key, value)) = dev_key {
        cmd.env(key, value);
    }
    Ok(cmd)
}

/// Authority retained in the trusted waiter, never serialized into the plan.
enum Pins {
    #[cfg(any(target_os = "linux", sealed_hvf))]
    Released,
    Direct(PinnedMountSet),
    #[cfg(any(target_os = "linux", sealed_hvf))]
    Exact(crate::sealed::mounts::mediated::EligibleFiles),
}
impl std::ops::Deref for Pins {
    type Target = PinnedMountSet;
    fn deref(&self) -> &Self::Target {
        match self {
            #[cfg(any(target_os = "linux", sealed_hvf))]
            Self::Released => unreachable!("released pins"),
            Self::Direct(p) => p,
            #[cfg(any(target_os = "linux", sealed_hvf))]
            Self::Exact(e) => e.pins(),
        }
    }
}
struct LaunchGrants {
    pins: Pins,
    #[cfg(any(target_os = "linux", sealed_hvf))]
    exact: Option<Arc<crate::sealed::exact_file::Owner>>,
    /// The run's one folder proxy (R9).
    #[cfg(any(target_os = "linux", sealed_hvf))]
    folders: Option<proxy::FolderProxy>,
    /// The proxy's TreeFs stream, until `send` hands it to the boot child.
    #[cfg(any(target_os = "linux", sealed_hvf))]
    tree: Option<std::os::unix::net::UnixStream>,
    /// macOS: this side's copies of the sent streams (the TreeFs stream,
    /// the exact lanes), until the boot owner has them. XNU's unix-socket
    /// collector flushes a socket that only a queued message holds (its
    /// reader then sees EOF), so none may be in flight alone.
    #[cfg(sealed_hvf)]
    sent: Vec<std::os::unix::net::UnixStream>,
}
#[cfg(any(target_os = "linux", sealed_hvf))]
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

/// One mediated grant of a run, as its revoke order sees it. A drained
/// grant is released; one that did not drain stays for the retained set.
#[cfg(any(target_os = "linux", sealed_hvf))]
trait RunGrant {
    /// Unordered: end it at once, without waiting.
    fn end_now(&mut self);
    /// Ordered: revoke it and wait for its service. `true` once drained.
    fn revoke_and_wait(&mut self) -> impl Future<Output = bool> + Send;
}
#[cfg(any(target_os = "linux", sealed_hvf))]
impl RunGrant for Option<Arc<crate::sealed::exact_file::Owner>> {
    fn end_now(&mut self) {
        if let Some(owner) = self {
            let _ = owner.revoke();
        }
    }
    async fn revoke_and_wait(&mut self) -> bool {
        let Some(owner) = self.clone() else {
            return true;
        };
        let drained = tokio::task::spawn_blocking(move || owner.revoke().and(owner.drain()))
            .await
            .is_ok_and(|r| r.is_ok());
        if drained {
            self.take();
        }
        drained
    }
}
#[cfg(any(target_os = "linux", sealed_hvf))]
impl RunGrant for Option<proxy::FolderProxy> {
    fn end_now(&mut self) {
        if let Some(proxy) = self {
            let _ = proxy.revoke();
        }
    }
    async fn revoke_and_wait(&mut self) -> bool {
        let Some(mut proxy) = self.take() else {
            return true;
        };
        // A second revoke after `end_now` changes nothing; `drain` decides.
        let _ = proxy.revoke();
        proxy.drain().await.is_ok()
    }
}
/// After the guest ended (on the jail, after the drain witness): the exact
/// owner, then the folder proxy. Both are attempted; drained only if both are.
#[cfg(any(target_os = "linux", sealed_hvf))]
async fn drain_in_order<E: RunGrant + Send, F: RunGrant + Send>(
    exact: &mut E,
    folders: &mut F,
) -> bool {
    let exact = exact.revoke_and_wait().await;
    let folders = folders.revoke_and_wait().await;
    exact && folders
}
/// Provider loss, escalation or a VM stop: every grant ends at once.
#[cfg(any(target_os = "linux", sealed_hvf))]
fn invalidate_all<E: RunGrant, F: RunGrant>(exact: &mut E, folders: &mut F) {
    exact.end_now();
    folders.end_now();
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
    fn end_now(&mut self) {
        self.record("end");
    }
    async fn revoke_and_wait(&mut self) -> bool {
        self.record("drain");
        self.drains
    }
}

impl LaunchGrants {
    async fn drain(&mut self) -> bool {
        #[cfg(any(target_os = "linux", sealed_hvf))]
        return drain_in_order(&mut self.exact, &mut self.folders).await;
        #[cfg(not(any(target_os = "linux", sealed_hvf)))]
        true
    }
    #[cfg(any(target_os = "linux", sealed_hvf))]
    fn invalidate(&mut self) {
        invalidate_all(&mut self.exact, &mut self.folders);
    }
    /// R5, on one fresh socket: `FRV3` with the proxy's stream, then `EFM1`
    /// with the exact files. A run with neither sends `MFD1` alone.
    fn send(
        &mut self,
        socket: std::os::unix::net::UnixDatagram,
        run: &SealRun,
        folders: &[crate::sealed::boot_plan::FolderSlot],
        exact: Option<(&[crate::sealed::boot_plan::ExactSlot], &ExactChannels)>,
    ) -> io::Result<()> {
        #[cfg(any(target_os = "linux", sealed_hvf))]
        if self.tree.is_some() || exact.is_some() {
            // Only the boot child keeps the stream: its end is the proxy's EOF.
            if let Some(stream) = self.tree.take() {
                handoff::filtered::send_tree(&socket, run, folders, &stream)?;
                #[cfg(sealed_hvf)]
                self.sent.push(stream);
            }
            if let Some((slots, channels)) = exact {
                handoff::exact::send(&socket, run, slots, channels)?;
            }
            return Ok(());
        }
        #[cfg(not(any(target_os = "linux", sealed_hvf)))]
        let _ = (run, folders, exact);
        handoff::send_mounts(socket, &self.pins)
    }
}

#[cfg(any(target_os = "linux", sealed_hvf))]
use handoff::exact::Channels as ExactChannels;
/// No exact-file channels off Linux: `send` always gets `None`.
#[cfg(not(any(target_os = "linux", sealed_hvf)))]
type ExactChannels = std::convert::Infallible;

/// A refused grant of the Direct route: S501, or on macOS S305 for a
/// grant macOS privacy (TCC) keeps or one off a local APFS volume.
fn mount_refusal(e: MountError) -> SandboxError {
    #[cfg(target_os = "macos")]
    match e {
        MountError::PrivacyProtected => return SandboxError::PrivacyProtected(e.to_string()),
        MountError::NotLocalApfs => return SandboxError::UnsupportedFilesystem(e.to_string()),
        _ => {}
    }
    SandboxError::SourceRejected(e.to_string())
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn a_direct_grant_macos_keeps_or_off_apfs_is_s305() {
    use crate::sandbox_daemon::errors::SandboxErrorCode;
    for (e, code) in [
        (MountError::PrivacyProtected, SandboxErrorCode::S305),
        (MountError::NotLocalApfs, SandboxErrorCode::S305),
        (MountError::SharedAcl, SandboxErrorCode::S501),
        (MountError::OutsideRoot, SandboxErrorCode::S501),
    ] {
        let refused = mount_refusal(e);
        assert_eq!(refused.code(), code, "{e:?}");
        assert!(refused.to_string().contains(&e.to_string()), "{refused}");
    }
}

impl WorkerVms {
    pub(crate) async fn start_sealed(
        &self,
        req: WorkerStartSealedRequest,
    ) -> Result<WorkerStartSealedResponse, SandboxError> {
        self.start_sealed_with(req, select, boot_command).await
    }

    async fn start_sealed_with(
        &self,
        req: WorkerStartSealedRequest,
        select: impl FnOnce() -> Result<SealBoundary, SandboxError> + Send + 'static,
        command: impl FnOnce(handoff::BootEndpoints) -> io::Result<BootLaunch> + Send + 'static,
    ) -> Result<WorkerStartSealedResponse, SandboxError> {
        let receipt = self.tracked_start(req, select, command).1.await?;
        // The route's caller can die, whatever its token: a run nothing follows
        // stops after the grace. Armed before the receipt leaves, so the caller's
        // log follower holds it from its first call.
        if let Ok(Slot::Booted(vm)) = self.lookup(&receipt.run.vm_id, receipt.run.instance.get()) {
            self.lease_sealed(vm, &receipt.run.vm_id);
        }
        Ok(receipt)
    }

    /// Leave a sealed run to its lease, once.
    fn lease_sealed(&self, vm: Arc<Vm>, vm_id: &str) {
        if !vm.leased.swap(true, Ordering::SeqCst) {
            tokio::spawn(lease(vm, vm_id.to_string(), self.lease_grace));
        }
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
        C: FnOnce(handoff::BootEndpoints) -> io::Result<BootLaunch> + Send + 'static,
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
        command: impl FnOnce(handoff::BootEndpoints) -> io::Result<BootLaunch> + Send + 'static,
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
        command: impl FnOnce(handoff::BootEndpoints) -> io::Result<BootLaunch> + Send + 'static,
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
        // R7 rev 3: no count cap; the host is the limit.
        attempting!(FileGrant);
        // Every directory is a folder of the run's proxy, read-only or
        // writable (R7 rev 3); the proxy admits each host folder (R10). The
        // exact files pass the unchanged file-grant checks.
        let (folders, files) = admitted_mounts(mounts);
        let folder_slots = folder_slots(&folders);
        // Only a project token grants a writable mount, folder or file.
        if authority == MountAuthority::Scoped && mounts.iter().any(|m| !m.read_only) {
            return Err(SandboxError::ScopeRefused(
                "grant writable sealed mounts".into(),
            ));
        }
        let grants = BootFileGrants::check(&files, authority).map_err(|e| match e {
            MountError::Scope => SandboxError::ScopeRefused("grant writable sealed mounts".into()),
            _ => SandboxError::BoundaryUnavailable(e.to_string()),
        })?;
        // The jail's group rule, before any admission or pin.
        attempting!(BoundarySelection);
        #[cfg(target_os = "linux")]
        jail_groups(host_backend(), crate::cli::sealed_jail::groups::refusal)?;
        // Rev 3.3: the run's descriptors, then R10 for every folder, before
        // backend selection. The pins go to the proxy unchanged.
        #[cfg(any(target_os = "linux", sealed_hvf))]
        let mut admitted = if folders.is_empty() {
            None
        } else {
            attempting!(FolderEnrollment);
            Some(self.admit_run_folders(&folders, files.len())?)
        };
        // Rev 3.4, the managed route: the exact files by the host folder
        // rules, before backend selection as the folders.
        #[cfg(any(target_os = "linux", sealed_hvf))]
        let managed = {
            attempting!(FileGrant);
            self.admit_managed_files(&grants)?
        };
        #[cfg(not(any(target_os = "linux", sealed_hvf)))]
        let managed = None;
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
        // Before any pin or process: the boundary takes every grant kind of
        // the run, or the start is refused. Never fall back.
        attempting!(BoundarySelection);
        let selected = select()?;
        takes_files(selected, &files)?;
        attempting!(SourceAdmission);
        let (source_fd, pins) = self
            .pin_grants(grants, &dir, !mounts.is_empty(), managed, &process)
            .await?;
        // B3: the folders and the managed files were admitted against the
        // packages as listed then; check them against the package as pinned.
        #[cfg(any(target_os = "linux", sealed_hvf))]
        {
            let package = source_fd
                .package_ids()
                .map_err(|e| SandboxError::SourceRejected(e.to_string()))?;
            outside_package(admitted.as_mut(), &pins, &package)?;
        }
        // Rev 3.4, before the proxy starts: a writable folder must not hold
        // an exact file (or the placement), on both routes.
        #[cfg(any(target_os = "linux", sealed_hvf))]
        if let (Some(admitted), Pins::Exact(eligible)) = (&admitted, &pins) {
            admitted.check_exact_overlap(eligible.chains())?;
        }
        let labels: Vec<_> = files.iter().map(|m| PathBuf::from(&m.host_path)).collect();
        let evidence = match &pins {
            Pins::Direct(p) => mount_claims::ReservationPins::Direct(p),
            #[cfg(any(target_os = "linux", sealed_hvf))]
            Pins::Exact(e) if e.is_host() => mount_claims::ReservationPins::Host(e),
            #[cfg(target_os = "linux")]
            Pins::Exact(e) => mount_claims::ReservationPins::Eligible(e),
            // macOS (R8): host-admitted files only (the managed route).
            #[cfg(sealed_hvf)]
            Pins::Exact(e) => mount_claims::ReservationPins::Host(e),
            #[cfg(any(target_os = "linux", sealed_hvf))]
            Pins::Released => unreachable!(),
        };
        attempting!(GenerationReservation);
        #[cfg(any(target_os = "linux", sealed_hvf))]
        let roots = match &admitted {
            Some(admitted) => admitted.writable_roots()?,
            None => vec![],
        };
        #[cfg(not(any(target_os = "linux", sealed_hvf)))]
        let roots = vec![];
        // A refused write reservation is about the run's grants, not a
        // build directory: S501 with the same reason. A fault of the
        // adapter's own state is S300 or S216 already (`state_fault`).
        let reservation = blocking(|| {
            self.reserve_sealed_generation(
                &req.auth,
                &req.state_key,
                evidence,
                &labels,
                &roots,
                Some(process.clone()),
            )
        })
        .map_err(|e| match e {
            SandboxError::BuildDirRefused(reason) => SandboxError::SourceRejected(reason),
            e => e,
        })?;
        let finished = unallocated.take().expect("single preparation owner");
        reservation.marker().retain();
        let run = SealRun {
            vm_id: vm_id(&req.state_key),
            instance: reservation.instance(),
            seal_id: req.seal.seal_id.clone(),
        };
        let mut grants = LaunchGrants {
            pins,
            #[cfg(any(target_os = "linux", sealed_hvf))]
            exact: None,
            #[cfg(any(target_os = "linux", sealed_hvf))]
            folders: None,
            #[cfg(any(target_os = "linux", sealed_hvf))]
            tree: None,
            #[cfg(sealed_hvf)]
            sent: Vec::new(),
        };
        // An abandoned task is not evidence that staging stopped writing.
        let mut scratch = PathBuf::new();
        let prepared = async {
            process.check_start()?;
            // Before any helper: the staging folder holds the records by which
            // a later adapter proves this run over (`mount_claims::ended`).
            attempting!(Staging);
            let path = self
                .base
                .canonicalize()
                .map_err(boot_error)?
                .join(ended::stage_name(reservation.marker().generation()));
            blocking(|| ended::make_stage(&path)).map_err(boot_error)?;
            scratch = path;
            // One proxy serves every folder, all or none (R9).
            #[cfg(any(target_os = "linux", sealed_hvf))]
            if let Some(admitted) = admitted {
                attempting!(FolderEnrollment);
                let helper = ended::Helper::expect(&scratch, ended::PROXY).map_err(boot_error)?;
                let (proxy, tree) = self
                    .start_folder_proxy(&run, admitted, move |pid| helper.spawned(pid))
                    .await?;
                let lease = grants.folders.insert(proxy).watch()?;
                grants.tree = Some(tree);
                process.watch_folders(&[lease])?;
            }
            process.check_start()?;
            let image = req
                .build
                .as_ref()
                .map(|build| {
                    attempting!(BuildAdmission);
                    blocking(|| {
                        self.admit_build_for(
                            &req.auth,
                            &req.state_key,
                            build,
                            Some(reservation.marker()),
                        )
                    })
                })
                .transpose()?;
            attempting!(Staging);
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
                self.home.clone(),
            )
            .await?;
            process.check_start()?;
            #[cfg(target_os = "linux")]
            waiter.arm_filtered_jail(
                selected,
                grants.folders.is_some() || matches!(grants.pins, Pins::Exact(_)),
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
                folders: folder_slots,
                mediated_files: Vec::new(),
            };
            attempting!(PrivateHandoff);
            #[cfg(any(target_os = "linux", sealed_hvf))]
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
                let (files, locks) = lock_databases(files, &plan.mediated_files, mounts).await?;
                process.check_start()?;
                let (owner, channels) =
                    crate::sealed::exact_file::Owner::new(generation, files).map_err(boot_error)?;
                owner.hold(locks);
                let ordered = waiter.order_exact(&owner, &plan.workload.scratch, &run)?;
                grants.exact = Some(Arc::new(owner));
                process.watch_exact(grants.exact.as_ref().unwrap(), ordered)?;
                Some(channels)
            } else {
                None
            };
            let input = plan.encode_frame().map_err(boot_error)?;
            let (parent, ends) = handoff::private_pair().map_err(boot_error)?;
            #[cfg_attr(sealed_hvf, allow(unused_mut))]
            let mut cmd = command(ends).map_err(boot_error)?;
            // macOS: a clean child is never killed on drop either.
            #[cfg(not(sealed_hvf))]
            cmd.kill_on_drop(process::BOOT_KILL_ON_DROP);
            #[cfg(sealed_hvf)]
            const _: () = assert!(!process::BOOT_KILL_ON_DROP);
            // Bounded packets on a fresh empty socket, in the plan's order. Queue them
            // before spawn, never let a child pick a label/fd, and keep the admission
            // evidence until reap.
            parent.mounts.set_nonblocking(true).map_err(boot_error)?;
            #[cfg(any(target_os = "linux", sealed_hvf))]
            let exact = exact_channels
                .as_ref()
                .map(|ch| (&plan.mediated_files[..], ch));
            #[cfg(not(any(target_os = "linux", sealed_hvf)))]
            let exact = None;
            grants
                .send(parent.mounts, &run, &plan.folders, exact)
                .map_err(boot_error)?;
            #[cfg(sealed_hvf)]
            grants
                .sent
                .extend(exact_channels.into_iter().flat_map(|(c, d)| [c, d]));
            parent.control.set_nonblocking(true).map_err(boot_error)?;
            let io = tokio::net::UnixStream::from_std(parent.control).map_err(boot_error)?;
            process.check_start()?;
            attempting!(ProcessSpawn);
            // Recorded before the boot owner reads its plan, the input below.
            let boot = ended::Helper::expect(&scratch, ended::BOOT).map_err(boot_error)?;
            let spawned = reservation.spawn_sealed(cmd, process.clone())?;
            boot.spawned(spawned.vm.pid.as_raw() as u32);
            Ok::<_, SandboxError>((spawned, selected, io, input))
        }
        .await;
        let (spawned, selected, io, input) = match prepared {
            Ok(v) => v,
            Err(e) => {
                let provider_lost = !process.provider_live();
                let drained = grants.drain().await;
                // No boot child will take them: close after the drain (macOS).
                #[cfg(sealed_hvf)]
                grants.sent.clear();
                // An undrained run keeps its staging folder: its records let a
                // later adapter prove the end (`mount_claims::ended`).
                let scratch_clean = drained && remove_entry(&scratch).is_ok();
                if drained {
                    drop(grants);
                } else {
                    process.retain(grants);
                }
                let clean = drained && scratch_clean && reservation.marker().release().is_ok();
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
        // macOS: closed once the handshake ends; the boot owner received the
        // stream before it installs, and from then the VMM's end is the
        // proxy's EOF, as on Linux.
        #[cfg(sealed_hvf)]
        let sent = std::mem::take(&mut grants.sent);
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
        #[cfg(sealed_hvf)]
        drop(sent);
        match result {
            Err(e) => Err(process.fail_start(e).await),
            Ok(receipt) => {
                if leased {
                    self.lease_sealed(vm, &run.vm_id);
                }
                Ok(receipt)
            }
        }
    }

    /// Rev 3.4, the managed route (no provisioned placement): each exact
    /// file by the host folder rules. `None` with no files or a placement.
    #[cfg(any(target_os = "linux", sealed_hvf))]
    fn admit_managed_files(
        &self,
        grants: &BootFileGrants<'_>,
    ) -> Result<Option<Pins>, SandboxError> {
        let (files, authority) = grants.declarations();
        // macOS (R8): no provisioned placement (a private tmpfs is Linux).
        #[cfg(target_os = "linux")]
        let placed = self.project_placement.is_some();
        #[cfg(not(target_os = "linux"))]
        let placed = false;
        if files.is_empty() || placed {
            return Ok(None);
        }
        crate::sealed::exact_file::reserve_descriptors(files.len())
            .map_err(|e| SandboxError::BoundaryUnavailable(e.to_string()))?;
        Ok(Some(Pins::Exact(self.admit_host_files(files, authority)?)))
    }

    /// `managed`: the exact files of the managed route, admitted before
    /// selection (`admit_managed_files`).
    async fn pin_grants(
        &self,
        grants: BootFileGrants<'_>,
        source: &Path,
        has_mounts: bool,
        managed: Option<Pins>,
        _process: &Process,
    ) -> Result<(PinnedSource, Pins), SandboxError> {
        let denied = mount_refusal;
        let roots = ProjectMountRoot::for_source(
            &self.roots,
            source,
            has_mounts,
            self.project_root.as_deref(),
        )
        .map_err(denied)?;
        // Review M2: the proven state folder, by its descriptor.
        let state = super::state_dir::ensure(&self.state_root, &self.base)?;
        let source = roots.pin_source(source, &state).map_err(denied)?;
        if let Some(managed) = managed {
            return Ok((source, managed));
        }
        // A package source: no grant may be or reach its folder.
        let package = source.package_state().map_err(denied)?;
        let root = roots.mount_root();
        #[cfg(target_os = "linux")]
        _process.mark_start(crate::sealed::start_failure::StartCode::FileGrant);
        #[cfg(any(target_os = "linux", sealed_hvf))]
        let (files, authority) = grants.declarations();
        // macOS (R8): the managed route only.
        #[cfg(sealed_hvf)]
        let _ = authority;
        #[cfg(sealed_hvf)]
        if !files.is_empty() {
            let managed = self.admit_managed_files(&grants)?;
            return Ok((source, managed.expect("files and no placement")));
        }
        // Both sealed boundaries mediate every exact file.
        #[cfg(target_os = "linux")]
        if !files.is_empty() {
            let Some(placement) = self.project_placement.as_ref() else {
                // The managed route, when the caller did not admit it first.
                let managed = self.admit_managed_files(&grants)?;
                return Ok((source, managed.expect("files and no placement")));
            };
            // F10b: the exact files' own project, never the source root.
            let exact_root = self
                .exact_root
                .as_deref()
                .or(self.project_root.as_deref())
                .or(self.roots.first().map(PathBuf::as_path))
                .ok_or_else(|| denied(MountError::OutsideRoot))?;
            let root = ProjectMountRoot::open(exact_root).map_err(denied)?;
            let mut other = Vec::new();
            // `None` only in test constructors: `from_env` always sets it.
            if let Some(home) = self.home.as_ref() {
                other.push(File::open(home).map_err(boot_error)?);
                for path in [home.join(".iii"), home.join(".iii/cache")] {
                    match File::open(path) {
                        Ok(fd) => other.push(fd),
                        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                        Err(e) => return Err(boot_error(e)),
                    }
                }
            }
            let token = self.token.as_deref().ok_or(SandboxError::Unauthorized)?;
            // Review C14: a record of an earlier session reserves its folder
            // too. Round 2: a name that is gone, or is no folder (a link, a
            // FIFO, a file: ENOTDIR, ELOOP), holds no pinned file. O_PATH:
            // no FIFO blocks. An unproven record is a hint: it refuses only
            // a containment with the placement by identity, never by its
            // device. Each refusal names the VM.
            for (id, dir, proven) in reserved_build_dirs(&state, token)? {
                use nix::{errno::Errno, fcntl::OFlag};
                use std::os::unix::fs::MetadataExt;
                let flags =
                    OFlag::O_PATH | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
                let named = |e: SandboxError| mount_claims::of_record(&id, e);
                let fd = match nix::fcntl::open(&dir, flags, nix::sys::stat::Mode::empty()) {
                    Ok(fd) => File::from(fd),
                    Err(Errno::ENOTDIR | Errno::ELOOP) => continue,
                    Err(_) if !proven || mount_claims::gone(&dir) => continue,
                    Err(e) => return Err(named(boot_error(e))),
                };
                match crate::sealed::mounts::require_disjoint(placement, &fd) {
                    Err(MountError::Reserved) => return Err(named(denied(MountError::Reserved))),
                    Err(e) if proven => return Err(named(denied(e))),
                    _ if !proven => continue,
                    _ => (),
                }
                // A proven folder by the placement's rule for reserved state:
                // on another device.
                let device = |f: &File| f.metadata().map(|m| m.dev()).map_err(boot_error);
                if device(&fd)? == device(placement)? {
                    return Err(named(denied(MountError::IneligiblePlacement)));
                }
                other.push(fd);
            }
            other.extend(package);
            // R2: the host is the limit. A pin and an owner copy per file.
            crate::sealed::exact_file::reserve_descriptors(files.len())
                .map_err(|e| SandboxError::BoundaryUnavailable(e.to_string()))?;
            let eligible = crate::sealed::mounts::mediated::EligibleFiles::admit(
                &root,
                Some(placement),
                files,
                authority,
                &state,
                &other,
            )
            .await
            .map_err(denied)?;
            return Ok((source, Pins::Exact(eligible)));
        }
        let mut reserved = vec![state];
        reserved.extend(roots.merged_state().map_err(denied)?);
        reserved.extend(package);
        Ok((
            source,
            Pins::Direct(grants.pin(root, &reserved).map_err(denied)?),
        ))
    }

    /// Direct adapter route; no recovery of seals from disk. A finished run answers
    /// from its final page, kept in its slot until the next start of the key.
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
        let Ok(supervisor) = process.live() else {
            return process.final_page(&req).await;
        };
        let page = supervisor.events(&req).await;
        drop(supervisor);
        // A stop or end that races the query routes it to the final page.
        match page {
            Ok(page) if process.live().is_ok() => Ok(page),
            Ok(_) | Err(crate::sealed::supervisor::Error::Closed) => process.final_page(&req).await,
            Err(e) => Err(boot_error(e)),
        }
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

/// The selection on a host whose one sealed boundary is the VM (macOS on
/// Apple Silicon): the VM or the VM's reason, never the jail, no cgroup line.
#[cfg(all(test, any(sealed_hvf, target_os = "linux")))]
mod vm_only_tests {
    use super::*;

    #[test]
    fn a_vm_only_host_selects_the_vm_or_names_its_check() {
        assert_eq!(
            vm_only(None),
            Ok(Backend {
                selected: SealBoundary::Vm,
                vm: None,
            })
        );
        assert_eq!(split(vm_only(None).map_err(|_| vec![])), (None, None));
        let entitlement = "the adapter is not signed with com.apple.security.hypervisor";
        let missing = vm_only(Some(entitlement.into())).unwrap_err();
        assert_eq!(
            missing,
            Missing {
                vm: entitlement.into(),
                jail: "needs Linux".into(),
                cgroup: None,
            }
        );
        assert_eq!(
            reasons(false, false, Some(&missing)),
            [format!("vm: {entitlement}"), "jail: needs Linux".into()]
        );
    }
}

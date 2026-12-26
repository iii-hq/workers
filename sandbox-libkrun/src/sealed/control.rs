// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Private boot control; correlation is NOT authentication. The lifecycle owner must create
//! a fresh connected pair for each reserved instance, deliver its far end only to trusted
//! boot code, and exclude both ends from worker inheritance. Never reconnect or resume.
//! Dropping a handshake (including its future) closes its owned endpoint. The owner must
//! also stop/reap on every failed or cancelled start, including an ambiguous final write.
//! A transport does not attest that an installer actually enforced anything.

#![allow(dead_code)] // Internal seam; no runtime entry point until both installers exist.

use std::future::Future;
use std::io::Cursor;
use std::sync::Arc;
use std::time::Duration;

use iii_network::seal::{DestinationFault, SealEventPage, SealJournal, SealRun};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::{Instant, timeout_at};

use crate::wire::SealBoundary;

mod events;
#[cfg(all(test, target_os = "linux"))]
mod root_step_tests;
#[cfg(test)]
mod tests;

pub(crate) use events::Next;

const FRAME_LIMIT: usize = 32 * 1024;
const HISTORY: usize = 32;
const START_LIMIT: Duration = Duration::from_secs(30);
/// Exact grants the selected boundary does not mediate. Only defensive
/// checks give it: the jail backend's refusal of a raw file grant, and the
/// manager's second check of the jail gate (`jail_mediates`).
pub(crate) const EXACT_FILES_NEED_VM: &str = "exact files require VM";
/// The VM's guest kernel command line would pass its limit (2048 bytes on
/// x86). Refused before the VMM starts, never a readiness timeout.
pub(crate) const GUEST_COMMAND_LINE: &str =
    "sealed VM guest command line exceeds the guest kernel limit; reduce grants or environment";

/// Last trusted operation attempted, never a claim of readiness. The names are
/// private wire/log identifiers; no guest strings, paths, errno text or fd values.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum VmStage {
    BootAssets,
    BootIdentity,
    KvmAccess,
    CgroupDelegation,
    Image,
    GrantPlan,
    GuestEnvironment,
    SealedNetwork,
    StagedObjects,
    MachineConfig,
    CgroupLimits,
    ChildExecEnrollment,
    Pidfd,
    CgroupMembership,
    SetupPipe,
    ChildFrame,
    /// The root step's VMM copy found inheritable or ambient capabilities.
    InheritedCapabilities,
    DescriptorInventory,
    NamespaceCreation,
    IdentityMaps,
    PrivateStageInputs,
    PrivateMountTree,
    KvmLocalPin,
    KvmBind,
    KvmMountFlags,
    ProcFdBind,
    LowerBind,
    WorkspaceBind,
    ExportBinds,
    ReadOnlyBootstrap,
    PrivilegeDrop,
    ConfinedExports,
    Seccomp,
    FilteredRoot,
    VmmBuild,
    VmmPlacement,
    VmmFirmware,
    VmmMemory,
    VmmDevices,
    VmmMachineSetup,
    VmmMachineBuild,
    VmmConfiguration,
    VmmEntry,
    GuestInstallGate,
    GuestMount,
    GuestWorkspace,
    GuestNetwork,
    GuestCommand,
    GuestResources,
}

/// Why the signed door cannot run this adapter's payload: the wire form of
/// `sealed::door::DoorUnready`, with the same variants. No path or free text:
/// the receiver renders the reason with its own adapter folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RootStepReason {
    NoDoorInBuild,
    Absent,
    UnsafeInstall,
    V1Leftovers,
    DoorTooOld,
    AdapterRevoked,
    KeyNotTrusted,
    PinnedBuildDiffers,
    SignatureMissing,
    MemfdNoexec,
    SuidDumpable,
    Seccomp,
    PayloadTooLarge(u32),
    Refused(DoorToken),
}

/// A door `check` token. It deserializes to the same token of
/// `door::KNOWN_TOKENS` (a table lookup, nothing else), else to
/// [`DoorToken::UNKNOWN`]: never to a string from the channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DoorToken(pub(crate) &'static str);

impl DoorToken {
    pub(crate) const UNKNOWN: DoorToken = DoorToken("unknown");

    fn known(token: &str) -> DoorToken {
        #[cfg(target_os = "linux")]
        if let Some(t) = crate::sealed::door::KNOWN_TOKENS
            .iter()
            .find(|t| **t == token)
        {
            return DoorToken(t);
        }
        let _ = token;
        DoorToken::UNKNOWN
    }
}

impl Serialize for DoorToken {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(self.0)
    }
}

impl<'de> Deserialize<'de> for DoorToken {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let token = std::borrow::Cow::<'de, str>::deserialize(d)?;
        Ok(DoorToken::known(&token))
    }
}

impl RootStepReason {
    /// A fault in this adapter (its door check did not run or did not answer,
    /// its file was replaced, or it is over the door's payload limit), not
    /// the host's setup: no root step helps.
    pub(crate) fn is_adapter_fault(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            crate::sealed::door::DoorUnready::from(*self).is_adapter_fault()
        }
        #[cfg(not(target_os = "linux"))]
        false
    }

    /// The S300 text: the cause, then the reason line `adapter::info` gives.
    pub(crate) fn message(&self) -> String {
        let cause = if self.is_adapter_fault() {
            "the adapter could not use the signed door"
        } else {
            "this host restricts unprivileged user namespaces"
        };
        format!("{cause}: {}", self.text())
    }

    /// The reason line, with the folder of this running adapter.
    pub(crate) fn text(&self) -> String {
        #[cfg(target_os = "linux")]
        {
            let exe = std::env::current_exe().ok();
            let folder = exe
                .as_deref()
                .and_then(std::path::Path::parent)
                .unwrap_or(std::path::Path::new("<adapter folder>"));
            crate::sealed::door::DoorUnready::from(*self).reason(folder)
        }
        #[cfg(not(target_os = "linux"))]
        String::from("root step needed")
    }
}

#[cfg(target_os = "linux")]
impl From<crate::sealed::door::DoorUnready> for RootStepReason {
    fn from(unready: crate::sealed::door::DoorUnready) -> Self {
        use crate::sealed::door::DoorUnready as U;
        match unready {
            U::NoDoorInBuild => Self::NoDoorInBuild,
            U::Absent => Self::Absent,
            U::UnsafeInstall => Self::UnsafeInstall,
            U::V1Leftovers => Self::V1Leftovers,
            U::DoorTooOld => Self::DoorTooOld,
            U::AdapterRevoked => Self::AdapterRevoked,
            U::KeyNotTrusted => Self::KeyNotTrusted,
            U::PinnedBuildDiffers => Self::PinnedBuildDiffers,
            U::SignatureMissing => Self::SignatureMissing,
            U::MemfdNoexec => Self::MemfdNoexec,
            U::SuidDumpable => Self::SuidDumpable,
            U::Seccomp => Self::Seccomp,
            U::PayloadTooLarge(mib) => Self::PayloadTooLarge(mib),
            U::Refused(token) => Self::Refused(DoorToken(token)),
        }
    }
}

#[cfg(target_os = "linux")]
impl From<RootStepReason> for crate::sealed::door::DoorUnready {
    fn from(reason: RootStepReason) -> Self {
        use RootStepReason as R;
        match reason {
            R::NoDoorInBuild => Self::NoDoorInBuild,
            R::Absent => Self::Absent,
            R::UnsafeInstall => Self::UnsafeInstall,
            R::V1Leftovers => Self::V1Leftovers,
            R::DoorTooOld => Self::DoorTooOld,
            R::AdapterRevoked => Self::AdapterRevoked,
            R::KeyNotTrusted => Self::KeyNotTrusted,
            R::PinnedBuildDiffers => Self::PinnedBuildDiffers,
            R::SignatureMissing => Self::SignatureMissing,
            R::MemfdNoexec => Self::MemfdNoexec,
            R::SuidDumpable => Self::SuidDumpable,
            R::Seccomp => Self::Seccomp,
            R::PayloadTooLarge(mib) => Self::PayloadTooLarge(mib),
            R::Refused(DoorToken(token)) => Self::Refused(token),
        }
    }
}

/// Never serialize an underlying I/O or guest error.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, thiserror::Error)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StartupFailure {
    #[error("sealed VM installation unconfirmed: {0:?}")]
    VmStage(VmStage),
    #[error("selected sealed jail could not satisfy the requested configuration")]
    JailUnsupported,
    #[error("sealed backend preparation failed before installation was confirmed")]
    Preparation,
    #[error(
        "selected sealed backend could not satisfy the requested configuration; check platform prerequisites and grant types"
    )]
    Unsupported,
    /// On a restricting host: the signed door cannot run this adapter's
    /// payload (before any exec, or the door's own refusal at its exec). The
    /// text is the reason `adapter::info` gives; an adapter fault does not
    /// read as the host's setup ([`RootStepReason::message`]).
    #[error("{}", .0.message())]
    RootStep(RootStepReason),
    #[error("sealed mount admission failed; check the private grant handoff")]
    MountAdmission,
    /// The jail got a raw exact file grant: it takes exact files only
    /// mediated.
    #[error("{}", EXACT_FILES_NEED_VM)]
    ExactFilesNeedVm,
    /// Before the VMM starts: the computed guest command line is too long.
    #[error("{}", GUEST_COMMAND_LINE)]
    GuestCommandLine,
    /// The jail could not drop the adapter's supplementary groups through
    /// `newgidmap`. The manager names them (S300).
    #[error("the jail could not drop the adapter's supplementary groups")]
    GroupsDrop,
    #[error(
        "sealed network setup failed; check destination reachability and network prerequisites"
    )]
    Network,
    /// The host has no permitted address for `seal.network[index]`, or its
    /// resolver failed. The manager adds the host (S300).
    #[error("sealed destination {index} refused: {fault}")]
    Destination { index: u16, fault: DestinationFault },
    #[error("sealed release was not acknowledged; check backend and control liveness")]
    ReleaseUnconfirmed,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum Error {
    #[error("sealed control channel lost")]
    Disconnected,
    #[error("sealed control deadline exceeded")]
    Timeout,
    #[error("invalid sealed control message or state")]
    Protocol,
    #[error("sealed restrictions not installed")]
    Installation,
    /// The boot owner's own exit after the release; never sent. With the
    /// workload's exit code when its backend kept one (`runtime::exited`).
    #[error("sealed run ended after its release")]
    Ended(Option<std::num::NonZeroU8>),
    #[error(transparent)]
    Startup(#[from] StartupFailure),
    #[error("sealed event journal incomplete")]
    Journal,
    /// P42 (macOS): the memory watchdog ended the run after its release. The
    /// boot owner sends it as its typed end record ([`Next::MemoryOver`]),
    /// then exits [`MEMORY_OVER_EXIT`].
    #[error(transparent)]
    MemoryOver(#[from] crate::sealed::limits::MemoryOver),
}

/// The boot owner's exit code after a [`Error::MemoryOver`] end (its own
/// failure, never a workload's end record).
pub(crate) const MEMORY_OVER_EXIT: u8 = 1;
type Result<T> = std::result::Result<T, Error>;

/// Report from the trusted installer, not requested settings or a spawned PID.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Installed {
    pub(crate) network_installed: bool,
    pub(crate) mounts_installed: bool,
    pub(crate) boundary_hardened: bool,
    pub(crate) boundary: SealBoundary,
}

impl Installed {
    fn check(&self) -> Result<()> {
        if self.network_installed && self.mounts_installed && self.boundary_hardened {
            Ok(())
        } else {
            Err(Error::Installation)
        }
    }
}

// External tagging also rejects duplicate discriminants. No free-form error messages,
// configuration, paths, credentials or worker output on this channel or in diagnostics.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum Frame {
    Begin(SealRun),
    Failed {
        run: SealRun,
        reason: StartupFailure,
    },
    Installed {
        run: SealRun,
        report: Installed,
    },
    Arm(SealRun),
    Armed(SealRun),
    Release(SealRun),
    Released(SealRun),
    Events(SealEventPage),
    /// The boot owner's end record: its backend ended by itself with `code`
    /// (0, or the workload's own code), and `next` is the journal's end. Sent
    /// once, after the last page, before EOF.
    Ended {
        run: SealRun,
        code: u8,
        next: u64,
    },
    /// The boot owner's typed end record of a run that the memory watchdog
    /// ended (P42, macOS): in place of `Ended`, after the last page.
    MemoryOver {
        run: SealRun,
        next: u64,
        footprint: u64,
        limit: u64,
    },
}

async fn send(io: &mut (impl AsyncWrite + Unpin), frame: &Frame) -> Result<()> {
    // A fixed writer bounds encoding too; never truncate a message to fit.
    let mut buf = vec![0; FRAME_LIMIT];
    let mut writer = Cursor::new(&mut buf[..]);
    serde_json::to_writer(&mut writer, frame).map_err(|_| Error::Protocol)?;
    let len = writer.position() as u32;
    io.write_u32(len).await.map_err(|_| Error::Disconnected)?;
    io.write_all(&buf[..len as usize])
        .await
        .map_err(|_| Error::Disconnected)?;
    io.flush().await.map_err(|_| Error::Disconnected)
}

async fn recv(io: &mut (impl AsyncRead + Unpin)) -> Result<Frame> {
    let len = io.read_u32().await.map_err(|_| Error::Disconnected)? as usize;
    if !(1..=FRAME_LIMIT).contains(&len) {
        return Err(Error::Protocol);
    }
    let mut buf = vec![0; len];
    io.read_exact(&mut buf)
        .await
        .map_err(|_| Error::Disconnected)?;
    serde_json::from_slice(&buf).map_err(|_| Error::Protocol)
}

// Only the boot owner can send this negative reply. It conveys no authority,
// even for the expected run. EOF and wrong-generation failures stay distinct.
async fn startup_reply(io: &mut (impl AsyncRead + Unpin), run: &SealRun) -> Result<Frame> {
    match recv(io).await? {
        Frame::Failed { run: r, reason } if &r == run => Err(reason.into()),
        Frame::Failed { .. } => Err(Error::Protocol),
        frame => Ok(frame),
    }
}

async fn report_failure<T>(
    io: &mut (impl AsyncWrite + Unpin),
    run: &SealRun,
    result: Result<T>,
) -> Result<T> {
    if let Err(Error::Startup(reason)) = &result {
        send(
            io,
            &Frame::Failed {
                run: run.clone(),
                reason: *reason,
            },
        )
        .await?;
    }
    result
}

async fn bounded<T>(end: Instant, f: impl Future<Output = Result<T>>) -> Result<T> {
    if Instant::now() >= end {
        return Err(Error::Timeout);
    }
    timeout_at(end, f).await.map_err(|_| Error::Timeout)?
}

fn check_run(run: &SealRun) -> Result<()> {
    // Local transport budget, not an additional public wire constraint.
    if run.vm_id.len() > 512 || run.seal_id.len() != 32 {
        return Err(Error::Protocol);
    }
    crate::wire::SealRun::try_from(run.clone())
        .map(|_| ())
        .map_err(|_| Error::Protocol)
}

/// A complete install, still suspended; NOT a start receipt. Drop to abort.
/// The parent reserves the stop/reap path and journal consumer before calling `release`.
pub(crate) struct Pending<S> {
    io: S,
    run: SealRun,
    boundary: SealBoundary,
    end: Instant,
}

pub(crate) async fn await_install<S: AsyncRead + AsyncWrite + Unpin>(
    mut io: S,
    run: SealRun,
) -> Result<Pending<S>> {
    check_run(&run)?;
    let end = Instant::now() + START_LIMIT;
    bounded(end, async move {
        send(&mut io, &Frame::Begin(run.clone())).await?;
        match startup_reply(&mut io, &run).await? {
            Frame::Installed {
                run: reported,
                report,
            } if reported == run => {
                report.check()?;
                Ok(Pending {
                    io,
                    run,
                    boundary: report.boundary,
                    end,
                })
            }
            _ => Err(Error::Protocol),
        }
    })
    .await
}

impl<S> Pending<S> {
    /// Compare with the locally selected backend while the child is still suspended.
    pub(crate) fn boundary(&self) -> SealBoundary {
        self.boundary
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> Pending<S> {
    pub(crate) async fn release(mut self) -> Result<Parent<S>> {
        bounded(self.end, async move {
            let run = self.run;
            // An arm is NOT permission to run. A replayed Installed in lieu of Armed
            // fails here before sending the only message that opens the gate.
            send(&mut self.io, &Frame::Arm(run.clone())).await?;
            if !matches!(recv(&mut self.io).await?, Frame::Armed(r) if r == run) {
                return Err(Error::Protocol);
            }
            send(&mut self.io, &Frame::Release(run.clone())).await?;
            if !matches!(startup_reply(&mut self.io, &run).await?, Frame::Released(r) if r == run) {
                return Err(Error::Protocol);
            }
            Ok(Parent {
                io: self.io,
                run,
                boundary: self.boundary,
                next: 0,
                ended: false,
            })
        })
        .await
    }
}

/// Parent receipt plus the only live receiver. Keep it in the lifecycle owner, not a PID map.
pub(crate) struct Parent<S> {
    io: S,
    run: SealRun,
    boundary: SealBoundary,
    next: u64,
    /// The end record was read: only EOF may follow.
    ended: bool,
}

impl<S> Parent<S> {
    pub(crate) fn receipt(&self) -> (&SealRun, SealBoundary) {
        (&self.run, self.boundary)
    }
}

impl<S: AsyncRead + AsyncWrite> Parent<S> {
    /// The receiver and the write side apart: shut the write side down to end
    /// the stream, and still read every page the child sent before its EOF.
    pub(crate) fn split(self) -> (Parent<tokio::io::ReadHalf<S>>, tokio::io::WriteHalf<S>) {
        let (io, write) = tokio::io::split(self.io);
        let parent = Parent {
            io,
            run: self.run,
            boundary: self.boundary,
            next: self.next,
            ended: self.ended,
        };
        (parent, write)
    }
}

/// The installer has completed the workload release. Supervise `forward` alongside the
/// owned worker; failure, cancellation or parent EOF requires stopping it.
pub(crate) struct Released<S> {
    io: S,
    run: SealRun,
    journal: Arc<SealJournal>,
}

/// `install` is cancellable, must clean up on drop, must NOT launch worker code, and must
/// install the supplied journal on the actual network boundary before reporting success.
/// Supply the expected run from trusted boot context, not by adopting the first frame.
pub(crate) async fn install_and_release<S, F, Fut, Open, Opened, Owner>(
    mut io: S,
    run: SealRun,
    install: F,
) -> Result<(Released<S>, Owner)>
where
    S: AsyncRead + AsyncWrite + Unpin,
    F: FnOnce(Arc<SealJournal>) -> Fut,
    Fut: Future<Output = Result<(Installed, Open)>>,
    Open: FnOnce() -> Opened,
    Opened: Future<Output = Result<Owner>>,
{
    check_run(&run)?;
    bounded(Instant::now() + START_LIMIT, async move {
        if !matches!(recv(&mut io).await?, Frame::Begin(r) if r == run) {
            return Err(Error::Protocol);
        }
        let journal = Arc::new(SealJournal::new(run.clone(), HISTORY).map_err(|_| Error::Journal)?);
        let installed = tokio::select! {
            biased;
            premature = io.read_u8() => return Err(if premature.is_ok() { Error::Protocol } else { Error::Disconnected }),
            result = install(journal.clone()) => result,
        };
        let (report, open_gate) = report_failure(&mut io, &run, installed).await?;
        report.check()?;
        send(&mut io, &Frame::Installed { run: run.clone(), report }).await?;
        if !matches!(recv(&mut io).await?, Frame::Arm(r) if r == run) {
            return Err(Error::Protocol);
        }
        send(&mut io, &Frame::Armed(run.clone())).await?;
        if !matches!(recv(&mut io).await?, Frame::Release(r) if r == run) {
            return Err(Error::Protocol);
        }
        if !journal.is_healthy() {
            return Err(Error::Journal);
        }
        // The trusted init's gate must have opened for this installation before reporting
        // success. On EOF, timeout or failed acknowledgment, the boot owner is dropped.
        let owner = tokio::select! {
            biased;
            premature = io.read_u8() => return Err(if premature.is_ok() { Error::Protocol } else { Error::Disconnected }),
            result = open_gate() => result,
        };
        let owner = report_failure(&mut io, &run, owner).await?;
        if !journal.is_healthy() {
            return Err(Error::Journal);
        }
        send(&mut io, &Frame::Released(run.clone())).await?;
        Ok((Released { io, run, journal }, owner))
    }).await
}

#[cfg(test)]
pub(crate) async fn install_and_wait<S, F, Fut>(
    io: S,
    run: SealRun,
    install: F,
) -> Result<Released<S>>
where
    S: AsyncRead + AsyncWrite + Unpin,
    F: FnOnce(Arc<SealJournal>) -> Fut,
    Fut: Future<Output = Result<Installed>>,
{
    let (released, ()) = install_and_release(io, run, |journal| async move {
        Ok((install(journal).await?, || async { Ok(()) }))
    })
    .await?;
    Ok(released)
}

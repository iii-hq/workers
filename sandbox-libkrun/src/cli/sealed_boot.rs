// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Dedicated trusted exec. Not a worker function or a user-facing backend selector.

use std::ffi::OsStr;
use std::io;

#[cfg(target_os = "linux")]
mod endpoints;
#[cfg(target_os = "linux")]
mod lifecycle;

/// Handle only the daemon's private boot argv. Dispatch before Tokio or tracing init.
///
/// # Safety
/// Call only once, in a fresh single-threaded exec, before opening application sockets:
/// validated inherited socket numbers transfer exclusive ownership to this process.
#[doc(hidden)]
pub unsafe fn try_sealed_boot_early() -> Option<io::Result<()>> {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(OsStr::new("__sealed-boot")) {
        return None;
    }
    #[cfg(target_os = "linux")]
    return Some((|| {
        let (control, mounts) = endpoints::parse(args)?;
        // SAFETY: same fresh-exec precondition as this entry; take validates both sockets.
        let ends = unsafe { endpoints::take(control, mounts) }?;
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(run(ends))
    })());
    #[cfg(not(target_os = "linux"))]
    Some(Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "private sealed boot is unavailable",
    )))
}

#[cfg(target_os = "linux")]
async fn run(ends: crate::sealed::handoff::Endpoints) -> io::Result<()> {
    use std::future::pending;
    use std::os::fd::AsFd;
    use std::time::Duration;

    use nix::fcntl::{FcntlArg, FdFlag, fcntl};
    use tokio::io::AsyncReadExt;
    use tokio::net::UnixStream;
    use tokio::net::unix::pipe::Receiver;

    use crate::sealed::{boot_plan::BootPlan, control::StartupFailure, handoff};
    use crate::wire::SealBoundary;

    // No blocking stdin task left alive on cancellation. This handoff must be a pipe,
    // not a terminal/regular file. Don't pass the private plan's stdin on at exec.
    let stdin = io::stdin();
    fcntl(&stdin, FcntlArg::F_SETFD(FdFlag::FD_CLOEXEC))?;
    let input = Receiver::from_owned_fd(stdin.as_fd().try_clone_to_owned()?)?;
    ends.control.set_nonblocking(true)?;
    let control = UnixStream::from_std(ends.control)?;
    let lifeline = crate::daemon_exit::take_early_lifeline()
        .map(Receiver::from_owned_fd)
        .transpose()?;
    let parent_gone = async move {
        let Some(mut pipe) = lifeline else {
            return pending::<()>().await;
        };
        // No bytes are legal on this write-never pipe. EOF, data or error: stop.
        let _ = pipe.read_u8().await;
    };
    let boot = async move {
        // Before decoding the run there is no identity for a private failure reply.
        let preparation = |_| io::Error::other(StartupFailure::Preparation);
        let plan = tokio::time::timeout(Duration::from_secs(30), BootPlan::read_frame(input))
            .await
            .map_err(|_| io::Error::other("sealed boot plan deadline exceeded"))?
            .map_err(preparation)?;
        let run = (&plan.run)
            .try_into()
            .map_err(|_| io::Error::other(StartupFailure::Preparation))?;
        lifecycle::supervise(control, run, plan.selected, move |journal| async move {
            // One bounded SCM_RIGHTS packet. receive_mounts verifies the count and
            // corroborates each declared kind, dev/inode and access against the fd.
            // No backend resource is created in this blocking task.
            let folders: Vec<String> = plan.folders.iter().map(|f| f.guest_path.clone()).collect();
            let expected_run = plan.run.clone();
            let slots = plan.mediated_files.clone();
            let selected = plan.selected;
            let mounts = tokio::task::spawn_blocking(move || {
                if folders.is_empty() && slots.is_empty() {
                    let files = handoff::receive_mounts(ends.mounts)?;
                    if selected == SealBoundary::Vm && !files.is_empty() {
                        return Err(io::Error::other(
                            "external file descriptors are not VM grants",
                        ));
                    }
                    return Ok(handoff::ReceivedGrants::Files(files));
                }
                // Both boundaries mediate every folder and exact file. The plan
                // chooses the packets, in the frozen order: FRV2, then EFM1.
                // Neither is ever read as ordinary file grants.
                let folders = if folders.is_empty() {
                    vec![]
                } else {
                    handoff::filtered::receive(&ends.mounts, &expected_run, &folders)?
                };
                let files = if slots.is_empty() {
                    None
                } else {
                    Some(handoff::exact::receive(&ends.mounts, &expected_run, slots)?)
                };
                Ok(handoff::ReceivedGrants::Mediated(handoff::MediatedGrants {
                    folders,
                    files,
                }))
            })
            .await
            .map_err(|_| StartupFailure::Preparation)?
            .map_err(|_| StartupFailure::MountAdmission)?;
            match plan.selected {
                SealBoundary::Vm => super::sealed_vm::install(plan, mounts, journal).await,
                SealBoundary::Jail => super::sealed_jail::install(plan, mounts, journal).await,
            }
            .map_err(backend_failure)
        })
        .await
        .map_err(io::Error::other)
    };
    tokio::select! {
        biased;
        _ = parent_gone => Err(io::Error::other("sealed boot parent disconnected")),
        _ = crate::daemon_exit::wait_for_shutdown_signal() => Err(io::Error::other("sealed boot cancelled")),
        result = boot => result,
    }
}

/// Never parse resolver output, child stderr, or guest gate errors. An ambiguous
/// installer error has no more authority than a failed preparation.
#[cfg(target_os = "linux")]
fn backend_failure(error: io::Error) -> crate::sealed::control::StartupFailure {
    use crate::sealed::control::StartupFailure;
    if let Some(refusal) = crate::sealed::root_step::refusal(&error) {
        return refusal;
    }
    // Typed refusals that name their cause pass through unchanged.
    match error
        .get_ref()
        .and_then(|e| e.downcast_ref::<StartupFailure>())
    {
        Some(StartupFailure::ExactFilesNeedVm) => return StartupFailure::ExactFilesNeedVm,
        Some(StartupFailure::GuestCommandLine) => return StartupFailure::GuestCommandLine,
        _ => (),
    }
    match error.kind() {
        io::ErrorKind::Unsupported => StartupFailure::Unsupported,
        io::ErrorKind::NetworkUnreachable
        | io::ErrorKind::HostUnreachable
        | io::ErrorKind::NetworkDown
        | io::ErrorKind::AddrNotAvailable => StartupFailure::Network,
        _ => StartupFailure::Preparation,
    }
}

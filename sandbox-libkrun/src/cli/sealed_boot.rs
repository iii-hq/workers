// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Dedicated trusted exec. Not a worker function or a user-facing backend selector.

use std::ffi::OsStr;
use std::io;

#[cfg(any(target_os = "linux", sealed_hvf))]
mod endpoints;
#[cfg(any(target_os = "linux", sealed_hvf))]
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
    #[cfg(any(target_os = "linux", sealed_hvf))]
    return Some((|| {
        let endpoints::Parsed {
            control,
            mounts,
            image,
            lifeline,
        } = endpoints::parse(args)?;
        // SAFETY: same fresh-exec precondition as this entry; take validates both sockets.
        let ends = unsafe { endpoints::take(control, mounts) }?;
        // macOS: the lifeline by number (a clean spawn has no environment).
        #[cfg(sealed_hvf)]
        let lifeline = Some(unsafe {
            // SAFETY: the same fresh-exec precondition; it validates the pipe.
            endpoints::take_lifeline(lifeline.ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "invalid private boot endpoints",
                )
            })?)
        }?);
        #[cfg(not(sealed_hvf))]
        let lifeline = {
            let _ = lifeline;
            crate::daemon_exit::take_early_lifeline()
        };
        // The daemon's one `vmm` image for the signed door, or none: a boot
        // owner never makes its own.
        // SAFETY: the same fresh-exec precondition; adopt validates the memfd.
        #[cfg(target_os = "linux")]
        unsafe { crate::sealed::door::adopt_vmm_image(image) }?;
        // macOS has no signed door.
        #[cfg(sealed_hvf)]
        if image.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid private boot endpoints",
            ));
        }
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(run(ends, lifeline))
    })());
    #[cfg(not(any(target_os = "linux", sealed_hvf)))]
    Some(Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "private sealed boot is unavailable",
    )))
}

/// The exit code of a boot that failed with `error`, when its run ended after
/// the release with the workload's own non-zero code; `None`: exit 1. Never 0:
/// the manager takes it as an orderly end only with the end record of that code.
#[doc(hidden)]
pub fn exit_code(error: &io::Error) -> Option<i32> {
    use crate::sealed::control::Error;
    match error.get_ref()?.downcast_ref::<Error>()? {
        Error::Ended(Some(code)) => Some(code.get().into()),
        Error::MemoryOver(_) => Some(crate::sealed::control::MEMORY_OVER_EXIT.into()),
        _ => None,
    }
}

#[cfg(any(target_os = "linux", sealed_hvf))]
async fn run(
    ends: crate::sealed::handoff::Endpoints,
    lifeline: Option<std::os::fd::OwnedFd>,
) -> io::Result<()> {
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
    let lifeline = lifeline.map(Receiver::from_owned_fd).transpose()?;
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
        // P42 (macOS, no cgroup): the memory watchdog on the VMM, from the
        // start. Over the limit, the run ends (`supervise_limited`): before
        // the release with no end record, after it with a typed end record.
        // The VMM is killed, and this process exits 1 with the `MemoryOver`
        // text on stderr (the run's console log). A VMM that cannot be
        // sampled ends the run here, with no end record.
        #[cfg(sealed_hvf)]
        let (over, unsampled) = {
            let memory_mib = plan.workload.memory_mib;
            let (failed, unsampled) = tokio::sync::oneshot::channel();
            let over = async move {
                let e = crate::sealed::limits::watch_vmm(memory_mib).await;
                let typed = e
                    .get_ref()
                    .and_then(|e| e.downcast_ref::<crate::sealed::limits::MemoryOver>())
                    .copied();
                match typed {
                    Some(over) => over,
                    None => {
                        let _ = failed.send(e);
                        pending().await
                    }
                }
            };
            (over, unsampled)
        };
        #[cfg(not(sealed_hvf))]
        let over = pending();
        let supervised = lifecycle::supervise_limited(
            control,
            run,
            plan.selected,
            over,
            move |journal| async move {
                // Bounded SCM_RIGHTS packets in the plan's order (FRV3, EFM1, or
                // MFD1 alone), each checked against the plan and the run. No
                // backend resource is created in this blocking task.
                let folders = plan.folders.clone();
                let expected_run = plan.run.clone();
                let slots = plan.mediated_files.clone();
                let selected = plan.selected;
                let mounts = tokio::task::spawn_blocking(move || {
                    handoff::receive_grants(ends.mounts, &expected_run, &folders, slots, selected)
                })
                .await
                .map_err(|_| StartupFailure::Preparation)?
                .map_err(|_| StartupFailure::MountAdmission)?;
                match plan.selected {
                    SealBoundary::Vm => {
                        let installed = super::sealed_vm::install(plan, mounts, journal).await;
                        // Fail closed: the watchdog and the reclaim need the record.
                        #[cfg(sealed_hvf)]
                        if installed.is_ok() && !crate::sealed::staging::record::vmm_recorded() {
                            return Err(StartupFailure::Preparation);
                        }
                        installed
                    }
                    #[cfg(target_os = "linux")]
                    SealBoundary::Jail => super::sealed_jail::install(plan, mounts, journal).await,
                    #[cfg(not(target_os = "linux"))]
                    SealBoundary::Jail => Err(io::Error::new(
                        io::ErrorKind::Unsupported,
                        "the sealed jail requires Linux",
                    )),
                }
                .map_err(backend_failure)
            },
        );
        #[cfg(sealed_hvf)]
        {
            tokio::select! {
                biased;
                result = supervised => result.map_err(io::Error::other),
                Ok(e) = unsampled => Err(e),
            }
        }
        #[cfg(not(sealed_hvf))]
        supervised.await.map_err(io::Error::other)
    };
    tokio::select! {
        biased;
        _ = parent_gone => Err(io::Error::other("sealed boot parent disconnected")),
        _ = crate::daemon_exit::wait_for_shutdown_signal() => Err(io::Error::other("sealed boot cancelled")),
        result = boot => result,
    }
}

/// Never parse resolver output, guest gate errors, or a child's stderr. The
/// one exception is the signed door's own refusal line, written before the
/// door's exec, which arrives here as a root-step refusal. An ambiguous
/// installer error has no more authority than a failed preparation.
#[cfg(any(target_os = "linux", sealed_hvf))]
pub(super) fn backend_failure(error: io::Error) -> crate::sealed::control::StartupFailure {
    use crate::sealed::control::StartupFailure;
    #[cfg(target_os = "linux")]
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
        Some(StartupFailure::GroupsDrop) => return StartupFailure::GroupsDrop,
        Some(&StartupFailure::Destination { index, fault }) => {
            return StartupFailure::Destination { index, fault };
        }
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

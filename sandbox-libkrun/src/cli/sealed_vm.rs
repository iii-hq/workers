//! Dedicated managed VM path. The async boot owner keeps the network policy,
//! journal and gate. The VMM subprocess receives only connected guest-facing
//! ports and the objects for this run. Never delegate to ordinary `__vm-boot`.
use crate::sealed::{boot_plan::BootPlan, handoff::ReceivedGrants, runtime::InstalledBackend};
use iii_network::seal::SealJournal;
use std::{io, sync::Arc};

#[cfg(target_os = "linux")]
use crate::sealed::control::{StartupFailure, VmStage};

// Scoped to one polled install future, not a process/thread-global last error.
// Preflight also runs outside installation; feature selection records nothing.
#[cfg(target_os = "linux")]
tokio::task_local! { static STAGE: std::cell::Cell<Option<VmStage>>; }

#[cfg(all(
    target_os = "linux",
    target_arch = "x86_64",
    target_env = "gnu",
    target_pointer_width = "64"
))]
fn attempting(stage: VmStage) {
    let _ = STAGE.try_with(|slot| slot.set(Some(stage)));
}

#[cfg(target_os = "linux")]
pub(super) async fn observe_install<T>(
    install: impl Future<Output = Result<T, StartupFailure>>,
) -> Result<T, StartupFailure> {
    STAGE
        .scope(std::cell::Cell::new(None), async {
            install.await.map_err(|failure| {
                STAGE.with(|slot| slot.get().map(StartupFailure::VmStage).unwrap_or(failure))
            })
        })
        .await
}

#[cfg(all(
    target_os = "linux",
    target_arch = "x86_64",
    target_env = "gnu",
    target_pointer_width = "64"
))]
mod linux;

fn unsupported(s: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, s.into())
}

fn prerequisites() -> io::Result<()> {
    #[cfg(all(
        target_os = "linux",
        target_arch = "x86_64",
        target_env = "gnu",
        target_pointer_width = "64"
    ))]
    {
        linux::prerequisites()
    }
    #[cfg(any(
        not(target_os = "linux"),
        not(target_arch = "x86_64"),
        not(target_env = "gnu"),
        not(target_pointer_width = "64")
    ))]
    Err(unsupported(if cfg!(target_os = "linux") {
        "no sealed VMM syscall profile for this Linux ABI"
    } else {
        "sealed VMM requires an atomic private descriptor handoff and confined device view on this platform"
    }))
}

pub(crate) fn supported() -> bool {
    prerequisites().is_ok()
}

pub(crate) async fn install(
    plan: BootPlan,
    grants: ReceivedGrants,
    journal: Arc<SealJournal>,
) -> io::Result<Box<dyn InstalledBackend>> {
    if plan.selected != crate::wire::SealBoundary::Vm {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "wrong sealed boot boundary",
        ));
    }
    prerequisites()?;
    #[cfg(all(
        target_os = "linux",
        target_arch = "x86_64",
        target_env = "gnu",
        target_pointer_width = "64"
    ))]
    {
        linux::install(plan, grants, journal).await
    }
    #[cfg(any(
        not(target_os = "linux"),
        not(target_arch = "x86_64"),
        not(target_env = "gnu"),
        not(target_pointer_width = "64")
    ))]
    {
        let _ = (grants, journal);
        Err(unsupported("sealed VMM unavailable on this platform"))
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn try_vmm_early() -> Option<i32> {
    if std::env::args_os().nth(1).as_deref() != Some(std::ffi::OsStr::new("__sealed-vmm")) {
        return None;
    }
    #[cfg(all(
        target_arch = "x86_64",
        target_env = "gnu",
        target_pointer_width = "64"
    ))]
    let result = linux::vmm();
    #[cfg(not(all(
        target_arch = "x86_64",
        target_env = "gnu",
        target_pointer_width = "64"
    )))]
    let result: io::Result<()> = Err(unsupported(
        "no sealed VMM syscall profile for this Linux ABI",
    ));
    // Never print the private plan, arguments, paths, environment or serde errors.
    Some(if result.is_ok() { 0 } else { 1 })
}

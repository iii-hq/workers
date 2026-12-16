//! Private managed backend. Platform detection never produces a receipt: only
//! the pinned, isolated PID 1 on this run's gate can complete installation.
use crate::sealed::{boot_plan::BootPlan, handoff::ReceivedGrants, runtime::InstalledBackend};
use iii_network::seal::SealJournal;
use std::{io, sync::Arc};

#[cfg(target_os = "linux")]
use crate::sealed::cgroup;
#[cfg(target_os = "linux")]
mod confine;
#[cfg(target_os = "linux")]
pub(crate) mod drain;
#[cfg(target_os = "linux")]
mod filtered;
#[cfg(target_os = "linux")]
pub(crate) use filtered::{VIEW_MODE, serve_files, serve_folders, serve_view};
#[cfg(target_os = "linux")]
#[allow(dead_code)] // Shared encoder/decoder; each endpoint uses one direction.
#[path = "../../crates/iii-init/src/jail/managed/frame.rs"]
mod frame;
#[cfg(target_os = "linux")]
mod launcher;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod owner;
#[cfg(target_os = "linux")]
mod tap;

fn unsupported(reason: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, reason.into())
}

pub(crate) fn supported() -> bool {
    #[cfg(target_os = "linux")]
    {
        cfg!(all(
            target_endian = "little",
            target_pointer_width = "64",
            any(target_arch = "x86_64", target_arch = "aarch64")
        )) && !iii_filesystem::init::JAIL_BYTES.is_empty()
            && unsafe { libc::geteuid() } != 0
            && cgroup::delegated().is_ok()
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

pub(crate) async fn install(
    plan: BootPlan,
    mounts: ReceivedGrants,
    journal: Arc<SealJournal>,
) -> io::Result<Box<dyn InstalledBackend>> {
    #[cfg(target_os = "linux")]
    {
        linux::install(plan, mounts, journal).await
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (plan, mounts, journal);
        Err(unsupported("managed jail requires Linux"))
    }
}

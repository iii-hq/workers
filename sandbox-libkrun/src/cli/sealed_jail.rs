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
pub(crate) use filtered::{VIEW_MODE, serve_files, serve_folders};
#[cfg(target_os = "linux")]
#[allow(dead_code)] // Shared encoder/decoder; each endpoint uses one direction.
#[path = "../../crates/iii-init/src/jail/managed/frame.rs"]
mod frame;
#[cfg(target_os = "linux")]
pub(crate) mod groups;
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

/// The first check that fails, or `None` when the jail can run here. The
/// last check is `cgroup::delegated()`, with its own text.
pub(crate) fn unavailable() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        if !cfg!(all(
            target_endian = "little",
            target_pointer_width = "64",
            any(target_arch = "x86_64", target_arch = "aarch64")
        )) {
            return Some("needs 64-bit little-endian x86_64 or aarch64".into());
        }
        if iii_filesystem::init::JAIL_BYTES.is_empty() {
            return Some("this build has no embedded iii-jail".into());
        }
        // SAFETY: no arguments.
        if unsafe { libc::geteuid() } == 0 {
            return Some("refuses to run as root".into());
        }
        // A host that restricts user namespaces: the door's reason, within
        // Compose's limit with the `jail: ` that `sealed_start` puts before it.
        if let Some(reason) = crate::sealed::door::unavailable(
            iii_door::Role::Jail,
            crate::sealed::door::REASON_MAX - "jail: ".len(),
        ) {
            return Some(reason);
        }
        cgroup::delegated().err().map(|e| e.to_string())
    }
    #[cfg(not(target_os = "linux"))]
    {
        Some("needs Linux".into())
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

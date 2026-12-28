// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

//! Translate manager-admitted inputs into a private launch. Authentication,
//! the state-key/build-directory claim, and source admission precede this call.
//! Never open a source or build path from the wire request here.

use std::path::Path;

use super::boot_plan::Workload;
use crate::sandbox_daemon::SandboxError;
use crate::wire::{SealBoundary, WorkerStartSealedRequest};

#[cfg(any(target_os = "linux", sealed_hvf))]
mod artifact;
#[cfg(any(target_os = "linux", sealed_hvf))]
mod header;
#[cfg(any(target_os = "linux", sealed_hvf))]
mod linux;
// Linux runs its tests (the format of every reclaim record).
#[cfg(any(sealed_hvf, all(test, target_os = "linux")))]
pub(crate) mod record;
#[cfg(any(target_os = "linux", sealed_hvf))]
pub(crate) mod snapshot;
#[cfg(all(test, any(target_os = "linux", sealed_hvf)))]
mod tests;

/// `home`: the home whose `.iii` is the adapter's own state
/// (`WorkerVms::home`); its image cache is the one a sealed start boots on.
pub(crate) async fn prepare(
    request: &WorkerStartSealedRequest,
    source_dir: super::mounts::PinnedSource,
    admitted_build: Option<&Path>,
    scratch: &Path,
    selected: SealBoundary,
    home: Option<std::path::PathBuf>,
) -> Result<Workload, SandboxError> {
    // `linux.rs` is the staging of both: macOS differs only in the file
    // walk (`snapshot`) and the lower's clone (`artifact`).
    #[cfg(any(target_os = "linux", sealed_hvf))]
    {
        linux::prepare(
            request,
            source_dir,
            admitted_build,
            scratch,
            selected,
            move || home,
        )
        .await
    }
    #[cfg(not(any(target_os = "linux", sealed_hvf)))]
    {
        let _ = (request, source_dir, admitted_build, scratch, selected, home);
        Err(SandboxError::BoundaryUnavailable(
            "private sealed staging requires Linux".into(),
        ))
    }
}

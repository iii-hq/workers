// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use std::future::Future;
use std::sync::Arc;

use iii_network::seal::{SealJournal, SealRun};
use tokio::io::{AsyncRead, AsyncWrite};

use crate::sealed::{
    control,
    limits::MemoryOver,
    runtime::{self, InstalledBackend},
};
use crate::wire::SealBoundary;

// The installer is the only injection point: in production it returns an owner only
// after positive enforcement, never on feature detection, preflight, or process spawn.
/// Tests only: the boot owner runs [`supervise_limited`].
#[cfg(test)]
pub(super) async fn supervise<S, F, Fut>(
    control: S,
    expected: SealRun,
    selected: SealBoundary,
    install: F,
) -> Result<(), control::Error>
where
    S: AsyncRead + AsyncWrite + Unpin,
    F: FnOnce(Arc<SealJournal>) -> Fut,
    Fut: Future<Output = Result<Box<dyn InstalledBackend>, control::StartupFailure>>,
{
    supervise_limited(control, expected, selected, std::future::pending(), install).await
}

/// [`supervise`], and `over` (P42, macOS: the memory watchdog), polled
/// from the start, ends the run. Before the release: the installation
/// drops (it kills the VMM) and no end record goes out. After it: the
/// backend drops (it kills the VMM), then the last page and the typed end
/// record go out.
pub(super) async fn supervise_limited<S, F, Fut>(
    control: S,
    expected: SealRun,
    selected: SealBoundary,
    over: impl Future<Output = MemoryOver>,
    install: F,
) -> Result<(), control::Error>
where
    S: AsyncRead + AsyncWrite + Unpin,
    F: FnOnce(Arc<SealJournal>) -> Fut,
    Fut: Future<Output = Result<Box<dyn InstalledBackend>, control::StartupFailure>>,
{
    use control::Error::Installation;
    let mut over = std::pin::pin!(over);
    let installing = control::install_and_release(control, expected, |journal| async move {
            let installation = install(journal);
            let mut installed = match selected {
                SealBoundary::Vm => super::super::sealed_vm::observe_install(installation).await,
                SealBoundary::Jail => installation.await.map_err(|failure| match failure {
                    control::StartupFailure::Unsupported => {
                        control::StartupFailure::JailUnsupported
                    }
                    other => other,
                }),
            }?;
            let boundary = installed.boundary();
            if boundary != selected {
                return Err(Installation);
            }
            let report = control::Installed {
                boundary,
                network_installed: true,
                mounts_installed: true,
                boundary_hardened: true,
            };
            Ok((report, move || async move {
                installed
                    .release()
                    .await
                    .map_err(|_| control::StartupFailure::ReleaseUnconfirmed)?;
                Ok(installed)
            }))
        });
    let (released, mut owner) = tokio::select! {
        biased;
        installed = installing => installed?,
        over = &mut over => return Err(control::Error::MemoryOver(over)),
    };

    // No detached forwarding/wait task. A forwarding failure drops the wait, and the
    // backend's stop-and-independent-reap guard drops, including on outer cancellation.
    // The backend's own end sends the last page and the end record first.
    let end = async move {
        let over = tokio::select! {
            biased;
            ended = owner.wait() => {
                return ended.map_err(|e| control::Error::Ended(runtime::exit_code(&e)));
            }
            over = over => over,
        };
        drop(owner);
        Err(control::Error::MemoryOver(over))
    };
    released.forward_until(end).await
}

#[cfg(test)]
mod tests;

// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use super::*;
use crate::sealed::supervisor::StopAndReap;
use tokio::sync::oneshot;

enum Phase {
    Starting,
    Ready(Arc<Supervisor>),
    Closed,
}

pub(crate) struct Process {
    #[cfg(target_os = "linux")]
    provider: std::sync::OnceLock<std::sync::Weak<folder::Health>>,
    phase: Mutex<Phase>,
    stop: watch::Sender<bool>,
    external_stop: watch::Sender<bool>,
    finished: watch::Receiver<bool>,
}

pub(super) struct Waiter {
    #[cfg(target_os = "linux")]
    jail_drain: Option<crate::cli::sealed_jail::drain::FilteredDrain>,
    stop: watch::Receiver<bool>,
    finished: watch::Sender<bool>,
}

#[cfg(target_os = "linux")]
impl Waiter {
    pub(super) fn arm_filtered_jail(
        mut self,
        boundary: SealBoundary,
        filtered: bool,
        scratch: &Path,
        run: &SealRun,
    ) -> Result<Self, SandboxError> {
        if filtered && boundary == SealBoundary::Jail {
            self.jail_drain = Some(
                crate::cli::sealed_jail::drain::FilteredDrain::arm(scratch, run)
                    .map_err(boot_error)?,
            );
        }
        Ok(self)
    }
}

impl Process {
    pub(super) fn new() -> (Arc<Self>, Waiter) {
        let (stop, receiver) = watch::channel(false);
        let (done, finished) = watch::channel(false);
        (
            Arc::new(Self {
                phase: Mutex::new(Phase::Starting),
                #[cfg(target_os = "linux")]
                provider: Default::default(),
                external_stop: watch::channel(false).0,
                stop,
                finished,
            }),
            Waiter {
                #[cfg(target_os = "linux")]
                jail_drain: None,
                stop: receiver,
                finished: done,
            },
        )
    }

    #[cfg(target_os = "linux")]
    pub(super) fn watch_folder(&self, health: &Arc<folder::Health>) -> Result<(), SandboxError> {
        if !health.live() {
            return Err(closed());
        }
        self.provider
            .set(Arc::downgrade(health))
            .map_err(|_| closed())
    }
    fn provider_live(&self) -> bool {
        #[cfg(target_os = "linux")]
        if let Some(p) = self.provider.get() {
            return p.upgrade().is_some_and(|p| p.live());
        }
        true
    }
    async fn provider_lost(&self) {
        #[cfg(target_os = "linux")]
        if let Some(p) = self.provider.get() {
            if let Some(p) = p.upgrade() {
                p.lost().await;
            }
            return;
        }
        std::future::pending().await
    }
    #[cfg(target_os = "linux")]
    pub(crate) fn stop_on_session_loss(&self) -> impl Drop + '_ {
        struct Session<'a>(&'a Process);
        impl Drop for Session<'_> {
            fn drop(&mut self) {
                self.0.stop();
            }
        }
        Session(self)
    }
    #[cfg(target_os = "linux")]
    pub(crate) async fn invalidated(&self) {
        let _ = self.stop.subscribe().wait_for(|closed| *closed).await;
    }
    pub(super) fn publish(&self, supervisor: Supervisor) -> Result<(), SandboxError> {
        let mut phase = self.phase.lock().unwrap_or_else(PoisonError::into_inner);
        if !matches!(*phase, Phase::Starting) || !self.provider_live() {
            return Err(closed());
        }
        *phase = Phase::Ready(Arc::new(supervisor));
        Ok(())
    }

    pub(super) fn live(&self) -> Result<Arc<Supervisor>, SandboxError> {
        match &*self.phase.lock().unwrap_or_else(PoisonError::into_inner) {
            Phase::Ready(s) if self.provider_live() => Ok(s.clone()),
            _ => Err(closed()),
        }
    }

    pub(super) async fn cancelled(&self) {
        let _ = self
            .external_stop
            .subscribe()
            .wait_for(|stopped| *stopped)
            .await;
    }

    pub(crate) async fn wait(&self) -> Result<(), SandboxError> {
        self.finished
            .clone()
            .wait_for(|done| *done)
            .await
            .map(|_| ())
            .map_err(|_| boot_error("sealed child reap or cleanup unconfirmed"))
    }

    pub(crate) fn ready(&self) -> bool {
        self.provider_live()
            && matches!(
                *self.phase.lock().unwrap_or_else(PoisonError::into_inner),
                Phase::Ready(_)
            )
    }

    pub(crate) fn stop(&self) {
        self.teardown();
        self.external_stop.send_replace(true);
    }

    // A boot refusal closes the run just like an explicit stop, but it must
    // not cancel the waiter about to receive the trusted, redacted reason.
    fn teardown(&self) {
        *self.phase.lock().unwrap_or_else(PoisonError::into_inner) = Phase::Closed;
        self.stop.send_replace(true);
    }
}

/// No signal by numeric PID. Only the waiter owns the tokio Child, including its kill
/// path; the supervisor can neither reap it early nor release resources by being dropped.
pub(super) fn supervise_child(
    spawned: SpawnedVm,
    marker: Marker,
    waiter: Waiter,
    grants: LaunchGrants,
    mut scratch: RemoveOnDrop,
) -> (Option<tokio::process::ChildStdin>, StopAndReap) {
    let SpawnedVm {
        vm,
        mut child,
        lifeline,
        pumps,
    } = spawned;
    let process = vm
        .sealed
        .as_ref()
        .expect("sealed spawn owns a process controller");
    let shutdown = Arc::downgrade(process);
    let stdin = child.stdin.take();
    let marker = marker.spawned();
    // On runtime shutdown or an ambiguous wait, retain on-disk state for reconciliation.
    // No live descriptors, leaked allocations or detached cleanup futures are needed.
    let staging = std::mem::take(&mut scratch.0);
    let (reaped, reap) = oneshot::channel();
    let Waiter {
        mut stop,
        finished,
        #[cfg(target_os = "linux")]
        jail_drain,
    } = waiter;
    let grace = DRAIN_GRACE;
    // Give the filtered launcher its own teardown deadline before escalating.
    // Even a confirmed wait after escalation does not replace the mount witness.
    #[cfg(target_os = "linux")]
    let grace = if jail_drain.is_some() {
        Duration::from_secs(15)
    } else {
        grace
    };
    tokio::spawn(async move {
        let process = vm.sealed.as_ref().expect("sealed child");
        let exited = tokio::select! {
            biased;
            _ = process.provider_lost() => { process.stop(); None },
            _ = stop.changed() => None,
            status = child.wait() => Some(status),
        };
        let provider_failed = !process.provider_live();
        process.teardown();
        #[cfg(target_os = "linux")]
        if let Some(folder) = &grants.folder {
            let _ = folder.invalidate();
        }
        // Close admission and the lifeline before waiting. Escalate only through
        // the owned child, even if the start/stop caller has already disappeared.
        drop(lifeline);
        let status = match exited {
            Some(status) => status,
            None => match tokio::time::timeout(grace, child.wait()).await {
                Ok(status) => status,
                Err(_) => {
                    let _ = child.start_kill();
                    child.wait().await
                }
            },
        };
        // A descendant retaining stdout must not keep a pump or its console FD alive
        // beyond the generation. Logs remain readable by pathname after the writer closes.
        let end = Instant::now() + DRAIN_GRACE;
        futures::future::join_all(pumps.map(|mut pump| async move {
            if timeout_at(end, &mut pump).await.is_err() {
                pump.abort();
                let _ = pump.await;
            }
        }))
        .await;
        vm.console
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .file
            .take();
        let Ok(status) = status else {
            tracing::error!("sealed boot child wait failed; retaining generation and staging");
            return;
        };
        vm.reaped.store(true, Ordering::SeqCst);
        #[cfg(target_os = "linux")]
        if let Some(folder) = grants.folder
            && let Err(e) = folder.drain().await
        {
            tracing::error!(error = %e, "folder issuer drain unconfirmed; retaining generation and staging");
            return;
        }
        #[cfg(target_os = "linux")]
        if let Some(witness) = jail_drain
            && witness.confirm().is_err()
        {
            tracing::error!("filtered jail unmount unconfirmed; retaining generation and staging");
            return;
        }
        drop(grants.pins);
        if let Err(e) = remove_entry(&staging) {
            tracing::error!(error = %e, "cannot retire sealed staging; retaining generation");
            return;
        }
        if !marker.finish(Some(status)) {
            tracing::error!("cannot release sealed generation; reconciliation required");
            return;
        }
        let _ = reaped.send(());
        vm.publish_exit(Some(status));
        if !provider_failed {
            finished.send_replace(true);
        }
    });
    let teardown = StopAndReap::new(
        move || {
            if let Some(p) = shutdown.upgrade() {
                p.teardown();
            }
        },
        reap,
    );
    (stdin, teardown)
}

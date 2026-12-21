// Copyright Motia LLC and/or licensed to Motia LLC under one or more
// contributor license agreements. Licensed under the Elastic License 2.0.

use super::*;
use crate::sealed::supervisor::{Ending, FINAL_PAGE_WAIT, Reaped, StopAndReap};
use tokio::sync::oneshot;

#[cfg(target_os = "linux")]
mod start_hint;

/// How long a stopped boot owner may take to end before the manager kills it.
/// On every Linux lane the owner first waits for its backend (the VMM, or the
/// jail's PID 1 and launcher), then retires the cgroup leaf for up to
/// `RETIRE_DEADLINE`. A kill during that wait leaves the leaf and fails the
/// stop, so the grace covers both.
#[cfg(target_os = "linux")]
const BOOT_STOP_GRACE: Duration =
    crate::sealed::cgroup::RETIRE_DEADLINE.saturating_add(BACKEND_EXIT);
/// The owner's budget for its backend to exit after the stop.
#[cfg(target_os = "linux")]
const BACKEND_EXIT: Duration = Duration::from_secs(5);
#[cfg(target_os = "linux")]
const _: () =
    assert!(BOOT_STOP_GRACE.as_millis() > crate::sealed::cgroup::RETIRE_DEADLINE.as_millis());
#[cfg(not(target_os = "linux"))]
const BOOT_STOP_GRACE: Duration = DRAIN_GRACE;

/// How long a read of a run that is no longer live waits for its reap: more than
/// the boot owner's whole stop budget.
const REAP_WAIT: Duration = Duration::from_secs(30);

/// A dropped waiter never kills the boot owner. The waiter holds the boot
/// owner's lifeline with its `Child`, so its drop (at the adapter's exit, the
/// SDK's runtime drops its tasks) ends the lifeline, and the boot owner stops
/// the run and retires its leaf itself. A kill there can come before the
/// retire and leave the leaf allocating: no later adapter can prove that
/// run's end. The stop's escalation (`reap_boot`) still kills. Once the
/// adapter has let go, only the boot owner's own bounds (`RETIRE_DEADLINE`)
/// and the supervisor's group kill (Compose's) end it; while it lives, a later
/// start of its key is refused and names it. macOS has no leaf: at the
/// lifeline's end the boot owner kills its VMM and leaves.
pub(super) const BOOT_KILL_ON_DROP: bool = false;

enum Phase {
    Starting,
    Ready(Arc<Supervisor>),
    Closed,
}

// The private FHR1 manager runs before tracing is configured. Carry only static
// teardown stages back through its existing stop error, never backend messages.
pub(super) type Completion = Option<Result<(), &'static str>>;

/// The loss signal of one folder lease, as the process watches it.
#[cfg(any(target_os = "linux", sealed_hvf))]
trait Liveness: Send + Sync {
    fn live(&self) -> bool;
    fn lost(&self) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send + '_>>;
}
#[cfg(any(target_os = "linux", sealed_hvf))]
impl Liveness for proxy::Lease {
    fn live(&self) -> bool {
        proxy::Lease::live(self)
    }
    fn lost(&self) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(proxy::Lease::lost(self))
    }
}

pub(crate) struct Process {
    #[cfg(target_os = "linux")]
    start_hint: std::sync::atomic::AtomicU8,
    /// Every folder lease of the run, in plan order. Weak: a lease and its
    /// end proof live with the proxy's owner and do not outlive its drain;
    /// a dropped lease reads as lost.
    #[cfg(any(target_os = "linux", sealed_hvf))]
    folders: std::sync::OnceLock<Vec<std::sync::Weak<dyn Liveness>>>,
    #[cfg(any(target_os = "linux", sealed_hvf))]
    exact_owner: std::sync::OnceLock<std::sync::Weak<crate::sealed::exact_file::Owner>>,
    #[cfg(any(target_os = "linux", sealed_hvf))]
    exact_ordered: std::sync::atomic::AtomicBool,
    #[cfg(any(target_os = "linux", sealed_hvf))]
    exact_failure: std::sync::OnceLock<watch::Receiver<bool>>,
    #[cfg(test)]
    pub(super) staging_gate: Mutex<Option<(oneshot::Sender<()>, oneshot::Receiver<()>)>>,
    undrained: Mutex<Option<LaunchGrants>>,
    ended_at: std::sync::OnceLock<u64>,
    phase: Mutex<Phase>,
    /// The final page, kept with the instance's slot until the next start of the key.
    ending: std::sync::OnceLock<Ending>,
    stop: watch::Sender<bool>,
    external_stop: watch::Sender<bool>,
    /// Set as soon as the waiter knows the end has no final page (a provider loss).
    lost_end: watch::Sender<bool>,
    finished: watch::Receiver<Completion>,
}

pub(super) struct Waiter {
    #[cfg(target_os = "linux")]
    leaf: Option<crate::cli::sealed_jail::drain::LeafDrain>,
    #[cfg(target_os = "linux")]
    jail_drain: Option<crate::cli::sealed_jail::drain::FilteredDrain>,
    stop: watch::Receiver<bool>,
    pub(super) finished: watch::Sender<Completion>,
}

#[cfg(target_os = "linux")]
impl Waiter {
    pub(super) fn arm_filtered_jail(
        &mut self,
        boundary: SealBoundary,
        filtered: bool,
        scratch: &Path,
        run: &SealRun,
    ) -> Result<(), SandboxError> {
        self.leaf = Some(
            crate::cli::sealed_jail::drain::LeafDrain::arm(scratch, run, boundary)
                .map_err(|_| boot_error("sealed-stop/cgroup-witness"))?,
        );
        if filtered && boundary == SealBoundary::Jail {
            self.jail_drain = Some(
                crate::cli::sealed_jail::drain::FilteredDrain::arm(scratch, run)
                    .map_err(boot_error)?,
            );
        }
        Ok(())
    }
    /// Exact files end in order only with the trusted boot owner's proof (the
    /// jail's drain witness), written before it closes its own copy of the
    /// lanes. The jail: its drain proof, and a stop revokes only after the
    /// launcher's unmount receipt (`true`). The VM: the same witness, armed
    /// here and written for the VMM's reap, whatever its status, or a refusal
    /// before the VMM; a stop revokes at once (`false`).
    pub(super) fn order_exact(
        &self,
        owner: &crate::sealed::exact_file::Owner,
        scratch: &Path,
        run: &SealRun,
    ) -> Result<bool, SandboxError> {
        let armed;
        let (witness, ordered) = match &self.jail_drain {
            Some(drain) => (drain, true),
            None => {
                armed = crate::cli::sealed_jail::drain::FilteredDrain::arm(scratch, run)
                    .map_err(boot_error)?;
                (&armed, false)
            }
        };
        owner
            .end_when(witness.completion().map_err(boot_error)?)
            .map_err(boot_error)?;
        Ok(ordered)
    }
}

/// macOS (R8, C2): no jail and no drain witness. The lanes end in order
/// only after the boot owner's END frame (`exact_file::end`): it writes it
/// after the VMM's reap, or for a refusal before any VMM, and only when
/// the VMM did not shut the lanes. Any other end is a provider loss, as on
/// Linux. A stop revokes at once (`false`), as the VM on Linux.
#[cfg(sealed_hvf)]
impl Waiter {
    pub(super) fn order_exact(
        &self,
        owner: &crate::sealed::exact_file::Owner,
        _scratch: &Path,
        _run: &SealRun,
    ) -> Result<bool, SandboxError> {
        owner.end_on_frame().map_err(boot_error)?;
        Ok(false)
    }
}

impl Process {
    pub(super) fn new() -> (Arc<Self>, Waiter) {
        let (stop, receiver) = watch::channel(false);
        let (done, finished) = watch::channel(None);
        (
            Arc::new(Self {
                #[cfg(target_os = "linux")]
                start_hint: std::sync::atomic::AtomicU8::new(
                    crate::sealed::start_failure::StartCode::Unclassified as u8,
                ),
                #[cfg(any(target_os = "linux", sealed_hvf))]
                exact_owner: Default::default(),
                #[cfg(any(target_os = "linux", sealed_hvf))]
                exact_ordered: Default::default(),
                #[cfg(any(target_os = "linux", sealed_hvf))]
                exact_failure: Default::default(),
                #[cfg(test)]
                staging_gate: Mutex::new(None),
                undrained: Mutex::new(None),
                ended_at: Default::default(),
                phase: Mutex::new(Phase::Starting),
                ending: Default::default(),
                #[cfg(any(target_os = "linux", sealed_hvf))]
                folders: Default::default(),
                external_stop: watch::channel(false).0,
                lost_end: watch::channel(false).0,
                stop,
                finished,
            }),
            Waiter {
                #[cfg(target_os = "linux")]
                leaf: None,
                #[cfg(target_os = "linux")]
                jail_drain: None,
                stop: receiver,
                finished: done,
            },
        )
    }

    /// Every folder lease of the run: live while all are live (an orderly
    /// end included); lost at the first loss.
    #[cfg(any(target_os = "linux", sealed_hvf))]
    pub(super) fn watch_folders(&self, healths: &[Arc<proxy::Lease>]) -> Result<(), SandboxError> {
        let healths: Vec<Arc<dyn Liveness>> = healths
            .iter()
            .map(|h| h.clone() as Arc<dyn Liveness>)
            .collect();
        self.watch_live(&healths)
    }
    #[cfg(any(target_os = "linux", sealed_hvf))]
    fn watch_live(&self, healths: &[Arc<dyn Liveness>]) -> Result<(), SandboxError> {
        if healths.is_empty() || !healths.iter().all(|h| h.live()) {
            return Err(closed());
        }
        self.folders
            .set(healths.iter().map(Arc::downgrade).collect())
            .map_err(|_| closed())
    }
    pub(super) fn interrupted_start(&self) -> SandboxError {
        #[cfg(target_os = "linux")]
        self.mark_start(if self.provider_live() {
            crate::sealed::start_failure::StartCode::Unclassified
        } else {
            crate::sealed::start_failure::StartCode::LifelineLoss
        });
        closed()
    }
    pub(super) fn check_start(&self) -> Result<(), SandboxError> {
        if *self.stop.borrow() || !self.provider_live() {
            return Err(self.interrupted_start());
        }
        Ok(())
    }
    #[cfg(any(target_os = "linux", sealed_hvf))]
    /// `ordered` (`Waiter::order_exact`): a jail run, whose stop revokes the
    /// owner only after the boot owner is reaped (the launcher's unmount
    /// receipt), never in `teardown`. Owner failure still revokes at once.
    pub(super) fn watch_exact(
        &self,
        owner: &Arc<crate::sealed::exact_file::Owner>,
        ordered: bool,
    ) -> Result<(), SandboxError> {
        self.exact_owner
            .set(Arc::downgrade(owner))
            .map_err(|_| closed())?;
        self.exact_ordered
            .store(ordered, std::sync::atomic::Ordering::Release);
        self.exact_failure
            .set(owner.failure_signal())
            .map_err(|_| closed())?;
        self.check_start()
    }
    /// The exact-file owner's sticky failure, still readable after the run's end
    /// (a revoke or the boot owner's drain proof never sets it). A folder
    /// proxy's health is not: it ends with the run.
    fn exact_failed(&self) -> bool {
        #[cfg(any(target_os = "linux", sealed_hvf))]
        if let Some(s) = self.exact_failure.get() {
            return *s.borrow();
        }
        false
    }
    /// The exact owner has not failed and every folder lease is live.
    pub(super) fn provider_live(&self) -> bool {
        #[cfg(any(target_os = "linux", sealed_hvf))]
        if self.exact_failure.get().is_some_and(|s| *s.borrow()) {
            return false;
        }
        #[cfg(any(target_os = "linux", sealed_hvf))]
        if let Some(folders) = self.folders.get() {
            return folders
                .iter()
                .all(|f| f.upgrade().is_some_and(|f| f.live()));
        }
        true
    }
    /// The first loss of any provider: the exact owner or one folder lease.
    pub(super) async fn provider_lost(&self) {
        #[cfg(any(target_os = "linux", sealed_hvf))]
        {
            let exact = async {
                match self.exact_failure.get() {
                    Some(s) if s.clone().wait_for(|failed| *failed).await.is_ok() => (),
                    _ => std::future::pending().await,
                }
            };
            let folders = async {
                let Some(folders) = self.folders.get() else {
                    return std::future::pending().await;
                };
                let Some(live) = folders
                    .iter()
                    .map(std::sync::Weak::upgrade)
                    .collect::<Option<Vec<_>>>()
                else {
                    return; // A dropped lease is a lost one.
                };
                futures::future::select_all(live.iter().map(|f| f.lost())).await;
            };
            tokio::select! { () = exact => (), () = folders => () }
        }
        #[cfg(not(any(target_os = "linux", sealed_hvf)))]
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
            return Err(self.interrupted_start());
        }
        let _ = self.ending.set(supervisor.ending());
        *phase = Phase::Ready(Arc::new(supervisor));
        Ok(())
    }

    /// The final page of a run that was live: only once its reap is confirmed, its
    /// control stream read to EOF and its end in order. No evidence while the reap is
    /// pending: a read waits for it, since a run that ends by itself is polled in that
    /// window, and a caller's timeout is no answer where S300 is a lost run.
    pub(super) async fn final_page(
        &self,
        req: &WorkerSealEventsRequest,
    ) -> Result<WorkerSealEventsResponse, SandboxError> {
        let ending = self.ending.get().ok_or_else(closed)?;
        let mut lost = self.lost_end.subscribe();
        let reaped = tokio::time::timeout(REAP_WAIT, async {
            tokio::select! {
                biased;
                _ = lost.wait_for(|lost| *lost) => false,
                result = self.wait() => result.is_ok(),
            }
        });
        if !matches!(reaped.await, Ok(true)) {
            return Err(closed());
        }
        ending
            .page(req, FINAL_PAGE_WAIT)
            .await
            .map_err(|_| closed())
    }

    /// The run's typed end, such as the memory watchdog's, for `worker::status`.
    pub(crate) fn end_reason(&self) -> Option<crate::wire::WorkerEndReason> {
        self.ending.get().and_then(Ending::reason)
    }

    /// A stop the manager asked for (`stop`), not the run's own end.
    fn stop_requested(&self) -> bool {
        *self.external_stop.borrow()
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

    pub(super) fn retain(&self, grants: LaunchGrants) {
        *self
            .undrained
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(grants);
    }
    pub(crate) fn terminal_time(&self) -> u64 {
        *self.ended_at.get_or_init(now_ms)
    }
    pub(crate) async fn wait(&self) -> Result<(), SandboxError> {
        self.completion().await.map_err(boot_error)
    }
    async fn completion(&self) -> Result<(), &'static str> {
        let mut finished = self.finished.clone();
        let result = finished
            .wait_for(Option::is_some)
            .await
            .map_err(|_| "sealed-stop/waiter-lost")?;
        result.expect("waited for completion")
    }

    /// Stop a start that failed and wait for its reap. The start's own error
    /// stays first, with its code: an unconfirmed stop must not hide it.
    pub(super) async fn fail_start(&self, first: SandboxError) -> SandboxError {
        self.stop();
        match self.completion().await {
            Ok(()) => first,
            Err(stage) => then_stopped(first, stage),
        }
    }

    pub(crate) fn ready(&self) -> bool {
        self.provider_live()
            && matches!(
                *self.phase.lock().unwrap_or_else(PoisonError::into_inner),
                Phase::Ready(_)
            )
    }

    pub(crate) fn stop(&self) {
        // Marked first: the waiter that the teardown wakes reads it.
        self.external_stop.send_replace(true);
        self.teardown();
    }

    // A boot refusal closes the run just like an explicit stop, but it must
    // not cancel the waiter about to receive the trusted, redacted reason.
    fn teardown(&self) {
        *self.phase.lock().unwrap_or_else(PoisonError::into_inner) = Phase::Closed;
        #[cfg(any(target_os = "linux", sealed_hvf))]
        if let Some(owner) = self.exact_owner.get().and_then(std::sync::Weak::upgrade)
            && (!self
                .exact_ordered
                .load(std::sync::atomic::Ordering::Acquire)
                || !self.provider_live())
        {
            let _ = owner.revoke();
        }
        self.stop.send_replace(true);
    }
}

/// No signal by numeric PID. Only the waiter owns the tokio Child, including its kill
/// path; the supervisor can neither reap it early nor release resources by being dropped.
pub(super) fn supervise_child(
    spawned: SpawnedVm,
    marker: Marker,
    waiter: Waiter,
    mut grants: LaunchGrants,
    mut scratch: RemoveOnDrop,
) -> (Option<VmStdin>, StopAndReap) {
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
    let stdin = child.take_stdin();
    let marker = marker.spawned();
    // On runtime shutdown or an ambiguous wait, retain on-disk state for reconciliation.
    // No live descriptors, leaked allocations or detached cleanup futures are needed.
    let staging = std::mem::take(&mut scratch.0);
    let (reaped, reap) = oneshot::channel();
    let Waiter {
        mut stop,
        finished,
        #[cfg(target_os = "linux")]
        leaf,
        #[cfg(target_os = "linux")]
        jail_drain,
    } = waiter;
    tokio::spawn(async move {
        let process = vm.sealed.as_ref().expect("sealed child");
        let exited = tokio::select! {
            biased;
            _ = process.provider_lost() => { process.stop(); None },
            _ = stop.changed() => None,
            status = child.wait() => Some(status),
        };
        // A child that had already exited ended on its own, whatever stop came after.
        let exited = exited.or_else(|| child.try_wait().ok().flatten().map(Ok));
        // The manager's stop came before the run's own end.
        let stopped = exited.is_none() && process.stop_requested();
        let own_end = exited.is_some();
        let provider_failed = !process.provider_live();
        if provider_failed {
            process.lost_end.send_replace(true);
        }
        process.teardown();
        // The manager has already closed admission. For a healthy mediated jail,
        // signal the boot owner first: its Guard cancels PID 1 and its independent
        // blocking waiter needs every served stage until the launcher proves their
        // removal. Then the owner, then each folder in index order (`drain`).
        // Provider loss, escalation and the VM end every grant at once.
        #[cfg(target_os = "linux")]
        let ordered = jail_drain.is_some() && !provider_failed;
        #[cfg(not(target_os = "linux"))]
        let ordered = false;
        // Even a confirmed wait after escalation does not replace the mount witness.
        let (status, escalated) = reap_boot(
            &mut child,
            lifeline,
            exited,
            BOOT_STOP_GRACE,
            ordered,
            || {
                #[cfg(any(target_os = "linux", sealed_hvf))]
                grants.invalidate();
            },
        )
        .await;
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
        let issuer_failed = !grants.drain().await;
        let Ok(status) = status else {
            process.retain(grants);
            finished.send_replace(Some(Err("sealed-stop/child-wait")));
            return;
        };
        vm.reaped.store(true, Ordering::SeqCst);
        #[cfg(target_os = "linux")]
        {
            // Always drive issuer drain, including after an ambiguous jail exit.
            let missing = jail_drain.and_then(|w| w.confirm().err());

            let failure = match (missing, issuer_failed, escalated) {
                (Some(_), true, _) => Some("sealed-stop/filtered-witness-and-issuer"),
                (Some(_), false, true) => Some("sealed-stop/filtered-witness-after-escalation"),
                (code @ Some(_), false, false) => code,
                (None, true, _) => Some("sealed-stop/issuer-drain"),
                (None, false, _) => None,
            };
            let leaf_result = leaf
                .ok_or("sealed-stop/cgroup-witness")
                .and_then(|ticket| ticket.confirm());
            if let Some(code) = failure.or(leaf_result.err()) {
                process.retain(grants);
                finished.send_replace(Some(Err(code)));
                return;
            }
        }
        // P48/P49 (macOS, no cgroup): drained only when the recorded proxy,
        // boot owner and VMM are gone. A proxy that did not drain or a boot
        // owner that was killed is no proof alone.
        #[cfg(sealed_hvf)]
        if let Some(code) = undrained(&staging, issuer_failed, escalated, HELPERS_GONE).await {
            process.retain(grants);
            finished.send_replace(Some(Err(code)));
            return;
        }
        #[cfg(not(any(target_os = "linux", sealed_hvf)))]
        let _ = (escalated, issuer_failed); // No sealed run on this target.
        drop(grants);
        if remove_entry(&staging).is_err() {
            finished.send_replace(Some(Err("sealed-stop/staging-retire")));
            return;
        }
        if !marker.finish(Some(status)) {
            finished.send_replace(Some(Err("sealed-stop/generation-release")));
            return;
        }
        // An exact-file owner that failed during the ordered drain is a provider
        // loss too: no final page. The stop's own result stays as it was.
        let lost = provider_failed || process.exact_failed();
        if lost {
            process.lost_end.send_replace(true);
        }
        let _ = reaped.send(end_order(lost, stopped, escalated, status));
        // A run that ended by itself with the code of a typed end (the memory
        // watchdog's): its end record is read before the exit is published,
        // so the first `worker::status` that reads it ended holds its reason.
        if own_end
            && status.code() == Some(crate::sealed::control::MEMORY_OVER_EXIT.into())
            && let Some(ending) = process.ending.get()
        {
            ending.settled(FINAL_PAGE_WAIT).await;
        }
        vm.publish_exit(Some(status));
        finished.send_replace(Some(if provider_failed {
            Err("sealed-stop/provider-lost")
        } else {
            Ok(())
        }));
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

/// `first`, then the stop's stage. A failed start is refused already, and an
/// unconfirmed stop keeps the run's slot reserved for reconciliation, so the
/// first error keeps its variant and code. A message that ends in free text
/// gets the stage; any other stays as it is and the stage goes to the log.
/// No wildcard: a new variant must choose.
fn then_stopped(first: SandboxError, stage: &str) -> SandboxError {
    use SandboxError as E;
    let t = |s: String| format!("{s}; then: {stage}");
    match first {
        E::InvalidRequest(s) => E::InvalidRequest(t(s)),
        E::NotFound(s) => E::NotFound(t(s)),
        E::AlreadyStopped(s) => E::AlreadyStopped(t(s)),
        E::AutoInstallFailed { image, reason } => E::AutoInstallFailed {
            image,
            reason: t(reason),
        },
        E::BootFailed(s) => E::BootFailed(t(s)),
        E::StateFolderRefused(s) => E::StateFolderRefused(t(s)),
        E::BoundaryUnavailable(s) => E::BoundaryUnavailable(t(s)),
        E::UnsupportedFilesystem(s) => E::UnsupportedFilesystem(t(s)),
        E::PrivacyProtected(s) => E::PrivacyProtected(t(s)),
        E::ResourceLimit(s) => E::ResourceLimit(t(s)),
        E::SourceRejected(s) => E::SourceRejected(t(s)),
        E::BuildDirRefused(s) => E::BuildDirRefused(t(s)),
        E::ScopeRefused(s) => E::ScopeRefused(t(s)),
        E::PrepareFailed(s) => E::PrepareFailed(t(s)),
        E::BuildFailed(s) => E::BuildFailed(t(s)),
        E::BuildMismatch(s) => E::BuildMismatch(t(s)),
        E::FsInvalidRequest(s) => E::FsInvalidRequest(t(s)),
        E::FsPermission(s) => E::FsPermission(t(s)),
        E::FsIo(s) => E::FsIo(t(s)),
        E::FsRegex(s) => E::FsRegex(t(s)),
        E::FsChannelAborted(s) => E::FsChannelAborted(t(s)),
        E::RunStepFailed {
            step,
            sandbox_id,
            message,
            inner_code,
        } => E::RunStepFailed {
            step,
            sandbox_id,
            message: t(message),
            inner_code,
        },
        // An identifier inside the message, a path, or no text.
        other @ (E::ConcurrentExec(_)
        | E::VmNotFound(_)
        | E::BuildInProgress(_)
        | E::ImageNotInCatalog { .. }
        | E::RootfsMissing { .. }
        | E::ExecTimedOut { .. }
        | E::StateBusy { .. }
        | E::InstanceMismatch { .. }
        | E::Unauthorized
        | E::FsNotFound { .. }
        | E::FsParentNotFound { .. }
        | E::FsWrongType { .. }
        | E::FsAlreadyExists { .. }
        | E::FsNotEmpty { .. }
        | E::FsUnsupported) => {
            tracing::warn!(error = %other, stage, "failed sealed start: stop unconfirmed");
            other
        }
    }
}

/// In order: the manager's stop that the boot owner obeyed within the grace (it exits
/// with a code), with no provider loss. Its own exit with a code (0 too) is in order
/// only with its end record of that code (`Reaped::Exited`). Any other end, such as a
/// signal from another process, has no final page.
fn end_order(
    provider_failed: bool,
    stopped: bool,
    escalated: bool,
    status: std::process::ExitStatus,
) -> Reaped {
    if provider_failed || escalated {
        return Reaped::Lost;
    }
    if stopped && status.code().is_some() {
        return Reaped::InOrder;
    }
    status
        .code()
        .and_then(|code| u8::try_from(code).ok())
        .map_or(Reaped::Lost, Reaped::Exited)
}

/// How long the macOS stop waits for the run's recorded helpers to be gone
/// (a killed proxy's reap, an orphaned VMM's parent watch) before it keeps
/// the claim.
#[cfg(sealed_hvf)]
const HELPERS_GONE: Duration = Duration::from_secs(5);

/// macOS (P48, P49): `None` when the issuer drained and the folder proxy,
/// boot owner and VMM recorded in `staging` are gone within `limit`,
/// whatever the reap said; else the stop's code, and the claim stays. As on
/// Linux, an issuer that did not drain keeps the claim even when the
/// helpers are gone.
#[cfg(sealed_hvf)]
async fn undrained(
    staging: &Path,
    issuer_failed: bool,
    escalated: bool,
    limit: Duration,
) -> Option<&'static str> {
    if issuer_failed {
        return Some("sealed-stop/issuer-drain");
    }
    let deadline = Instant::now() + limit;
    loop {
        let stage = staging.to_owned();
        let gone = tokio::task::spawn_blocking(move || {
            crate::worker_vm::mount_claims::ended::helpers_gone(&stage)
        })
        .await
        .unwrap_or(false);
        if gone {
            return None;
        }
        if Instant::now() >= deadline {
            return Some(if escalated {
                "sealed-stop/vmm-witness-after-escalation"
            } else {
                "sealed-stop/vmm-witness"
            });
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// A boot owner's process, as the stop reaps it.
pub(super) trait BootProcess {
    fn wait(&mut self) -> impl Future<Output = io::Result<std::process::ExitStatus>> + Send;
    fn start_kill(&mut self) -> io::Result<()>;
}
impl BootProcess for tokio::process::Child {
    fn wait(&mut self) -> impl Future<Output = io::Result<std::process::ExitStatus>> + Send {
        tokio::process::Child::wait(self)
    }
    fn start_kill(&mut self) -> io::Result<()> {
        tokio::process::Child::start_kill(self)
    }
}
impl BootProcess for VmChild {
    fn wait(&mut self) -> impl Future<Output = io::Result<std::process::ExitStatus>> + Send {
        VmChild::wait(self)
    }
    fn start_kill(&mut self) -> io::Result<()> {
        VmChild::start_kill(self)
    }
}

/// `ordered`: `invalidate` runs only on escalation, after the kill; the
/// caller's drain then ends each grant in order. Otherwise it runs at once.
async fn reap_boot(
    child: &mut impl BootProcess,
    lifeline: Lifeline,
    exited: Option<io::Result<std::process::ExitStatus>>,
    grace: Duration,
    ordered: bool,
    invalidate: impl FnOnce(),
) -> (io::Result<std::process::ExitStatus>, bool) {
    let deferred = if ordered {
        Some(invalidate)
    } else {
        invalidate();
        None
    };
    drop(lifeline);
    let result = match exited {
        Some(status) => (status, false),
        None => match tokio::time::timeout(grace, child.wait()).await {
            Ok(status) => (status, false),
            Err(_) => {
                let _ = child.start_kill();
                (child.wait().await, true)
            }
        },
    };
    if result.1
        && let Some(invalidate) = deferred
    {
        invalidate();
    }
    result
}

#[cfg(all(test, sealed_hvf))]
mod mac_tests {
    use super::*;
    use crate::worker_vm::mount_claims::ended;
    use std::os::unix::fs::DirBuilderExt;

    const SHORT: Duration = Duration::from_millis(300);

    fn new_stage() -> (tempfile::TempDir, PathBuf) {
        let base = tempfile::tempdir().unwrap();
        let stage = base.path().canonicalize().unwrap().join("stage");
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&stage)
            .unwrap();
        (base, stage)
    }

    /// H1 (P48, P49): a recorded VMM that still runs keeps the claim,
    /// whatever the drain and the reap said; once it is gone the stop
    /// releases it. One that ends within the bound is waited for.
    #[tokio::test]
    async fn a_recorded_vmm_that_runs_keeps_the_claim() {
        let (_base, stage) = new_stage();
        assert_eq!(undrained(&stage, false, false, SHORT).await, None);
        let mut vmm = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        ended::Helper::expect(&stage, ended::VMM)
            .unwrap()
            .spawned(vmm.id());
        for (issuer_failed, escalated, code) in [
            (true, false, "sealed-stop/issuer-drain"),
            (true, true, "sealed-stop/issuer-drain"),
            (false, true, "sealed-stop/vmm-witness-after-escalation"),
            (false, false, "sealed-stop/vmm-witness"),
        ] {
            assert_eq!(
                undrained(&stage, issuer_failed, escalated, SHORT).await,
                Some(code)
            );
        }
        vmm.kill().unwrap();
        vmm.wait().unwrap();
        assert_eq!(undrained(&stage, false, true, SHORT).await, None);

        let (_base, stage) = new_stage();
        let mut vmm = std::process::Command::new("sleep")
            .arg("1")
            .spawn()
            .unwrap();
        ended::Helper::expect(&stage, ended::VMM)
            .unwrap()
            .spawned(vmm.id());
        assert_eq!(
            undrained(&stage, false, false, Duration::from_secs(20)).await,
            None
        );
        vmm.wait().unwrap();
    }

    /// A live proxy keeps the claim; an issuer that did not drain keeps it
    /// even when its proxy is gone (as on Linux); a helper recorded before
    /// its spawn and never written proves nothing.
    #[tokio::test]
    async fn a_live_or_unrecorded_proxy_keeps_the_claim() {
        let (_base, stage) = new_stage();
        let mut proxy = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        ended::Helper::expect(&stage, ended::PROXY)
            .unwrap()
            .spawned(proxy.id());
        assert_eq!(
            undrained(&stage, false, false, SHORT).await,
            Some("sealed-stop/vmm-witness")
        );
        proxy.kill().unwrap();
        proxy.wait().unwrap();
        assert_eq!(
            undrained(&stage, true, false, SHORT).await,
            Some("sealed-stop/issuer-drain")
        );
        assert_eq!(undrained(&stage, false, false, SHORT).await, None);
        let _boot = ended::Helper::expect(&stage, ended::BOOT).unwrap();
        assert_eq!(
            undrained(&stage, false, false, SHORT).await,
            Some("sealed-stop/vmm-witness")
        );
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::{net::Shutdown, os::fd::OwnedFd, os::unix::net::UnixStream, process::Stdio};

    /// A folder lease that the test ends.
    struct Lease(watch::Sender<bool>);
    impl Lease {
        fn set(k: usize) -> (Vec<Arc<Self>>, Vec<Arc<dyn Liveness>>) {
            let leases: Vec<_> = (0..k)
                .map(|_| Arc::new(Self(watch::channel(false).0)))
                .collect();
            let live = leases.iter().map(|l| l.clone() as _).collect();
            (leases, live)
        }
        fn lose(&self) {
            self.0.send_replace(true);
        }
    }
    impl Liveness for Lease {
        fn live(&self) -> bool {
            !*self.0.borrow()
        }
        fn lost(&self) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send + '_>> {
            let mut lost = self.0.subscribe();
            Box::pin(async move {
                let _ = lost.wait_for(|lost| *lost).await;
            })
        }
    }
    const SHORT: Duration = Duration::from_millis(50);
    const LIMIT: Duration = Duration::from_secs(5);
    /// A guard against a hang, never a timing claim.
    const HANG: Duration = Duration::from_secs(20);
    const FAKE_BOOT: &str = "PRIVATE_FAKE_BOOT";

    /// A started boot owner stand-in. A test that fails kills it on drop.
    struct Fake {
        child: tokio::process::Child,
        life: Lifeline,
        stderr: tokio::process::ChildStderr,
    }

    /// The boot owner stand-in: this test binary in `fake_boot` `mode`,
    /// with its lifeline, `lane` on fd 0. Returns once the fake runs (its
    /// ready byte on fd 2), so no timed part counts its start.
    async fn boot(mode: &str, lane: Option<OwnedFd>) -> Fake {
        boot_killed_on_drop(mode, lane, true).await
    }

    /// [`boot`] with the kill-on-drop setting of its `Child`.
    async fn boot_killed_on_drop(mode: &str, lane: Option<OwnedFd>, kill: bool) -> Fake {
        use tokio::io::AsyncReadExt;
        let path = module_path!().split_once("::").unwrap().1;
        let mut cmd = tokio::process::Command::new(std::env::current_exe().unwrap());
        cmd.env_clear()
            .env(FAKE_BOOT, mode)
            .args([
                "--exact",
                &format!("{path}::fake_boot"),
                "--ignored",
                "--nocapture",
                "--test-threads=1",
                "-q",
            ])
            .stdin(lane.map_or_else(Stdio::null, Stdio::from))
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(kill);
        let life = crate::daemon_exit::attach_lifeline(&mut cmd).unwrap();
        let mut child = cmd.spawn().unwrap();
        let mut stderr = child.stderr.take().unwrap();
        let mut ready = [0];
        tokio::time::timeout(HANG, stderr.read_exact(&mut ready))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&ready, b"R");
        Fake {
            child,
            life,
            stderr,
        }
    }

    /// How a fake ended, and what it wrote on fd 2 after its ready byte.
    #[derive(Debug)]
    struct Outcome {
        status: std::process::ExitStatus,
        forced: bool,
        #[allow(dead_code)] // Read only through `Debug`, in assert messages.
        stderr: String,
    }

    /// `reap_boot` of `fake`, with a hang guard.
    async fn reaped(
        fake: Fake,
        grace: Duration,
        ordered: bool,
        invalidate: impl FnOnce(),
    ) -> Outcome {
        use tokio::io::AsyncReadExt;
        let Fake {
            mut child,
            life,
            mut stderr,
        } = fake;
        let reap = reap_boot(&mut child, life, None, grace, ordered, invalidate);
        let (status, forced) = tokio::time::timeout(grace + HANG, reap)
            .await
            .expect("the reap hung");
        let mut text = String::new();
        let _ = tokio::time::timeout(HANG, stderr.read_to_string(&mut text)).await;
        Outcome {
            status: status.unwrap(),
            forced,
            stderr: text,
        }
    }

    /// The boot owner stand-in that `boot` starts. It writes its ready
    /// byte, then by mode: `ignores` the stop (exit 3 after a long time);
    /// `obeys` it (exit 0 at lifeline EOF); `retires <ms>` (exit 0 that long
    /// after the EOF); `retired <ms>` (the same, and `D` on fd 2 before the
    /// exit); `receipt` (after the EOF, one byte on fd 0: exit 0, or 1 when
    /// the lane is gone).
    #[test]
    #[ignore = "child helper for boot()"]
    fn fake_boot() {
        use std::io::{Read, Write};
        use std::os::fd::FromRawFd;
        let Ok(mode) = std::env::var(FAKE_BOOT) else {
            return;
        };
        // SAFETY: fd 2 is this fake's stderr pipe; one live byte.
        assert_eq!(unsafe { libc::write(2, b"R".as_ptr().cast(), 1) }, 1);
        let fd = std::env::var(crate::daemon_exit::LIFELINE_FD_ENV)
            .unwrap()
            .parse()
            .unwrap();
        // SAFETY: the lifeline's read end, inherited by this fake alone.
        let mut lifeline = unsafe { std::fs::File::from_raw_fd(fd) };
        let mut eof = || assert_eq!(lifeline.read(&mut [0]).unwrap(), 0);
        let code = match mode.split_once(' ').unwrap_or((&mode, "")) {
            ("ignores", _) => {
                std::thread::sleep(HANG * 3);
                3
            }
            ("obeys", _) => {
                eof();
                0
            }
            ("retires", ms) => {
                eof();
                std::thread::sleep(Duration::from_millis(ms.parse().unwrap()));
                0
            }
            ("retired", ms) => {
                eof();
                std::thread::sleep(Duration::from_millis(ms.parse().unwrap()));
                // SAFETY: fd 2 is this fake's stderr pipe; one byte.
                i32::from(unsafe { libc::write(2, b"D".as_ptr().cast(), 1) } != 1)
            }
            ("receipt", _) => {
                eof();
                // SAFETY: fd 0 is the lane this fake borrows.
                let mut lane = unsafe { std::fs::File::from_raw_fd(0) };
                i32::from(lane.write_all(b"U").is_err())
            }
            _ => 2,
        };
        std::process::exit(code);
    }

    #[tokio::test]
    async fn the_first_loss_of_any_of_k_folders_is_the_runs_provider_loss() {
        for k in [1, 3, 40] {
            for lost in [0, k / 2, k - 1] {
                let (process, _waiter) = Process::new();
                let (leases, live) = Lease::set(k);
                process.watch_live(&live).unwrap();
                assert!(process.provider_live() && process.check_start().is_ok());
                assert!(
                    tokio::time::timeout(SHORT, process.provider_lost())
                        .await
                        .is_err()
                );
                leases[lost].lose();
                assert!(!process.provider_live());
                tokio::time::timeout(LIMIT, process.provider_lost())
                    .await
                    .unwrap();
                assert!(process.check_start().is_err());
                // One loss is enough; the others stay live.
                assert_eq!(leases.iter().filter(|l| l.live()).count(), k - 1);
            }
        }
    }

    #[tokio::test]
    async fn a_dropped_lease_is_lost_and_registration_needs_every_lease_live_once() {
        let (process, _waiter) = Process::new();
        let (_, mut live) = Lease::set(3);
        process.watch_live(&live).unwrap();
        // The process holds no lease: dropping one is its loss.
        live.remove(1);
        assert!(!process.provider_live());
        tokio::time::timeout(LIMIT, process.provider_lost())
            .await
            .unwrap();
        assert!(process.watch_live(&live).is_err(), "registered twice");
        let (process, _waiter) = Process::new();
        assert!(process.watch_live(&[]).is_err());
        let (leases, live) = Lease::set(2);
        leases[1].lose();
        assert!(process.watch_live(&live).is_err());
    }

    #[tokio::test]
    async fn exact_files_and_folders_are_live_only_together() {
        for owner_fails in [true, false] {
            let (process, _waiter) = Process::new();
            let (owner, channels) = crate::sealed::exact_file::Owner::new([0; 32], vec![]).unwrap();
            let owner = Arc::new(owner);
            process.watch_exact(&owner, false).unwrap();
            let (leases, live) = Lease::set(2);
            process.watch_live(&live).unwrap();
            assert!(process.provider_live());
            if owner_fails {
                drop(channels);
            } else {
                leases[1].lose();
            }
            tokio::time::timeout(LIMIT, process.provider_lost())
                .await
                .unwrap();
            assert!(!process.provider_live());
            let _ = owner.revoke();
            tokio::task::spawn_blocking(move || owner.drain())
                .await
                .unwrap()
                .unwrap();
        }
    }

    /// One rule on the jail: the boot owner ends first (its witness, every
    /// stage removed), then the exact owner, then the folder proxy. A VM stop
    /// (unordered) and an escalation end every grant at once, then drain.
    #[tokio::test]
    async fn grants_end_after_the_reap_in_order_or_at_once() {
        use super::super::{LoggedGrant, drain_in_order, invalidate_all};
        use std::os::unix::process::ExitStatusExt;
        // (ordered, the boot owner ignores the stop)
        for (ordered, stuck) in [(true, false), (false, false), (true, true)] {
            let log = Arc::new(Mutex::new(Vec::new()));
            let mut owner = LoggedGrant::new("owner", true, &log);
            let mut proxy = LoggedGrant::new("proxy", true, &log);
            let fake = boot(if stuck { "ignores" } else { "obeys" }, None).await;
            // The escalation's bound: short for an owner that ignores the
            // stop; for one that obeys, only a hang guard.
            let grace = if stuck { SHORT } else { HANG };
            let o = reaped(fake, grace, ordered, || {
                invalidate_all(&mut owner, &mut proxy)
            })
            .await;
            assert_eq!(o.forced, stuck, "{o:?}");
            if stuck {
                assert_eq!(o.status.signal(), Some(libc::SIGKILL), "{o:?}");
            } else {
                assert!(o.status.success(), "{o:?}");
            }
            log.lock().unwrap().push("reaped".into());
            assert!(drain_in_order(&mut owner, &mut proxy).await);
            let at_once = ["end owner", "end proxy"];
            let reaped = ["reaped"];
            let in_order = ["drain owner", "drain proxy"];
            let expected: Vec<&str> = if ordered && !stuck {
                [&reaped[..], &in_order].concat()
            } else {
                [&at_once[..], &reaped, &in_order].concat()
            };
            assert_eq!(
                *log.lock().unwrap(),
                expected,
                "ordered {ordered}, stuck {stuck}"
            );
        }
    }

    #[tokio::test]
    async fn manager_control_exact_owner_failure_invalidates_generation() {
        for unexpected in [true, false] {
            let (process, _waiter) = Process::new();
            let (owner, channels) = crate::sealed::exact_file::Owner::new([0; 32], vec![]).unwrap();
            let owner = Arc::new(owner);
            process.watch_exact(&owner, false).unwrap();
            if unexpected {
                drop(channels);
                tokio::time::timeout(Duration::from_secs(3), process.provider_lost())
                    .await
                    .unwrap();
                assert!(process.check_start().is_err());
            } else {
                process.stop();
                drop(channels);
            }
            tokio::task::spawn_blocking(move || owner.drain())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(process.provider_live(), !unexpected);
            assert_eq!(process.exact_failed(), unexpected);
        }
    }

    /// An exact-file owner lost after an ordered stop, during the drain, still
    /// reads as a loss at the end verdict; its orderly revoke never does.
    #[tokio::test]
    async fn an_exact_owner_lost_during_the_ordered_drain_is_a_late_loss() {
        for lost in [true, false] {
            let (process, _waiter) = Process::new();
            let (owner, channels) = crate::sealed::exact_file::Owner::new([0; 32], vec![]).unwrap();
            let owner = Arc::new(owner);
            process.watch_exact(&owner, true).unwrap();
            process.stop(); // Ordered: the owner stays served until the reap.
            assert!(!process.exact_failed());
            if lost {
                drop(channels);
                let mut failure = owner.failure_signal();
                tokio::time::timeout(Duration::from_secs(3), failure.wait_for(|f| *f))
                    .await
                    .unwrap()
                    .unwrap();
            } else {
                owner.revoke().unwrap();
                drop(channels);
            }
            tokio::task::spawn_blocking(move || owner.drain())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(process.exact_failed(), lost);
        }
    }

    /// The adapter's exit (soak S4): its SDK's runtime drops the waiter
    /// while the run is live. The boot owner sees its lifeline end and
    /// retires its leaf; the drop never kills it before that.
    #[test]
    fn a_dropped_waiter_lets_the_boot_owner_retire_its_leaf() {
        use std::io::Read;
        for _ in 0..3 {
            let waiters = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            let Fake {
                mut child,
                life,
                stderr,
            } = waiters.block_on(boot_killed_on_drop("retired 300", None, BOOT_KILL_ON_DROP));
            let mut said = std::fs::File::from(stderr.into_owned_fd().unwrap());
            // The waiter of a live run, as `supervise_child` holds it.
            waiters.spawn(async move {
                let _life = life;
                let _ = child.wait().await;
            });
            waiters.block_on(tokio::task::yield_now());
            drop(waiters);
            // Bounded: the fake's end closes the pipe.
            let (text, read) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let mut all = Vec::new();
                let _ = text.send(said.read_to_end(&mut all).map(|_| all));
            });
            let said = read.recv_timeout(HANG).expect("the fake hung").unwrap();
            assert_eq!(said, b"D", "killed before its retire: {said:?}");
        }
    }

    #[tokio::test]
    async fn a_boot_owner_still_retiring_its_leaf_is_not_killed() {
        // The owner's exit path after a stop: lifeline EOF, then a retire that
        // takes longer than the 1 s pump grace. Every lane gets the same grace.
        let retire = DRAIN_GRACE + Duration::from_millis(500);
        assert!(BOOT_STOP_GRACE >= crate::sealed::cgroup::RETIRE_DEADLINE + retire);
        for ordered in [true, false] {
            let mode = format!("retires {}", retire.as_millis());
            let o = reaped(boot(&mode, None).await, BOOT_STOP_GRACE, ordered, || ()).await;
            assert!(!o.forced && o.status.success(), "{o:?}");
        }
    }

    /// C4 (try-9): a boot that fails, then a drain that is unconfirmed. The
    /// boot error stays first, with its code; the stop's stage follows it.
    #[tokio::test]
    async fn a_failed_start_keeps_its_cause_before_an_unconfirmed_stop() {
        let refusal =
            || SandboxError::BoundaryUnavailable(crate::sealed::control::GUEST_COMMAND_LINE.into());
        for (first, stop, code) in [
            (
                boot_error("sealed control channel lost"),
                Some("sealed-stop/filtered-witness"),
                "S300",
            ),
            (refusal(), Some("sealed-stop/cgroup-witness"), "S305"),
            (refusal(), None, "S305"),
        ] {
            let (p, waiter) = Process::new();
            let cause = first.to_string();
            let (done, mut stopped) = (waiter.finished.clone(), waiter.stop.clone());
            tokio::spawn(async move {
                let _ = stopped.wait_for(|s| *s).await;
                done.send_replace(Some(stop.map_or(Ok(()), Err)));
            });
            let e = p.fail_start(first).await;
            let expected = match stop {
                Some(stage) => format!("{cause}; then: {stage}"),
                None => cause,
            };
            assert_eq!(e.to_string(), expected);
            assert_eq!(e.code().as_str(), code);
            assert!(*waiter.stop.borrow(), "the failed start is stopped");
        }
        // A lost waiter is an unconfirmed stop too.
        let (p, waiter) = Process::new();
        drop(waiter);
        let e = p.fail_start(boot_error("sealed readiness timed out")).await;
        assert_eq!(
            e.to_string(),
            "boot failed: sealed readiness timed out; then: sealed-stop/waiter-lost"
        );
        // Every kind keeps its variant and code; every message that ends
        // in free text gets the stage.
        use SandboxError as E;
        let stage = "sealed-stop/filtered-witness";
        let x = || "x".to_string();
        let free = [
            E::InvalidRequest(x()),
            E::NotFound(x()),
            E::AlreadyStopped(x()),
            E::AutoInstallFailed {
                image: "i".into(),
                reason: x(),
            },
            E::BootFailed(x()),
            E::StateFolderRefused(x()),
            E::BoundaryUnavailable(x()),
            E::UnsupportedFilesystem(x()),
            E::PrivacyProtected(x()),
            E::ResourceLimit(x()),
            E::SourceRejected(x()),
            E::BuildDirRefused(x()),
            E::ScopeRefused(x()),
            E::PrepareFailed(x()),
            E::BuildFailed(x()),
            E::BuildMismatch(x()),
            E::FsInvalidRequest(x()),
            E::FsPermission(x()),
            E::FsIo(x()),
            E::FsRegex(x()),
            E::FsChannelAborted(x()),
            E::RunStepFailed {
                step: "exec".into(),
                sandbox_id: "s".into(),
                message: x(),
                inner_code: crate::sandbox_daemon::errors::SandboxErrorCode::S216,
            },
        ];
        for first in free {
            let (code, text) = (first.code(), first.to_string());
            let e = then_stopped(first, stage);
            assert_eq!(
                (e.code(), e.to_string()),
                (code, format!("{text}; then: {stage}"))
            );
        }
        let kept = [
            E::ConcurrentExec(x()),
            E::VmNotFound(x()),
            E::BuildInProgress(x()),
            E::StateBusy {
                vm_id: "v".into(),
                instance: 1,
            },
            E::FsNotFound { path: "/p".into() },
            E::Unauthorized,
        ];
        for first in kept {
            let (code, text) = (first.code(), first.to_string());
            let e = then_stopped(first, stage);
            assert_eq!((e.code(), e.to_string()), (code, text));
        }
    }

    /// An obeyed stop without provider loss keeps a final page. A boot owner's
    /// own exit, 0 too, waits for its end record (`Exited`); a signal, an
    /// escalation or a provider loss has none.
    #[test]
    fn only_an_obeyed_stop_ends_in_order() {
        use std::os::unix::process::ExitStatusExt;
        let code = |code: i32| std::process::ExitStatus::from_raw(code << 8);
        let (zero, one, three) = (code(0), code(1), code(3));
        let killed = std::process::ExitStatus::from_raw(libc::SIGKILL);
        let exited = Reaped::Exited;
        for (provider_failed, stopped, escalated, status, expected) in [
            (false, true, false, one, Reaped::InOrder),
            (false, true, false, zero, Reaped::InOrder),
            // A signal from another process during the grace: no obeyed stop.
            (false, true, false, killed, Reaped::Lost),
            (false, false, false, zero, exited(0)),
            (false, false, false, one, exited(1)),
            (false, false, false, three, exited(3)),
            (false, false, false, code(137), exited(137)),
            (false, false, false, killed, Reaped::Lost),
            (false, false, true, three, Reaped::Lost),
            (true, false, false, three, Reaped::Lost),
            (false, true, true, killed, Reaped::Lost),
            (true, true, false, zero, Reaped::Lost),
            (true, false, false, zero, Reaped::Lost),
        ] {
            assert_eq!(
                end_order(provider_failed, stopped, escalated, status),
                expected,
                "{provider_failed} {stopped} {escalated} {status}"
            );
        }
    }

    #[tokio::test]
    async fn a_boot_owner_that_ignores_the_stop_is_killed_after_the_grace() {
        use std::os::unix::process::ExitStatusExt;
        let o = reaped(boot("ignores", None).await, SHORT, false, || ()).await;
        assert!(o.forced, "{o:?}");
        assert_eq!(o.status.signal(), Some(libc::SIGKILL), "{o:?}");
    }

    /// The view ends (and with it the mediated lanes) in every orderly end:
    /// the jail's view helper, or the VMM once its boot owner reaped it. The
    /// boot owner closes its last copy of the lanes only after its proof (the
    /// jail's drain witness, on both boundaries); that is no provider loss. A
    /// close before the proof (a boot owner lost before its reap, a crashed
    /// jail view) still is one. A read-write file has every acknowledged write
    /// before the lanes end.
    #[tokio::test]
    async fn exact_lanes_closed_after_the_boot_owners_proof_are_no_provider_loss() {
        use crate::sealed::exact_file::Client;
        use iii_filesystem::GrantMode::ReadWrite;
        use std::os::unix::fs::{FileExt, PermissionsExt};
        for (boundary, proven) in [
            (SealBoundary::Jail, true),
            (SealBoundary::Jail, false),
            (SealBoundary::Vm, true),
            (SealBoundary::Vm, false),
        ] {
            let scratch = tempfile::Builder::new()
                .permissions(std::fs::Permissions::from_mode(0o700))
                .tempdir()
                .unwrap();
            let run = SealRun {
                vm_id: "demo".into(),
                instance: 1.try_into().unwrap(),
                seal_id: "a".repeat(32).try_into().unwrap(),
            };
            let (process, mut waiter) = Process::new();
            waiter
                .arm_filtered_jail(boundary, true, scratch.path(), &run)
                .unwrap();
            let file = tempfile::tempfile().unwrap();
            let slots = vec![(file.try_clone().unwrap(), ReadWrite)];
            let (owner, lanes) = crate::sealed::exact_file::Owner::new([0; 32], slots).unwrap();
            // Only the jail's stop waits for the unmount receipt.
            let ordered = waiter.order_exact(&owner, scratch.path(), &run).unwrap();
            assert_eq!(ordered, boundary == SealBoundary::Jail);
            // The boot owner's side of the ticket.
            let proof =
                crate::cli::sealed_jail::drain::inert_completion(scratch.path(), &run).unwrap();
            let owner = Arc::new(owner);
            process.watch_exact(&owner, ordered).unwrap();
            // The view's last write, acknowledged before the drain proof.
            let client = tokio::task::spawn_blocking(move || {
                let client = Client::new([0; 32], lanes, vec![ReadWrite])?;
                let slot = client.slot(0)?;
                let handle = slot.open(2)?;
                assert_eq!(slot.write_from(handle, 0, 5, &mut &b"saved"[..])?, 5);
                slot.release(handle)?;
                Ok::<_, std::io::Error>(client)
            })
            .await
            .unwrap()
            .unwrap();
            let mut bytes = [0; 8];
            assert_eq!(file.read_at(&mut bytes, 0).unwrap(), 5);
            assert_eq!(&bytes[..5], b"saved");
            if proven {
                proof().unwrap();
            }
            drop(client); // The boot owner's last copies of the lanes.
            let until = Instant::now() + Duration::from_secs(5);
            while !owner.ended_by_itself() {
                assert!(Instant::now() < until);
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            assert_eq!(process.provider_live(), proven);
            let lost = tokio::time::timeout(Duration::from_millis(100), process.provider_lost());
            assert_eq!(lost.await.is_ok(), !proven);
        }
    }

    #[tokio::test]
    async fn an_ordered_jail_stop_revokes_the_exact_owner_after_the_unmount_receipt() {
        // The boot owner stands in for the jail: after lifeline EOF its
        // launcher still needs the served file stages until it reports their
        // removal and exits. Only then may the stop revoke the generation.
        for ordered in [true, false] {
            let (process, _waiter) = Process::new();
            let (owner, (ctrl, _data)) =
                crate::sealed::exact_file::Owner::new([0; 32], vec![]).unwrap();
            let owner = Arc::new(owner);
            process.watch_exact(&owner, ordered).unwrap();
            process.stop(); // An external stop runs teardown first.
            let fake = boot("receipt", Some(OwnedFd::from(ctrl))).await;
            let o = reaped(fake, HANG, ordered, || {
                let _ = owner.revoke();
            })
            .await;
            assert!(!o.forced, "{o:?}");
            assert_eq!(o.status.code(), Some(if ordered { 0 } else { 1 }), "{o:?}");
            // Either way the generation ends revoked (ordered: by the drain).
            assert!(owner.revoke().is_ok());
        }
    }

    #[tokio::test]
    async fn idle_boot_can_finish_using_its_lane_after_lifeline_eof() {
        for ordered in [true, false] {
            let (lane, peer) = UnixStream::pair().unwrap();
            // After actual lifeline EOF the inert boot emits one final byte on
            // the borrowed lane. Early shutdown deterministically prevents it.
            let fake = boot("receipt", Some(OwnedFd::from(peer))).await;
            let o = reaped(fake, HANG, ordered, || {
                lane.shutdown(Shutdown::Both).unwrap();
            })
            .await;
            assert!(!o.forced, "{o:?}");
            assert_eq!(o.status.code(), Some(if ordered { 0 } else { 1 }), "{o:?}");
        }
    }
}

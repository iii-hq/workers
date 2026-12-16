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

enum Phase {
    Starting,
    Ready(Arc<Supervisor>),
    Closed,
}

// The private FHR1 manager runs before tracing is configured. Carry only static
// teardown stages back through its existing stop error, never backend messages.
pub(super) type Completion = Option<Result<(), &'static str>>;

/// The loss signal of one folder lease, as the process watches it.
#[cfg(target_os = "linux")]
trait Liveness: Send + Sync {
    fn live(&self) -> bool;
    fn lost(&self) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send + '_>>;
}
#[cfg(target_os = "linux")]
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
    #[cfg(target_os = "linux")]
    folders: std::sync::OnceLock<Vec<std::sync::Weak<dyn Liveness>>>,
    #[cfg(target_os = "linux")]
    exact_owner: std::sync::OnceLock<std::sync::Weak<crate::sealed::exact_file::Owner>>,
    #[cfg(target_os = "linux")]
    exact_ordered: std::sync::atomic::AtomicBool,
    #[cfg(target_os = "linux")]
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
    /// here and written for the VMM's own exit 0 or a refusal before the VMM;
    /// a stop revokes at once (`false`).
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
                #[cfg(target_os = "linux")]
                exact_owner: Default::default(),
                #[cfg(target_os = "linux")]
                exact_ordered: Default::default(),
                #[cfg(target_os = "linux")]
                exact_failure: Default::default(),
                #[cfg(test)]
                staging_gate: Mutex::new(None),
                undrained: Mutex::new(None),
                ended_at: Default::default(),
                phase: Mutex::new(Phase::Starting),
                ending: Default::default(),
                #[cfg(target_os = "linux")]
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
    #[cfg(target_os = "linux")]
    pub(super) fn watch_folders(&self, healths: &[Arc<proxy::Lease>]) -> Result<(), SandboxError> {
        let healths: Vec<Arc<dyn Liveness>> = healths
            .iter()
            .map(|h| h.clone() as Arc<dyn Liveness>)
            .collect();
        self.watch_live(&healths)
    }
    #[cfg(target_os = "linux")]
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
    #[cfg(target_os = "linux")]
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
        #[cfg(target_os = "linux")]
        if let Some(s) = self.exact_failure.get() {
            return *s.borrow();
        }
        false
    }
    /// The exact owner has not failed and every folder lease is live.
    pub(super) fn provider_live(&self) -> bool {
        #[cfg(target_os = "linux")]
        if self.exact_failure.get().is_some_and(|s| *s.borrow()) {
            return false;
        }
        #[cfg(target_os = "linux")]
        if let Some(folders) = self.folders.get() {
            return folders
                .iter()
                .all(|f| f.upgrade().is_some_and(|f| f.live()));
        }
        true
    }
    /// The first loss of any provider: the exact owner or one folder lease.
    pub(super) async fn provider_lost(&self) {
        #[cfg(target_os = "linux")]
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
        #[cfg(not(target_os = "linux"))]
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
        let mut finished = self.finished.clone();
        let result = finished
            .wait_for(Option::is_some)
            .await
            .map_err(|_| boot_error("sealed-stop/waiter-lost"))?;
        result.expect("waited for completion").map_err(boot_error)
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
        #[cfg(target_os = "linux")]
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
                #[cfg(target_os = "linux")]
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
        #[cfg(not(target_os = "linux"))]
        let _ = (escalated, issuer_failed); // No Linux issuer or resource witness on this target.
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

/// In order: the manager's stop that the boot owner obeyed within the grace, or its
/// exit 0 (its workload ended while its journal was whole), with no provider loss.
/// Any other end has no final page.
fn end_order(
    provider_failed: bool,
    stopped: bool,
    escalated: bool,
    status: std::process::ExitStatus,
) -> Reaped {
    if !provider_failed && !escalated && (stopped || status.success()) {
        Reaped::InOrder
    } else {
        Reaped::Lost
    }
}

/// `ordered`: `invalidate` runs only on escalation, after the kill; the
/// caller's drain then ends each grant in order. Otherwise it runs at once.
async fn reap_boot(
    child: &mut tokio::process::Child,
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
        // (ordered, the boot owner ignores the stop)
        for (ordered, stuck) in [(true, false), (false, false), (true, true)] {
            let log = Arc::new(Mutex::new(Vec::new()));
            let mut owner = LoggedGrant::new("owner", true, &log);
            let mut proxy = LoggedGrant::new("proxy", true, &log);
            let script = if stuck {
                "import time; time.sleep(60)"
            } else {
                "import os, sys; assert os.read(int(os.environ[sys.argv[1]]), 1) == b''"
            };
            let mut cmd = tokio::process::Command::new("/usr/bin/python3");
            cmd.env_clear().args([
                "-I",
                "-B",
                "-c",
                script,
                crate::daemon_exit::LIFELINE_FD_ENV,
            ]);
            let life = crate::daemon_exit::attach_lifeline(&mut cmd).unwrap();
            let mut child = cmd.spawn().unwrap();
            drop(cmd);
            let (_, escalated) = reap_boot(
                &mut child,
                life,
                None,
                Duration::from_millis(300),
                ordered,
                || invalidate_all(&mut owner, &mut proxy),
            )
            .await;
            assert_eq!(escalated, stuck);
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

    #[tokio::test]
    async fn a_boot_owner_still_retiring_its_leaf_is_not_killed() {
        // The owner's exit path after a stop: lifeline EOF, then a retire that
        // takes longer than the 1 s pump grace. Every lane gets the same grace.
        let retire = DRAIN_GRACE + Duration::from_millis(500);
        assert!(BOOT_STOP_GRACE >= crate::sealed::cgroup::RETIRE_DEADLINE + retire);
        for ordered in [true, false] {
            let mut cmd = tokio::process::Command::new("/usr/bin/python3");
            cmd.env_clear().args([
                "-I",
                "-B",
                "-c",
                r#"
import os, sys, time
assert os.read(int(os.environ[sys.argv[1]]), 1) == b''
time.sleep(float(sys.argv[2]))
"#,
                crate::daemon_exit::LIFELINE_FD_ENV,
                &retire.as_secs_f64().to_string(),
            ]);
            let life = crate::daemon_exit::attach_lifeline(&mut cmd).unwrap();
            let mut child = cmd.spawn().unwrap();
            drop(cmd);
            let (status, forced) =
                reap_boot(&mut child, life, None, BOOT_STOP_GRACE, ordered, || ()).await;
            assert!(!forced);
            assert!(status.unwrap().success());
        }
    }

    /// Only an obeyed stop or an exit 0 without provider loss keeps a final page.
    #[test]
    fn only_an_obeyed_stop_or_exit_zero_ends_in_order() {
        use std::os::unix::process::ExitStatusExt;
        let (zero, one) = (
            std::process::ExitStatus::from_raw(0),
            std::process::ExitStatus::from_raw(1 << 8),
        );
        let killed = std::process::ExitStatus::from_raw(libc::SIGKILL);
        for (provider_failed, stopped, escalated, status, expected) in [
            (false, true, false, one, Reaped::InOrder),
            (false, false, false, zero, Reaped::InOrder),
            (false, false, false, one, Reaped::Lost),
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
        let mut cmd = tokio::process::Command::new("/usr/bin/python3");
        cmd.env_clear()
            .args(["-I", "-B", "-c", "import time; time.sleep(60)"]);
        let life = crate::daemon_exit::attach_lifeline(&mut cmd).unwrap();
        let mut child = cmd.spawn().unwrap();
        drop(cmd);
        let (status, forced) = reap_boot(
            &mut child,
            life,
            None,
            Duration::from_millis(200),
            false,
            || (),
        )
        .await;
        assert!(forced);
        assert_eq!(status.unwrap().signal(), Some(libc::SIGKILL));
    }

    /// The view ends (and with it the mediated lanes) in every orderly end:
    /// the jail's view helper, or the VMM that exits 0. The boot owner closes
    /// its last copy of the lanes only after its proof (the jail's drain
    /// witness, on both boundaries); that is no provider loss. A close before
    /// the proof (a crashed peer or boot owner) still is one. A read-write
    /// file has every acknowledged write before the lanes end.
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
            let mut cmd = tokio::process::Command::new("/usr/bin/python3");
            cmd.env_clear()
                .args([
                    "-I",
                    "-B",
                    "-c",
                    r#"
import os, sys
assert os.read(int(os.environ[sys.argv[1]]), 1) == b''
try: os.write(0, b'U')
except BrokenPipeError: sys.exit(1)
"#,
                    crate::daemon_exit::LIFELINE_FD_ENV,
                ])
                .stdin(Stdio::from(OwnedFd::from(ctrl)));
            let life = crate::daemon_exit::attach_lifeline(&mut cmd).unwrap();
            let mut child = cmd.spawn().unwrap();
            drop(cmd);
            let (status, forced) = reap_boot(
                &mut child,
                life,
                None,
                Duration::from_secs(5),
                ordered,
                || {
                    let _ = owner.revoke();
                },
            )
            .await;
            assert!(!forced);
            assert_eq!(status.unwrap().code(), Some(if ordered { 0 } else { 1 }));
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
            let mut cmd = tokio::process::Command::new("/usr/bin/python3");
            cmd.env_clear()
                .args([
                    "-I",
                    "-B",
                    "-c",
                    r#"
import os, sys
assert os.read(int(os.environ[sys.argv[1]]), 1) == b''
try: os.write(0, b'U')
except BrokenPipeError: sys.exit(1)
"#,
                    crate::daemon_exit::LIFELINE_FD_ENV,
                ])
                .stdin(Stdio::from(OwnedFd::from(peer)));
            let life = crate::daemon_exit::attach_lifeline(&mut cmd).unwrap();
            let mut child = cmd.spawn().unwrap();
            drop(cmd);
            let (status, forced) = reap_boot(
                &mut child,
                life,
                None,
                Duration::from_secs(5),
                ordered,
                || {
                    lane.shutdown(Shutdown::Both).unwrap();
                },
            )
            .await;
            assert!(!forced);
            assert_eq!(status.unwrap().code(), Some(if ordered { 0 } else { 1 }));
        }
    }
}

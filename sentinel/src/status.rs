//! Live counters behind `sentinel::status`.
//!
//! Every number the operator needs to judge whether the monitor is working is
//! a counter incremented on the path that does the thing — there is no
//! separate bookkeeping pass to drift out of sync. Two of them are the ones
//! that matter when something is wrong: `lost_before_capture` says the
//! engine's ring dropped a trace before it could be read, and `redactions`
//! says the value redactor is actually firing.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, AtomicU64, Ordering};

use tokio::sync::Notify;

use crate::{
    EngineStatusV1, GroupCountsV1, IngestStatusV1, InvestigationCountsV1, RepositoryStatusV1,
    SourcesStatusV1, StatusResponseV1, StoredPassV1, TraceStoreStateV1, WorkerConfig,
};

const TRACE_STORE_UNKNOWN: u8 = 0;
const TRACE_STORE_MEMORY: u8 = 1;
const TRACE_STORE_DISABLED: u8 = 2;

/// Shared worker counters. Only the pass over the store, which moves once a
/// row, takes a lock.
#[derive(Debug)]
pub struct Counters {
    ready: AtomicBool,
    jobs_go: AtomicBool,
    jobs_went: Notify,
    pass: Mutex<StoredPassV1>,
    trace_store: AtomicU8,
    engine_logs: AtomicBool,
    queued: AtomicU64,
    processed_total: AtomicU64,
    deduped: AtomicU64,
    dropped_own_trace: AtomicU64,
    dropped_investigation: AtomicU64,
    dropped_ignored_service: AtomicU64,
    phantom_ticks_dropped: AtomicU64,
    logs_pending_join: AtomicU64,
    logs_unattributed: AtomicU64,
    redactions: AtomicU64,
    lost_before_capture: AtomicU64,
    tick_backlog_dropped: AtomicU64,
    dropped_not_ready: AtomicU64,
    dropped_failed: AtomicU64,
    dropped_unqueued: AtomicU64,
    cut_from_traces: AtomicU64,
    evidence_left_out: AtomicU64,
    /// When the first and the last loss were noticed: 0 while there is none.
    lost_since_ms: AtomicI64,
    lost_last_ms: AtomicI64,
    /// Traces to read and jobs to hand over, before the queue.
    tick_backlog: AtomicU64,
    kept: AtomicU64,
    /// Since when the queue takes nothing: 0 while it does.
    queue_down_since_ms: AtomicI64,
    /// Jobs the queue had given up when last asked, -1 before the first time.
    failed_seen: AtomicI64,
    paused_until_ms: AtomicI64,
    /// The sources watched, and since when: 0 while there is none.
    watched: AtomicU8,
    reading_since_ms: AtomicI64,
    heard_since_ms: Mutex<BTreeMap<String, i64>>,
}

impl Default for Counters {
    fn default() -> Self {
        Self {
            ready: AtomicBool::new(false),
            jobs_go: AtomicBool::new(false),
            jobs_went: Notify::new(),
            pass: Mutex::default(),
            trace_store: AtomicU8::new(TRACE_STORE_UNKNOWN),
            // The engine ships with its log store on; a failed
            // `engine::logs::list` corrects this.
            engine_logs: AtomicBool::new(true),
            queued: AtomicU64::new(0),
            processed_total: AtomicU64::new(0),
            deduped: AtomicU64::new(0),
            dropped_own_trace: AtomicU64::new(0),
            dropped_investigation: AtomicU64::new(0),
            dropped_ignored_service: AtomicU64::new(0),
            phantom_ticks_dropped: AtomicU64::new(0),
            logs_pending_join: AtomicU64::new(0),
            logs_unattributed: AtomicU64::new(0),
            redactions: AtomicU64::new(0),
            lost_before_capture: AtomicU64::new(0),
            tick_backlog_dropped: AtomicU64::new(0),
            dropped_not_ready: AtomicU64::new(0),
            dropped_failed: AtomicU64::new(0),
            dropped_unqueued: AtomicU64::new(0),
            cut_from_traces: AtomicU64::new(0),
            evidence_left_out: AtomicU64::new(0),
            lost_since_ms: AtomicI64::new(0),
            lost_last_ms: AtomicI64::new(0),
            tick_backlog: AtomicU64::new(0),
            kept: AtomicU64::new(0),
            queue_down_since_ms: AtomicI64::new(0),
            failed_seen: AtomicI64::new(-1),
            paused_until_ms: AtomicI64::new(0),
            watched: AtomicU8::new(0),
            reading_since_ms: AtomicI64::new(0),
            heard_since_ms: Mutex::default(),
        }
    }
}

macro_rules! counter {
    ($( $field:ident => $add:ident ),+ $(,)?) => {
        impl Counters {
            $(
                pub fn $add(&self, by: u64) {
                    self.$field.fetch_add(by, Ordering::Relaxed);
                }
            )+
        }
    };
}

/// What is gone: counted, and noted when.
macro_rules! loss {
    ($( $field:ident => $add:ident ),+ $(,)?) => {
        impl Counters {
            $(
                pub fn $add(&self, by: u64) {
                    self.$field.fetch_add(by, Ordering::Relaxed);
                    self.note_loss(by, crate::ids::now_ms());
                }
            )+

            fn lost_total(&self) -> u64 {
                [$( &self.$field ),+]
                    .into_iter()
                    .map(|lost| lost.load(Ordering::Relaxed))
                    .sum()
            }
        }
    };
}

loss! {
    lost_before_capture => add_lost_before_capture,
    tick_backlog_dropped => add_tick_backlog_dropped,
    dropped_failed => add_dropped_failed,
    dropped_unqueued => add_dropped_unqueued,
    cut_from_traces => add_cut_from_traces,
}

counter! {
    processed_total => add_processed,
    deduped => add_deduped,
    dropped_own_trace => add_dropped_own_trace,
    dropped_investigation => add_dropped_investigation,
    dropped_ignored_service => add_dropped_ignored_service,
    phantom_ticks_dropped => add_phantom_ticks_dropped,
    logs_unattributed => add_logs_unattributed,
    redactions => add_redactions,
    dropped_not_ready => add_dropped_not_ready,
    evidence_left_out => add_evidence_left_out,
}

impl Counters {
    /// The durable dependencies are claimed; ingest may run.
    pub fn mark_ready(&self) {
        self.ready.store(true, Ordering::Release);
    }

    pub fn is_ready(&self) -> bool {
        self.ready.load(Ordering::Acquire)
    }

    /// The groups already stored read the way a failure reads now, or took too
    /// long: a job may look for the group of its failure.
    pub fn let_jobs_go(&self) {
        self.jobs_go.store(true, Ordering::Release);
        self.jobs_went.notify_waiters();
    }

    pub fn may_jobs_go(&self) -> bool {
        self.jobs_go.load(Ordering::Acquire)
    }

    pub async fn jobs_may_go(&self) {
        // Asked for before looking, so that one said in between is not missed.
        let went = self.jobs_went.notified();
        if !self.may_jobs_go() {
            went.await;
        }
    }

    pub fn pass(&self) -> StoredPassV1 {
        StoredPassV1 {
            failures_wait: !self.may_jobs_go(),
            ..self.pass.lock().expect("no one panics with it").clone()
        }
    }

    pub fn set_pass(&self, change: impl FnOnce(&mut StoredPassV1)) {
        change(&mut self.pass.lock().expect("no one panics with it"));
    }

    pub fn set_trace_store(&self, state: TraceStoreStateV1) {
        let encoded = match state {
            TraceStoreStateV1::Unknown => TRACE_STORE_UNKNOWN,
            TraceStoreStateV1::Memory => TRACE_STORE_MEMORY,
            TraceStoreStateV1::Disabled => TRACE_STORE_DISABLED,
        };
        self.trace_store.store(encoded, Ordering::Relaxed);
    }

    pub fn trace_store(&self) -> TraceStoreStateV1 {
        match self.trace_store.load(Ordering::Relaxed) {
            TRACE_STORE_MEMORY => TraceStoreStateV1::Memory,
            TRACE_STORE_DISABLED => TraceStoreStateV1::Disabled,
            _ => TraceStoreStateV1::Unknown,
        }
    }

    pub fn set_engine_logs(&self, available: bool) {
        self.engine_logs.store(available, Ordering::Relaxed);
    }

    /// Jobs in flight: a gauge, so it goes both ways.
    pub fn add_queued(&self, by: u64) {
        self.queued.fetch_add(by, Ordering::Relaxed);
    }

    pub fn sub_queued(&self, by: u64) {
        let _ = self
            .queued
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                Some(current.saturating_sub(by))
            });
    }

    fn note_loss(&self, by: u64, now_ms: i64) {
        if by > 0 {
            let _ = self.lost_since_ms.compare_exchange(
                0,
                now_ms,
                Ordering::Relaxed,
                Ordering::Relaxed,
            );
            self.lost_last_ms.fetch_max(now_ms, Ordering::Relaxed);
        }
    }

    /// What the queue says it holds, and how many jobs it has given up. The
    /// ones it had given up before this run asked are not this run's.
    pub fn queue_holds(&self, waiting: u64, failed: u64) {
        self.queued.store(waiting, Ordering::Relaxed);
        let failed = i64::try_from(failed).unwrap_or(i64::MAX);
        let before = self.failed_seen.swap(failed, Ordering::Relaxed);
        if before >= 0 && failed > before {
            self.add_dropped_failed((failed - before) as u64);
        }
        self.queue_up();
    }

    pub fn queue_up(&self) {
        self.queue_down_since_ms.store(0, Ordering::Relaxed);
    }

    /// The queue did not take a job, or did not answer.
    pub fn queue_down(&self, now_ms: i64) {
        let _ = self.queue_down_since_ms.compare_exchange(
            0,
            now_ms,
            Ordering::Relaxed,
            Ordering::Relaxed,
        );
    }

    pub fn is_queue_down(&self) -> bool {
        self.queue_down_since_ms.load(Ordering::Relaxed) != 0
    }

    pub fn set_tick_backlog(&self, waiting: usize) {
        self.tick_backlog.store(waiting as u64, Ordering::Relaxed);
    }

    pub fn set_kept(&self, waiting: usize) {
        self.kept.store(waiting as u64, Ordering::Relaxed);
    }

    /// ERROR logs currently holding for the span of their own trace.
    pub fn set_logs_pending_join(&self, pending: u64) {
        self.logs_pending_join.store(pending, Ordering::Relaxed);
    }

    /// Open the ingest breaker until `until_ms`.
    pub fn pause_until(&self, until_ms: i64) {
        self.paused_until_ms.store(until_ms, Ordering::Relaxed);
    }

    /// When the breaker reopens, if it is open.
    pub fn paused_until(&self, now_ms: i64) -> Option<i64> {
        let until = self.paused_until_ms.load(Ordering::Relaxed);
        (until > now_ms).then_some(until)
    }

    /// Which sources are watched now. One that is new counts from `now_ms`:
    /// what it said before was not read.
    pub fn set_watching(&self, (trace, log): (bool, bool), now_ms: i64) {
        let watched = u8::from(trace) | u8::from(log) << 1;
        let before = self.watched.swap(watched, Ordering::Relaxed);
        if watched == 0 {
            self.reading_since_ms.store(0, Ordering::Relaxed);
        } else if watched & !before != 0 {
            self.reading_since_ms.store(now_ms, Ordering::Relaxed);
        }
    }

    /// What `ignore_services` was, and is from `now_ms` on. A worker that left
    /// it is heard from then: what it did before was not kept. Only in memory:
    /// a later run reads since a later moment anyway.
    pub fn set_ignored(&self, before: &[String], now: &[String], now_ms: i64) {
        let mut heard = self.heard_since_ms.lock().expect("heard since");
        heard.retain(|worker, _| !now.contains(worker));
        let left = before.iter().filter(|worker| !now.contains(worker));
        heard.extend(left.map(|worker| (worker.clone(), now_ms)));
    }

    /// Since when every source watched now is read.
    pub fn reading_since(&self) -> Option<i64> {
        let since = self.reading_since_ms.load(Ordering::Relaxed);
        (since > 0).then_some(since)
    }

    pub fn ingest_snapshot(&self, now_ms: i64) -> IngestStatusV1 {
        let time = |at: &AtomicI64| Some(at.load(Ordering::Relaxed)).filter(|at| *at > 0);
        IngestStatusV1 {
            queued: self.queued.load(Ordering::Relaxed),
            tick_backlog: self.tick_backlog.load(Ordering::Relaxed)
                + self.kept.load(Ordering::Relaxed),
            dropped_unqueued: self.dropped_unqueued.load(Ordering::Relaxed),
            cut_from_traces: self.cut_from_traces.load(Ordering::Relaxed),
            lost_total: self.lost_total(),
            lost_since_ms: time(&self.lost_since_ms),
            lost_last_ms: time(&self.lost_last_ms),
            queue_down_since_ms: time(&self.queue_down_since_ms),
            evidence_left_out: self.evidence_left_out.load(Ordering::Relaxed),
            processed_total: self.processed_total.load(Ordering::Relaxed),
            deduped: self.deduped.load(Ordering::Relaxed),
            dropped_own_trace: self.dropped_own_trace.load(Ordering::Relaxed),
            dropped_investigation: self.dropped_investigation.load(Ordering::Relaxed),
            dropped_ignored_service: self.dropped_ignored_service.load(Ordering::Relaxed),
            phantom_ticks_dropped: self.phantom_ticks_dropped.load(Ordering::Relaxed),
            logs_pending_join: self.logs_pending_join.load(Ordering::Relaxed),
            logs_unattributed: self.logs_unattributed.load(Ordering::Relaxed),
            redactions: self.redactions.load(Ordering::Relaxed),
            lost_before_capture: self.lost_before_capture.load(Ordering::Relaxed),
            tick_backlog_dropped: self.tick_backlog_dropped.load(Ordering::Relaxed),
            dropped_not_ready: self.dropped_not_ready.load(Ordering::Relaxed),
            dropped_failed: self.dropped_failed.load(Ordering::Relaxed),
            paused_until: self.paused_until(now_ms),
            reading_since_ms: self.reading_since(),
            heard_since_ms: self.heard_since_ms.lock().expect("heard since").clone(),
        }
    }

    /// The whole status surface. Group and investigation counts come from the
    /// caller because they are database aggregates, not counters.
    pub fn snapshot(
        &self,
        config: &WorkerConfig,
        now_ms: i64,
        groups: GroupCountsV1,
        investigations: InvestigationCountsV1,
        config_error: Option<String>,
    ) -> StatusResponseV1 {
        StatusResponseV1 {
            enabled: config.enabled && self.is_ready() && config_error.is_none(),
            engine: EngineStatusV1 {
                trace_store: self.trace_store(),
                logs: self.engine_logs.load(Ordering::Relaxed),
            },
            sources: SourcesStatusV1 {
                trace: config.sources.trace.enabled,
                log: config.sources.log.enabled,
            },
            ingest: self.ingest_snapshot(now_ms),
            stored: self.pass(),
            groups,
            investigations,
            repositories: config
                .projects
                .iter()
                .map(|repository| RepositoryStatusV1 {
                    id: repository.id.clone(),
                    path: repository.path.clone(),
                    exists: Path::new(&repository.path).is_dir(),
                    workers: repository.workers.clone(),
                })
                .collect(),
            ignore_services: config.ignore_services.clone(),
            config_error,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RepositoryConfigV1;

    #[test]
    fn a_worker_without_its_dependencies_reports_itself_disabled() {
        let counters = Counters::default();
        let config = WorkerConfig::default();
        let status = counters.snapshot(
            &config,
            1_000,
            GroupCountsV1::default(),
            InvestigationCountsV1::default(),
            None,
        );
        assert!(!status.enabled, "ingest is closed until the store is ready");
        assert_eq!(status.engine.trace_store, TraceStoreStateV1::Unknown);

        counters.mark_ready();
        let status = counters.snapshot(
            &config,
            1_000,
            GroupCountsV1::default(),
            InvestigationCountsV1::default(),
            None,
        );
        assert!(status.enabled);
    }

    #[test]
    fn an_operator_disabled_worker_stays_disabled_once_ready() {
        let counters = Counters::default();
        counters.mark_ready();
        let config = WorkerConfig {
            enabled: false,
            ignore_services: vec!["sandbox".into()],
            ..WorkerConfig::default()
        };
        let status = counters.snapshot(
            &config,
            1_000,
            GroupCountsV1::default(),
            InvestigationCountsV1::default(),
            None,
        );
        assert!(!status.enabled);
        assert_eq!(status.ignore_services, ["sandbox"]);
    }

    #[test]
    fn a_refused_configuration_disables_the_worker_and_says_so() {
        let counters = Counters::default();
        counters.mark_ready();
        let status = counters.snapshot(
            &WorkerConfig::default(),
            0,
            GroupCountsV1::default(),
            InvestigationCountsV1::default(),
            Some("workers_ttl_ms must be at least 1000".into()),
        );
        assert!(!status.enabled);
        assert_eq!(
            status.config_error.as_deref(),
            Some("workers_ttl_ms must be at least 1000")
        );
    }

    #[test]
    fn the_breaker_window_closes_on_its_own() {
        let counters = Counters::default();
        assert_eq!(counters.paused_until(1_000), None);
        counters.pause_until(31_000);
        assert_eq!(counters.paused_until(1_000), Some(31_000));
        assert_eq!(counters.paused_until(31_000), None, "the window is over");
    }

    #[test]
    fn it_says_while_new_failures_wait_for_the_stored_groups() {
        let counters = Counters::default();
        assert!(counters.pass().failures_wait);
        counters.let_jobs_go();
        assert!(!counters.pass().failures_wait);
    }

    #[test]
    fn it_says_since_when_it_reads() {
        let counters = Counters::default();
        let since = || counters.ingest_snapshot(0).reading_since_ms;
        assert_eq!(since(), None, "nothing is watched yet");
        counters.set_watching((true, false), 1_000);
        assert_eq!(since(), Some(1_000));
        counters.set_watching((true, false), 2_000);
        assert_eq!(since(), Some(1_000), "each pass says the same again");
        counters.set_watching((true, true), 3_000);
        assert_eq!(since(), Some(3_000), "the logs before it were not read");
        counters.set_watching((true, false), 4_000);
        assert_eq!(since(), Some(3_000), "one less makes no new gap");
        counters.set_watching((false, false), 5_000);
        assert_eq!(since(), None);
        counters.set_watching((true, false), 6_000);
        assert_eq!(since(), Some(6_000));
    }

    #[test]
    fn it_says_since_when_it_hears_a_worker_it_ignored() {
        let counters = Counters::default();
        let names = |all: &[&str]| all.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        let since = || {
            let heard = counters.ingest_snapshot(0).heard_since_ms;
            heard.into_iter().collect::<Vec<_>>()
        };
        counters.set_ignored(&[], &names(&["store", "queue"]), 1_000);
        assert_eq!(since(), [], "none of them is heard");
        counters.set_ignored(&names(&["store", "queue"]), &names(&["queue"]), 2_000);
        assert_eq!(since(), [("store".into(), 2_000)]);
        counters.set_ignored(&names(&["queue"]), &names(&["queue"]), 3_000);
        assert_eq!(since(), [("store".into(), 2_000)], "it goes on being heard");
        counters.set_ignored(&names(&["queue"]), &[], 4_000);
        assert_eq!(
            since(),
            [("queue".into(), 4_000), ("store".into(), 2_000)],
            "each has its own"
        );
        counters.set_ignored(&[], &names(&["store"]), 5_000);
        assert_eq!(since(), [("queue".into(), 4_000)], "ignored again");
        // A later run knows nothing of it, and vouches for less.
        let later = Counters::default();
        later.set_watching((true, true), 6_000);
        let said = later.ingest_snapshot(0);
        assert_eq!(said.reading_since_ms, Some(6_000));
        assert!(said.heard_since_ms.is_empty());
    }

    #[test]
    fn the_queue_gauge_never_goes_negative() {
        let counters = Counters::default();
        counters.add_queued(2);
        counters.sub_queued(5);
        assert_eq!(counters.ingest_snapshot(0).queued, 0);
    }

    #[test]
    fn whatever_is_lost_counts_and_says_since_when() {
        let quiet = Counters::default();
        quiet.add_lost_before_capture(0);
        quiet.add_dropped_not_ready(3);
        quiet.add_evidence_left_out(3);
        let quiet = quiet.ingest_snapshot(0);
        assert_eq!(
            (quiet.lost_total, quiet.lost_since_ms, quiet.lost_last_ms),
            (0, None, None),
            "refused and delivered again is not lost, nor is an error without its trace"
        );

        for lose in [
            Counters::add_lost_before_capture,
            Counters::add_tick_backlog_dropped,
            Counters::add_dropped_failed,
            Counters::add_dropped_unqueued,
            Counters::add_cut_from_traces,
        ] {
            let counters = Counters::default();
            lose(&counters, 2);
            let seen = counters.ingest_snapshot(0);
            assert_eq!(seen.lost_total, 2);
            assert!(seen.lost_since_ms.is_some() && seen.lost_last_ms.is_some());
        }

        let counters = Counters::default();
        counters.note_loss(1, 1_000);
        counters.note_loss(1, 9_000);
        let seen = counters.ingest_snapshot(0);
        assert_eq!(
            (seen.lost_since_ms, seen.lost_last_ms),
            (Some(1_000), Some(9_000))
        );
    }

    #[test]
    fn the_jobs_a_queue_gives_up_in_this_run_are_lost() {
        let counters = Counters::default();
        counters.add_queued(40);
        counters.queue_holds(7, 3);
        let first = counters.ingest_snapshot(0);
        assert_eq!(
            (first.queued, first.lost_total),
            (7, 0),
            "the 3 are from before"
        );
        counters.queue_holds(0, 5);
        assert_eq!(counters.ingest_snapshot(0).dropped_failed, 2);
        // Somebody handed them back to the queue: that is no loss undone.
        counters.queue_holds(5, 0);
        counters.queue_holds(4, 1);
        assert_eq!(counters.ingest_snapshot(0).dropped_failed, 3);
    }

    #[test]
    fn it_says_since_when_the_queue_is_away() {
        let counters = Counters::default();
        let since = || counters.ingest_snapshot(0).queue_down_since_ms;
        counters.queue_down(1_000);
        counters.queue_down(2_000);
        assert_eq!(since(), Some(1_000));
        counters.queue_holds(0, 0);
        assert_eq!(since(), None);
        counters.queue_down(3_000);
        assert_eq!(since(), Some(3_000));
    }

    #[test]
    fn what_waits_is_what_is_read_and_what_is_handed_over() {
        let counters = Counters::default();
        counters.set_tick_backlog(4);
        counters.set_kept(3);
        assert_eq!(counters.ingest_snapshot(0).tick_backlog, 7);
    }

    #[test]
    fn repository_status_reports_whether_the_checkout_is_here() {
        let counters = Counters::default();
        let config = WorkerConfig {
            projects: vec![
                RepositoryConfigV1 {
                    id: "here".into(),
                    path: env!("CARGO_MANIFEST_DIR").into(),
                    workers: vec!["sentinel".into()],
                },
                RepositoryConfigV1 {
                    id: "gone".into(),
                    path: "/nonexistent/checkout".into(),
                    workers: vec!["ghost".into()],
                },
            ],
            ..WorkerConfig::default()
        };
        let status = counters.snapshot(
            &config,
            0,
            GroupCountsV1::default(),
            InvestigationCountsV1::default(),
            None,
        );
        assert!(status.repositories[0].exists);
        assert!(!status.repositories[1].exists);
    }
}

//! What stands between seeing a failure and the durable queue.
//!
//! A job the queue does not take is an error nobody would ever see: the tick
//! or the log that announced it does not come twice. So it is kept here, and
//! handed over again once the queue answers. What does not fit is counted as
//! lost, oldest first.

use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use async_trait::async_trait;

use crate::ingest::IngestJob;
use crate::{Counters, SentinelError, ids};

const KEPT_JOBS: usize = 5_000;
const KEPT_BYTES: usize = 16 * 1024 * 1024;
/// How often a queue that is away is tried.
const RETRY: Duration = Duration::from_secs(5);
/// How often a queue that answers is asked what it holds, in retries.
const LOOK_EVERY: u32 = 6;

/// What the queue holds of this worker's.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct QueueDepth {
    pub waiting: u64,
    /// Given up after their retries, since ever.
    pub failed: u64,
}

#[async_trait]
pub trait JobQueue: Send + Sync {
    async fn enqueue(&self, job: &IngestJob) -> Result<(), SentinelError>;
    /// `None` when it answers and does not say, as an older queue worker.
    async fn depth(&self) -> Result<Option<QueueDepth>, SentinelError>;
}

#[derive(Default)]
struct Kept {
    jobs: VecDeque<(IngestJob, usize)>,
    /// What [`same`] says of those among them.
    known: HashSet<String>,
    bytes: usize,
}

/// What two jobs that do the same thing have in common: a trace ticks again,
/// and a log whose wait ran out is found again by each sweep. Two logs never
/// are the same.
fn same(job: &IngestJob) -> Option<String> {
    match job {
        IngestJob::Trace { trace_id } => Some(format!("trace {trace_id}")),
        IngestJob::Settle { trace_id } => Some(format!("settle {trace_id}")),
        IngestJob::Promote { occurrence_id, .. } => Some(format!("promote {occurrence_id}")),
        IngestJob::Log { .. } => None,
    }
}

fn size(job: &IngestJob) -> usize {
    serde_json::to_vec(job).map_or(0, |json| json.len())
}

impl Kept {
    /// Keeps one job and says how many had to go for it.
    fn push(&mut self, job: IngestJob) -> u64 {
        if same(&job).is_some_and(|name| !self.known.insert(name)) {
            return 0;
        }
        let bytes = size(&job);
        self.bytes += bytes;
        self.jobs.push_back((job, bytes));
        let mut dropped = 0;
        while self.jobs.len() > KEPT_JOBS || self.bytes > KEPT_BYTES {
            if self.pop().is_none() {
                break;
            }
            dropped += 1;
        }
        dropped
    }

    fn pop(&mut self) -> Option<IngestJob> {
        let (job, bytes) = self.jobs.pop_front()?;
        self.bytes -= bytes;
        if let Some(name) = same(&job) {
            self.known.remove(&name);
        }
        Some(job)
    }
}

pub struct Handover {
    queue: Arc<dyn JobQueue>,
    counters: Arc<Counters>,
    kept: Mutex<Kept>,
}

impl Handover {
    pub fn new(queue: Arc<dyn JobQueue>, counters: Arc<Counters>) -> Self {
        Self {
            queue,
            counters,
            kept: Mutex::default(),
        }
    }

    /// Hands a job to the queue, or keeps it. True when the queue has it.
    pub async fn hand(&self, job: IngestJob) -> bool {
        // A queue that is away is tried by `retry` alone: each try may take
        // the whole timeout, and the observer that calls this has more to do.
        if !self.counters.is_queue_down() {
            match self.queue.enqueue(&job).await {
                Ok(()) => {
                    self.counters.add_queued(1);
                    return true;
                }
                Err(error) => self.is_away(&error),
            }
        }
        self.keep(job);
        false
    }

    fn is_away(&self, error: &SentinelError) {
        if !self.counters.is_queue_down() {
            tracing::warn!(%error, "the queue does not take jobs; keeping them until it does");
        }
        self.counters.queue_down(ids::now_ms());
    }

    fn keep(&self, job: IngestJob) {
        let mut kept = self.kept();
        let dropped = kept.push(job);
        self.counters.set_kept(kept.jobs.len());
        drop(kept);
        if dropped > 0 {
            self.counters.add_dropped_unqueued(dropped);
            tracing::warn!(
                dropped,
                "gave up jobs the queue has not taken: there is no more room"
            );
        }
    }

    /// Gives the queue what it had not taken, in the order it came.
    pub async fn retry(&self) {
        loop {
            let Some(job) = self.kept().pop() else {
                break;
            };
            if let Err(error) = self.queue.enqueue(&job).await {
                self.is_away(&error);
                let mut kept = self.kept();
                // It may have ticked again meanwhile, and wait already.
                if same(&job).is_none_or(|name| kept.known.insert(name)) {
                    let bytes = size(&job);
                    kept.bytes += bytes;
                    kept.jobs.push_front((job, bytes));
                }
                break;
            }
            self.counters.add_queued(1);
            self.counters.queue_up();
        }
        let waiting = self.kept().jobs.len();
        self.counters.set_kept(waiting);
    }

    /// Asks the queue what it holds: whether it is there, how far behind this
    /// worker is, and what it gave up.
    pub async fn look(&self) {
        match self.queue.depth().await {
            Ok(Some(depth)) => self.counters.queue_holds(depth.waiting, depth.failed),
            Ok(None) => self.counters.queue_up(),
            Err(error) => self.is_away(&error),
        }
    }

    /// Keeps at it for as long as the worker runs.
    pub async fn run(&self) {
        let mut round: u32 = 0;
        loop {
            if self.counters.is_ready() {
                if self.counters.is_queue_down() || round.is_multiple_of(LOOK_EVERY) {
                    self.look().await;
                }
                if !self.counters.is_queue_down() {
                    self.retry().await;
                }
                round = round.wrapping_add(1);
            }
            tokio::time::sleep(RETRY).await;
        }
    }

    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.kept
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    #[derive(Default)]
    struct FakeQueue {
        away: AtomicBool,
        tries: AtomicUsize,
        took: Mutex<Vec<IngestJob>>,
        failed: AtomicUsize,
    }

    #[async_trait]
    impl JobQueue for FakeQueue {
        async fn enqueue(&self, job: &IngestJob) -> Result<(), SentinelError> {
            self.tries.fetch_add(1, Ordering::SeqCst);
            if self.away.load(Ordering::SeqCst) {
                return Err(SentinelError::dependency("enqueue: no queue"));
            }
            self.took.lock().unwrap().push(job.clone());
            Ok(())
        }
        async fn depth(&self) -> Result<Option<QueueDepth>, SentinelError> {
            if self.away.load(Ordering::SeqCst) {
                return Err(SentinelError::dependency("no queue"));
            }
            Ok(Some(QueueDepth {
                waiting: self.took.lock().unwrap().len() as u64,
                failed: self.failed.load(Ordering::SeqCst) as u64,
            }))
        }
    }

    fn trace(id: &str) -> IngestJob {
        IngestJob::Trace {
            trace_id: id.into(),
        }
    }

    fn log(id: &str, body: &str) -> IngestJob {
        IngestJob::Log {
            trace_id: id.into(),
            log: serde_json::json!({ "body": body }),
        }
    }

    fn handover() -> (Arc<FakeQueue>, Arc<Counters>, Handover) {
        let queue = Arc::new(FakeQueue::default());
        let counters = Arc::new(Counters::default());
        let handover = Handover::new(queue.clone(), counters.clone());
        (queue, counters, handover)
    }

    #[tokio::test]
    async fn what_failed_while_the_queue_was_away_is_there_when_it_comes_back() {
        let (queue, counters, handover) = handover();
        queue.away.store(true, Ordering::SeqCst);
        let promote = IngestJob::Promote {
            trace_id: "d".into(),
            occurrence_id: "occ_1".into(),
        };
        let seen_before = [trace("a"), log("b", "boom"), promote.clone(), trace("c")];
        for job in seen_before.iter().cloned().chain([trace("a"), promote]) {
            assert!(!handover.hand(job).await);
        }
        let seen = counters.ingest_snapshot(0);
        assert_eq!((seen.tick_backlog, seen.queued, seen.lost_total), (4, 0, 0));
        assert!(seen.queue_down_since_ms.is_some(), "and it says so");
        assert_eq!(
            queue.tries.load(Ordering::SeqCst),
            1,
            "a queue known to be away is not tried for each"
        );

        handover.retry().await;
        assert_eq!(counters.ingest_snapshot(0).tick_backlog, 4, "still away");

        queue.away.store(false, Ordering::SeqCst);
        handover.retry().await;
        assert_eq!(*queue.took.lock().unwrap(), seen_before);
        let seen = counters.ingest_snapshot(0);
        assert_eq!((seen.tick_backlog, seen.queued, seen.lost_total), (0, 4, 0));
        assert_eq!(seen.queue_down_since_ms, None);
    }

    #[tokio::test]
    async fn what_there_is_no_room_for_is_lost_and_counted_oldest_first() {
        let (queue, counters, handover) = handover();
        queue.away.store(true, Ordering::SeqCst);
        for n in 0..KEPT_JOBS + 7 {
            handover.hand(trace(&n.to_string())).await;
        }
        assert_eq!(counters.ingest_snapshot(0).dropped_unqueued, 7);
        queue.away.store(false, Ordering::SeqCst);
        handover.retry().await;
        assert_eq!(queue.took.lock().unwrap()[0], trace("7"));

        queue.away.store(true, Ordering::SeqCst);
        let body = "x".repeat(KEPT_BYTES / 4);
        for n in 0..5 {
            handover.hand(log(&n.to_string(), &body)).await;
        }
        let seen = counters.ingest_snapshot(0);
        assert_eq!((seen.dropped_unqueued, seen.tick_backlog), (9, 3));
    }

    #[tokio::test]
    async fn a_look_finds_a_queue_that_is_away_before_anything_fails() {
        let (queue, counters, handover) = handover();
        handover.look().await;
        assert!(!counters.is_queue_down());
        queue.away.store(true, Ordering::SeqCst);
        handover.look().await;
        assert!(counters.is_queue_down());
        queue.away.store(false, Ordering::SeqCst);
        queue.failed.store(4, Ordering::SeqCst);
        handover.look().await;
        assert!(!counters.is_queue_down());
        assert_eq!(counters.ingest_snapshot(0).dropped_failed, 4);
    }
}

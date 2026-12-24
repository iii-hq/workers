//! Merges catalog refreshes: rounds run one at a time, and every change that
//! arrives while one runs is served by the one round after it.

use std::future::Future;
use std::sync::{Mutex, MutexGuard, PoisonError};

use tokio::sync::oneshot;

/// `Ok(true)` = the round changed the catalog.
pub type RoundResult = Result<bool, String>;

/// The rounds of ONE catalog. A change is served by whichever caller's
/// `round` runs next, so all callers must pass equivalent ones.
pub struct CatalogRounds {
    /// Changes no round has started for yet.
    waiting: Mutex<Vec<oneshot::Sender<RoundResult>>>,
    running: tokio::sync::Mutex<()>,
}

impl CatalogRounds {
    pub const fn new() -> Self {
        Self {
            waiting: Mutex::new(Vec::new()),
            running: tokio::sync::Mutex::const_new(()),
        }
    }

    /// The result of a round that started after this call. Of the callers one
    /// round answers, only one is told that the catalog changed: for the
    /// others it already had.
    pub async fn refresh<R>(&'static self, round: R) -> RoundResult
    where
        R: Future<Output = RoundResult> + Send + 'static,
    {
        let (answer, answered) = oneshot::channel();
        self.lock_waiting().push(answer);
        // A task of its own: a dropped caller must not stop a round that
        // others wait for.
        tokio::spawn(async move {
            let _running = self.running.lock().await;
            // Taken before the round starts, so it sees all their changes.
            let callers = std::mem::take(&mut *self.lock_waiting());
            if callers.is_empty() {
                return;
            }
            let mut result = round.await;
            for caller in callers {
                if caller.send(result.clone()).is_ok() && result.is_ok() {
                    result = Ok(false);
                }
            }
        });
        // A round that panics drops its callers' senders and the lock.
        answered
            .await
            .unwrap_or_else(|_| Err("catalog_refresh_task_failed".into()))
    }

    fn lock_waiting(&self) -> MutexGuard<'_, Vec<oneshot::Sender<RoundResult>>> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

    use tokio::sync::mpsc;
    use tokio::task::JoinHandle;

    use super::*;

    /// An engine whose rounds report their start and end when told to.
    struct Engine {
        rounds: &'static CatalogRounds,
        /// Changes made so far; a round reads it when it starts.
        changes: Arc<AtomicUsize>,
        started: mpsc::UnboundedReceiver<Round>,
        start: mpsc::UnboundedSender<Round>,
    }

    struct Round {
        saw: usize,
        end: oneshot::Sender<RoundResult>,
    }

    impl Engine {
        fn new() -> Self {
            let (start, started) = mpsc::unbounded_channel();
            Self {
                rounds: Box::leak(Box::new(CatalogRounds::new())),
                changes: Arc::default(),
                started,
                start,
            }
        }

        /// One change; returns once its caller waits.
        async fn change(&self) -> JoinHandle<RoundResult> {
            self.changes.fetch_add(1, SeqCst);
            let (changes, start) = (self.changes.clone(), self.start.clone());
            let caller = tokio::spawn(self.rounds.refresh(async move {
                let (end, ended) = oneshot::channel();
                let saw = changes.load(SeqCst);
                start.send(Round { saw, end }).unwrap();
                // A dropped `end` panics here, inside the round.
                ended.await.unwrap()
            }));
            settle().await;
            caller
        }

        async fn round(&mut self) -> Round {
            settle().await;
            self.started.try_recv().expect("a round started")
        }

        async fn no_round(&mut self) {
            settle().await;
            assert!(self.started.try_recv().is_err(), "one round too many");
        }
    }

    /// Runs every task until it waits: paused time moves only when all do.
    async fn settle() {
        tokio::time::sleep(std::time::Duration::from_millis(1)).await;
    }

    async fn results(callers: Vec<JoinHandle<RoundResult>>) -> Vec<RoundResult> {
        let mut results = Vec::new();
        for caller in callers {
            results.push(caller.await.unwrap());
        }
        results
    }

    #[tokio::test(start_paused = true)]
    async fn changes_during_a_round_share_exactly_one_more() {
        let mut engine = Engine::new();
        let first = engine.change().await;
        let running = engine.round().await;
        let mut during = Vec::new();
        for _ in 0..80 {
            during.push(engine.change().await);
        }
        engine.no_round().await;

        running.end.send(Ok(true)).unwrap();
        let next = engine.round().await;
        assert_eq!(first.await.unwrap(), Ok(true));
        next.end.send(Ok(true)).unwrap();
        engine.no_round().await;
        // One changed catalog is reported once.
        let results = results(during).await;
        assert_eq!(results[0], Ok(true));
        assert!(results[1..].iter().all(|result| *result == Ok(false)));
    }

    #[tokio::test(start_paused = true)]
    async fn a_change_during_a_round_waits_for_one_that_saw_it() {
        let mut engine = Engine::new();
        let first = engine.change().await;
        let running = engine.round().await;
        assert_eq!(running.saw, 1);
        let second = engine.change().await;
        running.end.send(Ok(true)).unwrap();
        assert_eq!(first.await.unwrap(), Ok(true));

        let next = engine.round().await;
        assert_eq!(next.saw, 2);
        assert!(!second.is_finished(), "answered by a round that missed it");
        // A change during the shared round gets a round of its own again.
        let third = engine.change().await;
        next.end.send(Ok(true)).unwrap();
        assert_eq!(second.await.unwrap(), Ok(true));
        let last = engine.round().await;
        assert_eq!(last.saw, 3);
        last.end.send(Ok(false)).unwrap();
        assert_eq!(third.await.unwrap(), Ok(false));
        engine.no_round().await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_round_fails_all_its_callers_and_the_next_one_works() {
        let mut engine = Engine::new();
        let first = engine.change().await;
        let running = engine.round().await;
        let during = vec![engine.change().await, engine.change().await];
        running.end.send(Ok(false)).unwrap();
        assert_eq!(first.await.unwrap(), Ok(false));

        let failed = Err("catalog_fetch_failed".to_string());
        engine.round().await.end.send(failed.clone()).unwrap();
        engine.no_round().await;
        assert_eq!(results(during).await, [failed.clone(), failed]);

        let after = engine.change().await;
        engine.round().await.end.send(Ok(true)).unwrap();
        assert_eq!(after.await.unwrap(), Ok(true));
    }

    #[tokio::test(start_paused = true)]
    async fn a_dropped_caller_does_not_stop_the_round() {
        let mut engine = Engine::new();
        let first = engine.change().await;
        let running = engine.round().await;
        let dropped = engine.change().await;
        let kept = engine.change().await;
        // The caller of the running round, and the one that queued the next.
        first.abort();
        dropped.abort();
        settle().await;
        engine.no_round().await;

        running.end.send(Ok(true)).expect("the round still runs");
        engine.round().await.end.send(Ok(true)).unwrap();
        engine.no_round().await;
        // The change is reported to a caller that is still there.
        assert_eq!(kept.await.unwrap(), Ok(true));
    }

    #[tokio::test(start_paused = true)]
    async fn a_panic_in_a_round_does_not_block_later_ones() {
        let mut engine = Engine::new();
        let first = engine.change().await;
        let running = engine.round().await;
        let second = engine.change().await;
        drop(running.end);
        assert_eq!(
            first.await.unwrap(),
            Err("catalog_refresh_task_failed".to_string())
        );
        engine.round().await.end.send(Ok(true)).unwrap();
        assert_eq!(second.await.unwrap(), Ok(true));
    }
}

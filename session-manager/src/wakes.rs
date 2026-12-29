//! Telling that a snooze is over.
//!
//! Whoever reads compares `until` with now ([`crate::snooze`]), so nobody
//! depends on this to be right. It is for those who watch: when the time has
//! come, `session::on-meta-updated` is called once, with
//! `metadata.snoozed.woke_at` set. That date is stored first, so a time that
//! passed while the worker was down is told of when it is back, and none twice.
//!
//! Only the main instance does it. It hears of every snooze, a bridged
//! instance's too, from the events that pass its [`Emitter`].

use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use tokio::sync::Notify;

use crate::configuration::AppState;
use crate::error::SessionError;
use crate::events::{Emitter, EventKind};
use crate::runtime::AdapterMode;
use crate::service::SessionService;
use crate::snooze::snooze_in;
use crate::types::JsonMap;

/// The longest wait without a look at the clock: it may be set, the machine
/// may have been suspended, and the adapter may have been changed.
const LONGEST_WAIT: Duration = Duration::from_secs(60);

/// How often it is asked whether anybody observes, while something is due.
const UNTIL_OBSERVED: Duration = Duration::from_secs(5);

/// When the next conversation wakes.
#[derive(Debug, Default)]
pub struct NextWake {
    /// Epoch ms; `i64::MAX`: none does. It starts in the past, so that the
    /// first look reads what is stored.
    at: AtomicI64,
    sooner: Notify,
}

impl NextWake {
    /// A session's metadata, as an event carries it.
    pub fn hear(&self, metadata: Option<&JsonMap>) {
        if let Some(until) = metadata.and_then(snooze_in).and_then(|s| s.wakes_at()) {
            self.by(until);
        }
    }

    fn by(&self, at: i64) {
        if self.at.fetch_min(at, Ordering::SeqCst) > at {
            self.sooner.notify_one();
        }
    }

    fn wait(&self, now: i64) -> Duration {
        let ahead = self.at.load(Ordering::SeqCst).saturating_sub(now).max(0);
        Duration::from_millis(ahead as u64).min(LONGEST_WAIT)
    }
}

/// Tell of every snooze that is over. One that can't be written is tried again
/// with the next look, and keeps no other waiting.
pub async fn look(service: &SessionService, emitter: &Emitter) -> Result<(), SessionError> {
    let next = &emitter.next_wake;
    // Before the read: a snooze that begins meanwhile is heard on its own.
    next.at.store(i64::MAX, Ordering::SeqCst);
    let (over, ahead) = service.snoozes().await?;
    if let Some(ahead) = ahead {
        next.by(ahead);
    }
    let mut failed = Ok(());
    for session_id in over {
        match service.woke(&session_id).await {
            Ok(((), events)) => emitter.emit_all(&events).await,
            Err(error) => failed = Err(error),
        }
    }
    failed
}

/// Runs as long as the worker does.
pub async fn run(state: AppState) {
    loop {
        let (main, service, emitter) = {
            let runtime = state.runtime.read().await;
            (
                runtime.mode == AdapterMode::FsMain,
                runtime.service.clone(),
                runtime.local_emitter.clone(),
            )
        };
        if main {
            attend(&service, &emitter).await;
        } else {
            tokio::time::sleep(LONGEST_WAIT).await;
        }
    }
}

/// Wait until the next one wakes, or one that wakes sooner is heard of, and
/// tell of those whose time has come.
async fn attend(service: &SessionService, emitter: &Emitter) {
    let next = &emitter.next_wake;
    let wait = next.wait(service.now_ms());
    if !wait.is_zero() {
        // Which of the two it was, the next round sees.
        let _ = tokio::time::timeout(wait, next.sooner.notified()).await;
        return;
    }
    // Told to nobody it would be lost, as while the observers are not back yet
    // after a start.
    if !emitter.wants(EventKind::MetaUpdated) {
        tokio::time::sleep(UNTIL_OBSERVED).await;
        return;
    }
    if let Err(error) = look(service, emitter).await {
        tracing::warn!(%error, "could not tell of a snooze that is over; trying again");
        next.by(service.now_ms() + LONGEST_WAIT.as_millis() as i64);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use serde_json::Value;

    use super::*;
    use crate::config::WorkerConfig;
    use crate::events::{EventDeliverer, ON_META_UPDATED_FN};
    use crate::functions::create::CreateRequest;
    use crate::snooze::snooze_of;
    use crate::store::counting::CountingStore;
    use crate::store::{FsStore, SessionStore};

    struct Heard {
        observed: Mutex<bool>,
        events: Mutex<Vec<Value>>,
    }

    #[async_trait]
    impl EventDeliverer for Heard {
        fn is_observed(&self, function_id: &str) -> bool {
            *self.observed.lock().unwrap() && function_id == ON_META_UPDATED_FN
        }

        async fn call(&self, _function_id: &str, payload: Value) {
            self.events.lock().unwrap().push(payload);
        }
    }

    struct Main {
        dir: tempfile::TempDir,
        store: Arc<CountingStore>,
        service: SessionService,
        heard: Arc<Heard>,
        emitter: Emitter,
    }

    impl Main {
        fn new() -> Self {
            Self::over(tempfile::tempdir().unwrap())
        }

        fn over(dir: tempfile::TempDir) -> Self {
            let store = Arc::new(CountingStore::new(FsStore::new(dir.path()).unwrap()));
            let heard = Arc::new(Heard {
                observed: Mutex::new(true),
                events: Mutex::default(),
            });
            Self {
                service: SessionService::new(store.clone(), &WorkerConfig::default()),
                emitter: Emitter::feeding_bridges(heard.clone()),
                dir,
                store,
                heard,
            }
        }

        async fn snoozed_for(&self, ms: i64) -> String {
            let created = self.service.create(CreateRequest::default()).await.unwrap();
            let id = created.0.session_id;
            let until = self.service.now_ms() + ms;
            let (_, events) = self.service.snooze(&id, Some(until)).await.unwrap();
            self.emitter.emit_all(&events).await;
            id
        }

        /// The conversations of which it was told that they woke, after so many
        /// ms of attending.
        async fn told_after(&self, ms: u64) -> Vec<String> {
            let _ = tokio::time::timeout(Duration::from_millis(ms), async {
                loop {
                    attend(&self.service, &self.emitter).await;
                }
            })
            .await;
            let events = self.heard.events.lock().unwrap();
            let woke = |event: &&Value| event["metadata"]["snoozed"]["woke_at"].is_i64();
            let id = |event: &Value| event["session_id"].as_str().unwrap().to_string();
            events.iter().filter(woke).map(id).collect()
        }
    }

    // Prevents: a snooze that ends while everybody goes on showing it asleep.
    #[tokio::test]
    async fn the_end_of_a_snooze_is_told_of_once_and_reads_only_when_due() {
        let main = Main::new();
        let late = main.snoozed_for(3_600_000).await;
        assert!(main.told_after(50).await.is_empty());
        let reads = main.store.reads().0;
        // Sooner than the one it waits for.
        let soon = main.snoozed_for(80).await;
        assert_eq!(main.told_after(500).await, [soon.clone()]);
        assert_eq!(main.told_after(100).await, [soon.clone()]);
        assert_eq!(main.store.reads().0, reads + 1);
        let (due, next) = main.service.snoozes().await.unwrap();
        assert!(due.is_empty() && next.is_some(), "{late} sleeps on");
        // Asleep again, it is told of again.
        let until = main.service.now_ms() + 80;
        let (_, events) = main.service.snooze(&soon, Some(until)).await.unwrap();
        main.emitter.emit_all(&events).await;
        assert_eq!(main.told_after(500).await, [soon.clone(), soon]);
    }

    // Prevents: a time that passed while the worker was down, or before its
    // observers were back, being told to nobody.
    #[tokio::test]
    async fn a_time_that_passed_meanwhile_is_told_of_once_somebody_observes() {
        let before = Main::new();
        let id = before.snoozed_for(20).await;
        tokio::time::sleep(Duration::from_millis(40)).await;
        let main = Main::over(before.dir);
        *main.heard.observed.lock().unwrap() = false;
        assert!(main.told_after(50).await.is_empty());
        *main.heard.observed.lock().unwrap() = true;
        assert_eq!(main.told_after(500).await, [id]);
    }

    // Prevents: a snooze ended or renewed at the last moment being told of as
    // over, and the mark coming back.
    #[tokio::test]
    async fn what_changed_since_it_was_read_is_left_alone() {
        let main = Main::new();
        let id = main.snoozed_for(3_600_000).await;
        assert!(main.service.woke(&id).await.unwrap().1.is_empty());
        main.service.unsnooze(&id, None).await.unwrap();
        assert!(main.service.woke(&id).await.unwrap().1.is_empty());
        assert!(main.service.woke("s_gone").await.unwrap().1.is_empty());
        let stored = main.store.get_meta(&id).await.unwrap().unwrap();
        assert!(snooze_of(&stored).is_none());
    }
}

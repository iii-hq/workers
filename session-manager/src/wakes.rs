//! Telling that a snooze is over.
//!
//! Whoever reads compares `until` with now ([`crate::snooze`]), so nobody
//! depends on this to be right. It is for those who watch: when the time has
//! come and somebody observes `session::on-meta-updated`, that is called once
//! more, with `metadata.snoozed.woke_at` set. The date is stored first, so a
//! time that passed while the worker was down is told of when it is back. Like
//! every event, it reaches whoever observes at that moment.
//!
//! Only the main instance does it. It hears of every snooze, a bridged
//! instance's too, from the events that pass its [`Emitter`] and from what is
//! written through the store protocol.

use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use tokio::sync::Notify;

use crate::configuration::AppState;
use crate::error::SessionError;
use crate::events::{Emitter, EventKind};
use crate::runtime::AdapterMode;
use crate::service::SessionService;
use crate::snooze::{Snooze, snooze_in};
use crate::types::JsonMap;

/// The longest wait without a look at the clock: it may be set, and the
/// machine may have been suspended.
const LONGEST_WAIT: Duration = Duration::from_secs(60);

/// How often it is asked whether anybody observes, while something is due.
const UNTIL_OBSERVED: Duration = Duration::from_secs(5);

/// When the next conversation wakes.
#[derive(Debug)]
pub struct NextWake {
    /// Epoch ms; `i64::MAX`: none does.
    at: AtomicI64,
    /// The clock when it was last asked for the wait.
    clock: AtomicI64,
    sooner: Notify,
}

impl Default for NextWake {
    /// In the past, so that the first look reads what is stored.
    fn default() -> Self {
        Self {
            at: AtomicI64::new(i64::MIN),
            clock: AtomicI64::new(i64::MIN),
            sooner: Notify::new(),
        }
    }
}

impl NextWake {
    /// A session's metadata, as it is told of or stored.
    pub fn hear(&self, metadata: Option<&JsonMap>) {
        let untold = |snooze: Snooze| snooze.wakes_at(i64::MAX);
        if let Some(until) = metadata.and_then(snooze_in).and_then(untold) {
            self.by(until);
        }
    }

    /// Whoever waits sees at once what has changed.
    pub fn look_again(&self) {
        self.sooner.notify_one();
    }

    fn by(&self, at: i64) {
        if self.at.fetch_min(at, Ordering::SeqCst) > at {
            self.look_again();
        }
    }

    /// Nothing when something is due, or when the clock went back: what was
    /// told of by the wrong time is read again.
    fn wait(&self, now: i64) -> Duration {
        if self.clock.swap(now, Ordering::SeqCst) > now {
            self.at.store(i64::MIN, Ordering::SeqCst);
        }
        let ahead = self.at.load(Ordering::SeqCst).saturating_sub(now).max(0);
        Duration::from_millis(ahead as u64).min(LONGEST_WAIT)
    }

    async fn rest(&self, wait: Duration) {
        // Whether the time is up or something changed, the next round sees.
        let _ = tokio::time::timeout(wait, self.sooner.notified()).await;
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
            emitter.next_wake.rest(LONGEST_WAIT).await;
        }
    }
}

/// Wait until the next one wakes, or one that wakes sooner is heard of, and
/// tell of those whose time has come.
async fn attend(service: &SessionService, emitter: &Emitter) {
    let next = &emitter.next_wake;
    let wait = next.wait(service.now_ms());
    if !wait.is_zero() {
        next.rest(wait).await;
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
    use std::sync::atomic::AtomicBool;
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use serde_json::Value;

    use super::*;
    use crate::config::WorkerConfig;
    use crate::events::{EventDeliverer, ON_META_UPDATED_FN};
    use crate::functions::create::CreateRequest;
    use crate::service::{Clock, UuidIds};
    use crate::snooze::snooze_of;
    use crate::store::counting::CountingStore;
    use crate::store::{FsStore, SessionStore};

    struct SetClock(AtomicI64);

    impl Clock for SetClock {
        fn now_ms(&self) -> i64 {
            self.0.load(Ordering::SeqCst)
        }
    }

    #[derive(Default)]
    struct Heard {
        deaf: AtomicBool,
        events: Mutex<Vec<Value>>,
    }

    #[async_trait]
    impl EventDeliverer for Heard {
        fn is_observed(&self, function_id: &str) -> bool {
            !self.deaf.load(Ordering::SeqCst) && function_id == ON_META_UPDATED_FN
        }

        async fn call(&self, _function_id: &str, payload: Value) {
            self.events.lock().unwrap().push(payload);
        }
    }

    struct Main {
        dir: tempfile::TempDir,
        store: Arc<CountingStore>,
        clock: Arc<SetClock>,
        service: SessionService,
        heard: Arc<Heard>,
        emitter: Emitter,
    }

    impl Main {
        fn new() -> Self {
            Self::over(tempfile::tempdir().unwrap(), 1_000)
        }

        fn over(dir: tempfile::TempDir, now: i64) -> Self {
            let store = Arc::new(CountingStore::new(FsStore::new(dir.path()).unwrap()));
            let clock = Arc::new(SetClock(AtomicI64::new(now)));
            let heard = Arc::new(Heard::default());
            let ids = Arc::new(UuidIds);
            let config = WorkerConfig::default();
            Self {
                service: SessionService::with_parts(store.clone(), ids, clock.clone(), &config),
                emitter: Emitter::feeding_bridges(heard.clone()),
                dir,
                store,
                clock,
                heard,
            }
        }

        fn at(&self, now: i64) {
            self.clock.0.store(now, Ordering::SeqCst);
        }

        async fn conversation(&self) -> String {
            let created = self.service.create(CreateRequest::default()).await.unwrap();
            created.0.session_id
        }

        async fn snooze(&self, id: &str, until: i64) {
            let (_, events) = self.service.snooze(id, Some(until)).await.unwrap();
            self.emitter.emit_all(&events).await;
        }

        /// The conversations of which it was told that they woke.
        fn told(&self) -> Vec<String> {
            let events = self.heard.events.lock().unwrap();
            let woke = |event: &&Value| event["metadata"]["snoozed"]["woke_at"].is_i64();
            let id = |event: &Value| event["session_id"].as_str().unwrap().to_string();
            events.iter().filter(woke).map(id).collect()
        }

        /// Attends until there is nothing to do but wait.
        async fn attended(&self) {
            while self.emitter.next_wake.wait(self.service.now_ms()).is_zero() {
                attend(&self.service, &self.emitter).await;
            }
        }
    }

    // Prevents: a snooze that ends while everybody goes on showing it asleep.
    #[tokio::test]
    async fn the_end_of_a_snooze_is_told_of_once_and_reads_only_when_due() {
        let main = Main::new();
        let (late, soon) = (main.conversation().await, main.conversation().await);
        main.snooze(&late, 90_000).await;
        main.attended().await;
        main.snooze(&soon, 2_000).await;
        main.attended().await;
        assert!(main.told().is_empty());
        let reads = main.store.reads().0;
        main.at(2_000);
        main.attended().await;
        main.at(3_000);
        main.attended().await;
        assert_eq!(main.told(), std::slice::from_ref(&soon));
        assert_eq!(main.store.reads().0, reads + 1);
        // Asleep again, it is told of again.
        main.snooze(&soon, 4_000).await;
        main.at(90_000);
        main.attended().await;
        let mut told = main.told();
        told[1..].sort();
        let mut both = [soon.clone(), late];
        both.sort();
        assert_eq!((&told[0], &told[1..]), (&soon, &both[..]));
    }

    // Prevents: a snooze that is heard of while another one is waited for
    // being told of only when that one ends.
    #[tokio::test]
    async fn one_that_ends_sooner_is_not_waited_past() {
        let main = Main::new();
        let id = main.conversation().await;
        main.attended().await;
        let told = async {
            while main.told().is_empty() {
                attend(&main.service, &main.emitter).await;
            }
        };
        let snoozed = async {
            tokio::task::yield_now().await;
            main.snooze(&id, 1_001).await;
            main.at(1_001);
        };
        let both = async { tokio::join!(told, snoozed) };
        tokio::time::timeout(LONGEST_WAIT / 2, both).await.unwrap();
        assert_eq!(main.told(), [id]);
    }

    // Prevents: a time that passed while the worker was down, or before its
    // observers were back, being told to nobody.
    #[tokio::test]
    async fn a_time_that_passed_meanwhile_is_told_of_once_somebody_observes() {
        let before = Main::new();
        let id = before.conversation().await;
        before.snooze(&id, 2_000).await;
        let main = Main::over(before.dir, 9_000);
        main.heard.deaf.store(true, Ordering::SeqCst);
        let attended = tokio::time::timeout(Duration::from_millis(50), main.attended()).await;
        assert!(attended.is_err() && main.store.reads().0 == 0);
        main.heard.deaf.store(false, Ordering::SeqCst);
        main.attended().await;
        assert_eq!(main.told(), [id]);
    }

    // Prevents: a clock that ran ahead for a while taking the real end away.
    #[tokio::test]
    async fn an_end_told_of_by_a_wrong_clock_is_told_of_again() {
        let main = Main::new();
        let id = main.conversation().await;
        main.snooze(&id, 5_000).await;
        main.at(80_000);
        main.attended().await;
        main.at(3_000);
        main.attended().await;
        assert_eq!(main.told(), std::slice::from_ref(&id));
        main.at(5_000);
        main.attended().await;
        assert_eq!(main.told(), [id.clone(), id]);
    }

    // Prevents: a snooze ended or renewed at the last moment being told of as
    // over, and the mark coming back.
    #[tokio::test]
    async fn what_changed_since_it_was_read_is_left_alone() {
        let main = Main::new();
        let id = main.conversation().await;
        main.snooze(&id, 2_000).await;
        assert!(main.service.woke(&id).await.unwrap().1.is_empty());
        main.at(3_000);
        main.service.unsnooze(&id, None).await.unwrap();
        assert!(main.service.woke(&id).await.unwrap().1.is_empty());
        assert!(main.service.woke("s_gone").await.unwrap().1.is_empty());
        let stored = main.store.get_meta(&id).await.unwrap().unwrap();
        assert!(snooze_of(&stored).is_none());
    }
}

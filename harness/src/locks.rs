//! Per-session in-process serialization. The `harness-turn` queue orders queued
//! steps by session, while `harness::function::resolve` and the pending sweep
//! also write turn records OFF the queue (child completion, approval decisions,
//! cron). Guarding every writer with one per-session lock closes their
//! read-modify-write race within a single process.
//!
//! NOTE: this is single-process correctness. A multi-process deployment needs
//! an engine-level compare-and-set on the turn record; the fail-safe is the
//! deterministic entry id, which keeps duplicate deliveries idempotent.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use tokio::sync::OwnedMutexGuard;

use crate::calling_chat::Sender;
use crate::types::message::AgentMessage;

type LockMap = Arc<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>;

#[derive(Clone, Default)]
pub struct SessionLocks {
    map: LockMap,
}

/// A held [`SessionLocks`] lock. Dropping it releases the lock, and removes
/// the key's entry when nobody else holds or waits for it, so the map holds
/// only the keys in use.
pub struct LockGuard {
    guard: Option<OwnedMutexGuard<()>>,
    key: String,
    map: LockMap,
}

impl Drop for LockGuard {
    fn drop(&mut self) {
        drop(self.guard.take());
        let mut map = self.map.lock().unwrap_or_else(|p| p.into_inner());
        // Every holder and waiter keeps a clone, made under the map's lock:
        // one left is the map's own.
        if map
            .get(&self.key)
            .is_some_and(|lock| Arc::strong_count(lock) == 1)
        {
            map.remove(&self.key);
        }
    }
}

impl SessionLocks {
    pub fn new() -> Self {
        Self::default()
    }

    /// Acquire the lock for `session_id`, creating it on first use.
    pub async fn guard(&self, session_id: &str) -> LockGuard {
        let lock = {
            let mut map = self.map.lock().unwrap_or_else(|p| p.into_inner());
            map.entry(session_id.to_string())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
                .clone()
        };
        LockGuard {
            guard: Some(lock.lock_owned().await),
            key: session_id.to_string(),
            map: self.map.clone(),
        }
    }

    /// Whether somebody waits for the lock while another holds it.
    #[cfg(test)]
    pub(crate) fn wanted(&self, session_id: &str) -> bool {
        let map = self.map.lock().unwrap_or_else(|p| p.into_inner());
        // The map's own clone and the holder's are two.
        map.get(session_id)
            .is_some_and(|lock| Arc::strong_count(lock) > 2)
    }

    /// [`Self::guard`] without waiting: `None` while someone holds the lock.
    pub fn try_guard(&self, session_id: &str) -> Option<LockGuard> {
        let mut map = self.map.lock().unwrap_or_else(|p| p.into_inner());
        // Tried under the map's lock: a refused clone is gone before a holder's
        // drop counts them, so that drop still removes the entry.
        let guard = map
            .entry(session_id.to_string())
            .or_default()
            .clone()
            .try_lock_owned()
            .ok()?;
        Some(LockGuard {
            guard: Some(guard),
            key: session_id.to_string(),
            map: self.map.clone(),
        })
    }

    /// How many hold or wait for the lock of `session_id`.
    #[cfg(test)]
    pub(crate) fn users(&self, session_id: &str) -> usize {
        let map = self.map.lock().unwrap_or_else(|p| p.into_inner());
        // The map keeps a clone of its own.
        map.get(session_id)
            .map_or(0, |lock| Arc::strong_count(lock) - 1)
    }

    /// Keys with an entry (held, waited for, or not yet cleaned).
    #[cfg(test)]
    fn len(&self) -> usize {
        self.map.lock().unwrap_or_else(|p| p.into_inner()).len()
    }
}

/// Per-turn in-process cancel signals. `harness::stop` fires one lock-free so
/// the running step can observe the stop where durable state can't reach it:
/// inside the `router::chat` await (via `watch`) and between tool executions
/// (via `is_fired`) — the tool phase holds the session lock, so the durable
/// abort write is blocked behind it by construction. Level-triggered `watch`
/// channels: a fire before subscribe is still observed. Keyed by turn_id so a
/// stale fire can never cancel a newer turn. Same single-process caveat as
/// `SessionLocks` above.
#[derive(Clone, Default)]
pub struct TurnCancels {
    map: Arc<Mutex<HashMap<String, Cancel>>>,
    /// The last [`Self::tick`].
    last: Arc<Mutex<i64>>,
    /// When each session was asked to stop. See [`Self::note_stop`].
    asked: Arc<Mutex<HashMap<String, Stops>>>,
}

/// How long [`TurnCancels::note_stop`] is kept: far longer than a send takes to
/// start its turn.
const STOP_KEPT_MS: i64 = 3_600_000;

/// Each `harness::stop` by when it was asked for, with the chat that asked
/// (`None`: a person, or nobody known).
type Stops = BTreeMap<i64, Option<Sender>>;

struct Cancel {
    fired: tokio::sync::watch::Sender<bool>,
    /// When each `harness::stop` of the turn was asked for.
    stops: Stops,
}

impl Default for Cancel {
    fn default() -> Self {
        Self {
            fired: tokio::sync::watch::channel(false).0,
            stops: Stops::new(),
        }
    }
}

impl TurnCancels {
    pub fn new() -> Self {
        Self::default()
    }

    /// Signal cancellation for `turn_id` (idempotent).
    pub fn fire(&self, turn_id: &str) {
        let mut map = self.map.lock().unwrap_or_else(|p| p.into_inner());
        map.entry(turn_id.to_string())
            .or_default()
            .fired
            .send_replace(true);
    }

    /// The next stamp in the order of stops and messages: the time in ms, but
    /// always later than the last stamp and than `seen`, one a record already
    /// has. So two are never the same, and the order holds when the system's
    /// clock is set back.
    pub fn tick(&self, seen: Option<i64>) -> i64 {
        let mut last = self.last.lock().unwrap_or_else(|p| p.into_inner());
        let next = (*last).max(seen.unwrap_or(0)) + 1;
        *last = next.max(AgentMessage::now_ms());
        *last
    }

    /// `stamp`, of a stop or a message that came now, for a record that has the
    /// stamp `seen` of the other. One that [`Self::tick`] has not reached is
    /// from before the harness started again with its clock set back: what came
    /// now is later.
    pub fn later_than(&self, stamp: i64, seen: Option<i64>) -> i64 {
        match seen {
            Some(seen) if seen >= self.tick(None) => self.tick(Some(seen)),
            _ => stamp,
        }
    }

    /// Note a `harness::stop` of `session_id`, before its turn is looked for.
    /// A message that came first may still be on its way to a turn: the turn it
    /// starts finds the stop in [`Self::stopped_since`].
    pub fn note_stop(&self, session_id: &str, asked_at: i64, by: Option<&Sender>) {
        let mut asked = self.asked.lock().unwrap_or_else(|p| p.into_inner());
        asked.retain(|_, stops| {
            stops.retain(|at, _| *at > asked_at - STOP_KEPT_MS);
            !stops.is_empty()
        });
        let stops = asked.entry(session_id.to_string()).or_default();
        stops.insert(asked_at, by.cloned());
    }

    /// Take back the stop of `session_id` noted at `asked_at`: it was refused.
    pub fn forget_stop(&self, session_id: &str, asked_at: i64) {
        let mut asked = self.asked.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(stops) = asked.get_mut(session_id) {
            stops.remove(&asked_at);
        }
    }

    /// When `session_id` was last asked to stop, if that came after a message
    /// with the stamp `written_at`.
    pub fn stopped_since(&self, session_id: &str, written_at: Option<i64>) -> Option<i64> {
        let asked = self.asked.lock().unwrap_or_else(|p| p.into_inner());
        let asked_at = asked.get(session_id)?.last_key_value().map(|(at, _)| *at);
        asked_at.filter(|at| written_at.is_some_and(|written_at| written_at < *at))
    }

    /// The chat that asked for the first of the stops [`Self::stopped_since`]
    /// is about.
    pub fn stopper_since(&self, session_id: &str, written_at: Option<i64>) -> Option<Sender> {
        let asked = self.asked.lock().unwrap_or_else(|p| p.into_inner());
        let mut later = asked.get(session_id)?.range(written_at?.checked_add(1)?..);
        later.next()?.1.clone()
    }

    /// [`Self::fire`] for a `harness::stop` asked for at `asked_at`, by the
    /// chat `by` when one is known.
    pub fn stop(&self, turn_id: &str, asked_at: i64, by: Option<&Sender>) {
        let mut map = self.map.lock().unwrap_or_else(|p| p.into_inner());
        let cancel = map.entry(turn_id.to_string()).or_default();
        cancel.stops.insert(asked_at, by.cloned());
        cancel.fired.send_replace(true);
    }

    /// When the latest [`Self::stop`] of `turn_id` was asked for.
    pub fn stopped_at(&self, turn_id: &str) -> Option<i64> {
        let map = self.map.lock().unwrap_or_else(|p| p.into_inner());
        map.get(turn_id)?.stops.last_key_value().map(|(at, _)| *at)
    }

    /// When the first one was.
    pub fn first_stopped_at(&self, turn_id: &str) -> Option<i64> {
        let map = self.map.lock().unwrap_or_else(|p| p.into_inner());
        map.get(turn_id)?.stops.first_key_value().map(|(at, _)| *at)
    }

    /// The chat that asked for it. A later stop never changes the answer.
    pub fn stopped_by(&self, turn_id: &str) -> Option<Sender> {
        let map = self.map.lock().unwrap_or_else(|p| p.into_inner());
        map.get(turn_id)?.stops.first_key_value()?.1.clone()
    }

    pub fn is_fired(&self, turn_id: &str) -> bool {
        let map = self.map.lock().unwrap_or_else(|p| p.into_inner());
        map.get(turn_id).is_some_and(|c| *c.fired.borrow())
    }

    /// Subscribe to `turn_id`'s cancel signal, creating it on first use.
    pub fn watch(&self, turn_id: &str) -> tokio::sync::watch::Receiver<bool> {
        let mut map = self.map.lock().unwrap_or_else(|p| p.into_inner());
        map.entry(turn_id.to_string())
            .or_default()
            .fired
            .subscribe()
    }

    /// Drop `turn_id`'s signal once the turn is terminal.
    pub fn clear(&self, turn_id: &str) {
        let mut map = self.map.lock().unwrap_or_else(|p| p.into_inner());
        map.remove(turn_id);
    }
}

#[cfg(test)]
mod tests {
    use super::{STOP_KEPT_MS, SessionLocks, TurnCancels};
    use crate::types::turn::SkillContext;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    #[test]
    fn stamps_only_go_up() {
        let clock = TurnCancels::default();
        let first = clock.tick(None);
        assert!(clock.clone().tick(None) > first);
        // A message this process queued is where it is.
        assert_eq!(clock.later_than(first, Some(first + 1)), first);
        // The clock was an hour ahead, and is set back.
        let ahead = first + 3_600_000;
        assert_eq!(clock.tick(Some(ahead)), ahead + 1);
        assert_eq!(clock.tick(None), ahead + 2);
        // A restart forgets that, and meets it on a record.
        let clock = TurnCancels::default();
        let asked_at = clock.tick(None);
        assert!(clock.later_than(asked_at, Some(ahead)) > ahead);
        assert_eq!(clock.later_than(asked_at, None), asked_at);
    }

    #[test]
    fn a_turn_knows_its_first_stop_and_its_last() {
        let cancels = TurnCancels::default();
        cancels.fire("t");
        assert_eq!(cancels.first_stopped_at("t"), None);
        for asked_at in [12, 10, 11] {
            cancels.stop("t", asked_at, None);
        }
        assert_eq!(cancels.first_stopped_at("t"), Some(10));
        assert_eq!(cancels.stopped_at("t"), Some(12));
        assert_eq!(cancels.first_stopped_at("other"), None);
    }

    #[test]
    fn the_first_stop_says_who_stopped() {
        let by = |id: &str| Some(crate::calling_chat::Sender::session(id, None));
        let cancels = TurnCancels::default();
        cancels.stop("chat first", 10, by("s_1").as_ref());
        cancels.stop("chat first", 11, None);
        cancels.stop("chat first", 12, by("s_2").as_ref());
        assert_eq!(cancels.stopped_by("chat first"), by("s_1"));
        cancels.stop("person first", 10, None);
        cancels.stop("person first", 11, by("s_1").as_ref());
        assert_eq!(cancels.stopped_by("person first"), None);
        cancels.fire("deleted");
        assert_eq!(cancels.stopped_by("deleted"), None);

        for (at, who) in [(10, by("s_1")), (20, None), (30, by("s_2"))] {
            cancels.note_stop("s", at, who.as_ref());
        }
        assert_eq!(cancels.stopper_since("s", Some(9)), by("s_1"));
        assert_eq!(cancels.stopper_since("s", Some(10)), None, "the person's");
        assert_eq!(cancels.stopper_since("s", Some(25)), by("s_2"));
        assert_eq!(cancels.stopper_since("s", Some(30)), None);
        assert_eq!(cancels.stopper_since("s", None), None);
    }

    #[test]
    fn a_stop_is_about_what_came_before_it() {
        let cancels = TurnCancels::default();
        cancels.note_stop("s", 10, None);
        assert_eq!(cancels.stopped_since("s", Some(9)), Some(10));
        assert_eq!(cancels.stopped_since("s", Some(11)), None);
        assert_eq!(cancels.stopped_since("s", None), None);
        assert_eq!(cancels.stopped_since("other", Some(9)), None);
        // Two can be noted out of order.
        cancels.note_stop("s", 8, None);
        assert_eq!(cancels.stopped_since("s", Some(9)), Some(10));
        // One was refused: the other still counts.
        cancels.forget_stop("s", 10);
        assert_eq!(cancels.stopped_since("s", Some(9)), None);
        assert_eq!(cancels.stopped_since("s", Some(7)), Some(8));
        cancels.note_stop("s", 10, None);
        cancels.note_stop("s", 10, None);
        cancels.note_stop("s", 12, None);
        assert_eq!(cancels.stopped_since("s", Some(9)), Some(12));
        cancels.forget_stop("s", 12);
        // One of another session long after lets it go.
        cancels.note_stop("other", 10 + STOP_KEPT_MS, None);
        assert_eq!(cancels.stopped_since("s", Some(9)), None);
    }

    /// The property the abort-write fix relies on: two holders of the SAME
    /// session lock never overlap, so a read-modify-write under the guard can't
    /// be clobbered by a concurrent one (e.g. harness::stop vs the turn loop).
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn same_session_critical_sections_never_overlap() {
        let locks = SessionLocks::new();
        let inside = Arc::new(AtomicBool::new(false));
        let overlaps = Arc::new(AtomicU32::new(0));

        let tasks: Vec<_> = (0..16)
            .map(|_| {
                let (locks, inside, overlaps) = (locks.clone(), inside.clone(), overlaps.clone());
                tokio::spawn(async move {
                    let _g = locks.guard("s").await;
                    // If mutual exclusion holds, `inside` is always false here.
                    if inside.swap(true, Ordering::SeqCst) {
                        overlaps.fetch_add(1, Ordering::SeqCst);
                    }
                    tokio::task::yield_now().await; // widen the window for a racer
                    inside.store(false, Ordering::SeqCst);
                })
            })
            .collect();
        for t in tasks {
            t.await.unwrap();
        }
        assert_eq!(
            overlaps.load(Ordering::SeqCst),
            0,
            "critical sections overlapped"
        );
    }

    /// Different sessions must NOT serialize — holding one session's guard can't
    /// block another session's stop/step.
    #[tokio::test]
    async fn distinct_sessions_do_not_block_each_other() {
        let locks = SessionLocks::new();
        let held = locks.guard("a").await;
        // A different session acquires without waiting on `held`.
        let _other = locks.guard("b").await;
        drop(held);
    }

    #[tokio::test]
    async fn post_generation_refresh_keeps_a_filter_written_in_the_unlocked_window() {
        let locks = SessionLocks::new();
        let initial_guard = locks.guard("s").await;
        let durable = Arc::new(tokio::sync::Mutex::new(SkillContext {
            filter: Some(vec!["old".into()]),
            baseline: Some("durable baseline".into()),
            baseline_ref: None,
        }));
        let writer_locks = locks.clone();
        let writer_durable = durable.clone();
        let writer = tokio::spawn(async move {
            let _guard = writer_locks.guard("s").await;
            writer_durable.lock().await.filter = Some(vec!["new".into()]);
        });

        let mut in_memory = Some(SkillContext {
            filter: Some(vec!["old".into()]),
            baseline: Some("generation baseline".into()),
            baseline_ref: None,
        });
        drop(initial_guard);
        writer.await.unwrap();

        let _post_generation_guard = locks.guard("s").await;
        let durable = durable.lock().await;
        crate::skills::refresh_filter(&mut in_memory, Some(&durable));

        assert_eq!(in_memory.as_ref().unwrap().filter, Some(vec!["new".into()]));
        assert_eq!(
            in_memory.as_ref().unwrap().baseline.as_deref(),
            Some("generation baseline")
        );
    }

    /// The property the chat-abort backstop relies on: level-triggering. A fire
    /// BEFORE anyone subscribes is still observed by a later watch/is_fired.
    /// Prevents: one map entry per key ever locked (a usage row per day and
    /// conversation) kept for the process's life. An entry goes with its
    /// last holder, never while someone waits for it.
    #[tokio::test]
    async fn unused_lock_entries_are_removed() {
        let locks = SessionLocks::new();
        drop(locks.guard("usage_daily:2026-12-08/s_a").await);
        assert_eq!(locks.len(), 0);
        let held = locks.guard("s").await;
        let waiter = {
            let locks = locks.clone();
            tokio::spawn(async move {
                let _g = locks.guard("s").await;
            })
        };
        // Let the waiter clone the lock and park on it.
        while Arc::strong_count(locks.map.lock().unwrap().get("s").unwrap()) < 3 {
            tokio::task::yield_now().await;
        }
        drop(held);
        assert_eq!(locks.len(), 1, "kept while the waiter needs it");
        waiter.await.unwrap();
        assert_eq!(locks.len(), 0);
    }

    /// Prevents: a refused try leaving an entry behind, or keeping the
    /// holder's drop from removing it.
    #[tokio::test]
    async fn a_try_never_waits_and_leaves_no_entry() {
        let locks = SessionLocks::new();
        let held = locks.guard("s").await;
        assert!(locks.try_guard("s").is_none());
        drop(held);
        assert_eq!(locks.len(), 0);
        let tried = locks.try_guard("s");
        assert!(tried.is_some());
        assert!(locks.try_guard("s").is_none(), "a try holds the lock");
        drop(tried);
        assert_eq!(locks.len(), 0);
    }

    #[tokio::test]
    async fn cancel_fired_before_subscribe_is_observed() {
        let cancels = TurnCancels::new();
        cancels.fire("t1");
        assert!(cancels.is_fired("t1"));
        let rx = cancels.watch("t1");
        assert!(*rx.borrow());
        assert!(!cancels.is_fired("t2"));
        cancels.clear("t1");
        assert!(!cancels.is_fired("t1"));
    }
}

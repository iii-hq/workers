//! `slack::message::*`: a chat follows one channel, thread or person until it
//! ends (docs/sops/events-and-watches.md).
//!
//! What is new comes from [`crate::messages`]; [`rules`] decide what is told
//! and when a watch ends, [`standing`] asks Slack how a thing stands before it
//! is followed, and `again` says what `watch` does with an id it knows. Watches
//! are kept in this worker's own namespace of `state`, with what they have told
//! and how far they have read.

mod again;
mod functions;
pub mod rules;
pub mod standing;
pub mod thing;
pub mod types;

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use iii_sdk::runtime::IIIConnectionState;
use iii_sdk::{Call, CallRequest, Dispatch, IIIClient, Observer};
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::clients::state::Own;
use crate::deps::Deps;
use crate::httpio::now_unix;
use crate::messages::MessageArrived;
use crate::messages::look::Look;
use crate::messages::reading::Place;
pub use functions::*;
use rules::{Read, Watch};

pub const ON_EVENT_FN: &str = "slack::message::on-event";

/// How long an ended watch can still be asked about.
const KEEP_ENDED_MS: i64 = 7 * 24 * 3_600_000;
/// How long found messages are kept for a watch that is being started: longer
/// than it takes to ask Slack about the thing.
const LATELY_MS: i64 = 5 * 60_000;
const MOST_LATELY: usize = 500;
/// Between two tries to read the watches back from a `state` that is not there.
const LONGEST_RETRY: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct Watches {
    inner: Mutex<Inner>,
    /// The stored watches are read back and none runs.
    idle: AtomicBool,
    kept: Own,
}

impl Watches {
    /// Whether any watch may want a message, one not read back yet included,
    /// without waiting for one that is being told.
    pub fn any(&self) -> bool {
        !self.idle.load(Ordering::Relaxed)
    }
}

#[derive(Default)]
struct Inner {
    /// `state` was read after the start.
    loaded: bool,
    watches: BTreeMap<String, Watch>,
    /// What was found lately, with when.
    lately: VecDeque<(i64, MessageArrived)>,
}

impl Inner {
    fn note(&mut self, message: &MessageArrived, now: i64) {
        self.lately.push_back((now, message.clone()));
        let old = |(at, _): &(i64, MessageArrived)| *at < now - LATELY_MS;
        while self.lately.len() > MOST_LATELY || self.lately.front().is_some_and(old) {
            self.lately.pop_front();
        }
    }

    fn idle(&self) -> bool {
        self.loaded && !self.watches.values().any(Watch::live)
    }

    /// Takes the stored watches back, once, and gives them what was found
    /// before: Slack's events come once. Whatever a watch has seen it skips, now
    /// and when its thing is read on from where it had got to.
    fn take_back(&mut self, stored: Vec<Watch>, now: i64) {
        for mut watch in stored {
            self.catch_up(&mut watch, now);
            self.watches.insert(watch.watch_id.clone(), watch);
        }
        self.loaded = true;
    }

    /// Gives a watch what was found lately. For a new one that is what came
    /// since it was asked for: its thing may be read already, for somebody else,
    /// and is not read again.
    fn catch_up(&self, watch: &mut Watch, now: i64) {
        let mut lately: Vec<&MessageArrived> = self.lately.iter().map(|(_, m)| m).collect();
        lately.sort_by(|a, b| a.ts.cmp(&b.ts));
        for message in lately {
            watch.offer(message, now);
        }
    }
}

/// Whether an observer with these args observes the watch. One that names no
/// watch must not count: the news it hears would not have reached the chat.
fn names(args: &Value, watch_id: &str) -> bool {
    args["watch_id"] == watch_id
}

/// Who observes this watch: whoever names it in the args, whatever else they
/// filter on.
fn observers(iii: &IIIClient, watch_id: &str) -> Vec<Observer> {
    let mut observers = iii.observers(ON_EVENT_FN);
    observers.retain(|observer| names(observer.args_value(), watch_id));
    observers
}

fn observed(iii: &IIIClient, watch: &Watch) -> bool {
    !observers(iii, &watch.watch_id).is_empty()
}

/// Whether one of the watch's observers lets this event through its filters.
fn reaches(observers: &[Observer], event: &Value) -> bool {
    let call = Call {
        function_id: ON_EVENT_FN.into(),
        input: event.clone(),
        output: Some(event.clone()),
        ..Call::default()
    };
    observers.iter().any(|observer| observer.matches(&call))
}

/// Reads the watches back after a start. Until then there are none, and
/// everything else goes on.
pub async fn read_back(deps: Arc<Deps>) {
    let mut wait = Duration::from_secs(1);
    while let Err(e) = load(&deps).await {
        tracing::debug!(error = %e, "the Slack watches are not read back yet");
        tokio::time::sleep(wait).await;
        wait = (wait * 2).min(LONGEST_RETRY);
    }
}

/// Reads the watches back once.
pub async fn load(deps: &Deps) -> Result<(), Error> {
    if deps.watches.inner.lock().await.loaded {
        return Ok(());
    }
    let timeout = deps.cfg().await.timeout_ms;
    // Without the lock: a `state` that hangs holds up nobody else.
    let stored = deps.watches.kept.list(&deps.iii, timeout).await?;
    let mut inner = deps.watches.inner.lock().await;
    if inner.loaded {
        return Ok(());
    }
    let mut watches = Vec::new();
    for value in stored {
        match serde_json::from_value::<Watch>(value) {
            Ok(watch) => watches.push(watch),
            Err(e) => tracing::warn!(error = %e, "a stored Slack watch was not understood"),
        }
    }
    inner.take_back(watches, now_unix() * 1000);
    deps.watches.idle.store(inner.idle(), Ordering::Relaxed);
    // An observer may have the same place read already, from later on.
    let cfg = deps.cfg().await;
    let mut poll = deps.messages.poll.lock().await;
    for watch in inner.watches.values().filter(|watch| watch.live()) {
        if let Some(place) = watch.place(&cfg)
            && let Some(reading) = poll.readings.get_mut(&place)
        {
            reading.go_back(&watch.look, Instant::now());
        }
    }
    Ok(())
}

async fn save(deps: &Deps, watch: &mut Watch) -> Result<(), Error> {
    let timeout = deps.cfg().await.timeout_ms;
    let kept = &deps.watches.kept;
    kept.put(&deps.iii, &watch.watch_id, &json!(watch), timeout)
        .await?;
    watch.dirty = false;
    Ok(())
}

/// What the live watches need read, and from where on.
pub async fn wanted(deps: &Deps) -> BTreeMap<Place, Look> {
    let inner = deps.watches.inner.lock().await;
    deps.watches.idle.store(inner.idle(), Ordering::Relaxed);
    let cfg = deps.cfg().await;
    let mut wanted: BTreeMap<Place, Look> = BTreeMap::new();
    for watch in inner.watches.values().filter(|watch| watch.live()) {
        let Some(place) = watch.place(&cfg) else {
            continue;
        };
        let read = wanted.entry(place).or_insert_with(|| watch.look.clone());
        read.back_to(&watch.look);
    }
    wanted
}

/// A message either source found.
pub async fn offer(deps: &Deps, message: &MessageArrived, now: i64) {
    let mut inner = deps.watches.inner.lock().await;
    for watch in inner.watches.values_mut() {
        watch.offer(message, now);
    }
    inner.note(message, now);
}

/// After each look at Slack: ends what ended, tells what is due, and saves.
pub async fn settle(deps: &Deps, now: i64) {
    let mut inner = deps.watches.inner.lock().await;
    if inner.watches.is_empty() {
        return;
    }
    let cfg = deps.cfg().await;
    let mut forgotten = Vec::new();
    for (id, watch) in &mut inner.watches {
        if watch.live() {
            let read = match watch.place(&cfg) {
                Some(place) => {
                    let poll = deps.messages.poll.lock().await;
                    poll.readings.get(&place).map(|reading| Read {
                        looked: reading.looked,
                        gone: reading.gone,
                        refusals: reading.refusals,
                        last_error: reading.last_error.clone(),
                        look: reading.look.clone(),
                    })
                }
                // Slack's events tell of it; there is nothing to read.
                None => Some(Read {
                    looked: true,
                    last_error: watch.blind(&cfg),
                    look: watch.look.clone(),
                    ..Read::default()
                }),
            };
            if let Some(read) = read {
                watch.read(read, now);
            }
        }
        if watch.live() || watch.final_due {
            let observers = observers(&deps.iii, id);
            watch.pass(!observers.is_empty(), now);
            if let Some(event) = watch.due(now).map(|event| json!(event))
                && reaches(&observers, &event)
                && tell(deps, event).await
            {
                watch.told(now);
            }
        }
        if watch.ended_at.is_some_and(|at| now - at > KEEP_ENDED_MS) {
            forgotten.push(id.clone());
        } else if watch.dirty
            && let Err(e) = save(deps, watch).await
        {
            // Tried again at the next look; until then it is only in memory.
            tracing::warn!(error = %e, watch_id = %id, "a Slack watch was not saved");
        }
    }
    for id in forgotten {
        let kept = &deps.watches.kept;
        let removed = kept.put(&deps.iii, &id, &Value::Null, cfg.timeout_ms).await;
        if removed.is_ok() {
            inner.watches.remove(&id);
        }
    }
}

/// Calls the event. A failed call leaves the news held.
async fn tell(deps: &Deps, event: Value) -> bool {
    // Without the engine the SDK would keep each try and send them all once it
    // is back.
    if deps.iii.get_connection_state() != IIIConnectionState::Connected {
        return false;
    }
    // Through the engine, which delivers it: a call within this process would
    // succeed while the engine is away.
    let request = CallRequest {
        function_id: ON_EVENT_FN.into(),
        payload: event,
        action: None,
        timeout_ms: Some(10_000),
    }
    .dispatch(Dispatch::Remote);
    match deps.iii.call(request).await {
        Ok(_) => true,
        Err(e) => {
            tracing::warn!(error = %e, "slack::message::on-event was not called");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::watches::types::Thing;

    fn message(ts: &str) -> MessageArrived {
        let message = json!({
            "event_id": format!("slack:default:C1:{ts}"), "workspace": "default", "channel": "C1",
            "ts": ts, "user": "U1", "own": false, "for_me": false, "kind": "message",
            "use_user_token": false, "bridge_answers": false,
        });
        serde_json::from_value(message).unwrap()
    }

    fn watch(since: &str) -> Watch {
        let thing = Thing {
            workspace: "default".into(),
            channel: Some("C1".into()),
            thread_ts: None,
            user: None,
        };
        let expires_at = chrono::DateTime::from_timestamp_millis(i64::from(i32::MAX)).unwrap();
        Watch::new("w1".into(), thing, false, expires_at, since)
    }

    #[test]
    fn a_new_watch_hears_what_somebody_else_had_read_since_it_was_asked_for() {
        let mut inner = Inner::default();
        for ts in ["102.0", "099.0", "101.0"] {
            inner.note(&message(ts), 0);
        }
        let mut watch = watch("100.0");
        inner.catch_up(&mut watch, 0);
        let held: Vec<_> = watch.held.iter().map(|m| m.ts.as_str()).collect();
        assert_eq!(held, ["101.0", "102.0"]);
        // The loop may still be about to offer it.
        watch.offer(&message("102.0"), 0);
        assert_eq!(watch.held.len(), 2);
    }

    #[test]
    fn a_watch_read_back_hears_once_what_slacks_events_brought_before() {
        assert!(Watches::default().any(), "one may be stored");
        let mut stored = watch("100.0");
        stored.offer(&message("101.0"), 0);
        stored.told(0);
        let stored: Watch = serde_json::from_value(json!(stored)).unwrap();

        let mut inner = Inner::default();
        assert!(!inner.idle());
        // Slack sends one again, and both sources find the other.
        for ts in ["101.0", "102.0", "102.0"] {
            inner.note(&message(ts), 0);
        }
        inner.take_back(vec![stored], 0);
        assert!(!inner.idle());
        let watch = inner.watches.get_mut("w1").unwrap();
        // Then its channel is read on from where it had got to.
        for round in 0..2 {
            for ts in ["101.0", "102.0"] {
                watch.offer(&message(ts), 0);
            }
            let held: Vec<_> = watch.held.iter().map(|m| m.ts.as_str()).collect();
            let expected: &[&str] = if round == 0 { &["102.0"] } else { &[] };
            assert_eq!(held, expected);
            watch.told(0);
        }

        watch.unwatch(0);
        assert!(inner.idle(), "nobody waits for a message now");
    }

    #[test]
    fn what_was_found_is_not_kept_for_long() {
        let mut inner = Inner::default();
        inner.note(&message("101.0"), 0);
        inner.note(&message("102.0"), LATELY_MS + 1);
        assert_eq!(inner.lately.len(), 1);
        for _ in 0..2 * MOST_LATELY {
            inner.note(&message("103.0"), LATELY_MS + 1);
        }
        assert_eq!(inner.lately.len(), MOST_LATELY);
    }

    #[test]
    fn only_who_names_the_watch_observes_it() {
        assert!(names(&json!({ "watch_id": "w1" }), "w1"));
        for every in [json!({}), json!(null), json!({ "watch_id": null })] {
            assert!(!names(&every, "w1"), "{every}");
        }
        assert!(!names(&json!({ "watch_id": "w2" }), "w1"));
    }
}
